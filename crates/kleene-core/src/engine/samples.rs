//! Several answers to one model call, the first whose edits pass the check
//! kept (`samples = N`): small models are uneven, and the engine serves many
//! requests at once.

use super::{Engine, Run};
use crate::events::{Event, Tone};
use crate::model::{Reply, Request};
use crate::process;
use crate::tools::builtin::files::{apply_edit, apply_loosely};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

impl Engine<'_> {
    /// More answers to the request, asked at once, one per hint: a hint is
    /// a place to look first, told after the conversation, so the answers
    /// differ in where they edit (`None`: the request as it is). Order kept.
    pub(super) fn more_answers(&self, request: &Request<'_>, hints: &[Option<String>]) -> Vec<Reply> {
        let variants: Vec<Vec<Value>> = hints
            .iter()
            .map(|hint| {
                let mut messages = request.messages.to_vec();
                if let Some(hint) = hint {
                    messages.push(serde_json::json!({"role": "user", "content": hint}));
                }
                messages
            })
            .collect();
        let (model, interrupt) = (self.model, self.interrupt);
        std::thread::scope(|scope| {
            let asks: Vec<_> = variants
                .iter()
                .map(|messages| {
                    let varied = Request { messages, ..*request };
                    scope.spawn(move || model.complete(&varied, interrupt, &mut |_| {}).ok())
                })
                .collect();
            asks.into_iter().filter_map(|a| a.join().ok().flatten()).collect()
        })
    }

    /// The first answer whose edits apply and make the check pass, tried on the
    /// files and put back each time; `None` when none does.
    pub(super) fn passing(&mut self, replies: &[Reply], run: &mut Run<'_>) -> Option<usize> {
        let check = run.check.clone()?;
        for (i, reply) in replies.iter().enumerate() {
            let edits: Vec<Value> =
                reply.tool_calls.iter().filter(|c| c.name == "edit").map(crate::model::ToolCall::args).collect();
            if edits.is_empty() {
                continue;
            }
            let before = try_edits(&self.config.root, &edits);
            let passes = before.is_some()
                && process::run(
                    process::shell(&check, &self.config.root),
                    self.config.limits.check_timeout,
                    self.interrupt,
                )
                .is_ok_and(|o| o.success());
            if let Some(before) = before {
                restore(&self.config.root, &before);
            }
            if passes {
                let text = format!("Answer {} of {} passes the check; it is kept.", i + 1, replies.len());
                self.emit(run, Event::Note { tone: Tone::Info, text });
                return Some(i);
            }
        }
        None
    }
}

/// Where each extra answer is told to look first: the source files the run
/// has seen and those the task's words point to, tests left out, one each
/// in turn; `None` for an answer when there are fewer places than answers.
pub(super) fn hints(seen: &[String], located: &[String], n: usize) -> Vec<Option<String>> {
    let mut places: Vec<&String> = Vec::new();
    for p in seen.iter().rev().chain(located) {
        if !p.contains("test") && !places.contains(&p) {
            places.push(p);
        }
    }
    (0..n).map(|i| places.get(i).map(|p| format!("Look first at `{p}`: the change is most likely there."))).collect()
}

/// Applies the edits straight to the files; the files as they were, or
/// `None` (with nothing left changed) when one does not apply.
fn try_edits(root: &Path, edits: &[Value]) -> Option<BTreeMap<String, String>> {
    let mut before: BTreeMap<String, String> = BTreeMap::new();
    for args in edits {
        let path = args["path"].as_str().unwrap_or_default().trim_start_matches("./").to_string();
        let full = root.join(&path);
        let text = fs::read_to_string(&full).ok();
        let applied = text.as_deref().and_then(|t| {
            let (old, new) = (args["old"].as_str()?, args["new"].as_str()?);
            apply_edit(t, old, new).ok().or_else(|| apply_loosely(t, old, new))
        });
        let (Some(text), Some(applied)) = (text, applied) else {
            restore(root, &before);
            return None;
        };
        before.entry(path).or_insert(text);
        if fs::write(&full, applied.text).is_err() {
            restore(root, &before);
            return None;
        }
    }
    Some(before)
}

fn restore(root: &Path, before: &BTreeMap<String, String>) {
    for (path, text) in before {
        let _ = fs::write(root.join(path), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn edits_are_tried_and_put_back() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.rs"), "one two").unwrap();
        let before = try_edits(
            tmp.path(),
            &[json!({"path": "a.rs", "old": "one", "new": "1"}), json!({"path": "a.rs", "old": "two", "new": "2"})],
        )
        .unwrap();
        assert_eq!(fs::read_to_string(tmp.path().join("a.rs")).unwrap(), "1 2");
        restore(tmp.path(), &before);
        assert_eq!(fs::read_to_string(tmp.path().join("a.rs")).unwrap(), "one two");
        assert!(
            try_edits(
                tmp.path(),
                &[
                    json!({"path": "a.rs", "old": "one", "new": "1"}),
                    json!({"path": "a.rs", "old": "nope", "new": "x"})
                ]
            )
            .is_none()
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("a.rs")).unwrap(),
            "one two",
            "a failed try leaves nothing changed"
        );
    }

    #[test]
    fn each_extra_answer_is_sent_to_another_place() {
        let seen = vec!["tests/a_test.py".to_string(), "src/a.py".to_string(), "src/b.py".to_string()];
        let hints = hints(&seen, &["src/c.py".into(), "src/a.py".into()], 4);
        assert!(hints[0].as_deref().unwrap().contains("`src/b.py`"));
        assert!(hints[1].as_deref().unwrap().contains("`src/a.py`"));
        assert!(hints[2].as_deref().unwrap().contains("`src/c.py`"));
        assert_eq!(hints[3], None);
    }
}
