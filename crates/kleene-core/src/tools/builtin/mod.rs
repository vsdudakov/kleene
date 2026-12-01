//! The built-in tools: files, the code index, the shell and memory.

mod code;
pub mod files;
mod memory;
mod shell;

use super::{CallContext, Effect, Outcome, ToolProvider, ToolSpec};
use crate::budget::Budget;
use crate::code_index::CodeIndex;
use crate::config::Limits;
use crate::memory::MemoryStore;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub struct Builtin {
    root: PathBuf,
    sandbox: Option<crate::sandbox::Sandbox>,
    protect: Vec<String>,
    limits: Limits,
    budget: Budget,
    index: Arc<dyn CodeIndex>,
    memory: Arc<Mutex<MemoryStore>>,
}

impl Builtin {
    pub fn new(
        root: PathBuf,
        protect: Vec<String>,
        limits: Limits,
        budget: Budget,
        index: Arc<dyn CodeIndex>,
        memory: Arc<Mutex<MemoryStore>>,
    ) -> Builtin {
        Builtin { root, sandbox: None, protect, limits, budget, index, memory }
    }
}

fn spec(
    name: &str,
    label: &str,
    effect: Effect,
    subject: Option<&str>,
    description: &str,
    parameters: Value,
) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        label: label.into(),
        description: description.into(),
        parameters,
        effect,
        subject: subject.map(String::from),
    }
}

fn object(properties: &Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required})
}

fn name_only(what: &str) -> Value {
    object(&json!({"name": {"type": "string", "description": what}}), &["name"])
}

impl Builtin {
    /// Runs the model's shell commands in `sandbox`.
    pub fn sandboxed(mut self, sandbox: Option<crate::sandbox::Sandbox>) -> Builtin {
        self.sandbox = sandbox;
        self
    }
}

impl ToolProvider for Builtin {
    fn specs(&self) -> Vec<ToolSpec> {
        use Effect::{Change, Execute, Observe};
        let s = json!({"type": "string"});
        let n = json!({"type": "integer"});
        let block = json!({"type": "string", "enum": ["human", "persona", "project"]});
        vec![
            spec(
                "read",
                "Read",
                Observe,
                Some("path"),
                "Read a file. Small files come whole; a big one gives its outline, then read a range with start and end.",
                object(&json!({"path": s, "start": n, "end": n}), &["path"]),
            ),
            spec(
                "edit",
                "Update",
                Change,
                Some("path"),
                "Replace exact text in a file. `old` is copied exactly from the file and occurs once; `new` replaces it.",
                object(&json!({"path": s, "old": s, "new": s}), &["path", "old", "new"]),
            ),
            spec(
                "write",
                "Write",
                Change,
                Some("path"),
                "Create a new file.",
                object(&json!({"path": s, "content": s}), &["path", "content"]),
            ),
            spec(
                "shell",
                "Shell",
                Execute,
                Some("command"),
                "Run a shell command in the project root. Prefer the narrowest check.",
                object(&json!({"command": s, "timeout": {"type": "integer", "description": "seconds"}}), &["command"]),
            ),
            spec(
                "symbol",
                "Symbol",
                Observe,
                Some("name"),
                "Where a symbol (function, type, class) is defined.",
                name_only("the symbol's name"),
            ),
            spec(
                "usages",
                "Usages",
                Observe,
                Some("name"),
                "Where a symbol is used or called.",
                name_only("the symbol's name"),
            ),
            spec(
                "implementations",
                "Implementations",
                Observe,
                Some("name"),
                "Types that implement or extend a trait, interface or class.",
                name_only("the trait, interface or class"),
            ),
            spec(
                "outline",
                "Outline",
                Observe,
                Some("path"),
                "The symbols of one file with their lines.",
                object(&json!({"path": s}), &["path"]),
            ),
            spec(
                "search",
                "Search",
                Observe,
                Some("query"),
                "Search files, symbols and text in the project.",
                object(&json!({"query": s}), &["query"]),
            ),
            spec(
                "todo",
                "Tasks",
                Observe,
                None,
                "Keep your task list for this request: the whole list each time, each item with done true or false. The person sees it.",
                object(
                    &json!({"items": {"type": "array", "items": object(&json!({"text": s, "done": {"type": "boolean"}}), &["text", "done"])}}),
                    &["items"],
                ),
            ),
            spec(
                "start_agent",
                "Agent",
                Observe,
                Some("task"),
                "Ask for a background agent to do a task while you go on (the person's /bg does the same). It runs on its own and shows in the person's tray; the harness starts or queues it. flow: chat (default), review (the uncommitted changes) or fix (make the check pass). read_only: true when it only needs to look. Returns its id; read its result with agent_result.",
                object(
                    &json!({"task": s, "flow": {"type": "string", "enum": ["chat", "review", "fix"]}, "read_only": {"type": "boolean"}}),
                    &["task"],
                ),
            ),
            spec(
                "agent_result",
                "Agent result",
                Observe,
                Some("id"),
                "How a background agent you started ended: its report, or that it still runs.",
                object(&json!({"id": n}), &["id"]),
            ),
            spec(
                "memory_get",
                "Memory",
                Observe,
                Some("block"),
                "Read a memory block.",
                object(&json!({"block": block}), &["block"]),
            ),
            spec(
                "memory_set",
                "Remember",
                Observe,
                Some("block"),
                "Replace a memory block's whole text. Keep durable facts only: commands, conventions, where things are.",
                object(&json!({"block": block, "text": s}), &["block", "text"]),
            ),
            spec(
                "memory_replace",
                "Remember",
                Observe,
                Some("block"),
                "Replace exact text inside a memory block.",
                object(&json!({"block": block, "old": s, "new": s}), &["block", "old", "new"]),
            ),
        ]
    }

    fn call(&mut self, name: &str, args: &Value, context: &mut CallContext) -> Option<Outcome> {
        let outcome = match name {
            "read" => self.read(args, context),
            "edit" => self.edit(args, context),
            "write" => self.write(args, context),
            "shell" => self.shell(args, context),
            "symbol" | "usages" | "implementations" | "outline" | "search" => self.lookup(name, args),
            "memory_get" | "memory_set" | "memory_replace" => self.remember(name, args),
            "todo" => todo(args),
            "start_agent" | "agent_result" => Outcome::failed("Agents are started by the engine, not here."),
            _ => return None,
        };
        Some(outcome)
    }
}

/// `todo`: the model's task list, shown to the person and echoed back short.
fn todo(args: &Value) -> Outcome {
    let items: Vec<(String, bool)> = args["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| Some((i["text"].as_str()?.to_string(), i["done"].as_bool().unwrap_or(false))))
        .collect();
    if items.is_empty() {
        return Outcome::failed("Give `items`: each with `text` and `done`.");
    }
    let done = items.iter().filter(|(_, d)| *d).count();
    Outcome::done(format!("Task list kept: {done} of {} done.", items.len()), crate::tools::ToolView::Checklist(items))
}
