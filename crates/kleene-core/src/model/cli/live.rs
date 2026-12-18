//! Codex, Claude Code or Cursor's agent kept working in one turn across a step's tool calls, as it works on its own: the step's tools are
//! offered by a server of this process that holds each call open ([`stub::serve_held`]); the call is given
//! to the engine as the reply, the engine runs it through its gate as any tool, and its result goes back to
//! Codex as the tool's own when the engine asks the model again. Codex's context and its provider's cache
//! stay with the one process, instead of the transcript being sent to a new one at every step.
//!
//! A request continues the session when it is the same conversation (the same first messages) with the
//! results of exactly the calls the session holds. Any other request — another conversation, a step with
//! other tools, an answer in a schema — and the session is let go, and the call is made as one of its own.

use super::{CLAUDE_PREFIX, Cli, CliModel, Codex, Cursor, ModelError, Reply, Request, SERVER, ToolCall, Usage, stub};
use crate::interrupt::Interrupt;
use crate::model::Delta;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::Child;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Calls made together come within this of each other; after it, the batch is the reply.
const BATCH_QUIET: Duration = Duration::from_millis(400);
const POLL: Duration = Duration::from_millis(25);
/// Sessions kept at once (a request's agents, a background agent's own): the oldest is let go.
const MOST: usize = 4;

/// How Codex is told it is called in a session.
pub(super) const PROTOCOL: &str = "\n\n# How you are called\n\
You are the model inside the Kleene harness. What was said and done before is given to you as a transcript: \
<user> messages, <assistant> messages (your earlier replies, with the <tool_call>s you made) and each <tool_result>.\n\
To act, call the tools of the MCP server `kleene`: a tool these instructions call `read` is that server's `read`. \
Call them as tools, never as text. The harness runs each call and gives you its result as the tool's result; \
a result may end with notes from the harness or the person (<user>, <system>): follow them. \
Keep working with the tools until the task is done, then answer in words. A call that comes back refused or not \
run was decided by the harness: do not repeat it.\n\
You have no other tools: no shell, no files and no web of your own. Never write the transcript's tags yourself.";

/// One Codex turn, alive between calls.
pub(super) struct Session {
    cli: Cli,
    child: Child,
    group: u32,
    lines: mpsc::Receiver<String>,
    calls: mpsc::Receiver<stub::Held>,
    _stub: stub::Stub,
    _dir: tempfile::TempDir,
    said: Arc<Mutex<String>>,
    /// The tools it was offered, as they were offered.
    tools: String,
    /// The calls it made and waits on, by the id they were given.
    pending: Vec<(String, stub::Held)>,
    /// The last instruction the engine sent after the conversation, said again only when it changes.
    instruction: String,
    made: usize,
    /// Prompt tokens sent to it since its last reply (the transcript, then results), counted with the next.
    owed: u64,
    /// Tokens counted for its replies so far; its own count, at the end of its turn, is the whole.
    counted: Usage,
    used: Instant,
    /// Among the processes stopped when kleene ends: a session kept between two calls, or left by a turn that was
    /// stopped, is in a group of its own and would go on without kleene.
    _at_work: crate::process::AtWork,
}

impl Drop for Session {
    fn drop(&mut self) {
        crate::process::kill_group(self.group, &mut self.child);
    }
}

#[derive(Default)]
pub(super) struct Sessions(Mutex<HashMap<u64, Session>>);

/// The conversation a request belongs to: its first messages (the system prompt and the request).
fn key(messages: &[Value]) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for message in messages.iter().take(2) {
        std::hash::Hash::hash(&message.to_string(), &mut hash);
    }
    std::hash::Hasher::finish(&hash)
}

fn text_of(message: &Value) -> String {
    super::text_of(&message["content"])
}

impl Session {
    /// The results of the calls this session waits on, as the request gives them, with what was said after
    /// them; none when the request does not go on from this session.
    fn results(&self, request: &Request<'_>) -> Option<(Vec<String>, String)> {
        let messages = request.messages;
        let ids: Vec<&str> = self.pending.iter().map(|(id, _)| id.as_str()).collect();
        let at = messages.iter().rposition(|m| {
            m["role"] == "assistant"
                && m["tool_calls"]
                    .as_array()
                    .is_some_and(|calls| calls.iter().filter_map(|c| c["id"].as_str()).collect::<Vec<_>>() == ids)
        })?;
        let mut results: Vec<Option<String>> = vec![None; ids.len()];
        let mut after = Vec::new();
        for message in &messages[at + 1..] {
            match message["role"].as_str() {
                Some("tool") => {
                    let id = message["tool_call_id"].as_str().unwrap_or_default();
                    let slot = ids.iter().position(|i| *i == id)?;
                    results[slot] = Some(text_of(message));
                }
                Some(role) => after.push((role.to_string(), text_of(message))),
                None => {}
            }
        }
        let results: Vec<String> = results.into_iter().collect::<Option<_>>()?;
        // (The engine's last message is its instruction for the step: said again only when it changes.)
        let mut notes = String::new();
        let last = after.len().saturating_sub(1);
        for (i, (role, text)) in after.iter().enumerate() {
            if i == last && role == "user" && *text == self.instruction {
                continue;
            }
            notes.push_str(&format!("\n\n<{role}>\n{text}\n</{role}>"));
        }
        if request.require_tool {
            notes.push_str("\n\n<system>\nYour next reply must call a tool.\n</system>");
        }
        Some((results, notes))
    }
}

impl CliModel {
    /// The reply of a Codex session: the one this request goes on from, or a new one.
    pub(super) fn complete_live(
        &self,
        request: &Request<'_>,
        tools: Vec<Value>,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        let key = key(request.messages);
        let offered = Value::Array(tools.clone()).to_string();
        let kept = self.sessions.0.lock().ok().and_then(|mut s| s.remove(&key));
        let instruction = request.messages.last().filter(|m| m["role"] == "user").map(text_of).unwrap_or_default();
        // (A session told to end its turn before a call's result came has no turn left to give it to.)
        let kept = kept.filter(|s| s.tools == offered && !s.pending.iter().any(|(_, held)| held.expired()));
        let mut session = match kept {
            Some(mut session) => match session.results(request) {
                Some((results, notes)) => {
                    let last = results.len().saturating_sub(1);
                    let mut sent = 0;
                    for (i, ((_, held), result)) in session.pending.drain(..).zip(results).enumerate() {
                        let result = if i == last { result + &notes } else { result };
                        sent += crate::budget::estimate_tokens(&result);
                        held.answer(result);
                    }
                    session.owed += sent as u64;
                    session.instruction = instruction;
                    session
                }
                None => self.start(request, tools, offered, instruction)?,
            },
            None => self.start(request, tools, offered, instruction)?,
        };
        session.used = Instant::now();
        let reply = Self::read(&mut session, interrupt, on);
        // (A session waiting on calls is kept for the next request; one whose turn ended, or failed, is let go.)
        if matches!(&reply, Ok(r) if !r.tool_calls.is_empty() && !r.interrupted)
            && let Ok(mut sessions) = self.sessions.0.lock()
        {
            if sessions.len() >= MOST
                && let Some(oldest) = sessions.iter().min_by_key(|(_, s)| s.used).map(|(k, _)| *k)
            {
                sessions.remove(&oldest);
            }
            sessions.insert(key, session);
        }
        reply
    }

    fn start(
        &self,
        request: &Request<'_>,
        tools: Vec<Value>,
        offered: String,
        instruction: String,
    ) -> Result<Session, ModelError> {
        let local = |e: std::io::Error| ModelError::Server(format!("cannot prepare the call: {e}"));
        let (system, pieces, pictures) = super::transcript(request);
        let system = system.replace(super::PROTOCOL, PROTOCOL);
        // (Cursor's agent gives up on an MCP call after 60 s, a limit `-p` has no setting for.)
        let patience = (self.cli == Cli::Cursor).then_some(Duration::from_secs(50));
        // (Cursor's agent and Claude Code pass a result's image blocks to their model; Codex's are not tried.)
        let (stub, calls) =
            stub::serve_held(tools, patience, matches!(self.cli, Cli::Cursor | Cli::Claude)).map_err(local)?;
        let dir = super::nowhere().map_err(local)?;
        let mut cmd = self.command(request, &system, Some(stub.port()), dir.path(), &pictures);
        // (Its calls wait on the engine, which may run a long check or ask the person: no limit of the agent's.
        // They are kleene's to allow, by its own gate when it runs them: the agent is not to refuse or cancel
        // them for want of someone to approve them, as it does headless.)
        match self.cli {
            Cli::Codex => {
                cmd.args(["-c", &format!("mcp_servers.{SERVER}.tool_timeout_sec=86400")]);
                cmd.args(["-c", &format!("mcp_servers.{SERVER}.default_tools_approval_mode=\"approve\"")]);
                cmd.args(["-c", "approval_policy=\"never\""]);
            }
            Cli::Claude => {
                cmd.args(["--allowedTools", &format!("mcp__{SERVER}")]);
                cmd.env("MCP_TOOL_TIMEOUT", "86400000");
            }
            Cli::Cursor => {
                cmd.arg("--force");
                super::cursor_servers(dir.path(), stub.port()).map_err(local)?;
            }
        }
        let mut child = cmd.spawn().map_err(|e| self.missing(&e))?;
        let group = child.id();
        let input = match self.cli {
            Cli::Codex => pieces.join("\n\n"),
            Cli::Claude => super::claude_input(&pieces, &pictures),
            Cli::Cursor => super::cursor_input(&system, request.tools, &pieces, None),
        };
        let owed = crate::budget::estimate_tokens(&(system.clone() + &input)) as u64;
        if let Some(mut stdin) = child.stdin.take() {
            std::thread::spawn(move || {
                let _ = stdin.write_all(input.as_bytes());
            });
        }
        let said = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let said = Arc::clone(&said);
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = stderr.read_to_string(&mut text);
                if let Ok(mut said) = said.lock() {
                    *said = text;
                }
            });
        }
        let (tx, lines) = mpsc::channel::<String>();
        if let Some(stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        Ok(Session {
            cli: self.cli,
            child,
            group,
            lines,
            calls,
            _stub: stub,
            _dir: dir,
            said,
            tools: offered,
            pending: Vec::new(),
            instruction,
            made: 0,
            owed,
            counted: Usage::default(),
            used: Instant::now(),
            _at_work: crate::process::AtWork::new(group),
        })
    }

    /// Reads the session on to its next calls (held) or the end of its turn.
    fn read(session: &mut Session, interrupt: &Interrupt, on: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        let mut reading = Codex::default();
        let mut claude = ClaudeTurn::default();
        let mut cursor = Cursor::default();
        let mut calls: Vec<ToolCall> = Vec::new();
        let mut quiet: Option<Instant> = None;
        let ended = loop {
            if interrupt.is_raised() {
                return Ok(Reply { interrupted: true, ..Reply::default() });
            }
            while let Ok(held) = session.calls.try_recv() {
                session.made += 1;
                let id = format!("codex-{}-{}", session.group, session.made);
                on(&Delta::Tool(held.name.clone()));
                calls.push(ToolCall { id: id.clone(), name: held.name.clone(), arguments: held.arguments.to_string() });
                session.pending.push((id, held));
                quiet = Some(Instant::now());
            }
            // (Claude Code and Cursor's agent make their calls one at a time, each after the result of the one before:
            // the call held is the whole of the batch, and waiting for another was 0.4s lost at every step. Codex
            // makes several at once. What the agent has said up to here is read first, with no wait.)
            let ready = match session.cli {
                Cli::Codex => quiet.is_some_and(|at| at.elapsed() >= BATCH_QUIET),
                Cli::Claude | Cli::Cursor => !calls.is_empty(),
            };
            match session.lines.recv_timeout(if ready { Duration::ZERO } else { POLL }) {
                Ok(line) => {
                    let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
                    // (Its calls are the ones the server holds; its account of them is not read twice.)
                    let done = match session.cli {
                        Cli::Codex => {
                            let done = reading.event(&event, on);
                            reading.reply.tool_calls.clear();
                            done.map(|_| event["type"] == "turn.completed")
                        }
                        Cli::Claude => claude.event(&event, on),
                        Cli::Cursor => {
                            let done = cursor.event(&event, on);
                            cursor.reply.tool_calls.clear();
                            done.map(|_| event["type"] == "result")
                        }
                    };
                    match done {
                        Ok(true) => break true,
                        Ok(false) => {}
                        Err(e) => return Err(e),
                    }
                    if event["item"]["type"] == "mcp_tool_call" || event["type"] == "tool_call" {
                        quiet = quiet.map(|_| Instant::now());
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) if ready => break false,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = session.child.wait();
                    std::thread::sleep(POLL);
                    let said = session.said.lock().map(|s| s.clone()).unwrap_or_default();
                    let last: String = said
                        .trim()
                        .lines()
                        .rev()
                        .take(6)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join("\n");
                    let why = reading.error.clone().unwrap_or(if last.is_empty() {
                        "it ended without an answer".into()
                    } else {
                        last
                    });
                    return Err(ModelError::Stream(why.chars().take(800).collect()));
                }
            }
        };
        if session.cli == Cli::Claude {
            // (Claude Code says the tokens of each of its model calls: the reply's are those, not counted.)
            reading.reply.content = std::mem::take(&mut claude.content);
            reading.reply.reasoning = std::mem::take(&mut claude.reasoning);
            let mut reply = reading.reply;
            reply.usage = Some(claude.usage());
            let finish = match calls.is_empty() {
                true if claude.cut => "length",
                true => "stop",
                false => "tool_calls",
            };
            reply.finish = Some(finish.into());
            reply.tool_calls = calls;
            return Ok(reply);
        }
        let mut reply = if session.cli == Cli::Cursor { cursor.reply } else { reading.reply };
        let said: String = reply.content.clone() + &calls.iter().map(|c| c.arguments.as_str()).collect::<String>();
        let completion = crate::budget::estimate_tokens(&said) as u64;
        // (Its own count at the end of its turn is of the whole turn: what was counted before is taken off.)
        reply.usage = Some(if let (true, Some(told)) = (ended, reply.usage) {
            Usage {
                prompt: told.prompt.saturating_sub(session.counted.prompt),
                completion: told.completion.saturating_sub(session.counted.completion),
                cached: told.cached,
                estimated: false,
            }
        } else {
            let usage = Usage { prompt: std::mem::take(&mut session.owed), completion, cached: None, estimated: true };
            session.counted.prompt += usage.prompt;
            session.counted.completion += completion;
            usage
        });
        reply.finish = Some(if calls.is_empty() { "stop" } else { "tool_calls" }.into());
        reply.tool_calls = calls;
        Ok(reply)
    }
}

/// Claude Code's stream in a session: its words, and the tokens of each of its model calls, to the end of
/// its turn (`result`). Its calls are read from the server that holds them.
#[derive(Default)]
struct ClaudeTurn {
    content: String,
    reasoning: String,
    /// The model call being streamed: input (cache included), cached, output.
    current: (u64, u64, u64),
    /// The calls since the last reply, ended.
    spent: (u64, u64, u64),
    /// The last model call ended at the token limit. (Claude Code asks it to go on by itself a few times; then its
    /// turn ends as an error.)
    cut: bool,
}

impl ClaudeTurn {
    fn event(&mut self, m: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError> {
        match m["type"].as_str().unwrap_or_default() {
            "stream_event" => {
                let e = &m["event"];
                match e["type"].as_str().unwrap_or_default() {
                    "content_block_delta" => {
                        let delta = &e["delta"];
                        match delta["type"].as_str().unwrap_or_default() {
                            "text_delta" => {
                                let text = delta["text"].as_str().unwrap_or_default();
                                self.content.push_str(text);
                                on(&Delta::Text(text.into()));
                            }
                            "thinking_delta" => {
                                let text = delta["thinking"].as_str().unwrap_or_default();
                                self.reasoning.push_str(text);
                                on(&Delta::Reasoning(text.into()));
                            }
                            _ => {}
                        }
                    }
                    "content_block_start" if e["content_block"]["type"] == "text" && !self.content.is_empty() => {
                        // (After a cut it goes on from the middle of a line.)
                        if !self.cut {
                            self.content.push_str("\n\n");
                        }
                    }
                    "content_block_start" => {
                        if let Some(tool) =
                            e["content_block"]["name"].as_str().and_then(|n| n.strip_prefix(CLAUDE_PREFIX))
                        {
                            on(&Delta::Tool(tool.into()));
                        }
                    }
                    "message_start" | "message_delta" => {
                        let usage = if e["type"] == "message_start" { &e["message"]["usage"] } else { &e["usage"] };
                        let n = |key: &str| usage[key].as_u64().unwrap_or(0);
                        let cached = n("cache_read_input_tokens");
                        let input = n("input_tokens") + cached + n("cache_creation_input_tokens");
                        self.current = (
                            self.current.0.max(input),
                            self.current.1.max(cached),
                            self.current.2.max(n("output_tokens")),
                        );
                        if let Some(why) = e["delta"]["stop_reason"].as_str() {
                            self.cut = why == "max_tokens";
                        }
                    }
                    "message_stop" => {
                        let call = std::mem::take(&mut self.current);
                        self.spent = (self.spent.0 + call.0, self.spent.1 + call.1, self.spent.2 + call.2);
                    }
                    _ => {}
                }
                Ok(false)
            }
            "result" => {
                if self.cut && !self.content.trim().is_empty() {
                    return Ok(true);
                }
                if m["is_error"] == true || m["subtype"].as_str().is_some_and(|s| s != "success") {
                    let why = m["result"].as_str().map_or_else(|| m["subtype"].to_string(), String::from);
                    return Err(ModelError::Server(why));
                }
                if self.content.is_empty() {
                    self.content = m["result"].as_str().unwrap_or_default().to_string();
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// The tokens of the calls since the last reply.
    fn usage(&mut self) -> Usage {
        let (ended, open) = (std::mem::take(&mut self.spent), std::mem::take(&mut self.current));
        Usage {
            prompt: ended.0 + open.0,
            completion: ended.2 + open.2,
            cached: Some(ended.1 + open.1),
            estimated: false,
        }
    }
}
