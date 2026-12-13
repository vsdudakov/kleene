//! Work that goes to a pull request, and the review of one, is done in a worktree of its own beside the
//! repository, as the projects' own procedures ask ("Dev worktree `../callbear-<fix-description>`", "Review
//! worktree `../review-<N>`"): the person's checkout is never switched to kleene's branch, nor to the branch of a
//! pull request, and a review reads the pull request's whole source, not only its diff.
use super::{Event, Interrupt, Io, RunResult, Session, Tone};
use std::path::{Path, PathBuf};

/// Where a request is worked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    /// The review of pull request N: its head, read only.
    Review(u64),
    /// A change to pull request N, on its branch.
    Pull(u64, String),
    /// A change for a new pull request, from the default branch as the remote has it.
    New(String),
}

/// A worktree made or found for a request.
pub(super) struct Tree {
    pub path: PathBuf,
    /// The folder kleene works in: the worktree's counterpart of the session's root.
    pub root: PathBuf,
    /// Made by this request (a review's is taken away after it).
    pub made: bool,
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out =
        std::process::Command::new("git").args(args).current_dir(root).output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// The GitHub repository (`owner/name`) of the checkout at `root`, when its `origin` is on GitHub.
fn github(root: &Path) -> Option<String> {
    let url = git(root, &["config", "--get", "remote.origin.url"]).ok()?;
    crate::engine::harness::review::github_repo(&url)
}

/// Where the request is worked, when not in the person's checkout: a review of a pull request of this
/// repository, or a change that goes to a pull request while the checkout is not on its branch. Only for a
/// GitHub repository (pull requests are GitHub's here).
pub(super) fn place(root: &Path, review: bool, pull: bool, task: &str) -> Option<Place> {
    if !review && !pull {
        return None;
    }
    let repo = github(root)?;
    let named = crate::engine::harness::review::named_pull(task).filter(|(r, _, _)| r.eq_ignore_ascii_case(&repo));
    let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).ok()?;
    if review {
        let (_, number, _) = named?;
        return Some(Place::Review(number));
    }
    if let Some((_, number, _)) = named {
        let head = std::process::Command::new("gh")
            .args(["pr", "view", &number.to_string(), "--repo", &repo, "--json", "headRefName", "--jq", ".headRefName"])
            .current_dir(root)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|h| !h.is_empty())?;
        return (head != branch).then_some(Place::Pull(number, head));
    }
    let default = git(root, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .ok()
        .and_then(|r| r.strip_prefix("origin/").map(str::to_string))
        .unwrap_or_else(|| "main".into());
    (branch == "HEAD" || branch == default).then_some(Place::New(default))
}

/// The project's own names for its worktrees, from the backquoted `../…` paths its instruction files give:
/// `(review, pull, new)`, each with `<…>` placeholders.
fn patterns(root: &Path, files: &[PathBuf]) -> (Option<String>, Option<String>, Option<String>) {
    let mut found = (None, None, None);
    let mut texts: Vec<String> = files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
    texts.push(crate::outward::guidance(files, root, &["worktree", "worktrees", "rules"], 60_000));
    for text in texts {
        for quoted in text.split('`').skip(1).step_by(2) {
            let Some(name) = quoted.strip_prefix("../") else { continue };
            if !name.contains('<') || name.contains('/') || name.contains(' ') {
                continue;
            }
            let lower = name.to_lowercase();
            let slot = if lower.contains("review") {
                &mut found.0
            } else if lower.contains("pr-<") || lower.contains("-pr") {
                &mut found.1
            } else {
                &mut found.2
            };
            slot.get_or_insert_with(|| name.to_string());
        }
    }
    found
}

/// `pattern` with its `<N>`-like placeholder made `number` and any other made `words`.
fn fill(pattern: &str, number: Option<u64>, words: &str) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else { break };
        let inner = rest[start + 1..start + end].to_lowercase();
        match number {
            Some(n) if matches!(inner.as_str(), "n" | "number" | "pr" | "num") => out.push_str(&n.to_string()),
            _ => out.push_str(words),
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

/// A name a folder and a branch can both take.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// A folder beside `top` named `name`, or with a number after it when that one is taken by something else.
fn free(top: &Path, name: &str) -> PathBuf {
    let parent = top.parent().unwrap_or(top);
    let first = parent.join(name);
    if !first.exists() {
        return first;
    }
    (2..100).map(|n| parent.join(format!("{name}-{n}"))).find(|p| !p.exists()).unwrap_or(first)
}

/// The worktree for `place`: made beside the repository, or the one that already holds the branch.
pub(super) fn make(root: &Path, instructions: &[PathBuf], place: &Place) -> Result<Tree, String> {
    let top = PathBuf::from(git(root, &["rev-parse", "--show-toplevel"])?);
    let inside = root.canonicalize().ok().and_then(|r| {
        let top = top.canonicalize().ok()?;
        r.strip_prefix(&top).ok().map(Path::to_path_buf)
    });
    let inside = inside.unwrap_or_default();
    let name = github(root)
        .and_then(|r| r.rsplit('/').next().map(str::to_string))
        .unwrap_or_else(|| top.file_name().map_or_else(|| "repo".into(), |n| n.to_string_lossy().to_string()));
    let (review, pull, new) = patterns(&top, instructions);
    let tree = |path: PathBuf, made: bool| Tree { root: path.join(&inside), path, made };
    match place {
        Place::Review(number) => {
            git(&top, &["fetch", "-q", "origin", &format!("pull/{number}/head")])?;
            let head = git(&top, &["rev-parse", "FETCH_HEAD"])?;
            let wanted = review.map_or_else(|| format!("{name}-review-{number}"), |p| fill(&p, Some(*number), &name));
            let path = top.parent().unwrap_or(&top).join(&wanted);
            // (A clean worktree of this repository by that name is the earlier review's: it moves to this head.)
            if path.exists()
                && git(&path, &["status", "--porcelain"]).is_ok_and(|s| s.is_empty())
                && git(&path, &["checkout", "-q", "--detach", &head]).is_ok()
            {
                return Ok(tree(path, false));
            }
            let path = free(&top, &wanted);
            git(&top, &["worktree", "add", "-q", "--detach", &path.to_string_lossy(), &head])?;
            Ok(tree(path, true))
        }
        Place::Pull(number, head) => {
            let _ = git(&top, &["fetch", "-q", "origin", head]);
            let list = git(&top, &["worktree", "list", "--porcelain"])?;
            let mut at = None;
            for block in list.split("\n\n") {
                let path = block.lines().find_map(|l| l.strip_prefix("worktree "));
                if block.lines().any(|l| l == format!("branch refs/heads/{head}")) {
                    at = path.map(PathBuf::from);
                }
            }
            if let Some(path) = at {
                return Ok(tree(path, false));
            }
            let wanted = pull.map_or_else(|| format!("{name}-pr-{number}"), |p| fill(&p, Some(*number), &name));
            let path = free(&top, &wanted);
            let path_text = path.to_string_lossy().to_string();
            if git(&top, &["rev-parse", "--verify", "-q", &format!("refs/heads/{head}")]).is_ok() {
                git(&top, &["worktree", "add", "-q", &path_text, head])?;
                let _ = git(&path, &["merge", "-q", "--ff-only", &format!("origin/{head}")]);
            } else {
                git(&top, &["worktree", "add", "-q", "-b", head, &path_text, &format!("origin/{head}")])?;
            }
            Ok(tree(path, true))
        }
        Place::New(default) => {
            let _ = git(&top, &["fetch", "-q", "origin", default]);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() % 1_000_000);
            let wanted =
                new.map_or_else(|| format!("{name}-kleene-{stamp}"), |p| fill(&p, None, &format!("kleene-{stamp}")));
            let path = free(&top, &wanted);
            git(&top, &["worktree", "add", "-q", "--detach", &path.to_string_lossy(), &format!("origin/{default}")])?;
            Ok(tree(path, true))
        }
    }
}

impl Session {
    /// Runs `flow_name` on `task` in the worktree `place` asks for, with the conversation, permissions and
    /// routing of this session: the person's checkout stays as it is. Says where the work is.
    pub(super) fn run_in_worktree(
        &mut self,
        place: &Place,
        flow_name: &str,
        task: &str,
        io: &mut dyn Io,
        interrupt: &Interrupt,
    ) -> Option<RunResult> {
        let tree = match make(&self.config.root, &self.config.instructions, place) {
            Ok(tree) => tree,
            Err(why) => {
                let text = format!("No worktree could be made, so the work is done here: {why}");
                io.emit(Event::Note { tone: Tone::Warning, text });
                return None;
            }
        };
        let what = match place {
            Place::Review(n) => format!("the head of pull request {n}, read only"),
            Place::Pull(n, head) => format!("the branch `{head}` of pull request {n}"),
            Place::New(default) => format!("a fresh `origin/{default}`; your checkout is not touched"),
        };
        io.emit(Event::Note {
            tone: Tone::Info,
            text: format!("Working in the worktree {}: {what}.", tree.path.display()),
        });
        if !matches!(place, Place::Review(_)) {
            self.carry_earlier_turns(&tree.root, io);
        }
        let mut config = self.config.clone();
        config.root.clone_from(&tree.root);
        let mut inner = Session::with_shared(config, &self.shared, Vec::new());
        inner.in_worktree = true;
        inner.holder = self.holder;
        inner.permissions = self.permissions.clone();
        inner.routed_intent = self.routed_intent;
        inner.routed_publish = self.routed_publish.clone();
        inner.kept_review.clone_from(&self.kept_review);
        inner.spent = self.spent;
        inner.reviewer.clone_from(&self.reviewer);
        inner.flow_models.clone_from(&self.flow_models);
        inner.continue_history(self.history());
        let result = inner.run(flow_name, task, io, interrupt);
        self.permissions = inner.permissions;
        self.routed_intent = inner.routed_intent;
        self.routed_publish = inner.routed_publish;
        self.kept_review = inner.kept_review;
        self.after_worktree(place, &tree, io);
        Some(result)
    }

    /// The files this conversation's earlier turns changed here, still changed, put in the worktree too: a
    /// change asked for in one message and sent as a pull request in the next is all of it.
    fn carry_earlier_turns(&self, into: &Path, io: &mut dyn Io) {
        let files: Vec<String> = super::lock(&self.history)
            .turns
            .iter()
            .flat_map(|t| t.before.keys().cloned())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let root = &self.config.root;
        let changed: Vec<String> = files
            .into_iter()
            .filter(|f| git(root, &["status", "--porcelain", "--", f]).is_ok_and(|s| !s.is_empty()))
            .collect();
        if changed.is_empty() {
            return;
        }
        let _ = git(
            root,
            &["add", "-N", "--"].iter().copied().chain(changed.iter().map(String::as_str)).collect::<Vec<_>>(),
        );
        let mut args = vec!["diff", "--binary", "HEAD", "--"];
        args.extend(changed.iter().map(String::as_str));
        let carried = git(root, &args).and_then(|patch| {
            let file = std::env::temp_dir().join(format!("kleene-carry-{}.patch", std::process::id()));
            std::fs::write(&file, format!("{patch}\n")).map_err(|e| e.to_string())?;
            let applied = git(into, &["apply", "--3way", &file.to_string_lossy()]);
            let _ = std::fs::remove_file(&file);
            applied
        });
        let text = match carried {
            Ok(_) => format!(
                "Carried into the worktree what this conversation changed before: {} (still changed in your checkout too).",
                changed.join(", ")
            ),
            Err(why) => format!("What this conversation changed before could not be carried into the worktree: {why}"),
        };
        io.emit(Event::Note { tone: Tone::Info, text });
    }

    /// A review's worktree made for it is taken away when it is clean; a new change's is named after its branch.
    fn after_worktree(&self, place: &Place, tree: &Tree, io: &mut dyn Io) {
        let top = &self.config.root;
        match place {
            Place::Review(_) if tree.made => {
                let _ = git(top, &["worktree", "remove", &tree.path.to_string_lossy()]);
            }
            Place::New(_) => {
                let Ok(branch) = git(&tree.path, &["rev-parse", "--abbrev-ref", "HEAD"]) else { return };
                if branch == "HEAD" {
                    return;
                }
                let tail = plain(branch.rsplit('/').next().unwrap_or(&branch));
                let (_, _, new) = patterns(top, &self.config.instructions);
                let name = github(top).and_then(|r| r.rsplit('/').next().map(str::to_string)).unwrap_or_default();
                let wanted = new.map_or_else(|| format!("{name}-{tail}"), |p| fill(&p, None, &tail));
                let target = tree.path.parent().unwrap_or(&tree.path).join(&wanted);
                let at = if !target.exists()
                    && git(top, &["worktree", "move", &tree.path.to_string_lossy(), &target.to_string_lossy()]).is_ok()
                {
                    target
                } else {
                    tree.path.clone()
                };
                let text = format!("The change is on `{branch}` in the worktree {}.", at.display());
                io.emit(Event::Note { tone: Tone::Info, text });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) {
        assert!(std::process::Command::new("git").args(args).current_dir(dir).status().unwrap().success(), "{args:?}");
    }

    /// A repository with a GitHub `origin` (a local bare one, by `url.<bare>.insteadOf`) and a first commit.
    fn repo(tmp: &Path) -> PathBuf {
        let bare = tmp.join("origin.git");
        let work = tmp.join("acme-api");
        std::fs::create_dir_all(&work).unwrap();
        sh(tmp, &["init", "-q", "--bare", "-b", "main", &bare.to_string_lossy()]);
        sh(&work, &["init", "-q", "-b", "main"]);
        sh(&work, &["config", "user.email", "k@example.com"]);
        sh(&work, &["config", "user.name", "K"]);
        sh(&work, &["config", "commit.gpgsign", "false"]);
        sh(&work, &["config", &format!("url.{}.insteadOf", bare.display()), "https://github.com/acme/api.git"]);
        sh(&work, &["remote", "add", "origin", "https://github.com/acme/api.git"]);
        std::fs::write(work.join("a.txt"), "one\n").unwrap();
        sh(&work, &["add", "."]);
        sh(&work, &["commit", "-q", "-m", "first"]);
        sh(&work, &["push", "-q", "origin", "main"]);
        sh(&work, &["remote", "set-head", "origin", "main"]);
        work
    }

    #[test]
    fn a_change_for_a_new_pull_request_on_main_is_worked_in_a_fresh_worktree_beside_it() {
        let tmp = tempfile::tempdir().unwrap();
        let work = repo(tmp.path());
        assert_eq!(place(&work, false, false, "fix it"), None, "no pull request, no worktree");
        assert_eq!(place(&work, false, true, "fix it and open a PR"), Some(Place::New("main".into())));
        assert_eq!(place(&work, true, false, "review the change"), None, "a local review is of this checkout");
        let tree = make(&work, &[], &Place::New("main".into())).unwrap();
        assert!(tree.made);
        let (base, here) = (tmp.path().canonicalize().unwrap(), work.canonicalize().unwrap());
        assert!(tree.path.canonicalize().unwrap().starts_with(&base) && tree.path.canonicalize().unwrap() != here);
        assert!(tree.path.file_name().unwrap().to_string_lossy().starts_with("api-kleene-"), "{}", tree.path.display());
        assert_eq!(std::fs::read_to_string(tree.root.join("a.txt")).unwrap(), "one\n");
        assert_eq!(git(&work, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap(), "main", "the checkout stays");
        sh(&work, &["checkout", "-q", "-b", "mine"]);
        assert_eq!(
            place(&work, false, true, "fix it and open a PR"),
            None,
            "on a branch of the person's, it goes there"
        );
    }

    #[test]
    fn the_project_names_its_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let work = repo(tmp.path());
        std::fs::write(
            work.join("AGENTS.md"),
            "| Dev worktree | `../callbear-<fix-description>` |\n| Review worktree | `../review-<N>` |\n| PR worktree | `../callbear-pr-<N>` |\n",
        )
        .unwrap();
        let (review, pull, new) = patterns(&work, &[work.join("AGENTS.md")]);
        assert_eq!(review.as_deref(), Some("review-<N>"));
        assert_eq!(pull.as_deref(), Some("callbear-pr-<N>"));
        assert_eq!(new.as_deref(), Some("callbear-<fix-description>"));
        assert_eq!(fill("review-<N>", Some(7), "x"), "review-7");
        assert_eq!(fill("callbear-<fix-description>", None, "retry-redis"), "callbear-retry-redis");
        assert_eq!(plain("Retry Redis commands!"), "retry-redis-commands");
    }
}
