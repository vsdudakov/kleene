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
use crate::process::{Ended, Output};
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
    // (Each server is started on a thread of its own: the wait is the slowest server's, not the sum. The order of
    // the tools is the servers' order.)
    let found: Vec<_> = std::thread::scope(|scope| {
        let started: Vec<_> = servers.iter().map(|server| scope.spawn(move || tools_of(server, root))).collect();
        started.into_iter().map(|thread| thread.join().unwrap_or_else(|_| Err("its thread panicked".into()))).collect()
    });
    for (server, found) in servers.iter().zip(found) {
        match found {
            Ok(found) => tools.extend(found),
            Err(e) => errors.push(format!("{}: {e}", server.name)),
        }
    }
    (tools, errors)
}

fn tools_of(server: &Server, root: &Path) -> Result<Vec<McpTool>, String> {
    let mut connection = Connection::open(server, root)?;
    let listing = crate::Interrupt::default().with_timeout(connection::STARTING);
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
        let Some(background) = &place.background else {
            return call_on(&self.connection, &params, &place.interrupt, frontend, &Mutex::default());
        };
        // (On a thread of its own, so that it can go on in the background: sent there by the person, or making way
        // for their message. A bake or a render takes minutes.)
        let (shown, stop, waiting) = (background.shown(), crate::Interrupt::default(), background.wait());
        let asks = Arc::new(Mutex::new(false));
        let (done, outcome) = std::sync::mpsc::channel();
        let (slot, on, stopped, asking) =
            (Arc::clone(&self.connection), Arc::clone(&shown), stop.clone(), Arc::clone(&asks));
        std::thread::spawn(move || {
            let _ = done.send(call_on(&slot, &params, &stopped, on.as_ref(), &asking));
        });
        let broke = || Outcome::failed("The MCP call broke off: kleene failed while it waited.");
        loop {
            match outcome.recv_timeout(crate::interrupt::POLL) {
                Ok(outcome) => return outcome,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return broke(),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
            if place.interrupt.is_raised() {
                // (It ends at once, as stopped; or, while it waits for another call to the server, never begins.)
                stop.raise();
                return Outcome::failed(format!(
                    "Stopped: the effect of {} is unknown, check before trying again.",
                    self.spec.label
                ));
            }
            // (Not while its server's question waits for the person: asked under this agent's number, it would stay
            // there, and the call could not be stopped under its own. Their answer lets it go. Under the lock the
            // question is asked with: one asked after this is asked under the new number.)
            let asked = asks.lock().unwrap_or_else(PoisonError::into_inner);
            if waiting.sent() && !*asked {
                let title = self.spec.title(args);
                let id = background.take_in(&title, stop, &shown, waiting.for_message());
                drop(asked);
                background.end_on_thread(id, &title, shown, move || {
                    let outcome = outcome.recv().unwrap_or_else(|_| broke());
                    let ended = if outcome.ok { Ended::Exited(0) } else { Ended::Exited(1) };
                    Output { ended, text: outcome.for_model }
                });
                let why = waiting.told("call", "until its server's time limit", id);
                return Outcome::done(why, View::Summary(format!("Runs on in the background as {id} — ↓ to see it")));
            }
        }
    }

    fn waits(&self, _: &Value) -> bool {
        true
    }
}

/// A call to the server in `slot`, its `params` given, stopped by `stop`: what came of it. What the server sends
/// meanwhile goes to `frontend`; `asking` is true while its question waits for the person.
fn call_on(
    slot: &Slot,
    params: &Value,
    stop: &crate::Interrupt,
    frontend: &dyn Frontend,
    asking: &Mutex<bool>,
) -> Outcome {
    // (Another call of the agent's may hold the server, sent to the background: this one is stopped meanwhile too,
    // and then not sent at all.)
    let mut held = loop {
        match slot.connection.try_lock() {
            Ok(held) => break held,
            Err(std::sync::TryLockError::Poisoned(held)) => break held.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) if stop.is_raised() => {
                return Outcome::failed("Stopped before it was sent: it did nothing.");
            }
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(crate::interrupt::POLL),
        }
    };
    if stop.is_raised() {
        return Outcome::failed("Stopped before it was sent: it did nothing.");
    }
    let connection = match slot.connection(&mut held) {
        Ok(connection) => connection,
        Err(why) => return Outcome::failed(why),
    };
    let mut person = Person { frontend, server: connection.name.clone(), asking };
    match connection.request("tools/call", params, stop, &mut person) {
        Ok(result) => outcome_of(&result),
        Err(e) => Outcome::failed(e),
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
    /// True while a question waits for the person's answer.
    asking: &'a Mutex<bool>,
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
        *self.asking.lock().unwrap_or_else(PoisonError::into_inner) = true;
        let answer = self.frontend.ask(question);
        *self.asking.lock().unwrap_or_else(PoisonError::into_inner) = false;
        Ok(match answer {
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
    fn a_call_makes_way_for_the_person_s_message_runs_on_in_the_background_and_its_server_ends_with_its_group() {
        let tmp = tempfile::tempdir().unwrap();
        let starts = tmp.path().join("starts");
        // (The server starts a program of its own, as `npx` does: it is stopped with the server.)
        let child = tmp.path().join("child");
        let script = format!(
            "import subprocess\nopen('{}', 'w').write(str(subprocess.Popen(['sleep', '600'], stdin=subprocess.DEVNULL, \
             stdout=subprocess.DEVNULL).pid))\n{STARTS}",
            child.display()
        );
        let server = Server {
            name: "bed".into(),
            command: "python3".into(),
            args: vec!["-c".into(), script, starts.to_string_lossy().into_owned()],
            ..Server::default()
        };
        let (mut tools, errors) = connect(&[server], tmp.path());
        assert!(errors.is_empty(), "{errors:?}");
        let agents =
            crate::agents::tests::agents_with(Arc::new(crate::agents::tests::Echo), Arc::new(crate::frontend::Nobody));
        let background = crate::background::Background::new(agents.clone(), 0);
        let place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: Some(background.clone()),
        };
        let typed = std::thread::spawn(move || {
            while !background.message() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        });
        let started = std::time::Instant::now();
        let outcome = tools[0].call(&json!({"seconds": 1}), &place, &crate::frontend::Nobody);
        typed.join().unwrap();
        assert!(started.elapsed() < std::time::Duration::from_millis(900), "it did not wait for the call");
        assert!(outcome.for_model.contains("their message comes first") && outcome.for_model.contains("number 1"));
        let result = agents.result(1, true, std::time::Duration::from_secs(10), &|| false).unwrap().unwrap();
        assert!(result.answer.starts_with("rested"), "{}", result.answer);
        // (Its server's group goes with the server: nothing it started is left behind.)
        let pid = std::fs::read_to_string(&child).unwrap();
        let alive = || std::process::Command::new("kill").args(["-0", pid.trim()]).status().unwrap().success();
        assert!(alive());
        drop(tools);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while alive() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!alive(), "the program the server started is stopped with it");
    }

    /// A person who answers yes once the test lets them, telling it when they are asked.
    struct Slow(Mutex<std::sync::mpsc::Sender<()>>, Mutex<std::sync::mpsc::Receiver<()>>);
    impl Frontend for Slow {
        fn emit(&self, _: Event) {}
        fn ask(&self, _: Question) -> Answer {
            self.0.lock().unwrap().send(()).unwrap();
            self.1.lock().unwrap().recv().unwrap();
            Answer::Yes
        }
        fn mode(&self) -> Mode {
            Mode::Auto
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn a_call_whose_server_asks_the_person_goes_to_the_background_only_once_they_answered() {
        let tmp = tempfile::tempdir().unwrap();
        let server = Server {
            name: "tracker".into(),
            command: "python3".into(),
            args: vec!["-c".into(), STUB.into()],
            ..Server::default()
        };
        let (mut tools, errors) = connect(&[server], tmp.path());
        assert!(errors.is_empty(), "{errors:?}");
        let ((asked, on_ask), (answer, answered)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
        let person: Arc<dyn Frontend> = Arc::new(Slow(Mutex::new(asked), Mutex::new(answered)));
        let agents = crate::agents::tests::agents_with(Arc::new(crate::agents::tests::Echo), Arc::clone(&person));
        let background = crate::background::Background::new(agents.clone(), 0);
        let place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: Some(background.clone()),
        };
        let pressed = std::thread::spawn(move || {
            on_ask.recv().unwrap();
            assert!(background.send(false), "the call waits");
            // (Ctrl+B while the question waits: nothing goes to the background until the person answers.)
            std::thread::sleep(std::time::Duration::from_millis(300));
            assert!(agents.list().is_empty(), "it went while its question waited");
            answer.send(()).unwrap();
            agents
        });
        let outcome = tools[0].call(&json!({"key": "PROJ-1"}), &place, person.as_ref());
        let agents = pressed.join().unwrap();
        // (Answered, it goes, or has ended already: either way what came of it is the answer's.)
        let ended = if outcome.for_model.contains("as number 1") {
            agents.result(1, true, std::time::Duration::from_secs(10), &|| false).unwrap().unwrap().answer
        } else {
            outcome.for_model
        };
        assert!(ended.starts_with("Ticket PROJ-1 (yes, auto)"), "{ended}");
    }

    /// A person who takes this long to say yes.
    struct Thinks(std::time::Duration);
    impl Frontend for Thinks {
        fn emit(&self, _: Event) {}
        fn ask(&self, _: Question) -> Answer {
            std::thread::sleep(self.0);
            Answer::Yes
        }
        fn mode(&self) -> Mode {
            Mode::Auto
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn the_time_the_person_takes_to_answer_a_server_s_question_is_not_the_call_s() {
        let tmp = tempfile::tempdir().unwrap();
        let server = Server {
            name: "tracker".into(),
            command: "python3".into(),
            args: vec!["-c".into(), STUB.into()],
            timeout: Some(2),
            ..Server::default()
        };
        let (mut tools, errors) = connect(&[server], tmp.path());
        assert!(errors.is_empty(), "{errors:?}");
        let place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        // (Before, the call was ended as out of time, and its server stopped, the moment the person answered.)
        let person = Thinks(std::time::Duration::from_millis(2500));
        let outcome = tools[0].call(&json!({"key": "PROJ-1"}), &place, &person);
        assert_eq!(outcome.for_model, "Ticket PROJ-1 (yes, auto)");
    }

    #[test]
    fn a_call_stopped_while_another_holds_its_server_ends_at_once_and_sends_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let server = Server {
            name: "tracker".into(),
            command: "python3".into(),
            args: vec!["-c".into(), STUB.into()],
            ..Server::default()
        };
        let (tools, errors) = connect(&[server], tmp.path());
        assert!(errors.is_empty(), "{errors:?}");
        let held = tools[0].connection.connection.lock().unwrap();
        let stop = Interrupt::default();
        let (slot, stopped) = (Arc::clone(&tools[0].connection), stop.clone());
        let call = std::thread::spawn(move || {
            call_on(&slot, &json!({}), &stopped, &crate::frontend::Nobody, &Mutex::default()).for_model
        });
        std::thread::sleep(std::time::Duration::from_millis(200));
        stop.raise();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !call.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(call.is_finished(), "it ends while the other still holds the server");
        assert_eq!(call.join().unwrap(), "Stopped before it was sent: it did nothing.");
        drop(held);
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
    fn servers_start_together_and_tools_keep_configuration_order() {
        let tmp = tempfile::tempdir().unwrap();
        let server = |name: &str, setup: &str| Server {
            name: name.into(),
            command: "python3".into(),
            args: vec!["-c".into(), format!("import os, sys, time\n{setup}\n{STUB}")],
            ..Server::default()
        };
        let first = server(
            "first",
            r#"
deadline = time.monotonic() + 5
while not os.path.exists("ready"):
    if time.monotonic() >= deadline: sys.exit(1)
    time.sleep(0.01)"#,
        );
        let second = server("second", "open('ready', 'w').close()");
        let (tools, errors) = connect(&[first, second], tmp.path());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            tools.iter().map(|t| t.spec().name.clone()).collect::<Vec<_>>(),
            ["first__ticket", "second__ticket"]
        );
    }

    #[test]
    fn a_server_that_cannot_start_is_named_and_the_others_still_connect() {
        let gone = Server { name: "gone".into(), command: "/no/such/program".into(), ..Server::default() };
        let (tools, errors) = connect(&[gone], Path::new("."));
        assert!(tools.is_empty() && errors[0].starts_with("gone: "), "{errors:?}");
    }
}
