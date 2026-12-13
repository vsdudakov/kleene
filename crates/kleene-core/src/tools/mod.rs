//! What the agent can do.
//!
//! A tool is an object with the [`Tool`] interface: it describes itself ([`Spec`]) and runs a call ([`Tool::call`]).
//! The [`Toolbox`] holds the tools of one agent. For each call the model makes it finds the tool, asks the
//! [`Gate`] whether it may run, runs it, and cuts its output to the budget.
//!
//! The tools of the core: `read`, `edit`, `write` ([`files`]), `glob`, `grep` ([`search`]), `shell` ([`shell`]),
//! `fetch` ([`web`]) and `todo` ([`todo`]). The tools of MCP servers and of the agents come from their own modules,
//! through the same interface.

pub mod edit;
pub mod files;
pub mod memory;
pub mod search;
pub mod shell;
pub mod todo;
pub mod web;

use crate::budget::Budget;
use crate::frontend::Frontend;
use crate::interrupt::Interrupt;
use crate::model::Effort;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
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
    pub fn done(for_model: impl Into<String>, view: View) -> Outcome {
        Outcome { ok: true, refused: false, for_model: for_model.into(), view }
    }

    pub fn failed(message: impl Into<String>) -> Outcome {
        let message = message.into();
        Outcome { ok: false, refused: false, view: View::Summary(message.clone()), for_model: message }
    }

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
    Checklist(Vec<(String, bool)>),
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
    /// The model and the effort of the agent that calls: what a tool that asks a model itself (a workflow) uses,
    /// unless the person's settings name others for it.
    pub model: String,
    pub effort: Effort,
    /// The person's own words this turn answers (a background agent's: its task): what a workflow is also given,
    /// for what the caller's summary of it may leave out (a pull request's link).
    pub request: String,
}

/// A tool. Each one is an object of its own; it may keep state between calls (`&mut self`).
pub trait Tool: Send {
    fn spec(&self) -> Spec;
    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome;
}

/// Whether a call may run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admission {
    Allow,
    Refuse(String),
}

/// What decides whether a call may run ([`crate::gate`]).
pub trait Gate {
    fn admit(&mut self, spec: &Spec, title: &str, args: &Value) -> Admission;
}

/// The tools of one agent.
pub struct Toolbox {
    tools: Vec<Box<dyn Tool>>,
    /// Each file a tool changed since this was last taken, as it was before (`None`: it was not there): what
    /// `/rewind` puts back.
    pub touched: BTreeMap<String, Option<String>>,
}

impl Toolbox {
    pub fn new(tools: Vec<Box<dyn Tool>>) -> Toolbox {
        Toolbox { tools, touched: BTreeMap::new() }
    }

    pub fn add(&mut self, tool: Box<dyn Tool>) {
        self.tools.push(tool);
    }

    pub fn specs(&self) -> Vec<Spec> {
        self.tools.iter().map(|t| t.spec()).collect()
    }

    /// The `tools` of a request: every tool's schema.
    pub fn schemas(&self) -> Value {
        Value::Array(self.specs().iter().map(Spec::schema).collect())
    }

    /// The title a person sees for a call, before it runs.
    pub fn title(&self, name: &str, args: &Value) -> String {
        self.find(name).map_or_else(|| name.to_string(), |i| self.tools[i].spec().title(args))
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
        let Some(i) = self.find(name) else {
            let names: Vec<String> = self.specs().into_iter().map(|s| s.name).collect();
            return Outcome::refused(format!("No tool `{name}`. Tools: {}.", names.join(", ")));
        };
        let spec = self.tools[i].spec();
        if let Admission::Refuse(why) = gate.admit(&spec, &spec.title(args), args) {
            return Outcome::refused(why);
        }
        // (The file as it was, when it can be read whole or is not there; kept only when the change was made.)
        // (The path as the file tools take it: relative to the project, or a full path inside it.)
        let before = match spec.subject.as_deref().map(|key| files::writable(&place.root, text(args, key))) {
            Some(Ok((_, full))) if spec.effect == Effect::Change => match std::fs::read_to_string(&full) {
                Ok(text) => Some((full.to_string_lossy().into_owned(), Some(text))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some((full.to_string_lossy().into_owned(), None)),
                Err(_) => None,
            },
            _ => None,
        };
        let mut outcome = self.tools[i].call(args, place, frontend);
        if outcome.ok
            && let Some((path, text)) = before
        {
            self.touched.entry(path).or_insert(text);
        }
        outcome.for_model = place.budget.clip(&outcome.for_model, "a narrower call");
        outcome
    }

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
}
