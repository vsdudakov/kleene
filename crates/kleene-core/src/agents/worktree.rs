//! The Git worktree a background agent works in, and what it changed there.

use super::turn_of;

/// An agent's Git worktree: its folder, its branch, and the commit it began at.
pub(crate) struct Worktree {
    pub(crate) path: std::path::PathBuf,
    pub(crate) branch: String,
    pub(crate) base: String,
}

/// `git -C <at> <args>`, when it succeeds.
pub(super) fn git(at: &std::path::Path, args: &[&str]) -> Option<std::process::Output> {
    std::process::Command::new("git")
        .arg("-C")
        .arg(at)
        .args(args)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())
}

/// A Git worktree of its own for agent `id`, on a new branch, under `root/.kleene/worktrees`. None when `root` is
/// not the top of a Git repository with a commit, or Git refuses.
pub(super) fn worktree(root: &std::path::Path, id: u32) -> Option<Worktree> {
    let base = git(root, &["rev-parse", "--verify", "HEAD"])?;
    let base = String::from_utf8_lossy(&base.stdout).trim().to_string();
    let top = git(root, &["rev-parse", "--show-toplevel"])?;
    let top = std::path::PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    if top.canonicalize().ok()? != root.canonicalize().ok()? {
        return None;
    }
    let name = turn_of(id);
    let path = root.join(".kleene").join("worktrees").join(&name);
    let branch = format!("worktree-{name}");
    git(root, &["worktree", "add", path.to_str()?, "-b", &branch])?;
    Some(Worktree { path, branch, base })
}

impl Worktree {
    /// One isolated checkout per sequential flow, retained across waits. A missing checkout on resume
    /// must never silently turn a review into a review of the original HEAD.
    pub(crate) fn flow(root: &std::path::Path, run: &str, base: Option<&str>) -> Result<Option<Self>, String> {
        if !run.chars().all(|c| c.is_alphanumeric() || c == '-') {
            return Err("Invalid run name".into());
        }
        let name = format!("flow-{run}");
        let path = root.join(".kleene/worktrees").join(&name);
        let branch = format!("worktree-{name}");
        if let Some(base) = base {
            let current = git(&path, &["symbolic-ref", "--short", "HEAD"]);
            if current.is_none_or(|out| String::from_utf8_lossy(&out.stdout).trim() != branch) {
                return Err(format!("Restore the flow checkout {} on {branch} before resuming.", path.display()));
            }
            return Ok(Some(Self { path, branch, base: base.into() }));
        }
        let Some(head) = git(root, &["rev-parse", "--verify", "HEAD"]) else { return Ok(None) };
        if !git(root, &["rev-parse", "--show-toplevel"]).is_some_and(|out| {
            std::path::Path::new(String::from_utf8_lossy(&out.stdout).trim()).canonicalize().ok()
                == root.canonicalize().ok()
        }) {
            return Ok(None);
        }
        let base = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        let tree = Self { path, branch, base };
        let at = tree.path.to_str().ok_or("Invalid flow checkout path")?;
        git(root, &["worktree", "add", "-b", &tree.branch, at, &tree.base])
            .ok_or_else(|| format!("Cannot create flow checkout {at}"))?;
        // Stream the patch through a file so large binary changes stay out of the model and process heap.
        let snapshot = || -> Option<()> {
            let patch = tempfile::NamedTempFile::new().ok()?;
            let file = patch.path().to_str()?;
            git(
                root,
                &["diff", "--no-ext-diff", "--no-textconv", "--binary", "--output", file, &tree.base, "--", "."],
            )?;
            if patch.as_file().metadata().ok()?.len() > 0 {
                git(&tree.path, &["apply", "--whitespace=nowarn", file])?;
            }
            // (The files Git does not follow yet and does not ignore: a specification written a minute ago, a new
            // source file. The flow's input named one, and its agent found no such file where it worked.)
            let new = git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
            for name in new.stdout.split(|byte| *byte == 0).filter(|name| !name.is_empty()) {
                let name = std::path::Path::new(std::str::from_utf8(name).ok()?);
                let (from, to) = (root.join(name), tree.path.join(name));
                // (What is under kleene's own folder is its runs and checkouts, this one among them.)
                let Ok(kind) = from.symlink_metadata().map(|meta| meta.file_type()) else { continue };
                if name.starts_with(".kleene") || !(kind.is_file() || kind.is_symlink()) {
                    continue;
                }
                std::fs::create_dir_all(to.parent()?).ok()?;
                // (A link stays a link, to a folder or to nothing too: copied as what it leads to, the checkout
                // was not the project.)
                #[cfg(unix)]
                if kind.is_symlink() {
                    std::os::unix::fs::symlink(std::fs::read_link(&from).ok()?, &to).ok()?;
                    continue;
                }
                std::fs::copy(&from, &to).ok()?;
            }
            Some(())
        };
        if snapshot().is_none() {
            tree.remove_if_unused(root);
            return Err("Could not copy the project's uncommitted changes into the flow checkout".into());
        }
        Ok(Some(tree))
    }

    /// Removes it and its branch, of the repository at `root`, when the agent left nothing there: no commit over
    /// the one it began at, no file changed or new.
    pub(crate) fn remove_if_unused(&self, root: &std::path::Path) {
        // (Both where it is and its branch: an agent may have committed there, then gone back to look at the base.)
        let at = |rev: &str| git(&self.path, &["rev-parse", rev]);
        let unchanged = [at("HEAD"), at(&format!("refs/heads/{}", self.branch))]
            .iter()
            .all(|rev| rev.as_ref().is_some_and(|rev| String::from_utf8_lossy(&rev.stdout).trim() == self.base));
        let clean = git(&self.path, &["status", "--porcelain"]).is_some_and(|status| status.stdout.is_empty());
        if unchanged && clean && git(root, &["worktree", "remove", &self.path.to_string_lossy()]).is_some() {
            git(root, &["branch", "-D", &self.branch]);
        }
    }
}
