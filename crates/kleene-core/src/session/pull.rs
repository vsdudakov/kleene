//! A change asked for "in one PR": when it is done, it is committed, pushed and opened as a pull request
//! (`gh pr create`), as a person would. The push and the pull request are publications: asked about in every
//! mode unless an allow rule names them, refused with nobody to ask (ADR 0008). A change that was to be
//! opened and was not is not done.
mod written;
use super::{Io, Session};
use crate::events::{Answer, Event, RunResult, Status, Tone};

/// An `Io` that keeps back the end of the outermost runs (their `RunFinished`), for the caller to say once,
/// after the steps that follow them. The ends of runs inside them (a stage's, an agent's), every other event
/// and every question pass through.
pub(super) struct HoldEnd<'a> {
    pub inner: &'a mut dyn Io,
    pub held: Option<RunResult>,
    depth: usize,
}

impl<'a> HoldEnd<'a> {
    pub(super) fn new(inner: &'a mut dyn Io) -> Self {
        HoldEnd { inner, held: None, depth: 0 }
    }
}

impl Io for HoldEnd<'_> {
    fn emit(&mut self, event: Event) {
        match event {
            Event::RunStarted { .. } => {
                self.depth += 1;
                self.inner.emit(event);
            }
            Event::RunFinished { result } if self.depth <= 1 => {
                self.depth = 0;
                self.held = Some(result);
            }
            Event::RunFinished { result } => {
                self.depth -= 1;
                self.inner.emit(Event::RunFinished { result });
            }
            other => self.inner.emit(other),
        }
    }
    fn answer(&mut self, id: u64) -> Answer {
        self.inner.answer(id)
    }
    fn mode(&mut self) -> crate::config::Mode {
        self.inner.mode()
    }
    fn added(&mut self) -> Vec<crate::engine::Added> {
        self.inner.added()
    }
    fn unheard(&mut self, texts: Vec<String>) {
        self.inner.unheard(texts);
    }
}

/// Ids of the questions this step asks, apart from any run's.
static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new((1 << 62) + (1 << 61));

impl Session {
    pub(super) fn open_pull_request(
        &mut self,
        task: &str,
        mut result: RunResult,
        comment: bool,
        io: &mut dyn Io,
    ) -> RunResult {
        if result.status != Status::Done || result.files_changed.is_empty() {
            return result;
        }
        match self.pull_request(task, &result, comment, io) {
            Ok(url) => {
                io.emit(Event::Note { tone: Tone::Info, text: format!("Pull request: {url}") });
                result.answer = format!("{}\n\nPull request: {url}", result.answer.trim_end());
                result.summary = format!("{}\nPull request: {url}", result.summary.trim_end()).trim().to_string();
            }
            Err(why) => {
                let reason = format!("The change is made, but it was not opened as a pull request: {why}");
                io.emit(Event::Note { tone: Tone::Warning, text: reason.clone() });
                result.status = Status::Stuck;
                result.reason = Some(reason);
            }
        }
        result
    }

    fn pull_request(
        &mut self,
        task: &str,
        result: &RunResult,
        comment: bool,
        io: &mut dyn Io,
    ) -> Result<String, String> {
        let root = self.config.root.clone();
        let git = |args: &[&str]| run(&root, "git", args);
        git(&["remote", "get-url", "origin"]).map_err(|_| "the repository has no remote `origin`".to_string())?;
        let branch = git(&["rev-parse", "--abbrev-ref", "HEAD"])?;
        let default = git(&["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
            .ok()
            .and_then(|r| r.strip_prefix("origin/").map(str::to_string));
        let on_default = branch == "HEAD"
            || default.as_deref().map_or(["main", "master"].contains(&branch.as_str()), |d| d == branch);
        // (A pull request the request names is where the change goes: its branch, then a comment on it saying
        // what was done, as "fix the copilot comments <PR> and post a comment what was fixed" asks.)
        let named = crate::engine::harness::review::named_pull(task);
        if let Some((repo, number, _)) = &named {
            let head = run(
                &root,
                "gh",
                &["pr", "view", &number.to_string(), "--repo", repo, "--json", "headRefName", "--jq", ".headRefName"],
            )?;
            if !head.is_empty() && head != branch {
                git(&["checkout", &head]).map_err(|e| format!("the change could not be carried to {head}: {e}"))?;
            }
        }
        let branch = git(&["rev-parse", "--abbrev-ref", "HEAD"])?;
        let on_default = named.is_none() && on_default;
        // (The request's change is every file it changed, in this turn and the turns before it: "the Session is
        // closed fix was made earlier" was left out of the pull request that said it was in.)
        let files = self.request_files(result);
        let mut add = vec!["add", "--"];
        add.extend(files.iter().map(String::as_str));
        git(&add)?;
        // (Written by the model as the project writes its own, or not opened at all: the old pull request made of
        // the person's request and kleene's answer to them went out in Russian, with "#367" linked to a stranger.)
        let written = self
            .written(task, result)
            .or_else(|| self.written(task, result))
            .ok_or("the pull request was not opened: the model did not write its title and description (the change is staged, not committed)")?;
        let title = written.title.clone();
        // (On the default branch the change gets its own; on a branch of the person's, it goes on that one.)
        let branch = if on_default {
            git(&["checkout", "-b", &written.branch])?;
            written.branch.clone()
        } else {
            branch
        };
        if git(&["diff", "--cached", "--quiet"]).is_err() {
            git(&["commit", "-q", "-m", &written.commit])?;
        }
        let push = format!("git push -u origin {branch}");
        if self.publication(&push, "Push", io)? {
            git(&["push", "-u", "origin", &branch])?;
        }
        if let Some((repo, number, url)) = named {
            if !comment {
                return Ok(url);
            }
            let sha = git(&["rev-parse", "--short", "HEAD"])?;
            let said = written.body.trim();
            let body = std::env::temp_dir().join(format!("kleene-comment-{}.md", std::process::id()));
            std::fs::write(&body, format!("Fixed in {sha}:\n\n{said}\n")).map_err(|e| e.to_string())?;
            let body_path = body.to_string_lossy().to_string();
            let number = number.to_string();
            let comment = format!("gh pr comment {number} --repo {repo} --body-file {body_path}");
            let posted = match self.publication(&comment, "Comment", io) {
                Ok(true) => run(&root, "gh", &["pr", "comment", &number, "--repo", &repo, "--body-file", &body_path]),
                Ok(false) => Ok(String::new()),
                Err(why) => Err(why),
            };
            let _ = std::fs::remove_file(&body);
            posted?;
            return Ok(url);
        }
        if let Ok(url) = run(&root, "gh", &["pr", "view", &branch, "--json", "url", "--jq", ".url"])
            && url.starts_with("http")
        {
            return Ok(url);
        }
        let body = std::env::temp_dir().join(format!("kleene-pr-{}.md", std::process::id()));
        std::fs::write(&body, format!("{}\n", written.body.trim())).map_err(|e| e.to_string())?;
        let body_path = body.to_string_lossy().to_string();
        let create = format!("gh pr create --head {branch} --title {title:?} --body-file {body_path}");
        if !self.publication(&create, "Pull request", io)? {
            let _ = std::fs::remove_file(&body);
            return run(&root, "gh", &["pr", "view", &branch, "--json", "url", "--jq", ".url"]);
        }
        let made = run(&root, "gh", &["pr", "create", "--head", &branch, "--title", &title, "--body-file", &body_path]);
        let _ = std::fs::remove_file(&body);
        made?.lines().rev().find(|l| l.starts_with("http")).map(str::to_string).ok_or("gh printed no URL".into())
    }

    /// The files of the request's change: what this run changed and what the turns before it changed, while
    /// they are still changed in the tree.
    fn request_files(&self, result: &RunResult) -> Vec<String> {
        let mut files: Vec<String> = result.files_changed.clone();
        let earlier: Vec<String> =
            super::lock(&self.history).turns.iter().flat_map(|t| t.before.keys().cloned()).collect();
        for file in earlier {
            let changed =
                run(&self.config.root, "git", &["status", "--porcelain", "--", &file]).is_ok_and(|s| !s.is_empty());
            if changed && !files.contains(&file) {
                files.push(file);
            }
        }
        files
    }

    /// The pull request written by the model as the project writes its own, from what is staged.
    fn written(&self, task: &str, result: &RunResult) -> Option<written::Written> {
        let root = &self.config.root;
        let (files, chars) = (&self.config.instructions, self.config.budget.instructions_chars);
        let instructions = self.shared.instructions.get_or_init(|| crate::instructions::section(files, root, chars));
        let mut diff = run(root, "git", &["diff", "--cached", "--stat"]).unwrap_or_default();
        let patch = run(root, "git", &["diff", "--cached"]).unwrap_or_default();
        diff.push_str("\n\n");
        diff.push_str(&patch.chars().take(16_000).collect::<String>());
        let report = if result.answer.trim().is_empty() { result.summary.as_str() } else { result.answer.as_str() };
        let guidance = crate::outward::guidance(files, root, written::WORDS, 30_000);
        let instructions = format!("{instructions}\n\n{guidance}");
        let facts = written::Facts {
            instructions: &instructions,
            template: written::template(root),
            commits: run(root, "git", &["log", "-15", "--format=%s"]).unwrap_or_default(),
            author: run(root, "git", &["config", "user.name"]).unwrap_or_default(),
            request: task,
            report,
            diff,
        };
        written::write(self.shared.model().as_ref(), &facts)
    }

    /// The gate for one publication: an allow rule that names it, else the person's yes.
    /// Whether `command` is to be run: `false` when what it publishes is already on the remote (said, and
    /// not done twice), an error when it was not allowed.
    fn publication(&mut self, command: &str, title: &str, io: &mut dyn Io) -> Result<bool, String> {
        if let Some(done) = crate::publication::already_done(&self.config.root, command) {
            io.emit(Event::Note { tone: Tone::Info, text: format!("Not done again: {done}.") });
            return Ok(false);
        }
        if self.permissions.rules.allows_publication("Shell", command) {
            return Ok(true);
        }
        let id = ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        io.emit(Event::PermissionAsked {
            id,
            title: format!("{title}({command})"),
            question: format!("Run `{command}`?"),
            effect: crate::tools::Effect::Execute,
            preview: None,
            publication: true,
        });
        match io.answer(id) {
            Answer::Yes | Answer::Always => Ok(true),
            _ => Err(format!("`{command}` was not allowed")),
        }
    }
}

fn run(root: &std::path::Path, program: &str, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!("{program} {}: {}", args.join(" "), err.trim()))
    }
}
