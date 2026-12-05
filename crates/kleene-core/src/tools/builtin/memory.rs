//! `memory_get`, `memory_set`, `memory_replace` over the memory store.

use super::Builtin;
use crate::tools::{Outcome, ToolView};
use serde_json::Value;

impl Builtin {
    pub(super) fn remember(&self, name: &str, args: &Value) -> Outcome {
        let arg = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
        let block = arg("block");
        let Ok(mut memory) = self.memory.lock() else { return Outcome::failed("Memory is unavailable.") };
        let result = match name {
            "memory_get" => memory.get(block).map(|text| {
                let text = if text.trim().is_empty() { "(empty)" } else { text };
                Outcome::done(text, ToolView::Summary(format!("{} lines", text.lines().count())))
            }),
            "memory_set" => memory.set(block, arg("text")).map(|()| saved(block)),
            "memory_add" => memory.add(block, arg("text")).map(|()| saved(block)),
            _ => memory.replace(block, arg("old"), arg("new")).map(|()| saved(block)),
        };
        result.unwrap_or_else(|e| Outcome::failed(e.to_string()))
    }
}

fn saved(block: &str) -> Outcome {
    Outcome::done(
        format!("Saved the {block} block; it is in the prompt from the next session."),
        ToolView::Summary(format!("Saved {block}")),
    )
}
