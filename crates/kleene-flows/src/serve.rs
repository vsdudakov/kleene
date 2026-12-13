//! kleene's workflows as an MCP server (`kleene flows mcp`), one tool for each (ADR 0013).
//!
//! A call runs that workflow alone on its task, as its state machine says, in a session of its own, and answers
//! with its report. While it works:
//! - what it does is sent as `notifications/message`, which kleene shows;
//! - its questions to the person (a command, a change, a publication) go to kleene as `elicitation/create`, and
//!   kleene puts them to the person. The workflow's own gate decides what needs asking, by the mode kleene names
//!   in the call (`_meta`, `kleene/mode`) and the person's rules.
//!
//! The model and the effort are the main agent's, as kleene names them in the call (`kleene/model`,
//! `kleene/effort`), unless the person's settings name others for this workflow:
//! `{"flows": {"review": {"model": "codex", "effort": "high"}}}`.

use crate::config::Config;
use crate::config::Mode;
use crate::engine::Io;
use crate::events::{Answer, Event};
use crate::flow::Library;
use crate::model::Effort;
use crate::session::Session;
use serde_json::{Value, json};
use std::io::{BufRead, Lines, Write};

const PROTOCOL: &str = "2025-06-18";

/// The workflows that are the agent itself, not a job for it: never served.
const NOT_SERVED: &[&str] = &["agent", "chat", "aside", "auto"];

/// Answers requests from `input` on `output` until `input` ends. `config` is the session every call starts from.
pub fn serve(config: &Config, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    let mut lines = input.lines();
    while let Some(line) = lines.next() {
        let Ok(request) = serde_json::from_str::<Value>(&line?) else { continue };
        let Some(id) = request.get("id").cloned() else { continue };
        let result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => Ok(json!({"protocolVersion": PROTOCOL, "capabilities": {"tools": {}},
                                      "serverInfo": {"name": "kleene-flows", "version": env!("CARGO_PKG_VERSION")}})),
            "tools/list" => Ok(json!({"tools": tools(config)})),
            "tools/call" => call(config, &request["params"], &mut lines, &mut output),
            "ping" => Ok(json!({})),
            other => Err(format!("no method {other}")),
        };
        let reply = match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(message) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": message}}),
        };
        writeln!(output, "{reply}")?;
        output.flush()?;
    }
    Ok(())
}

/// What a workflow's question to the person is answered when nobody is there to answer it.
const NOBODY_TO_ANSWER: &str =
    "Nobody is here to answer. Go on from what is known, take the safer reading, and say what you assumed.";

/// One tool for each workflow: what it is for, as its description says.
fn tools(config: &Config) -> Vec<Value> {
    let library = Library::new(config.flow_dirs.clone());
    library
        .catalog()
        .into_iter()
        .filter(|entry| !NOT_SERVED.contains(&entry.name.as_str()))
        .map(|entry| {
            let description = entry.description.unwrap_or_else(|| "run by name, as another workflow does.".into());
            json!({
                "name": entry.name,
                "description": format!("kleene's `{}` workflow: {description}", entry.name),
                "inputSchema": {"type": "object", "properties": {"task": {"type": "string",
                    "description": "The whole task: what to do, where, and what is known."}}, "required": ["task"]},
                "annotations": {"readOnlyHint": entry.intent.as_deref() == Some("read")}
            })
        })
        .collect()
}

fn call<R: BufRead>(
    config: &Config,
    params: &Value,
    input: &mut Lines<R>,
    output: &mut dyn Write,
) -> Result<Value, String> {
    let flow = params["name"].as_str().unwrap_or_default();
    let task = params["arguments"]["task"].as_str().unwrap_or_default().trim();
    if NOT_SERVED.contains(&flow) || !Library::new(config.flow_dirs.clone()).flow_names().iter().any(|n| n == flow) {
        return Err(format!("no workflow {flow}"));
    }
    if task.is_empty() {
        return Ok(json!({"content": [{"type": "text", "text": "Give `task`."}], "isError": true}));
    }
    let meta = &params["_meta"];
    let task = with_request(task, meta["kleene/request"].as_str().unwrap_or_default());
    let task = task.as_str();
    let mut config = config.clone();
    config.mode = serde_json::from_value(meta["kleene/mode"].clone()).unwrap_or(config.mode);
    let chosen = crate::config::setting(&config.settings_files, "flows").unwrap_or_default();
    let own = &chosen[flow];
    if let Some(model) =
        own["model"].as_str().or_else(|| meta["kleene/model"].as_str()).filter(|m| !m.trim().is_empty())
    {
        config.endpoint.model = model.trim().to_string();
    }
    if let Some(effort) = own["effort"].as_str().or_else(|| meta["kleene/effort"].as_str())
        && let Ok(effort) = serde_json::from_value::<Effort>(json!(effort))
    {
        config.effort = effort;
    }
    // (The workflow runs alone, as its states say: the general agent is the caller's, not this server's.)
    config.general_agent = false;
    let mode = config.mode;
    let mut session = Session::new(config, Vec::new());
    let mut bridge = Bridge { input, output, mode, asked: None, next: 0, flow: flow.to_string() };
    let result = session.run(flow, task, &mut bridge, &crate::Interrupt::default());
    let failed = result.status == crate::Status::Failed;
    Ok(json!({"content": [{"type": "text", "text": result.report()}], "isError": failed}))
}

/// The workflow's link to kleene: its events as notifications, its questions as elicitations.
struct Bridge<'a, R: BufRead> {
    input: &'a mut Lines<R>,
    output: &'a mut dyn Write,
    mode: Mode,
    /// The question it showed last, which `answer` asks.
    asked: Option<Event>,
    next: u64,
    flow: String,
}

impl<R: BufRead> Bridge<'_, R> {
    fn send(&mut self, message: &Value) {
        let _ = writeln!(self.output, "{message}");
        let _ = self.output.flush();
    }

    fn say(&mut self, text: &str) {
        self.send(
            &json!({"jsonrpc": "2.0", "method": "notifications/message", "params": {"level": "info", "data": text}}),
        );
    }
}

impl<R: BufRead> Io for Bridge<'_, R> {
    fn emit(&mut self, event: Event) {
        let text = match &event {
            Event::PermissionAsked { .. } | Event::PersonAsked { .. } => {
                self.asked = Some(event);
                return;
            }
            Event::StateEntered { state } => format!("{} · {state}", self.flow),
            Event::ToolStarted { title } => format!("{} · {title}", self.flow),
            Event::Note { text, .. } => format!("{} · {text}", self.flow),
            _ => return,
        };
        self.say(&text);
    }

    fn answer(&mut self, _: u64) -> Answer {
        let open = matches!(self.asked, Some(Event::PersonAsked { .. }));
        let (message, meta) = match self.asked.take() {
            Some(Event::PermissionAsked { title, question, effect, preview, publication, .. }) => (
                question,
                json!({"kleene/title": format!("{} · {title}", self.flow), "kleene/effect": effect,
                       "kleene/preview": preview, "kleene/publication": publication}),
            ),
            Some(Event::PersonAsked { question, .. }) => {
                (question, json!({"kleene/title": self.flow, "kleene/kind": "question"}))
            }
            _ => return Answer::No { say: None },
        };
        self.next += 1;
        let id = format!("flows-{}", self.next);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": "elicitation/create",
                          "params": {"message": message, "requestedSchema": {"type": "object", "properties": {
                              "answer": {"type": "string", "enum": ["yes", "always", "no"]}, "say": {"type": "string"}}},
                          "_meta": meta}}));
        // (The answer is the next message with this id; anything else kleene sends meanwhile is passed over.)
        for line in self.input.by_ref() {
            let Ok(line) = line else { break };
            let Ok(reply) = serde_json::from_str::<Value>(&line) else { continue };
            if reply["id"] != json!(id) {
                continue;
            }
            let result = &reply["result"];
            let say = result["content"]["say"].as_str().filter(|s| !s.trim().is_empty()).map(String::from);
            // (A question is answered in words; with nobody there, the workflow goes on from what it knows.)
            if open {
                let text = say.filter(|_| result["action"] == "accept").unwrap_or_else(|| NOBODY_TO_ANSWER.into());
                return Answer::Text { text };
            }
            if result["action"] != "accept" {
                return Answer::No { say: Some(crate::agents::NOBODY_TO_PUBLISH.into()) };
            }
            return match result["content"]["answer"].as_str() {
                Some("yes") => Answer::Yes,
                Some("always") => Answer::Always,
                _ => Answer::No { say },
            };
        }
        Answer::No { say: None }
    }

    fn mode(&mut self) -> Mode {
        self.mode
    }
}

/// The task as the caller gave it, and the person's own words when it does not hold them: what the caller's
/// summary left out (a pull request's link, without which a review searched the whole project) is still there.
fn with_request(task: &str, request: &str) -> String {
    let request = request.trim();
    if request.is_empty() || task.contains(request) {
        return task.to_string();
    }
    format!("{task}\n\nThe person's request, in their words: {request}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_person_s_words_reach_the_workflow_when_the_task_leaves_them_out() {
        let request = "проревьюй https://github.com/acme/orderdesk/pull/12";
        let task = with_request("Review PR #12: check the pricing change.", request);
        assert!(task.ends_with(request), "{task}");
        assert_eq!(with_request(request, request), request);
        assert_eq!(with_request("Fix it.", " "), "Fix it.");
    }
}
