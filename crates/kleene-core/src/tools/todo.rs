//! `todo`: the agent's task list for the request, which the person sees.

use super::{Effect, Outcome, Place, Spec, Tool, View, object};
use crate::frontend::Frontend;
use serde_json::{Value, json};

pub struct Todo;

impl Tool for Todo {
    fn spec(&self) -> Spec {
        let item = object(json!({"text": {"type": "string"}, "done": {"type": "boolean"}}), &["text", "done"]);
        Spec {
            name: "todo".into(),
            label: "Tasks".into(),
            description: "Keep your task list for this request: the whole list each time, each item done or not. \
                The person sees it. With `progress`, say how far the item you are working on is, 0 to 100: the person \
                sees it beside that item."
                .into(),
            parameters: object(
                json!({"items": {"type": "array", "items": item}, "progress": {"type": "integer"}}),
                &["items"],
            ),
            effect: Effect::Observe,
            subject: None,
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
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
        let progress = args["progress"].as_u64().map(|p| p.min(100) as u8);
        Outcome::done(format!("Task list kept: {done} of {} done.", items.len()), View::Checklist(items, progress))
    }
}
