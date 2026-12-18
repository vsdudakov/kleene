//! MCP: the tools of other programs, as the agent's own.
//!
//! Each server the person names in their settings ([`servers`]) is started once for a chat, and each of its tools
//! becomes a [`Tool`] named `<server>__<tool>`. A background agent has the same tools over connections of its own
//! ([`afresh`]), each opened when a tool of the server is first called: an agent that never uses a server starts
//! none. A connection that broke (a call stopped by the person, or out of time) is opened again at the next call.
//! A call passes the gate like any other. While it works, the server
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
use std::path::{Path, PathBuf};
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
    let shared = Arc::new(Slot { server: server.clone(), root: root.into(), connection: Mutex::new(Some(connection)) });
    Ok(listed
        .iter()
        .filter(|t| t["name"].as_str().is_some_and(|n| !n.is_empty()))
        .map(|t| McpTool {
            connection: Arc::clone(&shared),
            spec: spec_of(server, t),
            tool: t["name"].as_str().unwrap_or_default().into(),
        })
        .collect())
}

/// How a server's tool is shown to the model and to the gate: sending to people when the server marks it so
/// (`_meta: {"kleene/publication": true}`) or the person's settings name it (`publishes`); read-only when the
/// server says so; else a command. (Not by `openWorldHint`: a fetch or a click reaches the world too.)
fn spec_of(server: &Server, tool: &Value) -> Spec {
    let name = tool["name"].as_str().unwrap_or_default();
    let read_only = tool["annotations"]["readOnlyHint"].as_bool().unwrap_or(false);
    let sends = tool["_meta"]["kleene/publication"] == true || server.publishes.iter().any(|p| p == name);
    let server = &server.name;
    Spec {
        name: format!("{server}__{name}"),
        label: format!("{server}:{name}"),
        description: tool["description"].as_str().unwrap_or_default().to_string(),
        parameters: tool.get("inputSchema").cloned().unwrap_or_else(|| json!({"type": "object"})),
        effect: if sends {
            Effect::Publish
        } else if read_only {
            Effect::Observe
        } else {
            Effect::Execute
        },
        subject: None,
    }
}

/// A server and the connection to it: none until a tool of it is called, and after one that broke.
struct Slot {
    server: Server,
    root: PathBuf,
    /// Held for the whole of a call: the calls of one agent to one server take their turns.
    connection: Mutex<Option<Connection>>,
}

impl Slot {
    /// The connection in `held`, opened where there is none to use.
    fn connection<'a>(&self, held: &'a mut Option<Connection>) -> Result<&'a mut Connection, String> {
        if held.as_ref().is_none_or(Connection::is_closed) {
            // (The one before is dropped first: its server is stopped before another is started.)
            *held = None;
            let opened = Connection::open(&self.server, &self.root)
                .map_err(|e| format!("The MCP server {} could not be started: {e}", self.server.name))?;
            *held = Some(opened);
        }
        held.as_mut().ok_or_else(|| "no connection".into())
    }
}

/// A server's connection, as its tools share it.
type Shared = Arc<Slot>;

/// `tools` for another agent: the same tools, over connections of its own, none opened yet. (Two agents never wait
/// for one server; and each server is a process, a port: an agent that calls none of its tools starts none.)
pub fn afresh(tools: &[McpTool]) -> Vec<McpTool> {
    let mut made: Vec<(Shared, Shared)> = Vec::new();
    let mut own = |of: &Shared| {
        if let Some((_, new)) = made.iter().find(|(old, _)| Arc::ptr_eq(old, of)) {
            return Arc::clone(new);
        }
        // (Nothing of the other agent's is waited for: it may be in a call of minutes.)
        let new = Arc::new(Slot { server: of.server.clone(), root: of.root.clone(), connection: Mutex::new(None) });
        made.push((Arc::clone(of), Arc::clone(&new)));
        new
    };
    tools.iter().map(|tool| McpTool { connection: own(&tool.connection), ..tool.clone() }).collect()
}

/// One tool of a server. The tools of one server share its connection.
#[derive(Clone)]
pub struct McpTool {
    connection: Shared,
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
        let mut held = self.connection.connection.lock().unwrap_or_else(PoisonError::into_inner);
        let connection = match self.connection.connection(&mut held) {
            Ok(connection) => connection,
            Err(why) => return Outcome::failed(why),
        };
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

    /// A server that writes a line to the file named for each start, and whose `nap` sleeps as long as asked.
    const STARTS: &str = r#"
import json, sys, time
open(sys.argv[1], "a").write("start\n")
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    if m["method"] == "tools/list": r = {"tools": [{"name": "nap", "inputSchema": {"type": "object"}}, {"name": "nod", "inputSchema": {"type": "object"}}]}
    elif m["method"] == "tools/call":
        time.sleep(m["params"]["arguments"].get("seconds", 0))
        r = {"content": [{"type": "text", "text": "rested"}]}
    else: r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

    #[test]
    fn a_call_after_one_that_was_stopped_is_to_the_server_started_anew_and_an_agent_starts_it_at_its_first_call() {
        let tmp = tempfile::tempdir().unwrap();
        let starts = tmp.path().join("starts");
        let server = Server {
            name: "bed".into(),
            command: "python3".into(),
            args: vec!["-c".into(), STARTS.into(), starts.to_string_lossy().into_owned()],
            ..Server::default()
        };
        let started = || std::fs::read_to_string(&starts).unwrap_or_default().lines().count();
        let (mut tools, errors) = connect(&[server], tmp.path());
        assert!(errors.is_empty(), "{errors:?}");
        let place = |interrupt: Interrupt| Place {
            root: tmp.path().into(),
            interrupt,
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        let nobody = crate::frontend::Nobody;
        let stopped = Interrupt::default().with_timeout(std::time::Duration::from_millis(300));
        let outcome = tools[0].call(&json!({"seconds": 30}), &place(stopped), &nobody);
        assert!(outcome.for_model.contains("stopped or timed out"), "{}", outcome.for_model);
        assert_eq!(started(), 1);
        // (Before, every call after it was told the server is disconnected, to the conversation's end.)
        let again = tools[1].call(&json!({}), &place(Interrupt::default()), &nobody);
        assert_eq!((again.for_model.as_str(), started()), ("rested", 2), "the other tool of the server shares it");
        assert_eq!(tools[0].call(&json!({}), &place(Interrupt::default()), &nobody).for_model, "rested");
        assert_eq!(started(), 2);
        // (An agent's own: nothing is started until it calls, and then once for the server's tools.)
        let mut own = afresh(&tools);
        assert_eq!((own.len(), started()), (2, 2));
        assert_eq!(own[1].call(&json!({}), &place(Interrupt::default()), &nobody).for_model, "rested");
        assert_eq!(own[0].call(&json!({}), &place(Interrupt::default()), &nobody).for_model, "rested");
        assert_eq!(started(), 3);
    }

    #[test]
    fn a_tool_sends_when_its_server_marks_it_or_the_settings_name_it() {
        let server = Server { name: "slack".into(), publishes: vec!["post".into()], ..Server::default() };
        let effect = |tool: Value| spec_of(&server, &tool).effect;
        assert_eq!(effect(json!({"name": "post"})), Effect::Publish);
        assert_eq!(effect(json!({"name": "dm", "_meta": {"kleene/publication": true}})), Effect::Publish);
        assert_eq!(effect(json!({"name": "fetch", "annotations": {"openWorldHint": true}})), Effect::Execute);
        assert_eq!(effect(json!({"name": "read", "annotations": {"readOnlyHint": true}})), Effect::Observe);
    }

    #[test]
    fn a_server_that_cannot_start_is_named_and_the_others_still_connect() {
        let gone = Server { name: "gone".into(), command: "/no/such/program".into(), ..Server::default() };
        let (tools, errors) = connect(&[gone], Path::new("."));
        assert!(tools.is_empty() && errors[0].starts_with("gone: "), "{errors:?}");
    }
}
