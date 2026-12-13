//! `remember`: a line kept in a memory block, for the next conversations ([`crate::memory`]).

use super::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use crate::frontend::Frontend;
use crate::memory::Memory;
use serde_json::{Value, json};

pub struct Remember(pub Memory);

impl Tool for Remember {
    fn spec(&self) -> Spec {
        Spec {
            name: "remember".into(),
            label: "Remember".into(),
            description: "Keep one line for the next conversations: `project` for this repository (its commands, \
                conventions, where things are), `human` for who the person is and how they work. Only what will \
                matter again, never a secret. With `old`, the line `old` is replaced by `text` instead."
                .into(),
            parameters: object(
                json!({"block": {"type": "string", "enum": ["project", "human"]}, "text": {"type": "string"},
                       "old": {"type": "string"}}),
                &["block", "text"],
            ),
            // (It writes what every later conversation reads: asked as a change is, and never in plan mode.)
            effect: Effect::Change,
            subject: None,
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let (block, line, old) = (text(args, "block"), text(args, "text"), text(args, "old"));
        let done = self
            .0
            .change(|memory| if old.is_empty() { memory.add(block, line) } else { memory.replace(block, old, line) });
        match done {
            Ok(()) => Outcome::done(
                format!("Kept in the {block} block: it is in the prompt from the next conversation."),
                View::Summary(format!("Remembered in {block}")),
            ),
            Err(e) => Outcome::failed(e.to_string()),
        }
    }
}
