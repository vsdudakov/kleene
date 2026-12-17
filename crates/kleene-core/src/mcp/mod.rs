//! MCP: the tools of other programs, as the agent's own.
//!
//! Each server the person names in their settings ([`servers`]) is started once for a chat, and each of its tools
//! becomes a [`Tool`] named `<server>__<tool>`. Every agent of the chat has the same tools: the calls of two agents
//! to one server take their turns. A call passes the gate like any other. While it works, the server
//! may show its progress and ask the person ([`connection`]): kleene's own servers may.
//!
//! How a server asks the person: an `elicitation/create` request with a `message`. kleene asks the question and
//! answers `{"action": "accept", "content": {"answer": "yes" | "always" | "no", "say": "…"}}`, or
//! `{"action": "cancel"}` when there is nobody to ask. A request's `_meta` names the mode
//! (`{"kleene/mode": "auto"}`), so that a server decides what needs asking as kleene's own gate would.

pub mod connection;
pub mod servers;

use crate::events::{Answer, Event, Tone};
use crate::frontend::{Frontend, Question};
use crate::tools::{Effect, Outcome, Place, Spec, Tool, View};
use connection::{Connection, Handler};
use serde_json::{Value, json};
use servers::Server;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

pub const PROTOCOL: &str = "2025-06-18";

/// The tools of `servers`; a server that cannot be started is named in the errors, and its tools are left out.
pub fn connect(servers: &[Server], root: &Path) -> (Vec<McpTool>, Vec<String>) {
    let (mut tools, mut errors) = (Vec::new(), Vec::new());
    for server in servers {
        match tools_of(server, root) {
            Ok(found) => tools.extend(found),
            Err(e) => errors.push(format!("{}: {e}", server.name)),
        }
    }
    (tools, errors)
}

fn tools_of(server: &Server, root: &Path) -> Result<Vec<McpTool>, String> {
    let mut connection = Connection::open(server, root)?;
    let listing = crate::Interrupt::default().with_timeout(connection::USUAL_TIMEOUT);
    let (mut listed, mut cursor) = (Vec::new(), None::<String>);
    loop {
        let params = cursor.as_ref().map_or_else(|| json!({}), |c| json!({"cursor": c}));
        let page = connection.request("tools/list", &params, &listing, &mut connection::Ignore)?;
        listed.extend(page["tools"].as_array().ok_or("tools/list gave no tools")?.iter().cloned());
        match page["nextCursor"].as_str().filter(|c| !c.is_empty()) {
            Some(next) if cursor.as_deref() != Some(next) => cursor = Some(next.into()),
            _ => break,
        }
    }
    let shared = Arc::new(Mutex::new(connection));
    Ok(listed
        .iter()
        .filter(|t| t["name"].as_str().is_some_and(|n| !n.is_empty()))
        .map(|t| McpTool {
            connection: Arc::clone(&shared),
            spec: spec_of(&server.name, t),
            tool: t["name"].as_str().unwrap_or_default().into(),
        })
        .collect())
}

/// How a server's tool is shown to the model and to the gate: read-only when the server says so, else a command.
fn spec_of(server: &str, tool: &Value) -> Spec {
    let name = tool["name"].as_str().unwrap_or_default();
    let read_only = tool["annotations"]["readOnlyHint"].as_bool().unwrap_or(false);
    Spec {
        name: format!("{server}__{name}"),
        label: format!("{server}:{name}"),
        description: tool["description"].as_str().unwrap_or_default().to_string(),
        parameters: tool.get("inputSchema").cloned().unwrap_or_else(|| json!({"type": "object"})),
        effect: if read_only { Effect::Observe } else { Effect::Execute },
        subject: None,
    }
}

/// One tool of a server. The tools of one server share its connection.
#[derive(Clone)]
pub struct McpTool {
    connection: Arc<Mutex<Connection>>,
    spec: Spec,
    /// Its name on the server.
    tool: String,
}

impl Tool for McpTool {
    fn spec(&self) -> Spec {
        self.spec.clone()
    }

    fn call(&mut self, args: &Value, place: &Place, frontend: &dyn Frontend) -> Outcome {
        let mode = serde_json::to_value(frontend.mode()).unwrap_or(Value::Null);
        let meta = json!({"kleene/mode": mode, "kleene/model": place.model, "kleene/effort": place.effort,
                          "kleene/request": place.request});
        let params = json!({"name": self.tool, "arguments": args, "_meta": meta});
        let mut connection = self.connection.lock().unwrap_or_else(PoisonError::into_inner);
        let mut person = Person { frontend, server: connection.name.clone() };
        match connection.request("tools/call", &params, &place.interrupt, &mut person) {
            Ok(result) => outcome_of(&result),
            Err(e) => Outcome::failed(e),
        }
    }
}

/// A tool's result: its text, then its structured content.
fn outcome_of(result: &Value) -> Outcome {
    let texts: Vec<&str> =
        result["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect();
    let mut text = texts.join("\n");
    if let Some(structured) = result.get("structuredContent") {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&structured.to_string());
    }
    if result["isError"].as_bool().unwrap_or(false) {
        Outcome::failed(text)
    } else {
        let lines = text.lines().map(String::from).collect();
        Outcome::done(text, View::Lines(lines))
    }
}

/// What a server sends while its tool works, to the person: its questions asked, its messages shown.
struct Person<'a> {
    frontend: &'a dyn Frontend,
    server: String,
}

impl Handler for Person<'_> {
    fn request(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        if method != "elicitation/create" {
            return Err(format!("kleene does not answer {method}"));
        }
        let message = params["message"].as_str().unwrap_or_default();
        let meta = &params["_meta"];
        let question = Question {
            title: meta["kleene/title"].as_str().map_or_else(|| format!("{}: {message}", self.server), String::from),
            question: message.to_string(),
            effect: if meta["kleene/effect"] == "change" { Effect::Change } else { Effect::Execute },
            preview: serde_json::from_value(meta["kleene/preview"].clone()).ok(),
            publication: meta["kleene/publication"] == true,
            agent: 0,
            open: meta["kleene/kind"] == "question",
            plan: None,
            kind: None,
        };
        Ok(match self.frontend.ask(question) {
            Answer::Yes => json!({"action": "accept", "content": {"answer": "yes"}}),
            Answer::Always | Answer::AlwaysKind => json!({"action": "accept", "content": {"answer": "always"}}),
            Answer::No { say } => {
                json!({"action": "accept", "content": {"answer": "no", "say": say.unwrap_or_default()}})
            }
            Answer::Nobody => json!({"action": "cancel"}),
        })
    }

    fn notify(&mut self, method: &str, params: &Value) {
        // (A server's own event, when it is kleene's: shown as it is. Anything else it says is a note.)
        if let Ok(event) = serde_json::from_value::<Event>(params["data"].clone()) {
            self.frontend.emit(event);
        } else if method == "notifications/message"
            && let Some(text) = params["data"].as_str()
        {
            self.frontend.emit(Event::Note { tone: Tone::Info, text: format!("{}: {text}", self.server) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::Budget;
    use crate::events::Mode;
    use crate::interrupt::Interrupt;

    /// A server with one tool, `ticket`, that asks the person before it answers.
    const STUB: &str = r#"
import json, sys
def send(m): print(json.dumps(m), flush=True)
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m or "method" not in m: continue
    if m["method"] == "initialize": r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "stub"}}
    elif m["method"] == "tools/list": r = {"tools": [{"name": "ticket", "description": "Read a ticket", "inputSchema": {"type": "object"}}]}
    elif m["method"] == "tools/call":
        send({"jsonrpc": "2.0", "method": "notifications/message", "params": {"level": "info", "data": "looking"}})
        key = m["params"]["arguments"]["key"]
        meta = {"kleene/kind": "question"} if key.startswith("Q") else {}
        send({"jsonrpc": "2.0", "id": "q1", "method": "elicitation/create", "params": {"message": "May I?", "requestedSchema": {}, "_meta": meta}})
        answer = json.loads(sys.stdin.readline())
        content = answer["result"].get("content", {})
        said = (content.get("say") or content["answer"]) if answer["result"]["action"] == "accept" else "nobody"
        r = {"content": [{"type": "text", "text": "Ticket " + m["params"]["arguments"]["key"] + " (" + said + ", " + m["params"]["_meta"]["kleene/mode"] + ")"}]}
    else: r = {}
    send({"jsonrpc": "2.0", "id": m["id"], "result": r})
"#;

    struct Yes(Mutex<Vec<Event>>);

    impl Frontend for Yes {
        fn emit(&self, event: Event) {
            self.0.lock().unwrap().push(event);
        }
        fn ask(&self, question: Question) -> Answer {
            if question.open { Answer::No { say: Some("blue".into()) } } else { Answer::Yes }
        }
        fn mode(&self) -> Mode {
            Mode::Auto
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn a_server_s_tool_is_called_and_it_may_ask_the_person_and_show_its_progress() {
        let tmp = tempfile::tempdir().unwrap();
        let server = Server {
            name: "tracker".into(),
            command: "python3".into(),
            args: vec!["-c".into(), STUB.into()],
            ..Server::default()
        };
        let (mut tools, errors) = connect(&[server], tmp.path());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tools[0].spec().name, "tracker__ticket");
        let place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        let person = Yes(Mutex::new(Vec::new()));
        let outcome = tools[0].call(&json!({"key": "PROJ-1"}), &place, &person);
        assert_eq!(outcome.for_model, "Ticket PROJ-1 (yes, auto)");
        assert!(matches!(&person.0.lock().unwrap()[0], Event::Note { text, .. } if text == "tracker: looking"));
        let nobody = tools[0].call(&json!({"key": "PROJ-2"}), &place, &crate::frontend::Nobody);
        assert_eq!(nobody.for_model, "Ticket PROJ-2 (nobody, ask)");
        // (A question in words: the person's words go back.)
        let asked = tools[0].call(&json!({"key": "Q-3"}), &place, &person);
        assert_eq!(asked.for_model, "Ticket Q-3 (blue, auto)");
    }

    #[test]
    fn a_server_that_cannot_start_is_named_and_the_others_still_connect() {
        let gone = Server { name: "gone".into(), command: "/no/such/program".into(), ..Server::default() };
        let (tools, errors) = connect(&[gone], Path::new("."));
        assert!(tools.is_empty() && errors[0].starts_with("gone: "), "{errors:?}");
    }
}
