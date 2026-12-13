//! What a run changed: each file as it was before the run (for the summary)
//! and before the latest model edit (the rollback point).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Default)]
pub struct Changes {
    originals: BTreeMap<String, Option<String>>,
    /// Bytes, not text: a rollback puts back a file that is not UTF-8 as it was.
    checkpoint: BTreeMap<String, Option<Vec<u8>>>,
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
    ///
    /// Only a file that is not there is kept as absent. Any failure to read it as text was taken
    /// for that, and a rollback then deleted a person's Latin-1 file in place of restoring it. A
    /// file that is not text is kept for the rollback and left out of the originals, which are
    /// text; one that can not be read at all is left out of both, so nothing removes it.
    pub fn keep(&mut self, root: &Path, path: &str) {
        match fs::read(root.join(path)) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => self.record_before(path, Some(text)),
                Err(not_text) => {
                    self.checkpoint.entry(path.to_string()).or_insert_with(|| Some(not_text.into_bytes()));
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.record_before(path, None),
            Err(_) => {}
        }
    }

    /// A command changed a file: retain its observed pre-command contents.
    pub fn record_before(&mut self, path: &str, before: Option<String>) {
        self.originals.entry(path.to_string()).or_insert_with(|| before.clone());
        self.checkpoint.entry(path.to_string()).or_insert(before.map(String::into_bytes));
    }

    /// Puts the files of the last checkpoint back; returns which.
    pub fn roll_back(&mut self, root: &Path) -> Vec<String> {
        let mut restored = Vec::new();
        for (path, before) in std::mem::take(&mut self.checkpoint) {
            let full = root.join(&path);
            let done = match &before {
                Some(bytes) => fs::write(&full, bytes).is_ok(),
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

    #[test]
    fn a_file_that_is_not_text_is_put_back_by_a_rollback_and_never_taken_for_a_new_one() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let latin = b"caf\xe9\n";
        fs::write(root.join("notes.txt"), latin).unwrap();
        fs::create_dir(root.join("dir")).unwrap();
        let mut c = Changes::default();
        c.new_checkpoint();
        c.keep(root, "notes.txt");
        // It can not be read as a file at all, and it is there.
        c.keep(root, "dir");
        fs::write(root.join("notes.txt"), "cafe\n").unwrap();
        assert!(!c.originals().contains_key("notes.txt"), "it existed: it is not a file this run created");
        assert!(!c.originals().contains_key("dir"));
        assert_eq!(c.roll_back(root), ["notes.txt"]);
        assert_eq!(fs::read(root.join("notes.txt")).unwrap(), latin);
        assert!(root.join("dir").is_dir());
    }
}
