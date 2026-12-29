//! Codex, Claude Code or Cursor's agent kept working in one turn across a step's tool calls, as it works on its own: the step's tools are
//! offered by a server of this process that holds each call open ([`stub::serve_held`]); the call is given
//! to the engine as the reply, the engine runs it through its gate as any tool, and its result goes back to
//! Codex as the tool's own when the engine asks the model again. Codex's context and its provider's cache
//! stay with the one process, instead of the transcript being sent to a new one at every step.
//!
//! A request continues the session when it is the same conversation (the same first messages) with the
//! results of exactly the calls the session holds. Any other request — another conversation, a step with
//! other tools, an answer in a schema — and the session is let go, and the call is made as one of its own.
//!
//! What differs between the agents is in [`Agent`], which each of them implements: how it is started for a
//! session, how it is given the conversation, how its output is read, and whether its process takes what is said
//! after its turn has ended ([`Agent::further`]). One that does is kept from one turn of the person to the next,
//! and is given only what was said since: no new process, and its provider's cache stays warm. That request must
//! be the conversation the session has seen, to the letter, with its answer and then only what is new; a
//! conversation rewound, shortened or begun again is given whole to a new process.

use super::agent::Agent;
use super::pipes::{self, Pipes};
use super::{CliModel, stub, transcript};
use crate::interrupt::Interrupt;
use crate::model::{Delta, ModelError, Reply, Request, ToolCall, Usage};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::process::{Child, ChildStdin};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(25);
/// How long a program has to take what is written to its input.
const TOLD_IN: Duration = Duration::from_secs(30);
/// Sessions kept at once (a request's agents, a background agent's own): the oldest is let go.
const MOST: usize = 4;
/// How long a session whose turn has ended is kept for the turn after.
const IDLE: Duration = Duration::from_mins(15);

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

/// The conversation a session whose turn has ended has seen: how many messages, what they were, and its answer.
struct Ended {
    messages: usize,
    seen: u64,
    answer: String,
}

/// One agent's process, alive between the calls of its turn; and, where it takes more, between its turns.
pub(super) struct Session {
    agent: &'static dyn Agent,
    child: Child,
    /// Its input, kept open where it takes what is said after its turn.
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    /// Its turn has ended, and it waits for what is said next.
    ended: Option<Ended>,
    effort: crate::model::Effort,
    group: u32,
    lines: mpsc::Receiver<String>,
    calls: mpsc::Receiver<stub::Held>,
    _stub: stub::Stub,
    dir: tempfile::TempDir,
    said: Arc<Mutex<String>>,
    /// The tools it was offered, as they were offered.
    tools: String,
    /// The calls it made and waits on, by the id they were given.
    pending: Vec<(String, stub::Held)>,
    /// Prefix of the request that led to the pending calls.
    prior: Option<(usize, u64)>,
    /// The last instruction the engine sent after the conversation, said again only when it changes.
    instruction: String,
    made: usize,
    /// Prompt tokens sent to it since its last reply (the transcript, then results), counted with the next.
    owed: u64,
    /// Tokens counted for its replies so far; its own count, at the end of its turn, is the whole.
    counted: Usage,
    /// The dollars it said its process has cost so far, where it says (Claude Code, as each of its turns ends).
    cost: f64,
    used: Instant,
    /// How long it may say nothing while its reply is waited for.
    silence: Duration,
    /// Among the processes stopped when kleene ends: a session kept between two calls, or left by a turn that was
    /// stopped, is in a group of its own and would go on without kleene.
    _at_work: crate::process::AtWork,
}

impl Drop for Session {
    fn drop(&mut self) {
        crate::process::kill_group(self.group, &mut self.child);
        self.agent.left(self.dir.path());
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

/// These messages, to the letter, but for what a tool returned: the engine drops old results to save context
/// ([`crate::conversation`]), and a process that has the whole of one goes on all the same.
fn seen(messages: &[Value]) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for message in messages {
        if message["role"] == "tool" {
            std::hash::Hash::hash(&("tool", message["tool_call_id"].as_str()), &mut hash);
        } else {
            std::hash::Hash::hash(&message.to_string(), &mut hash);
        }
    }
    std::hash::Hasher::finish(&hash)
}

/// A message's text.
fn text_of(message: &Value) -> String {
    transcript::text_of(&message["content"])
}

impl Session {
    /// The results of the calls this session waits on, as the request gives them, with what was said after
    /// them; none when the request does not go on from this session.
    fn results(&self, request: &Request<'_>) -> Option<(Vec<String>, String)> {
        let messages = request.messages;
        let (count, hash) = self.prior?;
        if seen(messages.get(..count)?) != hash {
            return None;
        }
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

    /// What the request says after the turn this session ended, as its process takes it; none when the request is
    /// not that conversation gone on: other messages before, another answer than the one it gave, nothing new,
    /// something new that is not said to it (a call, a result), another effort, or an agent that takes no more.
    fn next(&self, request: &Request<'_>) -> Option<String> {
        let (ended, messages) = (self.ended.as_ref()?, request.messages);
        let said = messages.get(ended.messages)?;
        let new = messages.get(ended.messages + 1..).filter(|new| !new.is_empty())?;
        let same = request.effort == self.effort
            && seen(&messages[..ended.messages]) == ended.seen
            && said["role"] == "assistant"
            && said["tool_calls"].as_array().is_none_or(Vec::is_empty)
            && text_of(said).trim() == ended.answer.trim()
            && new.iter().all(|m| matches!(m["role"].as_str(), Some("user" | "system")));
        if !same {
            return None;
        }
        // (The pieces are the messages after the system prompt's, and then what the step asks of the reply.)
        let (_, pieces, pictures) = transcript::transcript(request, self.agent.prefix());
        let before = messages.iter().take_while(|m| m["role"] == "system").count();
        let from = (ended.messages + 1).checked_sub(before)?;
        self.agent.further(pieces.get(from..)?, pictures.get(from..)?)
    }

    /// Writes to its input; false when it takes no more.
    /// (Written on a thread of its own: a program that reads its input no more would hold the turn for ever, and
    /// a stop could not end it. One that has not taken it in [`TOLD_IN`] takes no more; its process is then stopped
    /// by whoever asked, which ends the writing.)
    fn tell(&self, text: &str) -> bool {
        let (pipe, text) = (Arc::clone(&self.stdin), text.to_string());
        let (done, taken) = mpsc::channel();
        std::thread::spawn(move || {
            let Ok(mut stdin) = pipe.lock() else { return };
            let wrote =
                stdin.as_mut().is_some_and(|pipe| pipe.write_all(text.as_bytes()).and_then(|()| pipe.flush()).is_ok());
            let _ = done.send(wrote);
        });
        taken.recv_timeout(TOLD_IN).unwrap_or(false)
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
        let key = key(request.session_prefix.unwrap_or(request.messages));
        let offered = Value::Array(tools.clone()).to_string();
        let kept = self.sessions.0.lock().ok().and_then(|mut sessions| {
            // (One that waited too long for the turn after is let go: its process is not kept for nothing.)
            sessions.retain(|_, s| s.ended.is_none() || s.used.elapsed() < IDLE);
            sessions.remove(&key)
        });
        let instruction = request.messages.last().filter(|m| m["role"] == "user").map(text_of).unwrap_or_default();
        // (A session told to end its turn before a call's result came has no turn left to give it to.)
        let kept = kept.filter(|s| s.tools == offered && !s.pending.iter().any(|(_, held)| held.expired()));
        let mut session = match kept {
            // (Its turn ended, and this is what was said next: its process goes on with that alone.)
            Some(mut session) if session.ended.is_some() => match session.next(request) {
                Some(said) if session.tell(&said) => {
                    session.owed += crate::budget::estimate_tokens(&said) as u64;
                    (session.ended, session.counted, session.instruction) = (None, Usage::default(), instruction);
                    session
                }
                _ => self.start(request, tools, offered, instruction)?,
            },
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
        // (A session waiting on calls is kept for the next request; so is one whose turn ended with its answer,
        // where the agent takes what is said next. One that failed, was stopped or was cut short is let go.)
        let waits = matches!(&reply, Ok(r) if !r.tool_calls.is_empty() && !r.interrupted);
        session.prior = waits.then(|| {
            let messages = request.messages;
            // Callers without a stable opening may replace their last step instruction on continuation.
            let count = messages.len()
                - usize::from(
                    request.session_prefix.is_none()
                        && messages.len() > 2
                        && messages.last().is_some_and(|message| message["role"] == "user"),
                );
            (count, seen(&messages[..count]))
        });
        if let Ok(r) = &reply
            && !waits
            && !r.interrupted
            && r.finish.as_deref() == Some("stop")
            && session.agent.further(&[], &[]).is_some()
        {
            // (What the engine will say it answered: the request's messages, then this.)
            let messages = request.messages.len();
            session.ended = Some(Ended { messages, seen: seen(request.messages), answer: r.content.clone() });
        }
        if (waits || session.ended.is_some())
            && let Ok(mut sessions) = self.sessions.0.lock()
        {
            // (The oldest that waits on no call is let go: one that holds a call has an agent at work on it, and
            // letting it go ends that agent's turn with its call unrun. With none to let go the limit is passed.)
            if sessions.len() >= MOST
                && let Some(oldest) =
                    sessions.iter().filter(|(_, s)| s.pending.is_empty()).min_by_key(|(_, s)| s.used).map(|(k, _)| *k)
            {
                sessions.remove(&oldest);
            }
            sessions.insert(key, session);
        }
        reply
    }

    /// Starts the CLI on the request with a stub that holds its tool calls, and sends it the transcript.
    ///
    /// # Errors
    ///
    /// When the call cannot be prepared, the transcript does not fit, or the CLI cannot be run.
    fn start(
        &self,
        request: &Request<'_>,
        tools: Vec<Value>,
        offered: String,
        instruction: String,
    ) -> Result<Session, ModelError> {
        let local = |e: std::io::Error| ModelError::Server(format!("cannot prepare the call: {e}"));
        let (system, mut pieces, mut pictures) = transcript::transcript(request, self.agent.prefix());
        let system = system.replace(transcript::PROTOCOL, PROTOCOL);
        transcript::fit_history(self.agent, request, &system, &mut pieces, &mut pictures)?;
        let agent = self.agent;
        let (stub, calls) = stub::serve_held(tools, agent.patience(), agent.sees_pictures()).map_err(local)?;
        let dir = super::nowhere().map_err(local)?;
        let mut cmd = self.command(request, &system, Some(stub.port()), dir.path(), &pictures);
        agent.prepare(&mut cmd, dir.path(), stub.port()).map_err(local)?;
        let mut child = cmd.spawn().map_err(|e| self.missing(&e))?;
        let group = child.id();
        let input = agent.input(&system, request.tools, &pieces, &pictures, None);
        let owed = crate::budget::estimate_tokens(&(system.clone() + &input)) as u64;
        // (Its input is closed after the request, which ends it for an agent that takes no more; kept open for
        // one that does.)
        let more = agent.further(&[], &[]).is_some();
        let Pipes { stdin, said, lines, .. } = pipes::pipe(&mut child, input, more);
        Ok(Session {
            agent,
            child,
            stdin,
            ended: None,
            effort: request.effort,
            group,
            lines,
            calls,
            _stub: stub,
            dir,
            said,
            tools: offered,
            pending: Vec::new(),
            prior: None,
            instruction,
            made: 0,
            owed,
            counted: Usage::default(),
            cost: 0.0,
            used: Instant::now(),
            silence: self.silence,
            _at_work: crate::process::AtWork::new(group),
        })
    }

    /// Reads the session on to its next calls (held) or the end of its turn.
    fn read(session: &mut Session, interrupt: &Interrupt, on: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        let mut turn = session.agent.output_of_turn();
        let mut calls: Vec<ToolCall> = Vec::new();
        let mut last_call = Instant::now();
        let mut heard = Instant::now();
        let ended = loop {
            // (Stopped while it answered: what it said so far is the person's, who saw it come; its calls are not run.)
            if interrupt.is_raised() {
                return Ok(Reply { interrupted: true, tool_calls: Vec::new(), finish: None, ..turn.reply() });
            }
            while let Ok(held) = session.calls.try_recv() {
                (last_call, heard) = (Instant::now(), Instant::now());
                session.made += 1;
                let id = format!("codex-{}-{}", session.group, session.made);
                on(&Delta::Tool(held.name.clone()));
                calls.push(ToolCall { id: id.clone(), name: held.name.clone(), arguments: held.arguments.to_string() });
                session.pending.push((id, held));
            }
            // (An agent makes its calls one at a time, the next after the result of the one before, but for tools that
            // only read, of which one may make several at once: after such calls the batch waits for the others,
            // until the agent says how many its model made ([`super::agent::Output::called`]) or, at most, what it
            // [`Agent::gathers`]. After any other call it is closed at once, as waiting was 0.4s lost at every step.
            // What the agent has said up to here is read first.)
            let ready = !calls.is_empty();
            // (All the calls its model made are here once their number is: nothing more to wait for.)
            let all = turn.called().is_some_and(|called| calls.len() >= called);
            let left = if !all && calls.iter().all(|c| transcript::reads_only(&c.name)) {
                (last_call + session.agent.gathers()).saturating_duration_since(Instant::now())
            } else {
                Duration::ZERO
            };
            let wait = if ready { left.min(POLL) } else { POLL };
            match session.lines.recv_timeout(wait) {
                Ok(line) => {
                    heard = Instant::now();
                    let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
                    match turn.event(&event, on) {
                        Ok(true) => break true,
                        Ok(false) => {}
                        Err(e) => return Err(e),
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) if ready && left <= POLL => break false,
                // (Dropped by whoever asked, its process is stopped: the call is asked again of a new one.)
                Err(mpsc::RecvTimeoutError::Timeout) if heard.elapsed() >= session.silence => {
                    return Err(super::fell_silent(session.silence));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let last = pipes::last_words(&mut session.child, session.group, &session.said);
                    return Err(turn.ended(&turn.error().unwrap_or(last)));
                }
            }
        };
        let mut reply = turn.reply();
        // (The cost it tells is of its whole process: what it told at the end of its turns before is taken off.)
        if let Some(usage) = &mut reply.usage
            && let Some(total) = usage.cost_usd
        {
            usage.cost_usd = Some((total - session.cost).max(0.0));
            session.cost = total;
        }
        if session.agent.counts_each_call() {
            // (The reply's tokens are those it said, not counted.)
            let finish = match (calls.is_empty(), reply.finish.take()) {
                (true, Some(cut)) => cut,
                (true, None) => "stop".into(),
                (false, _) => "tool_calls".into(),
            };
            reply.finish = Some(finish);
            reply.tool_calls = calls;
            return Ok(reply);
        }
        let said: String = reply.content.clone() + &calls.iter().map(|c| c.arguments.as_str()).collect::<String>();
        let completion = crate::budget::estimate_tokens(&said) as u64;
        // (Its own count at the end of its turn is of the whole turn: what was counted before is taken off.)
        reply.usage = Some(if let (true, Some(told)) = (ended, reply.usage) {
            Usage {
                prompt: told.prompt.saturating_sub(session.counted.prompt),
                completion: told.completion.saturating_sub(session.counted.completion),
                cached: told.cached,
                estimated: false,
                cost_usd: told.cost_usd,
            }
        } else {
            let prompt = std::mem::take(&mut session.owed);
            let usage = Usage { prompt, completion, cached: None, estimated: true, cost_usd: None };
            session.counted.prompt += usage.prompt;
            session.counted.completion += completion;
            usage
        });
        reply.finish = Some(if calls.is_empty() { "stop" } else { "tool_calls" }.into());
        reply.tool_calls = calls;
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_result_the_engine_dropped_does_not_make_the_conversation_another() {
        let before = [
            json!({"role": "user", "content": "go"}),
            json!({"role": "tool", "tool_call_id": "c1", "content": "a long result"}),
        ];
        let after = [
            json!({"role": "user", "content": "go"}),
            json!({"role": "tool", "tool_call_id": "c1", "content": "(dropped)"}),
        ];
        let other = [
            json!({"role": "user", "content": "go"}),
            json!({"role": "tool", "tool_call_id": "c2", "content": "a long result"}),
        ];
        assert_eq!(seen(&before), seen(&after));
        assert_ne!(seen(&before), seen(&other));
        assert_ne!(seen(&before), seen(&[json!({"role": "user", "content": "stop"}), before[1].clone()]));
    }
}
