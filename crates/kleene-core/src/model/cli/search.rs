//! `web_search` made by the agent's own program, for where the person's Chrome is not (a server): one run of
//! `claude -p`, `codex exec` or `cursor-agent -p`, the program and the sign-in of the agent's model, with its web
//! search turned on and nothing else of its own, asked for what it finds as data. The person's settings are kept
//! from it as they are from a model. A search was made by Claude Code 2.1.352 (`--tools WebSearch`) and by
//! cursor-agent 2026.12.15-99da7c2 (`--allowed-tools web_search_tool_call`); codex-cli 0.176.0 takes
//! `web_search="live"` (`disabled`, `cached`, `indexed` or `live`), and no search of its was seen: the account was
//! over its limit.

use super::pipes::{self, Pipes};
use super::{CliModel, POLL, nowhere, parse};
use crate::interrupt::Interrupt;
use serde_json::{Value, json};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

pub(super) const ASK: &str = "You are a web search. Search the web for the user's query with your web search tool, once or \
twice, and answer with what it found, the best first: at most 10 results, each with the page's title, its address \
as the search gave it, and a snippet, a sentence or two of what the page says on the query. Never give an address \
the search did not. Answer with the results alone: with nothing found, an empty list.";
/// The longest a search is waited for. (Claude Code answered in 13 to 29 seconds, Cursor's agent in 13.)
const LONGEST: Duration = Duration::from_secs(120);

/// The form of the answer: as the search in Chrome answers.
pub(super) fn form() -> Value {
    let page = ["title", "url", "content"];
    let members: serde_json::Map<String, Value> =
        page.iter().map(|name| ((*name).to_string(), json!({"type": "string"}))).collect();
    json!({"type": "object", "additionalProperties": false, "required": ["results"], "properties": {"results": {
        "type": "array",
        "items": {"type": "object", "additionalProperties": false, "required": page, "properties": members}}}})
}

/// The program that searches for an agent whose model is `name`: that model's own, asked of the same model (its
/// default one where kleene chooses, `auto`: no model of the program's); none for an endpoint's model.
pub fn by(name: &str) -> Option<CliModel> {
    let chosen = parse(name)?.1.is_none_or(|model| model == "auto");
    let mut program = CliModel::new(name)?;
    if chosen {
        program.model = None;
    }
    Some(program)
}

/// What the program's output has said of the search so far.
#[derive(Default)]
pub(super) struct Heard {
    pub(super) answer: String,
    /// The last error Codex told of; the reason, if its turn then fails.
    pub(super) error: Option<String>,
}

impl CliModel {
    /// The CLI's command for one web search, run in `dir`.
    ///
    /// # Errors
    ///
    /// When the agent's search flags cannot be prepared.
    fn search_command(&self, dir: &std::path::Path) -> std::io::Result<Command> {
        let mut cmd = Command::new(&self.program);
        self.agent.search_flags(&mut cmd, self.model.as_deref(), dir)?;
        cmd.current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::process::own_group(&mut cmd);
        Ok(cmd)
    }

    /// What a search of the web for `query` finds, by the program's own search: a list of pages, each with its
    /// `title`, `url` and `content`.
    pub fn search(&self, query: &str, interrupt: &Interrupt) -> Result<Value, String> {
        let local = |e: std::io::Error| format!("cannot prepare it: {e}");
        let dir = nowhere().map_err(local)?;
        let mut child = (self.search_command(dir.path()).map_err(local)?.spawn())
            .map_err(|e| format!("cannot run `{}` ({e})", self.program.display()))?;
        let group = child.id();
        // (In a group of its own, it would outlive a kleene that ends while it searches.)
        let _at_work = crate::process::AtWork::new(group);
        let input = self.agent.search_input(format!("Search the web for: {query}"));
        let Pipes { said, lines, writer, .. } = pipes::pipe(&mut child, input, false);
        let within = interrupt.with_timeout(LONGEST);
        let mut heard = Heard::default();
        let outcome = loop {
            if interrupt.is_raised() {
                break Err("stopped".to_string());
            }
            if within.is_raised() {
                break Err(format!("no answer in {} seconds", LONGEST.as_secs()));
            }
            match lines.recv_timeout(POLL) {
                Ok(line) => {
                    let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
                    match self.agent.search_event(&event, &mut heard) {
                        Ok(true) => break Ok(()),
                        Ok(false) => {}
                        Err(why) => break Err(why),
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    // (What it wrote on its way out says why.)
                    let why = pipes::last_words(&mut child, group, &said);
                    break Err(format!("`{}`: {}", self.agent.program(), why.chars().take(800).collect::<String>()));
                }
            }
        };
        crate::process::kill_group(group, &mut child);
        let _ = writer.join();
        self.agent.left(dir.path());
        outcome?;
        results(&heard.answer).ok_or_else(|| {
            let answer: String = heard.answer.chars().take(300).collect();
            format!("`{}` answered with no list of results: {answer}", self.agent.program())
        })
    }
}

/// Takes one line of an output that ends with a `result` (Claude Code's, Cursor's agent's); true when its answer
/// is whole.
pub(super) fn result(m: &Value, heard: &mut Heard) -> Result<bool, String> {
    let kind = m["type"].as_str().unwrap_or_default();
    if kind != "result" {
        return Ok(false);
    }
    if m["is_error"] == true || m["subtype"].as_str().is_some_and(|s| s != "success") {
        return Err(m["result"].as_str().map_or_else(|| m["subtype"].to_string(), String::from));
    }
    heard.answer = match &m["structured_output"] {
        Value::Null => m["result"].as_str().unwrap_or_default().to_string(),
        data => data.to_string(),
    };
    Ok(true)
}

/// The results an answer lists: its JSON, alone or among other words (the model Cursor's Auto chose, a fence of
/// Markdown).
fn results(answer: &str) -> Option<Value> {
    let (from, to) = (answer.find('{')?, answer.rfind('}')?);
    let mut data: Value = serde_json::from_str(answer.get(from..=to)?).ok()?;
    Some(data["results"].take()).filter(Value::is_array)
}

#[cfg(test)]
mod tests;
