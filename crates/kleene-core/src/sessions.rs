//! Kept conversations, and what is kept with them: the one module that knows the layout of the sessions folder.
//!
//! ```text
//! <dir>/<id>.jsonl            a conversation ([`Kept::save`], [`Kept::load`], [`Kept::list`])
//! <dir>/asks.jsonl            the questions asked of the person ([`Kept::asks`])
//! <dir>/flows/<id>/<run>.json the runs of flows that wait in the conversation `<id>` ([`Kept::runs`])
//! <dir>/flows/<run>.json      such runs of an older kleene, which kept them for no conversation ([`Kept::old_runs`])
//! <dir>/reports/<name>.txt    a flow's report too long for the conversation ([`Kept::keep_report`])
//! ```
//!
//! Each conversation is written after every turn to `<dir>/<id>.jsonl`: a first line describing it, then one
//! message per line (the system prompt is left out and rebuilt on resume, the same way as for a new session, so
//! the cached prefix still matches).

use crate::conversation::Summary;
use crate::flows::Runs;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The folder where a project's conversations are kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    dir: PathBuf,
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

impl Kept {
    /// The conversations kept in `dir`; the folder is made when the first is kept.
    pub fn new(dir: PathBuf) -> Kept {
        Kept { dir }
    }

    /// The conversations of the project at `root`, kept under `base` (the person's kleene folder).
    pub fn of_project(base: &Path, root: &Path) -> Kept {
        Kept::new(crate::memory::project_dir(base, root).join("sessions"))
    }

    /// The folder itself, for moving it whole.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Writes the conversation `info` describes down, in place of what was kept of it.
    ///
    /// # Errors
    /// The folder cannot be made, or the file cannot be written.
    pub fn save(&self, info: &SessionInfo, messages: &[Value]) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        // (Written beside it, then renamed over it: a reader never sees half a conversation.)
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        writeln!(file, "{}", serde_json::to_string(info).unwrap_or_default())?;
        for m in messages {
            writeln!(file, "{m}")?;
        }
        file.persist(self.dir.join(format!("{}.jsonl", info.id))).map(drop).map_err(|e| e.error)
    }

    /// The conversation kept under `id`, with its messages; none when there is none, or `id` is no name of one.
    pub fn load(&self, id: &str) -> Option<(SessionInfo, Vec<Value>)> {
        if id.is_empty() || id == "." || id.contains(['/', '\\', ':']) || id.contains("..") {
            return None;
        }
        let text = fs::read_to_string(self.dir.join(format!("{id}.jsonl"))).ok()?;
        let mut lines = text.lines();
        let info: SessionInfo = serde_json::from_str(lines.next()?).ok()?;
        if info.id != id {
            return None;
        }
        let messages = lines.filter_map(|l| serde_json::from_str(l).ok()).collect();
        Some((info, messages))
    }

    /// The kept sessions, the most recently updated first.
    pub fn list(&self) -> Vec<SessionInfo> {
        let Ok(entries) = fs::read_dir(&self.dir) else { return Vec::new() };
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

    /// The file the questions asked of the person are written to, one a line.
    pub fn asks(&self) -> PathBuf {
        self.dir.join("asks.jsonl")
    }

    /// The runs of flows that wait in the conversation `id`.
    pub fn runs(&self, id: &str) -> Runs {
        Runs::new(self.dir.join("flows").join(id))
    }

    /// The runs an older kleene kept for no conversation: still reached by a run's own name.
    pub fn old_runs(&self) -> Runs {
        Runs::new(self.dir.join("flows"))
    }

    /// Keeps a flow's whole `report` as `<name>.txt`, and says where.
    ///
    /// # Errors
    /// The folder cannot be made, or the file cannot be written.
    pub fn keep_report(&self, name: &str, report: &str) -> std::io::Result<PathBuf> {
        let reports = self.dir.join("reports");
        fs::create_dir_all(&reports)?;
        let path = reports.join(format!("{name}.txt"));
        fs::write(&path, report)?;
        Ok(path)
    }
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
        let sessions = Kept::new(tmp.path().into());
        sessions.save(&summarized, &messages).unwrap();
        sessions.save(&info("b", 20), &messages[..1]).unwrap();
        let (back, kept) = sessions.load("a").unwrap();
        assert_eq!(back, summarized);
        assert!(sessions.load("b").unwrap().0.summary.is_none());
        assert_eq!(kept, messages);
        assert_eq!(sessions.list().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert!(sessions.load("../a").is_none());
        assert_eq!(title_of("one two three four five six seven eight nine"), "one two three four five six seven eight");
    }
}
