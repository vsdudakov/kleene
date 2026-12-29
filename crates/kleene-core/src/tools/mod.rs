//! What the agent can do.
//!
//! A tool is an object with the [`Tool`] interface: it describes itself ([`Spec`]) and runs a call ([`Tool::call`]).
//! The [`Toolbox`] holds the tools of one agent. For each call the model makes it finds the tool, asks the
//! [`Gate`] whether it may run, runs it, and cuts its output to the budget.
//!
//! The tools of the core: `read`, `edit`, `write` ([`files`]), `glob`, `grep` ([`search`]), `shell` ([`shell`]),
//! `fetch` and `web_search` ([`web`]) and `todo` ([`todo`]). The tools of MCP servers and of the agents come from their own modules,
//! through the same interface.
//!
//! A server's tools (`<server>__<tool>`) are offered to the model only once it loads them with [`LOAD`], naming the
//! server: until then a request carries one line for each server, not every schema of every server.

pub mod conflict;
pub mod edit;
pub mod files;
pub mod memory;
pub mod plan;
pub mod search;
pub mod shell;
pub mod todo;
pub mod web;

use crate::background::Background;
use crate::budget::Budget;
use crate::frontend::Frontend;
use crate::interrupt::Interrupt;
use crate::model::Effort;
use crate::touched::Touched;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// What a call does to the world: what decides whether the gate asks first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Only reads (a file, a search): never asks.
    Observe,
    /// Changes files.
    Change,
    /// Runs a command, or reaches outside the machine.
    Execute,
    /// Sends something to people outside the machine (an MCP tool that posts a message, a comment, an email): as a
    /// push, no mode allows it, only the person's rule or their yes.
    Publish,
}

/// How a tool describes itself: to the model (name, description, parameters) and to a person (label, subject).
#[derive(Clone, Debug)]
pub struct Spec {
    pub name: String,
    /// How a person reads it: `Read`, `Update`, `Shell`.
    pub label: String,
    pub description: String,
    /// The JSON schema of its arguments.
    pub parameters: Value,
    pub effect: Effect,
    /// The argument shown after the label: `Read(src/main.rs)`.
    pub subject: Option<String>,
}

impl Spec {
    /// `Label(subject)`, the line a person sees for one call. A command is shown whole, its line breaks as `\n`.
    pub fn title(&self, args: &Value) -> String {
        let subject = self.subject.as_deref().and_then(|key| args.get(key)).and_then(Value::as_str);
        match subject.map(|s| s.trim_end().lines().collect::<Vec<_>>().join("\\n")) {
            Some(s) if !s.is_empty() => format!("{}({s})", self.label),
            _ => self.label.clone(),
        }
    }

    /// Its entry in a request's `tools`.
    pub fn schema(&self) -> Value {
        json!({"type": "function", "function": {
            "name": self.name, "description": self.description, "parameters": self.parameters}})
    }
}

/// What one call came to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub ok: bool,
    /// Refused before it ran: by the gate, or for naming no tool.
    #[serde(default)]
    pub refused: bool,
    /// What the model is told.
    pub for_model: String,
    /// What a person is shown.
    pub view: View,
}

impl Outcome {
    /// A call that did its work: `for_model` is what the model reads, `view` what the person sees.
    pub fn done(for_model: impl Into<String>, view: View) -> Outcome {
        Outcome { ok: true, refused: false, for_model: for_model.into(), view }
    }

    /// A call that failed: the model and the person read the same message.
    pub fn failed(message: impl Into<String>) -> Outcome {
        let message = message.into();
        Outcome { ok: false, refused: false, view: View::Summary(message.clone()), for_model: message }
    }

    /// A call that was not allowed to run.
    pub fn refused(message: impl Into<String>) -> Outcome {
        Outcome { refused: true, ..Outcome::failed(message) }
    }
}

/// What a person is shown of a call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum View {
    /// One line: `Read 42 lines`.
    Summary(String),
    /// Output a person may glance at.
    Lines(Vec<String>),
    /// One replacement in a file.
    Diff(Diff),
    /// The agent's task list: each item and whether it is done.
    /// The items, each with whether it is done, and how far the one at work is, in percent, as the model says.
    Checklist(Vec<(String, bool)>, Option<u8>),
}

/// One replacement in a file, for showing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diff {
    pub path: String,
    /// The 1-based line where `removed` started.
    pub first_line: usize,
    pub removed: Vec<String>,
    pub added: Vec<String>,
}

/// Where a call runs: the same for every tool of one agent.
#[derive(Clone, Debug)]
pub struct Place {
    /// The project's folder: relative paths are read from here, and commands run here.
    pub root: PathBuf,
    /// Raised to stop a call that takes long.
    pub interrupt: Interrupt,
    /// How much of a result the model is shown.
    pub budget: Budget,
    /// The model and the effort of the agent that calls: what a tool that asks a model itself uses,
    /// unless the person's settings name others for it.
    pub model: String,
    pub effort: Effort,
    /// The person's own words this turn answers (a background agent's: its task): what a server's tool is also given,
    /// for what the caller's summary of it may leave out (a pull request's link).
    pub request: String,
    /// Where what a call waits on goes when the person sends it to the background; none but for the main agent's.
    pub background: Option<Background>,
}

/// A tool. Each one is an object of its own; it may keep state between calls (`&mut self`).
pub trait Tool: Send {
    /// What the model is told of the tool, and what the gate asks about it.
    fn spec(&self) -> Spec;
    /// Runs one call in `place`: the gate has let it through.
    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome;
    /// Whether what the call waits on can go on in the background.
    fn waits(&self, _args: &Value) -> bool {
        false
    }
    /// Another of it, for a call that runs beside this one's: only a tool that reads and keeps nothing has one.
    fn fork(&self) -> Option<Box<dyn Tool>> {
        None
    }
}

/// Whether a call may run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admission {
    Allow,
    Refuse(String),
}

/// What decides whether a call may run ([`crate::gate`]).
pub trait Gate {
    /// Whether the call may run: asked once for each call, before it.
    fn admit(&mut self, spec: &Spec, title: &str, args: &Value) -> Admission;
}

/// The tool that offers a server's tools to the model.
pub const LOAD: &str = "load_tools";

/// The server a tool comes from: `art` of `art__guide`; none for the core's own tools.
fn server_of(name: &str) -> Option<&str> {
    name.split_once("__").map(|(server, _)| server).filter(|s| !s.is_empty())
}

/// The tools of one agent.
pub struct Toolbox {
    tools: Vec<Box<dyn Tool>>,
    /// The servers whose tools the model is offered: those it loaded, or called a tool of.
    loaded: BTreeSet<String>,
    /// The files the tools change, as they were before: what `/rewind` puts back.
    pub touched: Touched,
    /// The turn began in plan mode: [`plan::PresentPlan`] is offered.
    pub planning: bool,
}

impl Toolbox {
    /// A toolbox of `tools`, nothing loaded or touched yet.
    pub fn new(tools: Vec<Box<dyn Tool>>) -> Toolbox {
        Toolbox { tools, loaded: BTreeSet::new(), touched: Touched::default(), planning: false }
    }

    /// The servers the conversation already worked with (a conversation taken up again): loaded.
    pub fn recall(&mut self, messages: &[Value]) {
        let called = messages.iter().flat_map(|m| m["tool_calls"].as_array().into_iter().flatten());
        for call in called {
            let name = call["function"]["name"].as_str().unwrap_or_default();
            if name == LOAD {
                let args = call["function"]["arguments"].as_str().unwrap_or_default();
                let args: Value = serde_json::from_str(args).unwrap_or_default();
                self.loaded.insert(text(&args, "server").to_string());
            } else if let Some(server) = server_of(name) {
                self.loaded.insert(server.to_string());
            }
        }
    }

    /// Each server not loaded yet, with the names of its tools.
    fn unloaded(&self) -> BTreeMap<String, Vec<String>> {
        let mut servers: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for spec in self.specs() {
            if let Some((server, tool)) = spec.name.split_once("__")
                && !self.loaded.contains(server)
            {
                servers.entry(server.to_string()).or_default().push(tool.to_string());
            }
        }
        servers
    }

    /// The spec of [`LOAD`], naming the servers not loaded yet; none when there is none.
    fn load_spec(&self) -> Option<Spec> {
        let servers = self.unloaded();
        if servers.is_empty() {
            return None;
        }
        let names = servers.keys().map(String::as_str).collect::<Vec<_>>();
        let listed: Vec<String> =
            servers.iter().map(|(server, tools)| format!("`{server}`: {}", tools.join(", "))).collect();
        Some(Spec {
            name: LOAD.into(),
            label: "Load tools".into(),
            description: format!(
                "Offer you the tools of a server, as `<server>__<tool>`, from your next step on. Servers: {}.",
                listed.join("; ")
            ),
            parameters: object(json!({"server": {"type": "string", "enum": names}}), &["server"]),
            effect: Effect::Observe,
            subject: Some("server".into()),
        })
    }

    /// Keeps only the tools `keep` names.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.tools.retain(|t| keep(&t.spec().name));
    }

    /// Adds a tool, after those there are.
    pub fn add(&mut self, tool: Box<dyn Tool>) {
        self.tools.push(tool);
    }

    /// Whether a tool of this name is there.
    pub fn has(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// What each tool says of itself, in the toolbox's order.
    pub fn specs(&self) -> Vec<Spec> {
        self.tools.iter().map(|t| t.spec()).collect()
    }

    /// The `tools` of a request: the schema of each tool offered, and [`LOAD`] while a server is not loaded.
    pub fn schemas(&self) -> Value {
        let offered = self.specs().into_iter().filter(|s| {
            server_of(&s.name).is_none_or(|s| self.loaded.contains(s)) && (self.planning || s.name != plan::NAME)
        });
        Value::Array(offered.chain(self.load_spec()).map(|s| s.schema()).collect())
    }

    /// The title a person sees for a call, before it runs.
    pub fn title(&self, name: &str, args: &Value) -> String {
        if name == LOAD {
            return self.load_spec().map_or_else(|| name.to_string(), |s| s.title(args));
        }
        self.find(name).map_or_else(|| name.to_string(), |i| self.tools[i].spec().title(args))
    }

    /// [`LOAD`]: the server's tools offered from the next step.
    fn load(&mut self, args: &Value) -> Outcome {
        let server = text(args, "server");
        let tools: Vec<String> =
            self.specs().into_iter().filter(|s| server_of(&s.name) == Some(server)).map(|s| s.name).collect();
        if tools.is_empty() {
            let servers: BTreeSet<String> =
                self.specs().iter().filter_map(|s| server_of(&s.name).map(String::from)).collect();
            let names = servers.into_iter().collect::<Vec<_>>().join(", ");
            return Outcome::failed(format!("No server `{server}`. Servers: {names}."));
        }
        self.loaded.insert(server.to_string());
        let said = format!("Offered from your next step: {}.", tools.join(", "));
        Outcome::done(said.clone(), View::Summary(said))
    }

    /// Runs one call: the gate first, then the tool; its output cut to the budget.
    pub fn call(
        &mut self,
        name: &str,
        args: &Value,
        gate: &mut dyn Gate,
        place: &Place,
        frontend: &dyn Frontend,
    ) -> Outcome {
        if let Some(spec) = self.load_spec().filter(|_| name == LOAD) {
            if let Admission::Refuse(why) = gate.admit(&spec, &spec.title(args), args) {
                return Outcome::refused(why);
            }
            return self.load(args);
        }
        let Some(i) = self.find(name) else {
            let names: Vec<String> = self.specs().into_iter().map(|s| s.name).collect();
            return Outcome::refused(format!("No tool `{name}`. Tools: {}.", names.join(", ")));
        };
        let spec = self.tools[i].spec();
        if let Admission::Refuse(why) = gate.admit(&spec, &spec.title(args), args) {
            return Outcome::refused(why);
        }
        // (A tool of a server not loaded, called all the same, by its name: the server is loaded.)
        if let Some(server) = server_of(&spec.name) {
            self.loaded.insert(server.to_string());
        }
        // (The file as it was, when it can be read whole or is not there; kept only when the change was made.)
        // (The path as the file tools take it: relative to the project, or a full path inside it.)
        let before = match spec.subject.as_deref().map(|key| files::writable(&place.root, text(args, key))) {
            Some(Ok((_, full))) if spec.effect == Effect::Change => self.touched.before_change(&full),
            _ => None,
        };
        let mut outcome = self.tools[i].call(args, place, frontend);
        if outcome.ok {
            self.touched.keep(before);
        }
        outcome.for_model = place.budget.result(&spec.name, &outcome.for_model);
        if matches!(spec.effect, Effect::Change | Effect::Execute) {
            outcome.for_model.extend(conflict::unstaged(&place.root));
        }
        outcome
    }

    /// Whether a call of `name` can run beside others of the same reply: its tool only reads and keeps nothing.
    pub fn runs_beside(&self, name: &str) -> bool {
        self.find(name)
            .is_some_and(|i| self.tools[i].spec().effect == Effect::Observe && self.tools[i].fork().is_some())
    }

    /// Runs `calls`, each of a tool that [`Toolbox::runs_beside`], at once: the gate admits each in turn first,
    /// then they run together. Their outcomes, in order; none when one of them cannot run beside the others.
    pub fn call_together(
        &self,
        calls: &[(&str, &Value)],
        gate: &mut dyn Gate,
        place: &Place,
        frontend: &dyn Frontend,
    ) -> Option<Vec<Outcome>> {
        let mut forks = Vec::new();
        for (name, _) in calls {
            let i = self.find(name).filter(|_| self.runs_beside(name))?;
            forks.push(self.tools[i].fork()?);
        }
        let refused: Vec<Option<Outcome>> = (forks.iter().zip(calls))
            .map(|(tool, (_, args))| {
                let spec = tool.spec();
                match gate.admit(&spec, &spec.title(args), args) {
                    Admission::Allow => None,
                    Admission::Refuse(why) => Some(Outcome::refused(why)),
                }
            })
            .collect();
        let outcomes = std::thread::scope(|scope| {
            let running: Vec<_> = (forks.into_iter().zip(calls).zip(refused))
                .map(|((mut tool, (_, args)), refused)| {
                    scope.spawn(move || refused.unwrap_or_else(|| tool.call(args, place, frontend)))
                })
                .collect();
            running
                .into_iter()
                .map(|run| run.join().unwrap_or_else(|_| Outcome::refused("The call failed.")))
                .collect::<Vec<_>>()
        });
        Some(
            outcomes
                .into_iter()
                .zip(calls)
                .map(|(mut outcome, (name, _))| {
                    outcome.for_model = place.budget.result(name, &outcome.for_model);
                    outcome
                })
                .collect(),
        )
    }

    /// Whether what the call waits on can go on in the background.
    pub fn waits(&self, name: &str, args: &Value) -> bool {
        self.find(name).is_some_and(|i| self.tools[i].waits(args))
    }

    /// Where the tool of this name is.
    fn find(&self, name: &str) -> Option<usize> {
        self.tools.iter().position(|t| t.spec().name == name)
    }
}

/// The JSON schema of an object with these properties, these required.
pub fn object(properties: Value, required: &[&str]) -> Value {
    let mut schema = json!({"type": "object", "required": required});
    schema["properties"] = properties;
    schema
}

/// The string argument `key`, or `""`.
pub fn text<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;
    impl Tool for Echo {
        fn spec(&self) -> Spec {
            Spec {
                name: "echo".into(),
                label: "Echo".into(),
                description: String::new(),
                parameters: object(json!({}), &[]),
                effect: Effect::Execute,
                subject: Some("command".into()),
            }
        }
        fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
            Outcome::done(text(args, "command"), View::Summary(String::new()))
        }
    }

    struct Refuse;
    impl Gate for Refuse {
        fn admit(&mut self, _: &Spec, title: &str, _: &Value) -> Admission {
            Admission::Refuse(format!("no to {title}"))
        }
    }

    fn place() -> Place {
        Place {
            root: PathBuf::from("."),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        }
    }

    #[test]
    fn a_call_the_gate_refuses_never_runs_and_says_why() {
        let mut tools = Toolbox::new(vec![Box::new(Echo)]);
        let outcome = tools.call("echo", &json!({"command": "a\nb"}), &mut Refuse, &place(), &crate::frontend::Nobody);
        assert!(outcome.refused && !outcome.ok);
        assert_eq!(outcome.for_model, "no to Echo(a\\nb)", "two lines are one title, not the first line alone");
    }

    #[test]
    fn a_tool_that_is_not_there_is_refused_with_the_names_of_those_that_are() {
        let mut tools = Toolbox::new(vec![Box::new(Echo)]);
        let outcome = tools.call("nope", &json!({}), &mut Refuse, &place(), &crate::frontend::Nobody);
        assert!(outcome.refused);
        assert!(outcome.for_model.contains("echo"));
    }

    struct Named(&'static str);
    impl Tool for Named {
        fn spec(&self) -> Spec {
            Spec { name: self.0.into(), ..Echo.spec() }
        }
        fn call(&mut self, _: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
            Outcome::done(self.0, View::Summary(String::new()))
        }
    }

    struct Allow;
    impl Gate for Allow {
        fn admit(&mut self, _: &Spec, _: &str, _: &Value) -> Admission {
            Admission::Allow
        }
    }

    /// A read that takes a moment and says what it was given.
    struct Slow;
    impl Tool for Slow {
        fn spec(&self) -> Spec {
            Spec { name: "slow".into(), effect: Effect::Observe, ..Echo.spec() }
        }
        fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
            std::thread::sleep(std::time::Duration::from_millis(300));
            Outcome::done(text(args, "command"), View::Summary(String::new()))
        }
        fn fork(&self) -> Option<Box<dyn Tool>> {
            Some(Box::new(Slow))
        }
    }

    #[test]
    fn reads_of_one_reply_run_at_once_in_order_and_a_command_does_not_run_beside_them() {
        let tools = Toolbox::new(vec![Box::new(Slow), Box::new(Echo)]);
        assert!(tools.runs_beside("slow") && !tools.runs_beside("echo") && !tools.runs_beside("nope"));
        let args: Vec<Value> = (0..3).map(|i| json!({"command": format!("r{i}")})).collect();
        let calls: Vec<(&str, &Value)> = args.iter().map(|a| ("slow", a)).collect();
        let started = std::time::Instant::now();
        let done = tools.call_together(&calls, &mut Allow, &place(), &crate::frontend::Nobody).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_millis(800), "{:?}", started.elapsed());
        let said: Vec<&str> = done.iter().map(|o| o.for_model.as_str()).collect();
        assert_eq!(said, ["r0", "r1", "r2"]);
        let refused = tools.call_together(&calls, &mut Refuse, &place(), &crate::frontend::Nobody).unwrap();
        assert!(refused.iter().all(|o| o.refused), "the gate admits each");
        let mixed = [("slow", &args[0]), ("echo", &args[1])];
        assert!(tools.call_together(&mixed, &mut Allow, &place(), &crate::frontend::Nobody).is_none());
    }

    fn offered(tools: &Toolbox) -> Vec<String> {
        let schemas = tools.schemas();
        schemas.as_array().unwrap().iter().map(|s| s["function"]["name"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn a_server_s_tools_are_offered_once_it_is_loaded() {
        let mut tools =
            Toolbox::new(vec![Box::new(Echo), Box::new(Named("art__guide")), Box::new(Named("browser__open"))]);
        assert_eq!(offered(&tools), ["echo", LOAD]);
        let load = tools.load_spec().unwrap();
        assert!(load.description.contains("`art`: guide") && load.description.contains("`browser`: open"));
        let outcome = tools.call(LOAD, &json!({"server": "art"}), &mut Allow, &place(), &crate::frontend::Nobody);
        assert!(outcome.ok && outcome.for_model.contains("art__guide"));
        assert_eq!(offered(&tools), ["echo", "art__guide", LOAD]);
        let wrong = tools.call(LOAD, &json!({"server": "nope"}), &mut Allow, &place(), &crate::frontend::Nobody);
        assert!(!wrong.ok && wrong.for_model.contains("browser"));
        // (Called by its name without loading: run, and its server loaded.)
        let direct = tools.call("browser__open", &json!({}), &mut Allow, &place(), &crate::frontend::Nobody);
        assert!(direct.ok);
        assert_eq!(offered(&tools), ["echo", "art__guide", "browser__open"], "nothing left to load: no load_tools");
    }

    #[test]
    fn loading_a_server_passes_the_gate() {
        let mut tools = Toolbox::new(vec![Box::new(Named("art__guide"))]);
        let refused = tools.call(LOAD, &json!({"server": "art"}), &mut Refuse, &place(), &crate::frontend::Nobody);
        assert!(refused.refused);
        assert_eq!(offered(&tools), [LOAD]);
    }

    #[test]
    fn a_conversation_taken_up_again_has_the_servers_it_worked_with() {
        let mut tools = Toolbox::new(vec![
            Box::new(Named("art__guide")),
            Box::new(Named("browser__open")),
            Box::new(Named("x__y")),
        ]);
        tools.recall(&[
            json!({"role": "assistant", "tool_calls": [{"function": {"name": LOAD, "arguments": "{\"server\":\"art\"}"}}]}),
            json!({"role": "assistant", "tool_calls": [{"function": {"name": "browser__open", "arguments": "{}"}}]}),
        ]);
        assert_eq!(offered(&tools), ["art__guide", "browser__open", LOAD]);
    }
}
