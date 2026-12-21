//! Kept conversations: each chat conversation is written after every turn to
//! `<sessions_dir>/<id>.jsonl` — a first line describing it, then one message
//! per line (the system prompt is left out and rebuilt on resume, the same
//! way as for a new session, so the cached prefix still matches).

use crate::conversation::Summary;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Where a conversation keeps its paused flow runs.
pub fn flow_runs(dir: &Path, id: &str) -> PathBuf {
    dir.join("flows").join(id)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    /// Seconds since the epoch.
    pub started: u64,
    pub updated: u64,
    /// The first words of the first message.
    pub title: String,
    pub model_calls: u32,
    pub messages: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) summary: Option<Summary>,
}

pub fn save(dir: &Path, info: &SessionInfo, messages: &[Value]) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    // (Written beside it, then renamed over it: a reader never sees half a conversation.)
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    writeln!(file, "{}", serde_json::to_string(info).unwrap_or_default())?;
    for m in messages {
        writeln!(file, "{m}")?;
    }
    file.persist(dir.join(format!("{}.jsonl", info.id))).map(drop).map_err(|e| e.error)
}

pub fn load(dir: &Path, id: &str) -> Option<(SessionInfo, Vec<Value>)> {
    if id.is_empty() || id == "." || id.contains(['/', '\\', ':']) || id.contains("..") {
        return None;
    }
    let text = fs::read_to_string(dir.join(format!("{id}.jsonl"))).ok()?;
    let mut lines = text.lines();
    let info: SessionInfo = serde_json::from_str(lines.next()?).ok()?;
    if info.id != id {
        return None;
    }
    let messages = lines.filter_map(|l| serde_json::from_str(l).ok()).collect();
    Some((info, messages))
}

/// The kept sessions, the most recently updated first.
pub fn list(dir: &Path) -> Vec<SessionInfo> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<SessionInfo> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| {
            let text = fs::read_to_string(e.path()).ok()?;
            serde_json::from_str(text.lines().next()?).ok()
        })
        .collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.updated));
    out
}

/// `kleene`'s title for a session: the first words of its first message.
pub fn title_of(task: &str) -> String {
    let task = crate::model::images::readable(task);
    let words: Vec<&str> = task.split_whitespace().take(8).collect();
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sessions_round_trip_and_list_newest_first() {
        let tmp = tempfile::tempdir().unwrap();
        let info = |id: &str, updated| SessionInfo {
            id: id.into(),
            started: 1,
            updated,
            title: "Fix the tea price".into(),
            model_calls: 2,
            messages: 2,
            summary: None,
        };
        let messages =
            vec![json!({"role": "user", "content": "Привет"}), json!({"role": "assistant", "content": "ok"})];
        let mut summarized = info("a", 10);
        summarized.summary = Some(Summary { end: 2, text: "The person said hello.".into() });
        save(tmp.path(), &summarized, &messages).unwrap();
        save(tmp.path(), &info("b", 20), &messages[..1]).unwrap();
        let (back, kept) = load(tmp.path(), "a").unwrap();
        assert_eq!(back, summarized);
        assert!(load(tmp.path(), "b").unwrap().0.summary.is_none());
        assert_eq!(kept, messages);
        assert_eq!(list(tmp.path()).iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert!(load(tmp.path(), "../a").is_none());
        assert_eq!(title_of("one two three four five six seven eight nine"), "one two three four five six seven eight");
    }
}
