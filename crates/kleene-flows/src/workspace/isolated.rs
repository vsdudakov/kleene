//! Isolated input trees and optimistic, serial patch publication.
use crate::artifacts::snapshot::{Entry, Snapshot};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

pub trait Workspace {
    fn root(&self) -> &Path;
    fn snapshot(&self) -> io::Result<Snapshot> {
        Snapshot::capture(self.root())
    }
}
pub struct ProjectTree(pub PathBuf);
impl Workspace for ProjectTree {
    fn root(&self) -> &Path {
        &self.0
    }
}
pub struct ScratchCopy {
    dir: tempfile::TempDir,
    pub base: Snapshot,
}
impl Workspace for ScratchCopy {
    fn snapshot(&self) -> io::Result<Snapshot> {
        Snapshot::capture_with_inputs(self.root(), self.base.files.keys())
    }
    fn root(&self) -> &Path {
        self.dir.path()
    }
}
impl ScratchCopy {
    pub fn from_snapshot(base: &Snapshot) -> io::Result<Self> {
        let dir = tempfile::Builder::new().prefix("kleene-branch-").tempdir()?;
        base.materialize(dir.path())?;
        fs::create_dir_all(dir.path().join(".kleene"))?;
        fs::write(dir.path().join(".kleene/isolated"), b"1")?;
        Ok(Self { dir, base: base.clone() })
    }
    /// Existing Node dependencies are copied privately, including internal links.
    /// Build products and virtual environments are deliberately not reused.
    pub fn copy_dependencies(&self, project: &Path) -> io::Result<()> {
        copy_dependencies(project, self.root())
    }
    pub fn patch(&self) -> io::Result<Patch> {
        Ok(Patch::between(&self.base, &self.snapshot()?))
    }
}
pub(crate) fn copy_dependencies(project: &Path, destination: &Path) -> io::Result<()> {
    let source = project.join("node_modules");
    if !source.is_dir() {
        return Ok(());
    }
    let source = source.canonicalize()?;
    copy_dependency_tree(&source, &source, &destination.join("node_modules"))
}
fn copy_dependency_tree(boundary: &Path, from: &Path, to: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        let resolved = from.canonicalize()?;
        let relative = resolved
            .strip_prefix(boundary)
            .map_err(|_| io::Error::other("dependency link leaves its captured directory"))?;
        let mut target_root = to.to_path_buf();
        for _ in from.strip_prefix(boundary).map_err(io::Error::other)?.components() {
            target_root.pop();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target_root.join(relative), to)?;
        #[cfg(windows)]
        if resolved.is_dir() {
            std::os::windows::fs::symlink_dir(target_root.join(relative), to)?;
        } else {
            std::os::windows::fs::symlink_file(target_root.join(relative), to)?;
        }
    } else if meta.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_dependency_tree(boundary, &entry.path(), &to.join(entry.file_name()))?;
        }
    } else if meta.is_file() {
        fs::copy(from, to)?;
    } else {
        return Err(io::Error::other("unsupported dependency input"));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub before: Option<Entry>,
    pub after: Option<Entry>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Patch {
    pub base: String,
    pub changes: BTreeMap<String, Change>,
}
impl Patch {
    pub fn between(base: &Snapshot, after: &Snapshot) -> Self {
        let paths: BTreeSet<_> = base.files.keys().chain(after.files.keys()).collect();
        let changes = paths
            .into_iter()
            .filter_map(|path| {
                let (before, after) = (base.files.get(path), after.files.get(path));
                (before != after).then(|| (path.clone(), Change { before: before.cloned(), after: after.cloned() }))
            })
            .collect();
        Self { base: base.id.clone(), changes }
    }
    pub fn conflicts(&self, current: &Snapshot) -> Vec<String> {
        self.changes
            .iter()
            .filter(|(path, c)| current.files.get(*path) != c.before.as_ref())
            .map(|(p, _)| p.clone())
            .collect()
    }
    pub fn require_scope(&self, files: &[String]) -> Result<(), String> {
        if let Some(path) = self.changes.keys().find(|path| !files.contains(path)) {
            return Err(format!("branch changed a file outside its assigned scope: {path}"));
        }
        Ok(())
    }
    /// Callers authorize every path before publication. All conflicts and paths
    /// are checked before the first write; an I/O failure explicitly reports
    /// which files were applied instead of pretending the merge was atomic.
    pub fn apply(&self, workspace: &impl Workspace) -> Result<Vec<String>, MergeError> {
        let current = workspace.snapshot().map_err(|e| MergeError::Io { applied: vec![], message: e.to_string() })?;
        let conflicts = self.conflicts(&current);
        if !conflicts.is_empty() {
            return Err(MergeError::Conflict(conflicts));
        }
        let mut paths = Vec::new();
        for (path, change) in &self.changes {
            let (_, full) = super::paths::contained(workspace.root(), path)
                .map_err(|message| MergeError::Io { applied: vec![], message })?;
            if change.after.as_ref().is_some_and(|e| e.link) {
                return Err(MergeError::Conflict(vec![path.clone()]));
            }
            paths.push((path, full, change));
        }
        let mut applied = Vec::new();
        for (path, full, change) in paths {
            let written = (|| -> io::Result<()> {
                if let Some(entry) = &change.after {
                    if let Some(parent) = full.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(&full, &entry.bytes)?;
                    crate::process::set_mode(&full, entry.mode)?;
                } else {
                    fs::remove_file(&full)?;
                }
                Ok(())
            })();
            if let Err(e) = written {
                return Err(MergeError::Io { applied, message: e.to_string() });
            }
            applied.push(path.clone());
        }
        Ok(applied)
    }
}
#[derive(Debug, thiserror::Error)]
pub enum MergeError {
    #[error("merge_conflict: {0:?}")]
    Conflict(Vec<String>),
    #[error("partial merge ({applied:?}): {message}")]
    Io { applied: Vec<String>, message: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn branches_share_a_base_but_never_build_output_or_writes() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a"), "old").unwrap();
        let base = Snapshot::capture(root.path()).unwrap();
        let a = ScratchCopy::from_snapshot(&base).unwrap();
        let b = ScratchCopy::from_snapshot(&base).unwrap();
        fs::create_dir(a.root().join("target")).unwrap();
        fs::write(a.root().join("target/result"), "a").unwrap();
        fs::write(a.root().join("a"), "new").unwrap();
        assert!(!b.root().join("target").exists());
        assert_eq!(fs::read_to_string(root.path().join("a")).unwrap(), "old");
        let patch = a.patch().unwrap();
        assert!(patch.require_scope(&["b".into()]).is_err());
        patch.apply(&ProjectTree(root.path().into())).unwrap();
        assert!(matches!(patch.apply(&ProjectTree(root.path().into())), Err(MergeError::Conflict(_))));
    }
    #[test]
    fn dependency_links_are_retargeted_inside_the_copy() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("node_modules/.bin")).unwrap();
        fs::create_dir_all(root.path().join("node_modules/pkg")).unwrap();
        fs::write(root.path().join("node_modules/pkg/tool"), "old").unwrap();
        std::os::unix::fs::symlink("../pkg/tool", root.path().join("node_modules/.bin/tool")).unwrap();
        let base = Snapshot::capture(root.path()).unwrap();
        let copy = ScratchCopy::from_snapshot(&base).unwrap();
        copy.copy_dependencies(root.path()).unwrap();
        fs::write(copy.root().join("node_modules/.bin/tool"), "new").unwrap();
        assert_eq!(fs::read_to_string(root.path().join("node_modules/pkg/tool")).unwrap(), "old");
    }

    #[test]
    fn conflicts_never_apply_the_nonconflicting_half() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a"), "a").unwrap();
        fs::write(root.path().join("b"), "b").unwrap();
        let base = Snapshot::capture(root.path()).unwrap();
        let branch = ScratchCopy::from_snapshot(&base).unwrap();
        fs::write(branch.root().join("a"), "A").unwrap();
        fs::write(branch.root().join("b"), "B").unwrap();
        let patch = branch.patch().unwrap();
        fs::write(root.path().join("b"), "external").unwrap();
        assert!(patch.apply(&ProjectTree(root.path().into())).is_err());
        assert_eq!(fs::read_to_string(root.path().join("a")).unwrap(), "a");
    }
}
