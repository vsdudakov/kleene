//! Task-owned commits: verify the exact tree, journal intent, then publish by CAS.
mod git;
use crate::{
    Interrupt,
    artifacts::{
        CheckSpec, journal,
        snapshot::{Entry, Snapshot, digest},
    },
    checks::batch,
    config::Config,
    workspace::Patch,
};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::OpenOptionsExt;
use std::{collections::BTreeMap, fs, io::Write, path::PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("commit conflict: {0}")]
    Conflict(String),
    #[error("commit rejected: {0}")]
    Rejected(String),
    #[error("git: {0}")]
    Git(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct IndexEntry {
    mode: String,
    oid: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Intent {
    pub task: String,
    pub root: PathBuf,
    pub original_head: String,
    pub branch: String,
    pub tree: String,
    pub patch_id: String,
    pub commit: Option<String>,
    pub complete: bool,
    message: String,
    checks: Vec<CheckSpec>,
    before: BTreeMap<String, Option<IndexEntry>>,
    after: BTreeMap<String, Option<IndexEntry>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    IntentSaved,
    ObjectSaved,
    ReferencePublished,
    IndexReconciled,
}

pub struct Committer<'a> {
    config: &'a Config,
    interrupt: &'a Interrupt,
}
impl<'a> Committer<'a> {
    pub fn new(config: &'a Config, interrupt: &'a Interrupt) -> Self {
        Self { config, interrupt }
    }
    fn git(&self) -> git::Git<'_> {
        git::Git { root: &self.config.root, sandbox: self.config.sandbox.as_ref(), interrupt: self.interrupt }
    }
    fn path(&self, task: &str) -> Result<PathBuf, Error> {
        if task.is_empty() || !task.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
            return Err(Error::Rejected("Invalid task id".into()));
        }
        Ok(self.config.root.join(".kleene/commits").join(format!("{task}.json")))
    }
    pub fn commit(&self, task: &str, message: &str, patch: &Patch, checks: &[CheckSpec]) -> Result<Intent, Error> {
        self.commit_observed(task, message, patch, checks, &mut |_| Ok(()))
    }
    /// Fault boundaries allow deterministic crash/recovery tests without replacing Git.
    pub fn commit_observed(
        &self,
        task: &str,
        message: &str,
        patch: &Patch,
        checks: &[CheckSpec],
        on: &mut dyn FnMut(Boundary) -> Result<(), Error>,
    ) -> Result<Intent, Error> {
        let path = self.path(task)?;
        if path.exists() {
            let intent: Intent = journal::load(&path)?;
            if intent.patch_id != digest(&serde_json::to_vec(patch).map_err(std::io::Error::other)?)
                || intent.message != message
            {
                return Err(Error::Conflict("Task id already has a different commit intent".into()));
            }
            return self.resume_observed(task, on);
        }
        let intent = self.prepare(task, message, patch, checks)?;
        journal::save(&path, &intent)?;
        on(Boundary::IntentSaved)?;
        self.resume_observed(task, on)
    }
    fn prepare(&self, task: &str, message: &str, patch: &Patch, checks: &[CheckSpec]) -> Result<Intent, Error> {
        if patch.changes.is_empty() || checks.is_empty() || message.trim().is_empty() {
            return Err(Error::Rejected("Commit needs a task patch, message and mandatory checks".into()));
        }
        let git = self.git();
        let root = self.config.root.canonicalize()?;
        if PathBuf::from(git.run(&["rev-parse", "--show-toplevel"], None)?).canonicalize()? != root {
            return Err(Error::Rejected("Commit root must be the repository root".into()));
        }
        let original_head = git.head()?;
        let branch = git.branch()?;
        let tmp = tempfile::tempdir()?;
        let base_dir = tmp.path().join("base");
        fs::create_dir(&base_dir)?;
        let index = tmp.path().join("index");
        let base = git.materialize(&original_head, &base_dir, &index)?;
        let current = Snapshot::capture(&root)?;
        for (path, change) in &patch.changes {
            let (relative, _) = crate::workspace::paths::contained(&root, path).map_err(Error::Rejected)?;
            if relative != *path || path.split('/').any(|p| p == ".git" || p == ".kleene") {
                return Err(Error::Rejected(format!("Invalid commit path {path}")));
            }
            if !same_entry(base.files.get(path), change.before.as_ref()) {
                return Err(Error::Conflict(format!("Pre-existing changes overlap task file {path}")));
            }
            if !same_entry(current.files.get(path), change.after.as_ref()) {
                return Err(Error::Conflict(format!("Task file changed after verification: {path}")));
            }
            if let Some(entry) = &change.after {
                if entry.link {
                    return Err(Error::Rejected("Symlink patches are unsupported".into()));
                }
                reject_secret(&entry.bytes)?;
            }
        }
        let before = git.entries(patch.changes.keys().cloned(), Some(&index))?;
        if git.entries(patch.changes.keys().cloned(), None)? != before {
            return Err(Error::Conflict("Staged changes overlap the task patch".into()));
        }
        let mut after = BTreeMap::new();
        for (path, change) in &patch.changes {
            let entry = if let Some(entry) = &change.after {
                let mut blob = tempfile::NamedTempFile::new_in(tmp.path())?;
                blob.write_all(&entry.bytes)?;
                blob.flush()?;
                let oid = git.run(&["hash-object", "-w", "--", &blob.path().to_string_lossy()], None)?;
                Some(IndexEntry { mode: if entry.mode & 0o111 == 0 { "100644" } else { "100755" }.into(), oid })
            } else {
                None
            };
            after.insert(path.clone(), entry);
        }
        git.update(&index, &after)?;
        let tree = git.run(&["write-tree"], Some(&index))?;
        Ok(Intent {
            task: task.into(),
            root,
            original_head,
            branch,
            tree,
            patch_id: digest(&serde_json::to_vec(patch).map_err(std::io::Error::other)?),
            commit: None,
            complete: false,
            message: message.into(),
            checks: checks.into(),
            before,
            after,
        })
    }
    pub fn resume(&self, task: &str) -> Result<Intent, Error> {
        self.resume_observed(task, &mut |_| Ok(()))
    }
    pub fn resume_observed(
        &self,
        task: &str,
        on: &mut dyn FnMut(Boundary) -> Result<(), Error>,
    ) -> Result<Intent, Error> {
        let path = self.path(task)?;
        let mut intent: Intent = journal::load(&path)?;
        let git = self.git();
        if intent.task != task || intent.root != self.config.root.canonicalize()? || git.branch()? != intent.branch {
            return Err(Error::Conflict("Repository or target branch changed".into()));
        }
        if let Some(oid) = &intent.commit
            && (git.run(&["rev-parse", &format!("{oid}^{{tree}}")], None)? != intent.tree
                || git.run(&["rev-parse", &format!("{oid}^@")], None)? != intent.original_head)
        {
            return Err(Error::Conflict("Created commit has an unexpected tree or parent".into()));
        }
        let head = git.head()?;
        let published = intent.commit.as_ref() == Some(&head);
        if !published && (head != intent.original_head || intent.complete) {
            return Err(Error::Conflict("Target reference moved; no commit will be repeated".into()));
        }
        if !published {
            if git.index_path()?.with_extension("lock").exists() {
                return Err(Error::Conflict("Git index is locked by another operation".into()));
            }
            let snapshot = Snapshot::capture(&self.config.root)?;
            for (path, expected) in &intent.after {
                match (snapshot.files.get(path), expected) {
                    (None, None) => (),
                    (Some(entry), Some(expected)) => {
                        let full = self.config.root.join(path);
                        let oid = git.run(&["hash-object", "--no-filters", "--", &full.to_string_lossy()], None)?;
                        let mode = if entry.mode & 0o111 == 0 { "100644" } else { "100755" };
                        if oid != expected.oid || mode != expected.mode {
                            return Err(Error::Conflict(format!("Working file changed since intent: {path}")));
                        }
                    }
                    _ => return Err(Error::Conflict(format!("Working file changed since intent: {path}"))),
                }
            }
            let current = git.entries(intent.before.keys().cloned(), None)?;
            if current
                .iter()
                .any(|(path, value)| intent.before.get(path) != Some(value) && intent.after.get(path) != Some(value))
            {
                return Err(Error::Conflict("Index changed after intent creation".into()));
            }
            self.verify_tree(&intent)?;
            if intent.commit.is_none() {
                let mut message = tempfile::NamedTempFile::new()?;
                message.write_all(intent.message.as_bytes())?;
                message.flush()?;
                intent.commit = Some(git.run(
                    &[
                        "commit-tree",
                        &intent.tree,
                        "-p",
                        &intent.original_head,
                        "-F",
                        &message.path().to_string_lossy(),
                    ],
                    None,
                )?);
                journal::save(&path, &intent)?;
            }
            on(Boundary::ObjectSaved)?;
            git.run(
                &[
                    "update-ref",
                    &intent.branch,
                    intent.commit.as_deref().expect("created commit"),
                    &intent.original_head,
                ],
                None,
            )?;
            on(Boundary::ReferencePublished)?;
        }
        self.reconcile_index(&intent)?;
        on(Boundary::IndexReconciled)?;
        if git.head()? != *intent.commit.as_ref().expect("published commit") || git.branch()? != intent.branch {
            return Err(Error::Conflict("Reference moved during index reconciliation".into()));
        }
        intent.complete = true;
        journal::save(&path, &intent)?;
        Ok(intent)
    }
    fn verify_tree(&self, intent: &Intent) -> Result<(), Error> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("tree");
        fs::create_dir(&root)?;
        self.git().materialize(&intent.tree, &root, &tmp.path().join("index"))?;
        fs::create_dir_all(root.join(".kleene"))?;
        fs::write(root.join(".kleene/isolated"), b"1")?;
        crate::workspace::isolated::copy_dependencies(&self.config.root, &root)?;
        let mut config = self.config.clone();
        config.root = root;
        if let Some(s) = &mut config.sandbox {
            s.writable = vec![config.root.clone()];
        }
        let report = batch::verify(&config, &intent.checks, self.interrupt).map_err(Error::Rejected)?;
        journal::save(&self.path(&intent.task)?.with_extension("verification.json"), &report)?;
        report.require_success().map_err(Error::Rejected)
    }
    fn reconcile_index(&self, intent: &Intent) -> Result<(), Error> {
        let git = self.git();
        let index = git.index_path()?;
        let original = fs::read(&index)?;
        let current = git.entries(intent.after.keys().cloned(), None)?;
        for (path, entry) in &current {
            if intent.before.get(path) != Some(entry) && intent.after.get(path) != Some(entry) {
                return Err(Error::Conflict(format!("Index changed independently at {path}")));
            }
        }
        if current == intent.after {
            return Ok(());
        }
        let tmp = tempfile::tempdir()?;
        let next = tmp.path().join("index");
        fs::write(&next, &original)?;
        git.update(&next, &intent.after)?;
        let lock_path = index.with_extension("lock");
        let mut lock = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&lock_path)
            .map_err(|e| Error::Conflict(format!("Cannot lock index: {e}")))?;
        let mut guard = IndexLock(Some(lock_path.clone()));
        if fs::read(&index)? != original {
            return Err(Error::Conflict("Index changed while preparing reconciliation".into()));
        }
        lock.write_all(&fs::read(&next)?)?;
        lock.sync_all()?;
        fs::rename(&lock_path, &index)?;
        guard.0 = None;
        if let Some(parent) = index.parent() {
            fs::File::open(parent)?.sync_all()?;
        }
        drop(guard);
        Ok(())
    }
}
struct IndexLock(Option<PathBuf>);
impl Drop for IndexLock {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}
fn same_entry(a: Option<&Entry>, b: Option<&Entry>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.bytes == b.bytes && a.mode & 0o111 == b.mode & 0o111 && a.link == b.link,
        (None, None) => true,
        _ => false,
    }
}
fn reject_secret(bytes: &[u8]) -> Result<(), Error> {
    let text = String::from_utf8_lossy(bytes);
    if text.contains("PRIVATE KEY-----")
        || regex::Regex::new(r"\bAKIA[A-Z0-9]{16}\b").expect("secret pattern").is_match(&text)
    {
        return Err(Error::Rejected(
            "Possible private key or access key in the task patch; inspect before committing".into(),
        ));
    }
    Ok(())
}
