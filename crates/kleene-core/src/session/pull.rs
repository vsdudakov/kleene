//! A review of a pull request of this very repository, while another branch is
//! checked out: the review runs in a temporary worktree at the PR's head, so
//! it sees the PR's own source, and the person's branch, index and
//! uncommitted changes are never touched.

use super::{Event, Interrupt, Io, RunResult, Session, Shared};
use crate::code_index::AstIndex;
use crate::engine::harness::review::{github_repo, named_pull};
use crate::events::Tone;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const GIT_TIMEOUT: Duration = Duration::from_secs(120);

/// A temporary worktree, removed with its registration when dropped.
struct Worktree {
    repo: PathBuf,
    path: PathBuf,
}

impl Drop for Worktree {
    fn drop(&mut self) {
        let path = self.path.to_string_lossy().into_owned();
        let quiet = Interrupt::default();
        let removed = crate::process::run(
            crate::process::program("git", &["worktree", "remove", "--force", &path], &self.repo),
            GIT_TIMEOUT,
            &quiet,
        );
        if !removed.is_ok_and(|o| o.success()) {
            let _ = std::fs::remove_dir_all(&self.path);
            let _ = crate::process::run(
                crate::process::program("git", &["worktree", "prune"], &self.repo),
                GIT_TIMEOUT,
                &quiet,
            );
        }
    }
}

/// Passes events on, but holds the run's end until the worktree is removed:
/// a front end may exit as soon as it sees it.
struct HoldEnd<'a> {
    inner: &'a mut dyn Io,
    held: Vec<Event>,
}

impl Io for HoldEnd<'_> {
    fn emit(&mut self, event: Event) {
        if matches!(event, Event::RunFinished { .. }) {
            self.held.push(event);
        } else {
            self.inner.emit(event);
        }
    }
    fn answer(&mut self, id: u64) -> crate::events::Answer {
        self.inner.answer(id)
    }
    fn mode(&mut self) -> crate::config::Mode {
        self.inner.mode()
    }
}

fn git(root: &Path, args: &[&str], interrupt: &Interrupt) -> Option<String> {
    let out = crate::process::run(crate::process::program("git", args, root), GIT_TIMEOUT, interrupt).ok()?;
    out.success().then(|| out.text.trim().to_string())
}

impl Session {
    /// Runs a review of a linked pull request of this repository at the PR's
    /// head, when the checkout is elsewhere. `None` when the review should run
    /// here as usual: no link, another repository, already at the head, or the
    /// head could not be fetched (the review then says it saw the diff alone).
    pub(super) fn review_pull_elsewhere(
        &mut self,
        task: &str,
        io: &mut dyn Io,
        interrupt: &Interrupt,
    ) -> Option<RunResult> {
        let (repo, number, _) = named_pull(task)?;
        let root = self.config.root.clone();
        let origin = git(&root, &["remote", "get-url", "origin"], interrupt)?;
        if !github_repo(&origin)?.eq_ignore_ascii_case(&repo) {
            return None;
        }
        let refspec = format!("pull/{number}/head");
        git(&root, &["fetch", "-q", "origin", &refspec], interrupt)?;
        let head = git(&root, &["rev-parse", "FETCH_HEAD"], interrupt)?;
        if git(&root, &["rev-parse", "HEAD"], interrupt).as_deref() == Some(head.as_str()) {
            return None;
        }
        let name = format!("kleene-pr-{}-{number}-{}", repo.replace('/', "-"), &head[..head.len().min(12)]);
        let path = std::env::temp_dir().join(name);
        if path.exists() {
            let _ = git(&root, &["worktree", "remove", "--force", &path.to_string_lossy()], interrupt);
            let _ = std::fs::remove_dir_all(&path);
        }
        git(&root, &["worktree", "add", "-q", "--detach", &path.to_string_lossy(), &head], interrupt)?;
        let worktree = Worktree { repo: root, path };
        io.emit(Event::Note {
            tone: Tone::Info,
            text: format!(
                "Reviewing {repo}#{number} in a temporary checkout of its head ({}); your branch and changes stay as they are.",
                &head[..head.len().min(8)]
            ),
        });
        let mut config = self.config.clone();
        config.root.clone_from(&worktree.path);
        config.sessions_dir = None;
        let shared = Shared::from_parts(&config, self.shared.model(), Arc::new(AstIndex::prepare(&worktree.path)));
        let mut child = Session::with_shared(config, &shared, Vec::new());
        child.permissions = self.permissions.clone();
        let mut hold = HoldEnd { inner: io, held: Vec::new() };
        let result = child.run_primitive("review", task, None, &mut hold, interrupt, None);
        drop(worktree);
        for event in hold.held {
            hold.inner.emit(event);
        }
        Some(result)
    }
}
