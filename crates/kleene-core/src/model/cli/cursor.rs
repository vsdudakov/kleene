//! Cursor's agent, `cursor-agent -p`: its options as a model, in a session and for a search, the form of its
//! input, and the reading of its output. What it knows of the sign-in is kept between its runs in [`signin`].

mod signin;
#[cfg(test)]
mod tests;

use super::agent::{Agent, Call, Output};
use super::search::{self, Heard};
use super::transcript::{mcp_tools, stream_error, text_of};
use super::{SERVER, stub};
use crate::model::{Delta, ModelError, Reply, Request, ToolCall, Usage};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Said to it in a search: it cannot be held to a form.
const AS_JSON: &str = "Your other tools are turned off. Answer with JSON alone, in this form: \
{\"results\": [{\"title\": \"...\", \"url\": \"...\", \"content\": \"...\"}]}";

pub(super) struct CursorAgent;

impl Agent for CursorAgent {
    fn program(&self) -> &'static str {
        "cursor-agent"
    }

    fn headless(&self) -> &'static str {
        "cursor-agent -p"
    }

    fn usual_models(&self) -> &'static [&'static str] {
        &["cursor:auto", "cursor:default"]
    }

    fn flags(&self, cmd: &mut Command, call: &Call<'_>) {
        // (`--image <path>`, once for each: a headless option Cursor hides from `--help`, as `--allowed-tools`.
        // Its own tool that would read a file is off.)
        for picture in call.pictures.iter().flatten() {
            cmd.arg("--image").arg(picture);
        }
        // (Its own tools are off: `--allowed-tools` leaves it those of MCP servers. Its calls are refused
        // without `--force` (a session's are held by kleene's server instead), after kleene has read them.
        // Its settings are the empty folder's, with kleene's server alone (`.cursor/mcp.json`): none of the
        // person's hooks, plugins or MCP servers; the sign-in is kept apart from them.)
        cmd.args(["-p", "--output-format", "stream-json", "--approve-mcps", "--trust"]);
        cmd.args(["--allowed-tools", "mcp_tool_call"]);
        cmd.env("CURSOR_CONFIG_DIR", call.dir);
        signin::seed(call.dir);
        if let Some(model) = call.model {
            cmd.args(["--model", model]);
        }
    }

    fn write_files(&self, dir: &Path, _: Option<&Value>, port: Option<u16>) -> std::io::Result<()> {
        match port {
            Some(port) => servers(dir, port),
            None => Ok(()),
        }
    }

    fn prepare(&self, cmd: &mut Command, dir: &Path, port: u16) -> std::io::Result<()> {
        cmd.arg("--force");
        servers(dir, port)
    }

    /// (`cursor-agent -p` takes one request and ends with its turn: nothing further.)
    fn input(
        &self,
        system: &str,
        tools: &Value,
        pieces: &[String],
        _: &[Vec<PathBuf>],
        schema: Option<(&str, &Value)>,
    ) -> String {
        input_text(system, tools, pieces, schema)
    }

    fn fixed_size(&self, system: &str, request: &Request<'_>) -> usize {
        input_text(system, request.tools, &[], request.schema).chars().count()
    }

    /// (It gives up on an MCP call after 60 s, a limit `-p` has no setting for.)
    fn patience(&self) -> Option<Duration> {
        Some(Duration::from_secs(50))
    }

    fn sees_pictures(&self) -> bool {
        true
    }

    fn output_of_call(&self) -> Box<dyn Output> {
        Box::new(OneCall::default())
    }

    fn output_of_turn(&self) -> Box<dyn Output> {
        Box::new(InSession(OneCall::default()))
    }

    /// (It has no way to be held to the form: an answer in a fence of Markdown is taken out of it.)
    fn shaped(&self, answer: String, _: &Value) -> String {
        let fenced = answer.trim().strip_prefix("```").and_then(|t| t.strip_suffix("```"));
        match fenced {
            Some(inner) => inner.trim_start_matches("json").trim().to_string(),
            None => answer,
        }
    }

    fn left(&self, dir: &Path) {
        signin::keep(dir);
    }

    fn search_flags(&self, cmd: &mut Command, model: Option<&str>, dir: &Path) -> std::io::Result<()> {
        // (A search is refused without `--force`, "User Rejected"; `--allowed-tools` leaves it the search
        // alone, and asked to run a command with both it answered that it has no such tool. Its settings are
        // the empty folder's, as a model's.)
        cmd.args(["-p", "--output-format", "stream-json", "--trust", "--force"]);
        cmd.args(["--allowed-tools", "web_search_tool_call"]);
        cmd.env("CURSOR_CONFIG_DIR", dir);
        signin::seed(dir);
        if let Some(model) = model {
            cmd.args(["--model", model]);
        }
        Ok(())
    }

    fn search_input(&self, asked: String) -> String {
        format!("<system>\n{} {AS_JSON}\n</system>\n\n{asked}", search::ASK)
    }

    fn search_event(&self, event: &Value, heard: &mut Heard) -> Result<bool, String> {
        search::result(event, heard)
    }
}

/// The transcript as it is given it: text alone, the system prompt in it (`--system-prompt` is for Cursor's own
/// people), the tools with their arguments, and the form an answer must have, where one must.
fn input_text(system: &str, tools: &Value, pieces: &[String], schema: Option<(&str, &Value)>) -> String {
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
fn servers(dir: &Path, port: u16) -> std::io::Result<()> {
    std::fs::create_dir_all(dir.join(".cursor"))?;
    let servers = json!({"mcpServers": {SERVER: {"url": stub::url(port)}}});
    std::fs::write(dir.join(".cursor").join("mcp.json"), servers.to_string())
}

/// `cursor-agent -p --output-format stream-json` in a call of its own: whole messages, and each call as it
/// starts.
#[derive(Default)]
struct OneCall {
    reply: Reply,
}

impl Output for OneCall {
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

    /// (It refuses a model the plan has not, "Cannot use this model: …", in what it says on its way out, before
    /// any answer: a refusal another model may not meet.)
    fn ended(&self, why: &str) -> ModelError {
        if self.reply.content.is_empty() && self.reply.tool_calls.is_empty() {
            return ModelError::Server(why.chars().take(800).collect());
        }
        stream_error(why)
    }

    fn reply(self: Box<Self>) -> Reply {
        self.reply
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

/// Its output in a session: its calls are the ones the server holds.
struct InSession(OneCall);

impl Output for InSession {
    fn event(&mut self, event: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError> {
        let done = self.0.event(event, on);
        self.0.reply.tool_calls.clear();
        done.map(|_| event["type"] == "result")
    }

    /// (A model the plan has not is refused in its last words, before any answer: a refusal another model may not
    /// meet, as the reader of one call tells it. Asked again, the same model refuses again.)
    fn ended(&self, why: &str) -> ModelError {
        if self.0.reply.content.is_empty() && why.contains("Cannot use this model") {
            return ModelError::Server(why.chars().take(800).collect());
        }
        stream_error(why)
    }

    fn reply(self: Box<Self>) -> Reply {
        self.0.reply
    }
}
