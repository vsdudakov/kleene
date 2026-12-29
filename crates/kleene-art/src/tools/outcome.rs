//! What an artist's tool answers: whether it went, what the model is told, and what a person is shown.

use kleene_core::Interrupt;
use serde_json::Value;

/// What a tool may do: look, change files, or run a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Observe,
    Change,
    Execute,
}

/// A tool as the MCP client is told of it.
pub struct ToolSpec {
    pub name: String,
    pub label: String,
    pub description: String,
    pub parameters: Value,
    pub effect: Effect,
    pub subject: Option<String>,
}

/// One call's answer.
#[derive(Debug)]
pub struct Outcome {
    pub ok: bool,
    /// What the model is told.
    pub for_model: String,
    /// What a person is shown.
    pub view: ToolView,
}

impl Outcome {
    /// A tool that did its work: what the model reads, and what the person is shown.
    pub fn done(for_model: impl Into<String>, view: ToolView) -> Outcome {
        Outcome { ok: true, for_model: for_model.into(), view }
    }

    /// A tool that failed: one message for the model and the person.
    pub fn failed(message: impl Into<String>) -> Outcome {
        let message = message.into();
        Outcome { ok: false, view: ToolView::Summary(message.clone()), for_model: message }
    }
}

/// What a person is shown of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolView {
    /// One line.
    Summary(String),
    /// Output a person may glance at.
    Lines(Vec<String>),
}

/// What a call runs under: the stop of the call.
pub struct CallContext {
    pub interrupt: Interrupt,
}

impl CallContext {
    /// The context of a call that `interrupt` can stop.
    pub fn new(interrupt: Interrupt) -> CallContext {
        CallContext { interrupt }
    }
}
