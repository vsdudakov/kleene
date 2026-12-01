//! Several answers to one model call, the first whose edits pass the check
//! kept (`samples = N`): small models are uneven, and the engine serves many
//! requests at once.

use super::{Engine, Run};
use crate::events::{Event, Tone};
use crate::model::{Reply, Request};
use crate::process;
use crate::tools::builtin::files::apply_edit;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

impl Engine<'_> {
    /// `n` more answers to the request, asked at once; their order kept.
    pub(super) fn more_answers(&self, request: &Request<'_>, n: u32) -> Vec<Reply> {
        std::thread::scope(|scope| {
            let asks: Vec<_> = (0..n)
                .map(|_| scope.spawn(|| self.model.complete(request, self.interrupt, &mut |_| {}).ok()))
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

/// Applies the edits straight to the files; the files as they were, or
/// `None` (with nothing left changed) when one does not apply.
fn try_edits(root: &Path, edits: &[Value]) -> Option<BTreeMap<String, String>> {
    let mut before: BTreeMap<String, String> = BTreeMap::new();
    for args in edits {
        let path = args["path"].as_str().unwrap_or_default().trim_start_matches("./").to_string();
        let full = root.join(&path);
        let text = fs::read_to_string(&full).ok();
        let applied = text.as_deref().and_then(|t| apply_edit(t, args["old"].as_str()?, args["new"].as_str()?).ok());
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
}
