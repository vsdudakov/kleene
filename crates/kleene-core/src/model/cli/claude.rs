//! Claude Code, `claude -p`: its options as a model, in a session and for a search, the form of its input, the
//! form it takes a schema in, and how it tells what is left of the plan. Its output is read in [`stream`].

mod stream;
#[cfg(test)]
mod tests;

use super::agent::{Agent, Call, Output};
use super::plan::{Limit, left, seconds};
use super::search::{self, Heard};
use super::{ANSWER, SERVER, stub};
use crate::model::{Effort, images};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// What its name for a tool of kleene's has before the tool's own.
const PREFIX: &str = "mcp__kleene__";

pub(super) struct ClaudeCode;

impl Agent for ClaudeCode {
    fn program(&self) -> &'static str {
        "claude"
    }

    fn headless(&self) -> &'static str {
        "claude -p"
    }

    fn usual_models(&self) -> &'static [&'static str] {
        &["claude:auto", "claude:default", "claude:fable", "claude:opus", "claude:sonnet", "claude:haiku"]
    }

    fn flags(&self, cmd: &mut Command, call: &Call<'_>) {
        cmd.args(["-p", "--output-format", "stream-json", "--input-format", "stream-json", "--verbose"]);
        cmd.args(["--include-partial-messages", "--no-session-persistence", "--disable-slash-commands"]);
        // No settings of the person's (hooks, plugins, their MCP servers, CLAUDE.md): a model only.
        cmd.args(["--setting-sources", "", "--tools", "", "--strict-mcp-config"]);
        if let Some(port) = call.port {
            let servers = json!({"mcpServers": {SERVER: {"type": "http", "url": stub::url(port)}}});
            cmd.args(["--mcp-config", &servers.to_string()]);
        }
        cmd.args(["--system-prompt", call.system, "--effort", effort(call.request.effort)]);
        if let Some(model) = call.model {
            cmd.args(["--model", model]);
        }
        if let Some((_, schema)) = call.request.schema {
            cmd.args(["--json-schema", &claude_schema(schema).to_string()]);
        }
        // (It says what its model calls cost only as its turn ends: the budget is its own to keep until
        // then. It ends its turn after the call that passes it, `error_max_budget_usd`.)
        if let Some(left) = call.request.left_usd {
            cmd.args(["--max-budget-usd", &left.to_string()]);
        }
    }

    fn prepare(&self, cmd: &mut Command, _: &Path, _: u16) -> std::io::Result<()> {
        cmd.args(["--allowedTools", &format!("mcp__{SERVER}")]);
        cmd.env("MCP_TOOL_TIMEOUT", "86400000");
        // (Its own limit on a call that says nothing, 300 s where none is set: 0 is none. A command of six minutes
        // came back to its model as a call that failed.)
        cmd.env("CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT", "0");
        Ok(())
    }

    fn prefix(&self) -> &'static str {
        PREFIX
    }

    /// (It runs the calls of tools marked as only reading together, each a request of its own, begun up to 0.2s
    /// apart; its stream says how many there are as its model's call ends, so this is a bound, seldom waited.)
    fn gathers(&self) -> Duration {
        Duration::from_secs(1)
    }

    fn input(
        &self,
        _: &str,
        _: &Value,
        pieces: &[String],
        pictures: &[Vec<PathBuf>],
        _: Option<(&str, &Value)>,
    ) -> String {
        message(pieces, pictures)
    }

    /// (Its input is a stream of messages: the next one begins its next turn, in the same context.)
    fn further(&self, pieces: &[String], pictures: &[Vec<PathBuf>]) -> Option<String> {
        Some(message(pieces, pictures))
    }

    fn sees_pictures(&self) -> bool {
        true
    }

    fn counts_each_call(&self) -> bool {
        true
    }

    /// (Its `result` has `total_cost_usd`.)
    fn tells_cost(&self) -> bool {
        true
    }

    fn output_of_call(&self) -> Box<dyn Output> {
        Box::new(stream::OneCall::default())
    }

    fn output_of_turn(&self) -> Box<dyn Output> {
        Box::new(stream::InSession::default())
    }

    fn shaped(&self, answer: String, schema: &Value) -> String {
        if schema["type"] == "object" { answer } else { unwrapped(&answer).to_string() }
    }

    fn search_flags(&self, cmd: &mut Command, model: Option<&str>, _: &Path) -> std::io::Result<()> {
        cmd.args(["-p", "--output-format", "json", "--no-session-persistence", "--disable-slash-commands"]);
        // (No settings of the person's, as for a model; of its own tools the search alone, allowed to it.)
        cmd.args(["--setting-sources", "", "--strict-mcp-config"]);
        cmd.args(["--tools", "WebSearch", "--allowedTools", "WebSearch"]);
        cmd.args(["--system-prompt", search::ASK, "--effort", "low", "--json-schema", &search::form().to_string()]);
        if let Some(model) = model {
            cmd.args(["--model", model]);
        }
        Ok(())
    }

    fn search_event(&self, event: &Value, heard: &mut Heard) -> Result<bool, String> {
        search::result(event, heard)
    }

    /// (`get_usage`, a control request of its `stream-json` input.)
    fn limits_asked(&self, cmd: &mut Command) -> Option<Vec<Value>> {
        cmd.args(["-p", "--output-format", "stream-json", "--input-format", "stream-json", "--verbose"]);
        cmd.args(["--no-session-persistence", "--setting-sources", "", "--tools", "", "--strict-mcp-config"]);
        Some(vec![
            json!({"type": "control_request", "request_id": "1", "request": {"subtype": "initialize"}}),
            json!({"type": "control_request", "request_id": "2", "request": {"subtype": "get_usage"}}),
        ])
    }

    fn tells_limits(&self, said: &Value) -> bool {
        said["response"]["request_id"] == "2"
    }

    fn limits(&self, said: &Value) -> Option<Vec<Limit>> {
        limits(&said["response"]["response"]["rate_limits"])
    }
}

/// Its levels of effort begin at `low`.
fn effort(effort: Effort) -> &'static str {
    match effort {
        Effort::None | Effort::Minimal | Effort::Low => "low",
        Effort::Medium | Effort::Auto => "medium",
        Effort::High => "high",
        Effort::Xhigh => "xhigh",
        Effort::Max => "max",
    }
}

/// The transcript as its `stream-json` input: one user message, a piece a part, each picture beside the piece
/// that names it.
fn message(pieces: &[String], pictures: &[Vec<PathBuf>]) -> String {
    let mut content = Vec::new();
    for (piece, shown) in pieces.iter().zip(pictures) {
        content.push(json!({"type": "text", "text": piece}));
        for picture in shown {
            let Ok(bytes) = std::fs::read(picture) else { continue };
            content.push(json!({"type": "image", "source": {"type": "base64",
                "media_type": images::media_type(picture), "data": images::base64(&bytes)}}));
        }
    }
    json!({"type": "user", "message": {"role": "user", "content": content}, "parent_tool_use_id": null}).to_string()
        + "\n"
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

/// The limits of the plan in its answer to `get_usage`.
fn limits(said: &Value) -> Option<Vec<Limit>> {
    said.as_object()?;
    let limit = |window: &str, model: Option<String>, said: &Value| {
        Some(Limit {
            window: window.into(),
            model,
            left: left(said["utilization"].as_f64()?),
            resets_at: said["resets_at"].as_str().and_then(seconds),
        })
    };
    let mut limits: Vec<Limit> = [limit("5h", None, &said["five_hour"]), limit("week", None, &said["seven_day"])]
        .into_iter()
        .flatten()
        .collect();
    for scoped in said["model_scoped"].as_array().into_iter().flatten() {
        if let Some(model) = scoped["display_name"].as_str() {
            limits.extend(limit("week", Some(model.to_lowercase()), scoped));
        }
    }
    Some(limits)
}
