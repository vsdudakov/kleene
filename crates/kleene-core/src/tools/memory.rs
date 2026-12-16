//! `remember`: what is kept for the next conversations, and `recall`: the notes kept, found by their words
//! ([`crate::memory`]).

use super::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use crate::frontend::Frontend;
use crate::memory::Memory;
use crate::memory::notes::{Note, Notes};
use serde_json::{Value, json};

pub struct Remember(pub Memory);

impl Tool for Remember {
    fn spec(&self) -> Spec {
        Spec {
            name: "remember".into(),
            label: "Remember".into(),
            description: "Keep something for the next conversations, never a secret. What you learned of this \
                repository is a note: `project` with a `title` that says what it is about, in a few words a later \
                search would use, and the fact in `text`; the same title replaces the note. One line the \
                person said of themselves, or wants in every project: `human`, with no title; with `old`, the line `old` is replaced by `text`."
                .into(),
            parameters: object(
                json!({"block": {"type": "string", "enum": ["project", "human"]}, "title": {"type": "string"},
                       "text": {"type": "string"}, "old": {"type": "string"}}),
                &["block", "text"],
            ),
            // (It writes what every later conversation reads: asked as a change is, and never in plan mode.)
            effect: Effect::Change,
            subject: None,
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let (block, line, old) = (text(args, "block"), text(args, "text"), text(args, "old"));
        let title = text(args, "title");
        if block == "project" && !title.is_empty() {
            return match self.0.notes().keep(title, line) {
                Ok(()) => Outcome::done(
                    format!("Kept as the note \"{title}\"."),
                    View::Summary(format!("Remembered: {title}")),
                ),
                Err(e) => Outcome::failed(e.to_string()),
            };
        }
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

pub struct Recall(pub Notes);

impl Tool for Recall {
    fn spec(&self) -> Spec {
        Spec {
            name: "recall".into(),
            label: "Recall".into(),
            description: "Read the notes kept of this project that are about `query`: a note's title, or the words of \
                what you want to know."
                .into(),
            parameters: object(json!({"query": {"type": "string"}}), &["query"]),
            effect: Effect::Observe,
            subject: Some("query".into()),
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let found = self.0.find(text(args, "query"), 5);
        if found.is_empty() {
            return Outcome::done("No note is about that.", View::Summary("No note about that".into()));
        }
        let whole = |n: &Note| format!("# {}\n{}", n.title, n.text);
        Outcome::done(
            found.iter().map(whole).collect::<Vec<_>>().join("\n\n"),
            View::Summary(found.iter().map(|n| n.title.as_str()).collect::<Vec<_>>().join("; ")),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryDirs;

    #[test]
    fn what_is_learned_of_the_project_is_a_note_and_what_is_of_the_person_a_line() {
        let tmp = tempfile::tempdir().unwrap();
        let memory = Memory::new(MemoryDirs::new(&tmp.path().join("config"), &tmp.path().join("repo")));
        let place = Place {
            root: tmp.path().into(),
            interrupt: crate::Interrupt::default(),
            budget: crate::budget::Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        let mut remember = Remember(memory.clone());
        let mut keep = |args: Value| remember.call(&args, &place, &crate::frontend::Nobody);
        assert!(keep(json!({"block": "project", "title": "How tests run", "text": "`make ci` first"})).ok);
        assert!(keep(json!({"block": "human", "title": "Language", "text": "Answer in Russian"})).ok);
        assert!(!keep(json!({"block": "project", "title": "?", "text": "x"})).ok);

        let prompt = memory.prompt_section();
        assert!(prompt.contains("- How tests run\n") && !prompt.contains("make ci"), "a note's title alone");
        assert!(prompt.contains("- Answer in Russian"), "the person's lines whole");
        let mut recall = Recall(memory.notes());
        let found = recall.call(&json!({"query": "running the tests"}), &place, &crate::frontend::Nobody);
        assert_eq!(found.for_model, "# How tests run\n`make ci` first");
    }
}
