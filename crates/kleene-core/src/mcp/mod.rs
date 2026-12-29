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
use std::path::Path;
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

/// Starts a server and lists its tools, page after page, all on one connection.
///
/// # Errors
///
/// When the server cannot be started, or does not list its tools in time.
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
    let shared = Arc::new(Slot { server: server.clone(), connection: Mutex::new(Some(connection)) });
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
    /// Held for the whole of a call: the calls of one agent to one server take their turns.
    connection: Mutex<Option<Connection>>,
}

impl Slot {
    /// The connection in `held`, opened where there is none to use, with its server started in `root`: the folder
    /// of the agent that calls, which for a background agent is its own worktree, not the project's.
    fn connection<'a>(&self, held: &'a mut Option<Connection>, root: &Path) -> Result<&'a mut Connection, String> {
        if held.as_mut().is_none_or(Connection::is_closed) {
            // (The one before is dropped first: its server is stopped before another is started.)
            *held = None;
            let opened = Connection::open(&self.server, root)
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
        let new = Arc::new(Slot { server: of.server.clone(), connection: Mutex::new(None) });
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
            return call_on(&self.connection, &place.root, &params, &place.interrupt, frontend, &Mutex::default());
        };
        // (On a thread of its own, so that it can go on in the background: sent there by the person, or making way
        // for their message. A bake or a render takes minutes.)
        let (shown, stop, waiting) = (background.shown(), crate::Interrupt::default(), background.wait());
        let asks = Arc::new(Mutex::new(false));
        let (done, outcome) = std::sync::mpsc::channel();
        let (slot, on, stopped, asking) =
            (Arc::clone(&self.connection), Arc::clone(&shown), stop.clone(), Arc::clone(&asks));
        let root = place.root.clone();
        std::thread::spawn(move || {
            let _ = done.send(call_on(&slot, &root, &params, &stopped, on.as_ref(), &asking));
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
    root: &Path,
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
    let connection = match slot.connection(&mut held, root) {
        Ok(connection) => connection,
        Err(why) => return Outcome::failed(why),
    };
    // (Stopped while its server started: the call is not sent after all.)
    if stop.is_raised() {
        return Outcome::failed("Stopped before it was sent: it did nothing.");
    }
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
mod tests;
