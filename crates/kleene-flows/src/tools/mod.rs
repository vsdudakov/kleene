//! Tools the model calls. Tools come from providers ([`ToolProvider`]); the
//! [`ToolRegistry`] merges them, offers a set per conversation, applies
//! permissions and routes calls to built-ins and connected MCP clients.

pub mod art;
pub mod browser;
pub mod builtin;
mod observations;
pub mod processes;
pub mod read_only;
mod registry;
pub mod web;

pub use registry::{Admission, Gate, ToolRegistry};

use crate::interrupt::Interrupt;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a call does to the world, which decides whether it asks first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Reads or remembers; never asks.
    Observe,
    /// Changes files.
    Change,
    /// Runs a command.
    Execute,
}

/// A tool as a provider describes it.
#[derive(Clone, Debug)]
pub struct ToolSpec {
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

/// The most of a command a title shows (a compiled check's command ends
/// with its whole source).
const TITLE_COMMAND_CHARS: usize = 300;

impl ToolSpec {
    /// Canonical command text for gates; providers still receive the original argv.
    pub fn permission_args(&self, args: &Value) -> Value {
        let mut normalized = args.clone();
        if self.effect == Effect::Execute
            && args.get("command").is_none()
            && let Ok(command) = serde_json::from_value::<crate::process::probe::CheckCommand>(args.clone())
        {
            normalized["command"] = command.display().into();
        }
        normalized
    }

    /// `Label(subject)` for one call. A command is shown whole, its line
    /// breaks as `\n`: two commands that differ after the first line are not
    /// one title. Any other subject is its first line.
    pub fn title(&self, args: &Value) -> String {
        let args = self.permission_args(args);
        let subject = self.subject.as_deref().and_then(|key| args.get(key)).map(|v| match v {
            Value::String(s) if self.effect == Effect::Execute => {
                let whole = s.trim_end().lines().collect::<Vec<_>>().join("\\n");
                match whole.char_indices().nth(TITLE_COMMAND_CHARS) {
                    Some((cut, _)) => format!("{}…", &whole[..cut]),
                    None => whole,
                }
            }
            Value::String(s) => s.lines().next().unwrap_or_default().to_string(),
            other => other.to_string(),
        });
        match subject {
            Some(s) if !s.is_empty() => format!("{}({s})", self.label),
            _ => self.label.clone(),
        }
    }

    /// The function entry of a request's `tools`.
    pub fn schema(&self) -> Value {
        serde_json::json!({"type": "function", "function": {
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
    pub view: ToolView,
}

impl Outcome {
    pub fn done(for_model: impl Into<String>, view: ToolView) -> Outcome {
        Outcome { ok: true, refused: false, for_model: for_model.into(), view }
    }

    pub fn failed(message: impl Into<String>) -> Outcome {
        let message = message.into();
        Outcome { ok: false, refused: false, view: ToolView::Summary(message.clone()), for_model: message }
    }

    pub fn refused(message: impl Into<String>) -> Outcome {
        Outcome { refused: true, ..Outcome::failed(message) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ToolView {
    /// One line: `Read 42 lines`.
    Summary(String),
    /// Output a person may glance at; the UI shows its start.
    Lines(Vec<String>),
    Diff(Diff),
    /// The model's task list: each item and whether it is done.
    Checklist(Vec<(String, bool)>),
    /// What was concluded, and the plan as it now stands: the text is shown
    /// where the call is, the items replace the list a person keeps in view.
    Progress {
        text: String,
        items: Vec<(String, bool)>,
    },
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

/// Mutually exclusive file policies for specialized model stages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FilePolicy {
    #[default]
    General,
    NewTests,
    Documentation,
}

/// What a call carries besides its arguments.
pub struct CallContext {
    pub discovered: std::collections::BTreeSet<String>,
    pub source_coverage: observations::SourceCoverage,
    pub new_source: Option<bool>,
    pub investigation: builtin::workflow::Investigation,
    pub interrupt: Interrupt,
    /// Files the model has been shown in full, for an edit that names no path.
    pub shown: Vec<String>,
    /// Files this run created with `write`: its own, so they may be edited
    /// even where a test file could not be.
    pub created: Vec<String>,
    /// Accepted check inputs cannot be changed by a repair step.
    pub pinned: Vec<String>,
    /// A reproduction stage may propose an additional command before acceptance.
    pub allow_check_proposal: bool,
    /// Test-writing may only create test files and revise files it created.
    pub file_policy: FilePolicy,
    pub allow_findings: bool,
    pub findings: Option<crate::artifacts::findings::Findings>,
    pub proposed_check: Option<crate::artifacts::ProposedCheck>,
}

impl CallContext {
    pub fn new(interrupt: Interrupt) -> CallContext {
        CallContext {
            discovered: std::collections::BTreeSet::default(),
            source_coverage: observations::SourceCoverage::default(),
            new_source: None,
            investigation: builtin::workflow::Investigation::default(),
            interrupt,
            shown: Vec::new(),
            created: Vec::new(),
            pinned: Vec::new(),
            allow_check_proposal: false,
            file_policy: FilePolicy::General,
            allow_findings: false,
            findings: None,
            proposed_check: None,
        }
    }

    pub fn saw(&mut self, path: &str) {
        if !self.shown.iter().any(|p| p == path) {
            self.shown.push(path.to_string());
        }
    }
}

/// A source of tools: the built-in ones now, an MCP server later.
pub trait ToolProvider: Send {
    fn specs(&self) -> Vec<ToolSpec>;

    /// Read-only preparation before admission. No command execution or writes;
    /// the gate sees the exact normalized operation that will be invoked.
    fn prepare(&self, _name: &str, _args: &Value) -> Option<Result<Value, String>> {
        None
    }

    /// Runs `name`; `None` when the provider has no such tool.
    fn call(&mut self, name: &str, args: &Value, context: &mut CallContext) -> Option<Outcome>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(effect: Effect, subject: &str) -> ToolSpec {
        ToolSpec {
            name: "tool".into(),
            label: "Tool".into(),
            description: String::new(),
            parameters: json!({}),
            effect,
            subject: Some(subject.into()),
        }
    }

    #[test]
    fn a_command_title_keeps_what_follows_a_line_break_so_two_commands_are_not_one_title() {
        let shell = spec(Effect::Execute, "command");
        let one = shell.title(&json!({"command": "grep -e 'a\nb' one.txt\n"}));
        let two = shell.title(&json!({"command": "grep -e 'a\nb' two.txt"}));
        assert_eq!(one, "Tool(grep -e 'a\\nb' one.txt)");
        assert_eq!(two, "Tool(grep -e 'a\\nb' two.txt)");
        assert!(!one.contains('\n'), "a title is one line");
        assert_eq!(shell.title(&json!({"command": "ls"})), "Tool(ls)");
        let long = shell.title(&json!({"command": "é\n".repeat(400)}));
        assert_eq!(long.chars().count(), "Tool(…)".chars().count() + TITLE_COMMAND_CHARS, "a long command is cut");
    }

    #[test]
    fn a_title_of_another_subject_is_still_its_first_line() {
        let read = spec(Effect::Observe, "text");
        assert_eq!(read.title(&json!({"text": "first\nsecond"})), "Tool(first)");
    }
}
