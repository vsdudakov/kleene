//! Git plumbing with literal arguments and private indexes.
use super::{Error, IndexEntry};
use crate::{Interrupt, artifacts::snapshot::Snapshot, process, sandbox::Sandbox};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) struct Git<'a> {
    pub root: &'a Path,
    pub sandbox: Option<&'a Sandbox>,
    pub interrupt: &'a Interrupt,
}
impl Git<'_> {
    pub fn run(&self, args: &[&str], index: Option<&Path>) -> Result<String, Error> {
        let mut command = self
            .sandbox
            .map_or_else(|| process::program("git", args, self.root), |s| s.program("git", args, self.root));
        for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            command.env_remove(name);
        }
        if let Some(index) = index {
            command.env("GIT_INDEX_FILE", index);
        }
        let output = process::run(command, Duration::from_secs(30), self.interrupt)?;
        if !output.success() {
            return Err(Error::Git(output.text));
        }
        Ok(output.text.trim_end_matches('\n').into())
    }
    pub fn branch(&self) -> Result<String, Error> {
        self.run(&["symbolic-ref", "--quiet", "HEAD"], None)
    }
    pub fn head(&self) -> Result<String, Error> {
        self.run(&["rev-parse", "--verify", "HEAD"], None)
    }
    pub fn index_path(&self) -> Result<PathBuf, Error> {
        Ok(self.root.join(self.run(&["rev-parse", "--git-path", "index"], None)?))
    }
    pub fn entries(
        &self,
        paths: impl Iterator<Item = String>,
        index: Option<&Path>,
    ) -> Result<BTreeMap<String, Option<IndexEntry>>, Error> {
        let mut entries = BTreeMap::new();
        for path in paths {
            let text = self.run(&["ls-files", "--stage", "-z", "--", &path], index)?;
            let lines: Vec<_> = text.split('\0').filter(|s| !s.is_empty()).collect();
            let entry = if lines.is_empty() {
                None
            } else {
                if lines.len() != 1 {
                    return Err(Error::Conflict(format!("Unmerged index path {path}")));
                }
                let (header, named) =
                    lines[0].split_once('\t').ok_or_else(|| Error::Git("Invalid index entry".into()))?;
                let parts: Vec<_> = header.split_whitespace().collect();
                if parts.len() != 3 || parts[2] != "0" || named != path {
                    return Err(Error::Conflict(format!("Ambiguous index path {path}")));
                }
                Some(IndexEntry { mode: parts[0].into(), oid: parts[1].into() })
            };
            entries.insert(path, entry);
        }
        Ok(entries)
    }
    pub fn update(&self, index: &Path, entries: &BTreeMap<String, Option<IndexEntry>>) -> Result<(), Error> {
        for (path, entry) in entries {
            match entry {
                Some(e) => {
                    self.run(&["update-index", "--add", "--cacheinfo", &e.mode, &e.oid, path], Some(index))?;
                }
                None => {
                    self.run(&["update-index", "--force-remove", "--", path], Some(index))?;
                }
            }
        }
        Ok(())
    }
    pub fn materialize(&self, tree: &str, destination: &Path, index: &Path) -> Result<Snapshot, Error> {
        self.run(&["read-tree", tree], Some(index))?;
        let prefix = format!("{}/", destination.display());
        self.run(&["checkout-index", "--all", &format!("--prefix={prefix}")], Some(index))?;
        Ok(Snapshot::capture(destination)?)
    }
}
