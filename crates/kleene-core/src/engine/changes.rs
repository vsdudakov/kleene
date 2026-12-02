//! What a run changed: each file as it was before the run (for the summary)
//! and before the latest model edit (the rollback point).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Default)]
pub struct Changes {
    originals: BTreeMap<String, Option<String>>,
    checkpoint: BTreeMap<String, Option<String>>,
}

impl Changes {
    /// Every file the run touched, as it was before the run (`None`: it did not exist).
    pub fn originals(&self) -> &BTreeMap<String, Option<String>> {
        &self.originals
    }

    /// A new rollback point: the next edits are undone together.
    pub fn new_checkpoint(&mut self) {
        self.checkpoint.clear();
    }

    /// Keeps `path` as it is now, before an edit may change it.
    pub fn keep(&mut self, root: &Path, path: &str) {
        let now = fs::read_to_string(root.join(path)).ok();
        self.record_before(path, now);
    }

    /// A command changed a file: retain its observed pre-command contents.
    pub fn record_before(&mut self, path: &str, before: Option<String>) {
        self.originals.entry(path.to_string()).or_insert_with(|| before.clone());
        self.checkpoint.entry(path.to_string()).or_insert(before);
    }

    /// Puts the files of the last checkpoint back; returns which.
    pub fn roll_back(&mut self, root: &Path) -> Vec<String> {
        let mut restored = Vec::new();
        for (path, before) in std::mem::take(&mut self.checkpoint) {
            let full = root.join(&path);
            let done = match &before {
                Some(text) => fs::write(&full, text).is_ok(),
                None => fs::remove_file(&full).is_ok(),
            };
            if done {
                restored.push(path);
            }
        }
        restored
    }

    /// Files that differ from how they were before the run, with lines added and removed.
    pub fn changed(&self, root: &Path) -> Vec<(String, usize, usize)> {
        self.originals
            .iter()
            .filter_map(|(path, before)| {
                let now = fs::read_to_string(root.join(path)).ok();
                (now != *before).then(|| {
                    let (added, removed) = line_changes(before.as_deref().unwrap_or(""), now.as_deref().unwrap_or(""));
                    (path.clone(), added, removed)
                })
            })
            .collect()
    }
}

/// Lines added and removed between two texts, counted as multisets.
pub fn line_changes(before: &str, after: &str) -> (usize, usize) {
    let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
    for l in before.lines() {
        *counts.entry(l).or_default() -= 1;
    }
    for l in after.lines() {
        *counts.entry(l).or_default() += 1;
    }
    let added = counts.values().filter(|&&c| c > 0).sum::<i64>() as usize;
    let removed = counts.values().filter(|&&c| c < 0).map(|c| -c).sum::<i64>() as usize;
    (added, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolls_back_the_last_checkpoint_and_reports_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("a.rs"), "one\ntwo\n").unwrap();
        let mut c = Changes::default();
        c.new_checkpoint();
        c.keep(root, "a.rs");
        fs::write(root.join("a.rs"), "one\nTWO\n").unwrap();
        c.new_checkpoint();
        c.keep(root, "a.rs");
        c.keep(root, "new.rs");
        fs::write(root.join("a.rs"), "broken").unwrap();
        fs::write(root.join("new.rs"), "x").unwrap();
        assert_eq!(c.roll_back(root), ["a.rs", "new.rs"]);
        assert_eq!(fs::read_to_string(root.join("a.rs")).unwrap(), "one\nTWO\n");
        assert!(!root.join("new.rs").exists());
        assert_eq!(c.changed(root), [("a.rs".to_string(), 1, 1)]);
    }
}
