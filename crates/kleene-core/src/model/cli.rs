//! Claude Code and Codex as models: `claude -p` and `codex exec`, the
//! terminal agents run headless under the person's own login, one process a
//! call. The agent is used as a model only. Its own tools are off (Claude), or
//! those that can be are (Codex, in a read-only sandbox in an empty directory: [`CODEX_OFF`]); the step's
//! tools are offered to it by a server of this process ([`stub`]), so it
//! calls them as its own. A call it makes is read from its output and the
//! process is ended: the engine runs the tool, as with any model, and asks
//! again with the result in the transcript.
//!
//! A model is named `claude`, `codex` or `cursor`, with the agent's own model after a
//! colon where one is wanted: `claude:opus`, `codex:gpt-5.2`, `cursor:claude-opus-5-5-high`; `claude:default` is
//! the one the agent picks itself (for Cursor, its own Auto). (`claude` and `claude:auto` choose by the request:
//! [`super::auto`].) Cursor's agent has its own tools left out by `--allowed-tools`. (The one use of an agent's own
//! tool is a search of the web where the person's Chrome is not, in a run of its own: [`search`].)
//! Checked with Claude Code 2.1.346, codex-cli 0.176.0 and cursor-agent 2026.12.15-99da7c2.

mod live;
pub mod plan;
pub mod search;
pub(crate) mod stub;

use super::{Delta, Effort, Model, ModelError, Reply, Request, ToolCall, Usage};
use crate::interrupt::Interrupt;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The server the step's tools are offered under, as the agents name it.
const SERVER: &str = "kleene";
const CLAUDE_PREFIX: &str = "mcp__kleene__";
/// The tool Claude Code answers a `--json-schema` request through.
const STRUCTURED: &str = "StructuredOutput";
/// What Codex has of its own and kleene has no use for. Its shell stands in an empty read-only folder: gpt-6-luna
/// worked with it, not with kleene's tools, and answered that the project has no files. The rest is sent with every
/// call of the model, a third of the 15,000 tokens Codex 0.176 adds to each; its account of the folder, the sandbox
/// and the approvals is of that empty folder, not of the project.
const CODEX_OFF: [&str; 12] = [
    "features.shell_tool=false",
    "features.apps=false",
    "features.browser_use=false",
    "features.browser_use_external=false",
    "features.computer_use=false",
    "features.image_generation=false",
    "features.multi_agent=false",
    "features.plugins=false",
    "web_search=\"disabled\"",
    "include_permissions_instructions=false",
    "include_apps_instructions=false",
    "include_environment_context=false",
];
/// Codex has its calls refused one after another as fast as it makes them;
/// this long with no further call after one, and its answer was that batch.
const BATCH_QUIET: Duration = Duration::from_millis(400);
const POLL: Duration = Duration::from_millis(25);
/// How long an agent's program may say nothing while its answer is waited for. (Its own stream says something at
/// every step of its work: one that hangs, on its network or its sign-in, held its turn for ever, and a background
/// agent's place among those at work with it.)
const SILENT: Duration = Duration::from_mins(15);

/// How a call ends whose program said nothing for `silence`: as a dropped connection, to be asked again.
fn fell_silent(silence: Duration) -> ModelError {
    ModelError::Stream(format!("the agent's program said nothing for {}s and was stopped", silence.as_secs()))
}

const PROTOCOL: &str = "\n\n# How you are called\n\
You are the model inside the Kleene harness, called once for each step of its work. \
What was said and done so far is given to you as a transcript: <user> messages, <assistant> messages \
(your own earlier replies, with the <tool_call>s you made) and each <tool_result>. Write only your next reply.\n\
To act, call the tools of the MCP server `kleene`: a tool these instructions call `read` is that server's `read`. \
Call them as tools, never as text, several at once when they do not depend on each other, then stop: \
the harness runs them and calls you again with their results. A call that comes back as not run, refused or \
cancelled was taken by the harness all the same; do not repeat it and do not comment on it.\n\
You have no other tools: no shell, no files and no web of your own. Never write the transcript's tags yourself.";

/// Which agent answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cli {
    Claude,
    Codex,
    Cursor,
}

impl Cli {
    fn program(self) -> &'static str {
        match self {
            Cli::Claude => "claude",
            Cli::Codex => "codex",
            Cli::Cursor => "cursor-agent",
        }
    }
}

/// `claude`, `claude:<model>`, `codex`, `codex:<model>`, `cursor`, `cursor:<model>`; any other name is
/// not an agent's (the endpoint's own model).
pub fn parse(name: &str) -> Option<(Cli, Option<&str>)> {
    let (agent, model) = match name.split_once(':') {
        Some((agent, model)) => (agent, Some(model.trim()).filter(|m| !m.is_empty())),
        None => (name, None),
    };
    match agent.trim() {
        "claude" => Some((Cli::Claude, model)),
        "codex" => Some((Cli::Codex, model)),
        "cursor" => Some((Cli::Cursor, model)),
        _ => None,
    }
}

pub struct CliModel {
    cli: Cli,
    name: String,
    model: Option<String>,
    program: PathBuf,
    /// What the agent adds to every call of its own (its instructions, its tools), in prompt tokens: learned
    /// from the calls whose usage it told, for those it did not (see [`CliModel::account`]).
    overhead: std::sync::Mutex<Option<u64>>,
    /// Codex's turns kept alive between the calls of a step's work ([`live`]).
    sessions: live::Sessions,
    /// Every call its own process, as before sessions (`KLEENE_CODEX_ONE_SHOT=1`; a recorded agent's test).
    one_shot: bool,
    /// How long its program may say nothing ([`SILENT`]).
    silence: Duration,
}

impl CliModel {
    /// The model `name` names ([`parse`]), run by the agent's program on `PATH`.
    pub fn new(name: &str) -> Option<CliModel> {
        let (cli, model) = parse(name)?;
        Some(CliModel {
            cli,
            name: name.trim().to_string(),
            model: model.filter(|m| *m != "default").map(String::from),
            program: cli.program().into(),
            overhead: std::sync::Mutex::new(None),
            sessions: live::Sessions::default(),
            one_shot: std::env::var("KLEENE_CODEX_ONE_SHOT").is_ok_and(|v| v == "1"),
            silence: SILENT,
        })
    }

    /// Another time its program may say nothing (a test's).
    #[cfg(test)]
    pub(crate) fn with_silence(mut self, silence: Duration) -> CliModel {
        self.silence = silence;
        self
    }

    /// Another program in the agent's place (a recorded one, in a test).
    pub fn with_program(mut self, program: impl Into<PathBuf>) -> CliModel {
        self.program = program.into();
        self
    }

    /// Every call made by a process of its own, never a session.
    pub fn one_shot(mut self) -> CliModel {
        self.one_shot = true;
        self
    }

    /// The agent's version, where it is installed and runs.
    pub fn version(&self) -> Result<String, ModelError> {
        let mut cmd = Command::new(&self.program);
        let out =
            cmd.arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| self.missing(&e))?;
        if !out.status.success() {
            return Err(ModelError::Server(format!("`{} --version` failed", self.program.display())));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn missing(&self, error: &std::io::Error) -> ModelError {
        ModelError::Unreachable(format!(
            "cannot run `{}` ({error}): install it and sign in (`{} login`)",
            self.program.display(),
            self.cli.program()
        ))
    }

    fn command(
        &self,
        request: &Request<'_>,
        system: &str,
        port: Option<u16>,
        dir: &std::path::Path,
        pictures: &[Vec<std::path::PathBuf>],
    ) -> Command {
        let mut cmd = Command::new(&self.program);
        match self.cli {
            Cli::Claude => {
                cmd.args(["-p", "--output-format", "stream-json", "--input-format", "stream-json", "--verbose"]);
                cmd.args(["--include-partial-messages", "--no-session-persistence", "--disable-slash-commands"]);
                // No settings of the person's (hooks, plugins, their MCP servers, CLAUDE.md): a model only.
                cmd.args(["--setting-sources", "", "--tools", "", "--strict-mcp-config"]);
                if let Some(port) = port {
                    let servers = json!({"mcpServers": {SERVER: {"type": "http", "url": stub::url(port)}}});
                    cmd.args(["--mcp-config", &servers.to_string()]);
                }
                cmd.args(["--system-prompt", system, "--effort", claude_effort(request.effort)]);
                if let Some(model) = &self.model {
                    cmd.args(["--model", model]);
                }
                if let Some((_, schema)) = request.schema {
                    cmd.args(["--json-schema", &claude_schema(schema).to_string()]);
                }
                // (It says what its model calls cost only as its turn ends: the budget is its own to keep until
                // then. It ends its turn after the call that passes it, `error_max_budget_usd`.)
                if let Some(left) = request.left_usd {
                    cmd.args(["--max-budget-usd", &left.to_string()]);
                }
            }
            Cli::Codex => {
                cmd.args(["exec", "--json", "--sandbox", "read-only", "--skip-git-repo-check", "--ephemeral"]);
                cmd.args(["--ignore-user-config", "--color", "never"]);
                for setting in CODEX_OFF {
                    cmd.args(["-c", setting]);
                }
                // (A JSON string is a TOML basic string.)
                cmd.args(["-c", &format!("developer_instructions={}", Value::String(system.into()))]);
                cmd.args(["-c", &format!("model_reasoning_effort=\"{}\"", codex_effort(request.effort))]);
                if let Some(port) = port {
                    cmd.args(["-c", &format!("mcp_servers.{SERVER}.url=\"{}\"", stub::url(port))]);
                    // (Waited for: else the first request may go before the tools are listed, and the model answers
                    // that it has none.)
                    cmd.args(["-c", &format!("mcp_servers.{SERVER}.required=true")]);
                }
                if let Some(model) = &self.model {
                    cmd.args(["-m", model]);
                }
                if request.schema.is_some() {
                    cmd.arg("--output-schema").arg(dir.join("schema.json"));
                }
                // (In the order the conversation names them.)
                for picture in pictures.iter().flatten() {
                    cmd.arg(format!("--image={}", picture.display()));
                }
                cmd.arg("-");
            }
            Cli::Cursor => {
                // (`--image <path>`, once for each: a headless option Cursor hides from `--help`, as `--allowed-tools`.
                // Its own tool that would read a file is off.)
                for picture in pictures.iter().flatten() {
                    cmd.arg("--image").arg(picture);
                }
                // (Its own tools are off: `--allowed-tools` leaves it those of MCP servers. Its calls are refused
                // without `--force` (a session's are held by kleene's server instead), after kleene has read them.
                // Its settings are the empty folder's, with kleene's server alone (`.cursor/mcp.json`): none of the
                // person's hooks, plugins or MCP servers; the sign-in is kept apart from them.)
                cmd.args(["-p", "--output-format", "stream-json", "--approve-mcps", "--trust"]);
                cmd.args(["--allowed-tools", "mcp_tool_call"]);
                cmd.env("CURSOR_CONFIG_DIR", dir);
                cursor_seed(dir);
                if let Some(model) = &self.model {
                    cmd.args(["--model", model]);
                }
            }
        }
        cmd.current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::process::own_group(&mut cmd);
        cmd
    }
}

/// Claude Code's levels begin at `low`.
fn claude_effort(effort: Effort) -> &'static str {
    match effort {
        Effort::None | Effort::Minimal | Effort::Low => "low",
        Effort::Medium | Effort::Auto => "medium",
        Effort::High => "high",
        Effort::Xhigh => "xhigh",
        Effort::Max => "max",
    }
}

/// Codex's end at `xhigh`.
fn codex_effort(effort: Effort) -> &'static str {
    match effort {
        Effort::None | Effort::Minimal | Effort::Low => "low",
        Effort::Medium | Effort::Auto => "medium",
        Effort::High => "high",
        Effort::Xhigh | Effort::Max => "xhigh",
    }
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Array(parts) => {
            parts.iter().filter_map(|p| p["text"].as_str().map(String::from)).collect::<Vec<_>>().join("\n")
        }
        other => other.to_string(),
    }
}

/// The system prompt and the conversation as the agent is given it: one
/// piece a message, so a conversation that grew by a message begins with the
/// same pieces (what the agent's provider caches). A call is written with the name the agent calls the tool by
/// (`prefix` and the tool's: Claude Code's `mcp__kleene__read`), so that it copies what it sees and calls it right.
fn transcript(request: &Request<'_>, prefix: &str) -> (String, Vec<String>, Vec<Vec<std::path::PathBuf>>) {
    let mut system = String::new();
    let mut rest = request.messages;
    while let Some(first) = rest.first().filter(|m| m["role"] == "system") {
        if !system.is_empty() {
            system.push_str("\n\n");
        }
        system.push_str(&text_of(&first["content"]));
        rest = &rest[1..];
    }
    system.push_str(PROTOCOL);
    let mut pieces = Vec::new();
    // The pictures the tools' results show, beside the piece that names each.
    let mut pictures = super::images::of_messages(rest);
    for message in rest {
        let content = text_of(&message["content"]);
        pieces.push(match message["role"].as_str().unwrap_or("user") {
            "assistant" => {
                let mut piece = format!("<assistant>\n{content}");
                for call in message["tool_calls"].as_array().into_iter().flatten() {
                    let f = &call["function"];
                    piece.push_str(&format!(
                        "\n<tool_call id=\"{}\" name=\"{prefix}{}\">{}</tool_call>",
                        call["id"].as_str().unwrap_or_default(),
                        f["name"].as_str().unwrap_or_default(),
                        f["arguments"].as_str().map_or_else(|| f["arguments"].to_string(), String::from)
                    ));
                }
                piece + "\n</assistant>"
            }
            "tool" => format!(
                "<tool_result id=\"{}\">\n{content}\n</tool_result>",
                message["tool_call_id"].as_str().unwrap_or_default()
            ),
            "system" => format!("<system>\n{content}\n</system>"),
            _ => format!("<user>\n{content}\n</user>"),
        });
    }
    let mut last = String::new();
    if request.require_tool {
        last.push_str("Your next reply must call a tool.");
    }
    if request.schema.is_some() {
        last.push_str("Your next reply is data: answer in the required JSON form only.");
    }
    if !last.is_empty() {
        pieces.push(format!("<system>\n{last}\n</system>"));
    }
    if pieces.is_empty() {
        pieces.push("<user>\n\n</user>".into());
    }
    pictures.resize(pieces.len(), Vec::new());
    (system, pieces, pictures)
}

/// Only a new process gets the history. Keep the saved messages and live session indices intact.
fn fit_history(
    cli: Cli,
    request: &Request<'_>,
    system: &str,
    pieces: &mut Vec<String>,
    pictures: &mut Vec<Vec<PathBuf>>,
) -> Result<(), ModelError> {
    let fixed = match cli {
        Cli::Cursor => cursor_input(system, request.tools, &[], request.schema).chars().count(),
        _ => {
            system.chars().count()
                + request.tools.to_string().chars().count()
                + request.schema.map_or(0, |(_, schema)| schema.to_string().chars().count())
        }
    };
    // Inverse of budget::estimate_tokens. Codex also checks the text of turn/start itself.
    let mut limit = (request.prompt_tokens.saturating_mul(7) / 2).saturating_sub(fixed);
    if cli == Cli::Codex {
        limit = limit.min(1_048_576);
    }
    let sizes: Vec<_> = pieces.iter().map(|p| p.chars().count() + 2).collect();
    let mut total = sizes.iter().sum::<usize>().saturating_sub(2);
    if total <= limit {
        return Ok(());
    }
    let messages = request.messages;
    let messages = &messages[messages.iter().take_while(|m| m["role"] == "system").count()..];
    let user = messages.iter().rposition(|m| m["role"] == "user");
    let omitted = "<system>Earlier messages omitted to fit the context.</system>";
    let notice_size = omitted.len() + 2;
    total += notice_size;
    let mut end = 0;
    let mut show_notice = true;
    while total > limit {
        let start = end;
        end += 1;
        // A call and all its results leave together. Keep the latest exchange and any final instructions.
        while end < messages.len() && messages[end]["role"] == "tool" {
            end += 1;
        }
        if end >= messages.len() {
            if start > 0 && total - notice_size <= limit {
                end = start;
                show_notice = false;
                break;
            }
            return Err(ModelError::Limit(format!(
                "The latest request and required instructions exceed the available context ({limit} characters for messages). Shorten the request or tool output."
            )));
        }
        if Some(start) != user {
            total -= sizes[start..end].iter().sum::<usize>();
        }
    }
    let mut kept = Vec::new();
    let mut images = Vec::new();
    if show_notice {
        kept.push(omitted.to_owned());
        images.push(Vec::new());
    }
    if let Some(i) = user.filter(|&i| i < end) {
        kept.push(std::mem::take(&mut pieces[i]));
        images.push(std::mem::take(&mut pictures[i]));
    }
    pieces.splice(..end, kept);
    pictures.splice(..end, images);
    Ok(())
}

fn stream_error(why: &str) -> ModelError {
    let detail = why.chars().take(800).collect();
    let lower = why.to_ascii_lowercase();
    if ["input_too_large", "input exceeds the maximum length", "context_length_exceeded", "prompt is too long"]
        .iter()
        .any(|s| lower.contains(s))
    {
        ModelError::Limit(detail)
    } else {
        ModelError::Stream(detail)
    }
}

/// The transcript as Claude Code's `stream-json` input: one user message, a piece a part, each picture beside
/// the piece that names it.
fn claude_input(pieces: &[String], pictures: &[Vec<std::path::PathBuf>]) -> String {
    let mut content = Vec::new();
    for (piece, shown) in pieces.iter().zip(pictures) {
        content.push(json!({"type": "text", "text": piece}));
        for picture in shown {
            let Ok(bytes) = std::fs::read(picture) else { continue };
            content.push(json!({"type": "image", "source": {"type": "base64",
                "media_type": super::images::media_type(picture), "data": super::images::base64(&bytes)}}));
        }
    }
    json!({"type": "user", "message": {"role": "user", "content": content}, "parent_tool_use_id": null}).to_string()
        + "\n"
}

/// The transcript as Cursor's agent is given it: text alone, the system prompt in it (`--system-prompt` is for
/// Cursor's own people), the tools with their arguments, and the form an answer must have, where one must.
fn cursor_input(system: &str, tools: &Value, pieces: &[String], schema: Option<(&str, &Value)>) -> String {
    // (Cursor shows its model an MCP server's tools by name alone, their schemas kept on disk for a tool of its
    // own to read: without them it guessed `{"names": ["art"]}` for `load_tools`.)
    let listed: Vec<String> = mcp_tools(tools)
        .iter()
        .map(|t| {
            format!(
                "- {}: {}\n  arguments: {}",
                t["name"].as_str().unwrap_or_default(),
                t["description"].as_str().unwrap_or_default(),
                t["inputSchema"]
            )
        })
        .collect();
    let tools = if listed.is_empty() {
        String::new()
    } else {
        // (Its own tools are refused unseen, and a model that tried them took the server for gone.)
        format!(
            "<system>\nYour own tools (Shell, Read, Grep, Edit and the rest) are turned off here, and fail: reach \
             every tool through MCP (CallDynamicTool), on the server `{SERVER}`. Its tools, and the JSON schema of \
             each one's arguments:\n{}\n</system>\n\n",
            listed.join("\n")
        )
    };
    let mut input = format!("<system>\n{system}\n</system>\n\n{tools}{}", pieces.join("\n\n"));
    if let Some((_, schema)) = schema {
        input.push_str(&format!("\n\n<system>\nThe JSON schema of your answer: {schema}\n</system>"));
    }
    input
}

/// kleene's server for Cursor's agent working in `dir`: in the folder's own `.cursor/mcp.json`, the only place
/// besides `~/.cursor` it reads one from (not `$CURSOR_CONFIG_DIR`, which keeps the person's away).
fn cursor_servers(dir: &std::path::Path, port: u16) -> std::io::Result<()> {
    std::fs::create_dir_all(dir.join(".cursor"))?;
    let servers = json!({"mcpServers": {SERVER: {"url": stub::url(port)}}});
    std::fs::write(dir.join(".cursor").join("mcp.json"), servers.to_string())
}

/// Where kleene keeps what Cursor's agent knows of the sign-in, between its runs: in the person's own folder of
/// kleene (`~/.config/kleene`, or the one `KLEENE_CONFIG_DIR` names).
fn cursor_known() -> Option<std::path::PathBuf> {
    let folder = match std::env::var_os("KLEENE_CONFIG_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => std::path::PathBuf::from(dir),
        None => std::path::PathBuf::from(crate::home()?).join(".config/kleene"),
    };
    Some(folder.join("cursor-agent.json"))
}

/// Gives Cursor's agent, in its empty folder `dir`, who is signed in as it wrote it in a run before: with nothing
/// there it asks its server first, 2.5s of every turn. That alone: its other settings (the model it chose last) are
/// not carried from one run to the next.
fn cursor_seed(dir: &std::path::Path) {
    if let Some(known) = cursor_known() {
        seed_from(dir, &known);
    }
}

fn seed_from(dir: &std::path::Path, known: &std::path::Path) {
    if let Ok(known) = std::fs::read(known) {
        let _ = std::fs::write(dir.join("cli-config.json"), known);
    }
}

/// Keeps, of what Cursor's agent wrote in `dir`, who is signed in, for [`cursor_seed`]. (Written whole and moved
/// into place: another kleene reads the one before or this one.)
pub(super) fn cursor_keep(dir: &std::path::Path) {
    if let Some(known) = cursor_known() {
        keep_in(dir, &known);
    }
}

fn keep_in(dir: &std::path::Path, known: &std::path::Path) {
    let written = std::fs::read(dir.join("cli-config.json")).ok();
    let Some(config) = written.and_then(|text| serde_json::from_slice::<Value>(&text).ok()) else { return };
    let Some(who) = config.get("authInfo").filter(|who| who.is_object()) else { return };
    let text = json!({ "authInfo": who }).to_string();
    if std::fs::read(known).is_ok_and(|kept| kept == text.as_bytes()) {
        return;
    }
    let Some(folder) = known.parent() else { return };
    let moved =
        std::fs::create_dir_all(folder).and_then(|()| tempfile::NamedTempFile::new_in(folder)).and_then(|file| {
            std::fs::write(file.path(), &text)?;
            file.persist(known).map(drop).map_err(|e| e.error)
        });
    let _ = moved;
}

/// The step's functions as MCP tools.
fn mcp_tools(tools: &Value) -> Vec<Value> {
    tools
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            let f = tool.get("function").unwrap_or(tool);
            let name = f["name"].as_str()?;
            let schema = match &f["parameters"] {
                Value::Object(schema) if schema.get("type").is_some_and(|t| t == "object") => f["parameters"].clone(),
                _ => json!({"type": "object", "properties": {}}),
            };
            let description = f["description"].as_str().unwrap_or_default();
            // (A tool marked as only reading is one the agent may call several of at once.)
            let annotations = json!({"readOnlyHint": reads_only(name)});
            Some(json!({"name": name, "description": description, "inputSchema": schema, "annotations": annotations}))
        })
        .collect()
}

/// Whether kleene's tool `name` only reads, so that its calls of one step may run at once (`Toolbox::runs_beside`).
fn reads_only(name: &str) -> bool {
    matches!(name, "read" | "grep" | "glob")
}

/// A directory with nothing in it for the agent to stand in. (Not in kleene's scratch folder: an agent reads the
/// instructions and settings of the folders above its own, and a command may leave an `AGENTS.md` or a `.git` there.)
fn nowhere() -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new().prefix("kleene-model-").tempdir()
}

impl CliModel {
    /// The call's usage, told or counted. An agent ended at its first tool call (as kleene ends it, to run the
    /// tool itself) never says its usage, which it says only at the end of its turn: such a call is counted
    /// here — the transcript and tools sent, plus what the agent adds of its own, learned from the calls that
    /// did say — and marked as counted.
    fn account(&self, reply: &mut Reply, request: &Request<'_>) {
        let sent = crate::budget::estimate_tokens(&serde_json::to_string(request.messages).unwrap_or_default())
            + crate::budget::estimate_tokens(&request.tools.to_string());
        let sent = sent as u64;
        let mut overhead = self.overhead.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match reply.usage {
            Some(told) if told.prompt > 0 => {
                *overhead = Some(told.prompt.saturating_sub(sent));
            }
            _ => {
                let mut said = reply.content.clone();
                for call in &reply.tool_calls {
                    said.push_str(&call.name);
                    said.push_str(&call.arguments);
                }
                reply.usage = Some(Usage {
                    // (Before any call said, what an empty request costs Codex 0.176 and Claude Code 2.1.)
                    prompt: sent + overhead.unwrap_or(12_000),
                    completion: crate::budget::estimate_tokens(&said) as u64,
                    cached: None,
                    estimated: true,
                    cost_usd: reply.usage.and_then(|told| told.cost_usd),
                });
            }
        }
    }
}

impl Model for CliModel {
    fn name(&self) -> &str {
        &self.name
    }

    /// (Claude Code 2.1.347 says yes to a new effort sent to it within a turn, and goes on at the old one.)
    fn turn_effort(&self) -> Option<Effort> {
        (!self.one_shot).then_some(Effort::Medium)
    }

    /// (Claude Code's `result` has `total_cost_usd`; Codex's and Cursor's have tokens.)
    fn tells_cost(&self) -> Option<bool> {
        Some(self.cli == Cli::Claude)
    }

    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        if interrupt.is_raised() {
            return Ok(Reply { interrupted: true, ..Reply::default() });
        }
        let local = |e: std::io::Error| ModelError::Server(format!("cannot prepare the call: {e}"));
        let tools = mcp_tools(request.tools);
        // (The agent working with tools goes on in one turn across the calls: its context and cache stay.)
        if request.schema.is_none() && !tools.is_empty() && !self.one_shot {
            return self.complete_live(request, tools, interrupt, on);
        }
        let (system, mut pieces, mut pictures) = transcript(request, self.cli.live().prefix());
        fit_history(self.cli, request, &system, &mut pieces, &mut pictures)?;
        let offered = if tools.is_empty() { None } else { Some(stub::serve(tools).map_err(local)?) };
        let dir = nowhere().map_err(local)?;
        if let (Cli::Codex, Some((_, schema))) = (self.cli, request.schema) {
            std::fs::write(dir.path().join("schema.json"), codex_schema(schema).to_string()).map_err(local)?;
        }
        if let (Cli::Cursor, Some(stub)) = (self.cli, &offered) {
            cursor_servers(dir.path(), stub.port()).map_err(local)?;
        }
        let mut child = self
            .command(request, &system, offered.as_ref().map(stub::Stub::port), dir.path(), &pictures)
            .spawn()
            .map_err(|e| self.missing(&e))?;
        let group = child.id();
        // (In a group of its own, it would outlive a kleene that ends while it answers.)
        let _at_work = crate::process::AtWork::new(group);
        let input = match self.cli {
            Cli::Claude => claude_input(&pieces, &pictures),
            Cli::Codex => pieces.join("\n\n"),
            Cli::Cursor => cursor_input(&system, request.tools, &pieces, request.schema),
        };
        // (Written beside the reading: a long transcript does not fit a pipe.)
        let mut stdin = child.stdin.take();
        let writer = std::thread::spawn(move || {
            if let Some(mut stdin) = stdin.take() {
                let _ = stdin.write_all(input.as_bytes());
            }
        });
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
        let mut reading = match self.cli {
            Cli::Claude => Reading::Claude(Claude::default()),
            Cli::Codex => Reading::Codex(Codex::default()),
            Cli::Cursor => Reading::Cursor(Cursor::default()),
        };
        let mut heard = Instant::now();
        let outcome = loop {
            if interrupt.is_raised() {
                break Ok(true);
            }
            match lines.recv_timeout(POLL) {
                Ok(line) => {
                    heard = Instant::now();
                    let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
                    match reading.event(&event, on) {
                        Ok(true) => break Ok(false),
                        Ok(false) => {}
                        Err(e) => break Err(e),
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if reading.batch_over() {
                        break Ok(false);
                    }
                    if heard.elapsed() >= self.silence {
                        break Err(fell_silent(self.silence));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) if reading.whole() => break Ok(false),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    // (What it wrote on its way out says why.)
                    leave(&mut child, group);
                    std::thread::sleep(POLL);
                    let why = said.lock().map(|s| s.clone()).unwrap_or_default();
                    break Err(reading.ended(why.trim()));
                }
            }
        };
        crate::process::kill_group(group, &mut child);
        let _ = writer.join();
        if self.cli == Cli::Cursor {
            cursor_keep(dir.path());
        }
        let interrupted = outcome?;
        let mut reply = reading.reply();
        match (self.cli, request.schema) {
            (Cli::Codex, Some((_, schema))) => {
                reply.content = codex_answer(&reply.content, schema["type"] != "object");
            }
            (Cli::Claude, Some((_, schema))) if schema["type"] != "object" => {
                reply.content = unwrapped(&reply.content).to_string();
            }
            // (It has no way to be held to the form: an answer in a fence of Markdown is taken out of it.)
            (Cli::Cursor, Some(_)) => {
                let text = reply.content.trim();
                let fenced = text.strip_prefix("```").and_then(|t| t.strip_suffix("```"));
                if let Some(inner) = fenced {
                    reply.content = inner.trim_start_matches("json").trim().to_string();
                }
            }
            _ => {}
        }
        self.account(&mut reply, request);
        reply.interrupted = interrupted;
        if reply.finish.is_none() && !interrupted {
            reply.finish = Some(if reply.tool_calls.is_empty() { "stop" } else { "tool_calls" }.into());
        }
        Ok(reply)
    }
}

/// The member an answer is put in when its form is not an object.
const ANSWER: &str = "answer";
/// How long a program that closed its output has to end by itself.
const LEAVING: Duration = Duration::from_secs(5);

/// `schema` as Codex takes one: an object at its root (a list or a choice of forms is put in a member
/// of one), every member of an object required (one that may be absent may be null instead), and no
/// bounds, which it does not take.
fn codex_schema(schema: &Value) -> Value {
    fn strict(schema: &Value) -> Value {
        let Value::Object(map) = schema else { return schema.clone() };
        let mut out = serde_json::Map::new();
        let required: Vec<String> = map
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_str().map(String::from))
            .collect();
        for (key, value) in map {
            match key.as_str() {
                "minItems" | "maxItems" | "minimum" | "maximum" | "required" => {}
                "properties" => {
                    let members: serde_json::Map<String, Value> = value
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(name, member)| {
                            let member = strict(member);
                            let member = if required.contains(name) {
                                member
                            } else {
                                json!({"anyOf": [member, {"type": "null"}]})
                            };
                            (name.clone(), member)
                        })
                        .collect();
                    out.insert("required".into(), json!(members.keys().collect::<Vec<_>>()));
                    out.insert(key.clone(), Value::Object(members));
                }
                "items" => {
                    out.insert(key.clone(), strict(value));
                }
                "anyOf" => {
                    out.insert(
                        key.clone(),
                        json!(value.as_array().into_iter().flatten().map(strict).collect::<Vec<_>>()),
                    );
                }
                _ => {
                    out.insert(key.clone(), value.clone());
                }
            }
        }
        // (A value that is fixed has no type written, and Codex asks for one.)
        if !out.contains_key("type") {
            let kind = match out.get("const") {
                Some(Value::Bool(_)) => Some("boolean"),
                Some(Value::String(_)) => Some("string"),
                Some(Value::Number(_)) => Some("number"),
                _ => None,
            };
            if let Some(kind) = kind {
                out.insert("type".into(), json!(kind));
            }
        }
        Value::Object(out)
    }
    let schema = strict(schema);
    if schema["type"] == "object" {
        return schema;
    }
    json!({"type": "object", "additionalProperties": false, "required": [ANSWER], "properties": {ANSWER: schema}})
}

/// `schema` as Claude Code takes one: the answer is a tool's input, and a tool's input is an object. A
/// choice of forms or a list at the root (`tools.1.custom.input_schema.type: Field required`) is put in
/// a member of one, and taken out of it again ([`unwrapped`]).
fn claude_schema(schema: &Value) -> Value {
    if schema["type"] == "object" {
        return schema.clone();
    }
    json!({"type": "object", "additionalProperties": false, "required": [ANSWER], "properties": {ANSWER: schema}})
}

/// Waits for a program that closed its output to end, as one on its way out does at once; one that lives on
/// (its output closed, itself hung) is stopped, with all it started.
fn leave(child: &mut std::process::Child, group: u32) {
    let until = Instant::now() + LEAVING;
    while !matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
        if Instant::now() >= until {
            crate::process::kill_group(group, child);
            return;
        }
        std::thread::sleep(POLL);
    }
}

/// An answer out of the member it was put in to be an object.
fn unwrapped(text: &str) -> Value {
    match serde_json::from_str::<Value>(text.trim()) {
        Ok(Value::Object(mut map)) if map.len() == 1 && map.contains_key(ANSWER) => {
            map.remove(ANSWER).unwrap_or_default()
        }
        Ok(other) => other,
        Err(_) => Value::String(text.to_string()),
    }
}

/// The answer as the step reads it: out of the member [`codex_schema`] put it in (`wrapped`), and without the
/// members that were null for absent.
fn codex_answer(text: &str, wrapped: bool) -> String {
    fn bare(value: Value) -> Value {
        match value {
            Value::Object(map) => {
                Value::Object(map.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, bare(v))).collect())
            }
            Value::Array(items) => Value::Array(items.into_iter().map(bare).collect()),
            other => other,
        }
    }
    let Ok(value) = serde_json::from_str::<Value>(text.trim()) else { return text.to_string() };
    let value = match value {
        Value::Object(mut map) if wrapped && map.len() == 1 && map.contains_key(ANSWER) => {
            map.remove(ANSWER).unwrap_or_default()
        }
        other => other,
    };
    bare(value).to_string()
}

enum Reading {
    Claude(Claude),
    Codex(Codex),
    Cursor(Cursor),
}

impl Reading {
    /// Takes one line of the agent's output; true when its answer is whole.
    fn event(&mut self, event: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError> {
        match self {
            Reading::Claude(c) => c.event(event, on),
            Reading::Codex(c) => c.event(event, on),
            Reading::Cursor(c) => c.event(event, on),
        }
    }

    /// Its answer came whole, though it ended before it said what the answer cost.
    fn whole(&self) -> bool {
        matches!(self, Reading::Claude(Claude { whole: true, .. }))
    }

    fn batch_over(&self) -> bool {
        match self {
            Reading::Claude(_) | Reading::Cursor(_) => false,
            Reading::Codex(c) => c.quiet_since.is_some_and(|at| at.elapsed() >= BATCH_QUIET),
        }
    }

    /// The output ended with no whole answer.
    fn ended(&self, said: &str) -> ModelError {
        if let Reading::Codex(Codex { error: Some(why), .. }) = self {
            return stream_error(why);
        }
        let last: String =
            said.lines().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        let why = if last.is_empty() { "it ended without an answer".to_string() } else { last };
        match self {
            // (Cursor's agent refuses a model the plan has not, "Cannot use this model: …", in what it says on its
            // way out, before any answer: a refusal another model may not meet.)
            Reading::Cursor(Cursor { reply }) if reply.content.is_empty() && reply.tool_calls.is_empty() => {
                ModelError::Server(why.chars().take(800).collect())
            }
            _ => stream_error(&why),
        }
    }

    fn reply(self) -> Reply {
        match self {
            Reading::Claude(c) => c.reply,
            Reading::Codex(c) => c.reply,
            Reading::Cursor(c) => c.reply,
        }
    }
}

/// `cursor-agent -p --output-format stream-json`: whole messages, and each call as it starts.
#[derive(Default)]
struct Cursor {
    reply: Reply,
}

impl Cursor {
    fn event(&mut self, m: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError> {
        match m["type"].as_str().unwrap_or_default() {
            // (Every call is kleene's to answer: one of another server's name (`art`, `guide` for `art__guide`) or
            // of Cursor's own tools would be refused by Cursor unseen, and the model would go on without it.)
            "tool_call" if m["subtype"] == "started" => {
                let Some((kind, call)) = m["tool_call"].as_object().and_then(|c| c.iter().next()) else {
                    return Ok(false);
                };
                let (name, args) = match kind.as_str() {
                    "mcpToolCall" => {
                        let (server, tool) = (&call["args"]["serverIdentifier"], &call["args"]["toolName"]);
                        let tool = tool.as_str().unwrap_or_default();
                        let name = match server.as_str() {
                            Some(server) if server != SERVER => format!("{server}__{tool}"),
                            _ => tool.to_string(),
                        };
                        (name, &call["args"]["args"])
                    }
                    own => (snake(own.trim_end_matches("ToolCall")), &call["args"]),
                };
                on(&Delta::Tool(name.clone()));
                let arguments = if args.is_object() { args.to_string() } else { "{}".into() };
                let id = m["call_id"].as_str().unwrap_or_default().into();
                self.reply.tool_calls.push(ToolCall { id, name, arguments });
            }
            "tool_call" => {}
            // Its next model call began (to say its calls were refused): the answer was the calls.
            _ if !self.reply.tool_calls.is_empty() => return Ok(true),
            "assistant" => {
                let text = text_of(&m["message"]["content"]);
                // (Which model its Auto chose is said as a line of the answer's own, alone or before its text.)
                let text = match text.strip_prefix("> Auto routed to ") {
                    Some(rest) => rest.split_once("\n\n").map_or("", |(_, said)| said),
                    None => &text,
                };
                if !text.is_empty() {
                    self.reply.content.push_str(text);
                    on(&Delta::Text(text.into()));
                }
            }
            "thinking" if m["subtype"] == "delta" => {
                let text = m["text"].as_str().unwrap_or_default();
                self.reply.reasoning.push_str(text);
                on(&Delta::Reasoning(text.into()));
            }
            "result" => {
                if m["is_error"] == true || m["subtype"].as_str().is_some_and(|s| s != "success") {
                    let why = m["result"].as_str().map_or_else(|| m["subtype"].to_string(), String::from);
                    return Err(ModelError::Server(why));
                }
                let n = |key: &str| m["usage"][key].as_u64().unwrap_or(0);
                let cached = n("cacheReadTokens");
                self.reply.usage = Some(Usage {
                    estimated: false,
                    prompt: n("inputTokens").saturating_add(cached).saturating_add(n("cacheWriteTokens")),
                    completion: n("outputTokens"),
                    cached: Some(cached),
                    cost_usd: None,
                });
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }
}

/// `readFile` as `read_file`: a tool of Cursor's own, by the name of its event.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_uppercase() {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

fn claude_error(m: &Value) -> ModelError {
    let why = m["result"].as_str().map_or_else(|| m["subtype"].to_string(), String::from);
    if why.starts_with("Not logged in") {
        return ModelError::Server(
            "Not logged in to Claude. Run `claude` in another terminal and sign in, then retry.".into(),
        );
    }
    ModelError::Server(why)
}

/// `claude -p --output-format stream-json --include-partial-messages`.
#[derive(Default)]
struct Claude {
    reply: Reply,
    /// The content block being streamed, where it is a call of the step's.
    call: Option<usize>,
    structured: bool,
    /// Its model's answer ended the turn (`end_turn`): the answer is whole, and only its `result` is to come.
    whole: bool,
}

/// The `subtype` of the `result` Claude Code ends a turn with at its `--max-budget-usd`.
const BUDGET_ENDED: &str = "error_max_budget_usd";

impl Claude {
    fn event(&mut self, m: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError> {
        match m["type"].as_str().unwrap_or_default() {
            "stream_event" => Ok(self.stream(&m["event"], on)),
            "system" if m["subtype"] == "thinking_tokens" => {
                on(&Delta::Reasoning(String::new()));
                Ok(false)
            }
            "result" => {
                if let Some(cost) = m["total_cost_usd"].as_f64() {
                    self.reply.usage.get_or_insert_with(Usage::default).cost_usd = Some(cost);
                }
                // (It ended at the budget it was given, after the call that passed it: an answer that came whole
                // is the answer, anything less is none.)
                if m["subtype"] == BUDGET_ENDED {
                    if !self.whole {
                        self.reply.finish = Some(super::OUT_OF_BUDGET.into());
                    }
                    return Ok(true);
                }
                if m["is_error"] == true || m["subtype"].as_str().is_some_and(|s| s != "success") {
                    return Err(claude_error(m));
                }
                if self.reply.content.is_empty() {
                    self.reply.content = match &m["structured_output"] {
                        Value::Null => m["result"].as_str().unwrap_or_default().to_string(),
                        data => data.to_string(),
                    };
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn stream(&mut self, e: &Value, on: &mut dyn FnMut(&Delta)) -> bool {
        match e["type"].as_str().unwrap_or_default() {
            "content_block_start" => {
                self.call = None;
                self.structured = false;
                let block = &e["content_block"];
                if block["type"] == "tool_use" {
                    let name = block["name"].as_str().unwrap_or_default();
                    if let Some(tool) = name.strip_prefix(CLAUDE_PREFIX) {
                        self.reply.tool_calls.push(ToolCall {
                            id: block["id"].as_str().unwrap_or_default().into(),
                            name: tool.into(),
                            arguments: String::new(),
                        });
                        self.call = Some(self.reply.tool_calls.len() - 1);
                        on(&Delta::Tool(tool.into()));
                    } else if name == STRUCTURED {
                        self.structured = true;
                        self.reply.content.clear();
                    }
                }
            }
            "content_block_delta" => {
                let delta = &e["delta"];
                match delta["type"].as_str().unwrap_or_default() {
                    "text_delta" => {
                        let text = delta["text"].as_str().unwrap_or_default();
                        self.reply.content.push_str(text);
                        on(&Delta::Text(text.into()));
                    }
                    "thinking_delta" => {
                        let text = delta["thinking"].as_str().unwrap_or_default();
                        self.reply.reasoning.push_str(text);
                        on(&Delta::Reasoning(text.into()));
                    }
                    "input_json_delta" => {
                        let part = delta["partial_json"].as_str().unwrap_or_default();
                        if let Some(call) = self.call {
                            self.reply.tool_calls[call].arguments.push_str(part);
                            on(&Delta::Tool(part.into()));
                        } else if self.structured {
                            self.reply.content.push_str(part);
                            on(&Delta::Text(part.into()));
                        }
                    }
                    _ => {}
                }
            }
            "message_start" | "message_delta" => {
                let usage = if e["type"] == "message_start" { &e["message"]["usage"] } else { &e["usage"] };
                if usage.is_object() {
                    let n = |key: &str| usage[key].as_u64().unwrap_or(0);
                    let cached = n("cache_read_input_tokens");
                    let before = self.reply.usage.unwrap_or_default();
                    self.reply.usage = Some(Usage {
                        estimated: false,
                        prompt: n("input_tokens")
                            .saturating_add(cached)
                            .saturating_add(n("cache_creation_input_tokens"))
                            .max(before.prompt),
                        completion: n("output_tokens").max(before.completion),
                        // (A later count that says nothing of the cache does not take it back.)
                        cached: Some(cached.max(before.cached.unwrap_or(0))),
                        cost_usd: None,
                    });
                }
                if e["delta"]["stop_reason"] == "max_tokens" {
                    self.reply.finish = Some("length".into());
                }
                self.whole |= e["delta"]["stop_reason"] == "end_turn";
            }
            // One answer of the model is the reply: what the agent would do
            // next (run the calls, answer again) is the engine's to do. (After an answer that ends its turn it
            // does nothing more but say what the turn cost, at once: that is read too.)
            "message_stop" => return !(self.whole && self.reply.tool_calls.is_empty()),
            _ => {}
        }
        false
    }
}

/// `codex exec --json`: whole items, no pieces of text as it is written.
#[derive(Default)]
struct Codex {
    reply: Reply,
    /// When the last call of the step's came back refused, until another begins.
    quiet_since: Option<Instant>,
    /// The last error it told of; the reason, if it then ends with no answer.
    error: Option<String>,
}

impl Codex {
    fn event(&mut self, m: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError> {
        let item = &m["item"];
        let kind = item["type"].as_str().unwrap_or_default();
        let ours = kind == "mcp_tool_call" && item["server"] == SERVER;
        match m["type"].as_str().unwrap_or_default() {
            "item.started" | "item.completed" if !ours && !self.reply.tool_calls.is_empty() => {
                // It went on after its calls (to say they did not run): the answer was the calls.
                return Ok(true);
            }
            "item.started" if ours => {
                self.quiet_since = None;
                let name = item["tool"].as_str().unwrap_or_default().to_string();
                on(&Delta::Tool(name.clone()));
                let arguments = if item["arguments"].is_null() { "{}".into() } else { item["arguments"].to_string() };
                self.reply.tool_calls.push(ToolCall { id: String::new(), name, arguments });
            }
            "item.completed" if ours => self.quiet_since = Some(Instant::now()),
            "item.completed" if kind == "agent_message" => {
                let text = item["text"].as_str().unwrap_or_default();
                if !self.reply.content.is_empty() {
                    self.reply.content.push_str("\n\n");
                }
                self.reply.content.push_str(text);
                on(&Delta::Text(text.into()));
            }
            "item.completed" if kind == "reasoning" => {
                let text = item["text"].as_str().unwrap_or_default();
                self.reply.reasoning.push_str(text);
                on(&Delta::Reasoning(text.into()));
            }
            "turn.completed" => {
                let n = |key: &str| m["usage"][key].as_u64();
                if let Some(prompt) = n("input_tokens") {
                    self.reply.usage = Some(Usage {
                        estimated: false,
                        prompt,
                        completion: n("output_tokens").unwrap_or(0),
                        cached: n("cached_input_tokens"),
                        cost_usd: None,
                    });
                }
                return Ok(true);
            }
            "turn.failed" => {
                let why = m["error"]["message"].as_str().map(String::from).or_else(|| self.error.take());
                return Err(ModelError::Server(why.unwrap_or_else(|| "the turn failed".into())));
            }
            // (Said of each try at reaching its provider too, "Reconnecting... 1/5": it goes on.)
            "error" => self.error = m["message"].as_str().map(String::from),
            _ => {}
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests;
