//! The review's harness steps: the changes to review, then what they touch.

use super::{check, context, diff, search};
use crate::engine::{Engine, Run, Stop};
use crate::events::Event;
use crate::process;
use crate::tools::ToolView;
use regex::Regex;
use std::sync::LazyLock;

const MOST_SYMBOLS: usize = 8;
const MOST_CALLERS: usize = 5;
const MOST_CALLEES: usize = 6;
const MOST_NEEDS: usize = 4;

static AGAINST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bagainst\s+([\w./@^~-]+)").expect("valid regex"));

/// The base a task names (`… against <ref>`), if any.
pub fn named_base(task: &str) -> Option<String> {
    AGAINST.captures(task).map(|c| c[1].trim_end_matches('.').to_string())
}

static PULL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"https?://github\.com/([\w.-]+)/([\w.-]+)/pull/(\d+)").expect("valid regex"));

/// A pull request named the short way GitHub writes it: `acme/orderdesk#12`.
static SHORT_PULL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s(])([A-Za-z0-9][\w.-]*)/([\w.-]+)#(\d+)\b").expect("valid regex"));

/// A GitHub pull request a task names by its link or as `owner/repo#n`: `(owner/repo, number, url)`.
pub fn named_pull(task: &str) -> Option<(String, u64, String)> {
    let c = PULL.captures(task).or_else(|| SHORT_PULL.captures(task))?;
    let repo = format!("{}/{}", &c[1], c[2].trim_end_matches(".git"));
    let number = c[3].parse().ok()?;
    let url = format!("https://github.com/{repo}/pull/{number}");
    Some((repo, number, url))
}

const FOREIGN_SOURCE: &str = "\n\nThe pull request's source is not checked out here, so no surrounding code is shown and none can be fetched. Review the diff alone; say when a finding depends on code you cannot see.";

/// `owner/repo` of a GitHub remote URL (https, ssh or scp form).
pub fn github_repo(url: &str) -> Option<String> {
    let rest = url.trim().split_once("github.com")?.1.trim_start_matches([':', '/']);
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    (parts.next().is_none() && !owner.is_empty() && !name.is_empty()).then(|| format!("{owner}/{name}"))
}

/// The files a unit's task limits it to (`Files: a, b`).
pub fn only_files(task: &str) -> Option<Vec<String>> {
    task.lines()
        .find_map(|l| l.strip_prefix("Files:"))
        .map(|rest| rest.split(',').map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).collect())
}

impl Engine<'_> {
    fn git(&self, args: &[&str]) -> Option<String> {
        let out = process::run(
            process::program("git", args, &self.config.root),
            self.config.limits.shell_timeout,
            self.interrupt,
        )
        .ok()?;
        out.success().then_some(out.text)
    }

    /// The repository's default branch, else `main`.
    fn default_branch(&self) -> String {
        self.git(&["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "main".into())
    }

    pub(super) fn gather_diff(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        if self.config.check.is_some() {
            self.check(run)?;
        }
        self.emit(run, Event::ToolStarted { title: "Diff".into() });
        if let Some((repo, number, url)) = run.pull.clone() {
            return self.gather_pull(run, &repo, number, &url);
        }
        let (what, mut files) = {
            let uncommitted = self.git(&["diff", "-U5", "HEAD"]).unwrap_or_default();
            let (what, text) = if uncommitted.trim().is_empty() {
                // (A base is one git knows: "against the spec" named `the`, the diff failed, and a
                // failure was read as nothing changed. With no base to compare with, nothing is
                // compared; a diff that fails against a base there is, is said.)
                let known = |base: &String| {
                    self.git(&["rev-parse", "--verify", "--quiet", &format!("{base}^{{commit}}")]).is_some()
                };
                let base = named_base(&run.task).filter(known).or_else(|| Some(self.default_branch()).filter(known));
                match base {
                    Some(base) => {
                        let range = format!("{base}...HEAD");
                        let out = process::run(
                            process::program("git", &["diff", "-U5", &range], &self.config.root),
                            self.config.limits.shell_timeout,
                            self.interrupt,
                        )
                        .map_err(|e| Stop::Stuck(format!("git diff {range} could not run: {e}")))?;
                        if !out.success() {
                            let why = format!("git diff {range} failed: {}", out.text.trim());
                            let view = ToolView::Summary(why.clone());
                            self.emit(run, Event::ToolFinished { title: "Diff".into(), ok: false, view });
                            return Err(Stop::Stuck(why));
                        }
                        (format!("the branch against {base}"), out.text)
                    }
                    None => ("the branch (no base to compare it with)".to_string(), String::new()),
                }
            } else {
                ("the uncommitted changes".to_string(), uncommitted)
            };
            let mut files = diff::parse(&text);
            // A new module is absent from git diff until staged; review it as an
            // addition without staging or changing the user's index.
            if let Some(untracked) = self.git(&["ls-files", "--others", "--exclude-standard", "-z"]) {
                for path in untracked.split('\0').filter(|p| !p.is_empty()) {
                    if crate::artifacts::snapshot::generated_path(path) || files.iter().any(|f| f.path == path) {
                        continue;
                    }
                    let Ok((_, full)) = crate::workspace::paths::contained(&self.config.root, path) else {
                        continue;
                    };
                    let Ok(meta) = std::fs::metadata(&full) else {
                        continue;
                    };
                    if !meta.is_file() || meta.len() > self.config.limits.max_file_bytes {
                        continue;
                    }
                    let Ok(source) = std::fs::read_to_string(full) else {
                        continue;
                    };
                    files.push(whole_file(path, &source));
                }
            }

            (what, files)
        };

        if let Some(only) = only_files(&run.task) {
            files.retain(|f| only.contains(&f.path));
            for path in only {
                if files.iter().any(|f| f.path == path) {
                    continue;
                }
                let (_, full) = crate::workspace::paths::contained(&self.config.root, &path).map_err(Stop::Stuck)?;
                if !full.exists() {
                    continue;
                } // A deletion is described by the task's historical source.
                let meta = std::fs::metadata(&full).map_err(|e| Stop::Stuck(e.to_string()))?;
                if meta.len() > self.config.limits.max_file_bytes {
                    return Err(Stop::Stuck(format!("Review file {path} exceeds max_file_bytes")));
                }
                let source = std::fs::read_to_string(full).map_err(|e| Stop::Stuck(e.to_string()))?;
                files.push(whole_file(&path, &source));
            }
        }
        if let Some(unit) = self.unit {
            files.retain(|f| unit.files.contains(&f.path));
            if files.iter().all(|f| f.hunks.is_empty()) && !unit.files.is_empty() {
                // The parent already resolved existing code into file units.
                // A clean checkout must not send each child back to discovery.
                let mut scoped = Vec::new();
                for path in &unit.files {
                    let (path, full) =
                        crate::workspace::paths::contained(&self.config.root, path).map_err(Stop::Stuck)?;
                    let source = std::fs::read_to_string(full)
                        .map_err(|e| Stop::Stuck(format!("Could not read assigned review file {path}: {e}")))?;
                    if source.len() as u64 > self.config.limits.max_file_bytes {
                        return Err(Stop::Stuck(format!("Assigned review file {path} exceeds the file limit")));
                    }
                    scoped.push(whole_file(&path, &source));
                }
                self.present(run, "the assigned code", &scoped);
                return Ok(());
            }
        }
        if files.iter().all(|f| f.hunks.is_empty()) {
            // Nothing changed: the review may be of code the request names
            // (the `scope` states find it), else there is nothing to review.
            run.facts.set("diff.empty");
            let view = ToolView::Summary(format!("nothing changed in {what}"));
            self.emit(run, Event::ToolFinished { title: "Diff".into(), ok: true, view });
            run.summary = Some(format!("No changes to review in {what}."));
            // The request goes before the model that finds what it names.
            run.draft = Some(format!("The request: {}", run.task));
            return Ok(());
        }
        self.present(run, &what, &files);
        Ok(())
    }

    /// A pull request named by its link: its diff as GitHub has it, fetched by the person's own `gh`.
    /// Its source is not what is checked out here, so the diff is all the review has. Without this a
    /// link was a request for a service, and with no connector it was "No MCP tools are connected".
    fn gather_pull(&mut self, run: &mut Run<'_>, repo: &str, number: u64, url: &str) -> Result<(), Stop> {
        let out = process::run(
            process::program("gh", &["pr", "diff", &number.to_string(), "--repo", repo], &self.config.root),
            self.config.limits.shell_timeout,
            self.interrupt,
        );
        let text = match out {
            Ok(out) if out.success() => out.text,
            failed => {
                let why = match failed {
                    Ok(out) => out.text.trim().chars().take(400).collect::<String>(),
                    Err(e) => format!("{e} (is GitHub's `gh` installed and signed in?)"),
                };
                let why = format!("The pull request's diff could not be fetched with `gh pr diff`: {why}");
                let view = ToolView::Summary(why.clone());
                self.emit(run, Event::ToolFinished { title: "Diff".into(), ok: false, view });
                return Err(Stop::Stuck(why));
            }
        };
        let files = diff::parse(&text);
        if files.iter().all(|f| f.hunks.is_empty()) {
            let why = format!("{url} has no changes to review.");
            let view = ToolView::Summary(why.clone());
            self.emit(run, Event::ToolFinished { title: "Diff".into(), ok: false, view });
            return Err(Stop::Stuck(why));
        }
        // (In a worktree at the pull request's head — kleene makes one for a review by link — its source is the
        // checkout's, and the review reads the code around the change, not only the diff.)
        let local = self.git(&["rev-parse", "HEAD"]).map(|s| s.trim().to_string()).unwrap_or_default();
        let head = process::run(
            process::program(
                "gh",
                &["pr", "view", &number.to_string(), "--repo", repo, "--json", "headRefOid", "--jq", ".headRefOid"],
                &self.config.root,
            ),
            self.config.limits.shell_timeout,
            self.interrupt,
        )
        .ok()
        .filter(crate::process::Output::success)
        // (`gh` may print a hint of its own around the answer: the commit is the line that is one.)
        .and_then(|o| {
            o.text
                .lines()
                .map(str::trim)
                .find(|l| l.len() == 40 && l.chars().all(|c| c.is_ascii_hexdigit()))
                .map(str::to_string)
        })
        .unwrap_or_default();
        if local.is_empty() || local != head {
            run.no_source = Some(url.to_string());
        }
        run.summary = None;
        self.present(run, &format!("the pull request {repo}#{number}"), &files);
        Ok(())
    }

    /// The files of the code the request names (the model's list), each
    /// put in front of the review as a whole file.
    pub(super) fn gather_scope(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        self.emit(run, Event::ToolStarted { title: "Scope".into() });
        let answer = run.conversation.last_answer().unwrap_or_default();
        if serde_json::from_str::<serde_json::Value>(answer.trim()).ok()
            == Some(serde_json::json!({"changes_only": true}))
        {
            run.facts.set("scope.changes");
            let view = ToolView::Summary("the request concerns changes; collecting the diff".into());
            self.emit(run, Event::ToolFinished { title: "Scope".into(), ok: true, view });
            return Ok(());
        }
        run.facts.unset("diff.empty");
        let mut named = scope_names(answer);
        if named.is_empty() {
            // No list (a small model may keep searching in words): the files
            // it opened while it looked are the code it found.
            named = opened_files(run.conversation.messages());
        }
        // A name that is no file here (a guessed path) is left out and said;
        // the review is of the files that exist. None existing is no scope.
        let mut paths = std::collections::BTreeSet::new();
        // (What the request itself names, a folder above all, is reviewed whole: "review crates, all of the
        // code" was a review of the three entry files the model listed, and said nothing of the rest.)
        for name in request_paths(&run.task, &self.config.root) {
            paths.extend(self.resolve_up_to(&name, usize::MAX));
        }
        let mut unresolved = Vec::new();
        for name in &named {
            let resolved = self.resolve(name);
            if resolved.is_empty() {
                unresolved.push(name.clone());
            }
            paths.extend(resolved);
        }
        if let Some(name) = unresolved.first().filter(|_| paths.is_empty()) {
            return Err(Stop::Stuck(format!("Review scope contains an unresolved path: {name}")));
        }
        if !unresolved.is_empty() {
            let text = format!("Not in this project, left out: {}", unresolved.join(", "));
            self.emit(run, Event::Note { tone: crate::events::Tone::Info, text });
        }
        let mut files = Vec::new();
        run.expected = paths.iter().filter(|p| !crate::artifacts::snapshot::generated_path(p)).cloned().collect();
        let mut too_big = Vec::new();
        for path in paths {
            if crate::artifacts::snapshot::generated_path(&path) {
                continue;
            }
            let full = self.config.root.join(&path);
            let metadata = std::fs::metadata(&full).map_err(|e| Stop::Stuck(format!("Cannot inspect {path}: {e}")))?;
            // (A file too big to read is left out and said, not the end of the review of the rest.)
            if metadata.len() > self.config.limits.max_file_bytes {
                too_big.push(path);
                continue;
            }
            let source = std::fs::read_to_string(&full).map_err(|e| Stop::Stuck(format!("Cannot read {path}: {e}")))?;
            files.push(whole_file(&path, &source));
        }
        if !too_big.is_empty() {
            let text = format!("Too big to read, left out of the review: {}", too_big.join(", "));
            self.emit(run, Event::Note { tone: crate::events::Tone::Warning, text });
        }
        if files.is_empty() {
            run.summary = None;
            let reason = "Review scope could not be resolved; no code was reviewed.";
            let view = ToolView::Summary(reason.into());
            self.emit(run, Event::ToolFinished { title: "Scope".into(), ok: false, view });
            return Err(Stop::Stuck(reason.into()));
        }
        run.summary = None;
        let what = format!("the code the request names ({} files)", files.len());
        let names: Vec<_> = files.iter().map(|f| f.path.clone()).collect();
        let view = ToolView::Summary(names.join(", "));
        self.emit(run, Event::ToolFinished { title: "Scope".into(), ok: true, view });
        self.present(run, &what, &files);
        Ok(())
    }

    /// Puts `files` in front of the review as the change to review.
    fn present(&mut self, run: &mut Run<'_>, what: &str, files: &[diff::FileDiff]) {
        let files = files.to_vec();
        run.all_diff.clone_from(&files);
        let (shown, left_out) = diff::select(&files, self.source_chars());
        let (added, removed) = diff::counts(&files);
        let mut message = format!(
            "Task: {}\n\nReview {what}: {} files, +{added} -{removed}.\n\n```diff\n{}```",
            run.task,
            files.len(),
            diff::render(&shown)
        );
        if !left_out.is_empty() {
            message.push_str(&format!("\n\nLeft out for space (read them if they matter): {}", left_out.join(", ")));
        }
        if let Some(c) = run.last_check.as_ref().filter(|c| !c.passes) {
            message.push_str(&format!("\n\nThe check fails:\n```\n{}\n```", check::digest(&c.output)));
        }
        let hunks: usize = shown.iter().map(|f| f.hunks.len()).sum();
        let summary = format!("{} files, {hunks} hunks shown, {} files cut", files.len(), left_out.len());
        self.emit(
            run,
            Event::ToolFinished { title: format!("Diff({what})"), ok: true, view: ToolView::Summary(summary) },
        );
        for file in &shown {
            run.context.saw(&file.path);
        }
        run.reviewed = shown.iter().map(|f| f.path.clone()).collect();
        run.diff = shown;
        run.draft = Some(message);
    }

    pub(super) fn gather_context(&mut self, run: &mut Run<'_>) {
        self.gather_instructions(run);
        let reviewed: Vec<String> = run.diff.iter().map(|f| f.path.clone()).collect();
        let rules = self.instructions_for(run, &reviewed.iter().map(String::as_str).collect::<Vec<_>>());
        self.emit(run, Event::ToolStarted { title: "Context".into() });
        if run.no_source.is_some() {
            run.draft.get_or_insert_with(String::new).push_str(FOREIGN_SOURCE);
            run.draft.get_or_insert_with(String::new).push_str(&rules);
            let view = ToolView::Summary("the pull request's source is not checked out here".into());
            self.emit(run, Event::ToolFinished { title: "Context".into(), ok: true, view });
            // (A diff that one prompt does not hold is reviewed a file at a time, here as anywhere:
            // a pull request of 38 files stopped as "Remote diff is incomplete".)
            if self.unit.is_none() && run.all_diff != run.diff {
                run.facts.set("diff.large");
            }
            return;
        }
        if let Some(unit) = self.unit {
            let mut remaining = self.source_chars() / 2;
            let mut context = String::from(
                "\n\nDependency context supplied by the parent (read context, not additional finding scope):\n",
            );
            for path in unit.read_files.iter().filter(|p| !unit.files.contains(p)) {
                let source = crate::workspace::paths::contained(&self.config.root, path)
                    .ok()
                    .and_then(|(_, full)| std::fs::read_to_string(full).ok());
                if let Some(source) = source {
                    let lines = source.lines().collect::<Vec<_>>();
                    let block = format!("### {path}\n```\n{}\n```\n", numbered(&lines, 0, lines.len()));
                    if block.len() <= remaining {
                        remaining -= block.len();
                        context.push_str(&block);
                        run.context.saw(path);
                    } else {
                        context.push_str(&format!("Dependency source not yet shown: {path} ({} lines). Read the relevant definitions before judging a candidate that depends on it.\n", lines.len()));
                    }
                } else {
                    context.push_str(&format!("Dependency unavailable: {path}. Do not assume its behavior.\n"));
                }
            }
            run.draft.get_or_insert_with(String::new).push_str(&context);
        }
        let context_diff = run.diff.clone();
        let (block, names) = self.context_of(&context_diff, self.source_chars() / 2);
        if let Some(block) = block {
            run.draft.get_or_insert_with(String::new).push_str(&block);
        }
        run.draft.get_or_insert_with(String::new).push_str(&rules);
        // Selection is only a prompt budget, never a reduction of review scope.
        // Even a small change needs separate prompts if any hunks were omitted.
        if self.unit.is_none()
            && (run.all_diff.iter().filter(|f| !f.hunks.is_empty()).count() > FOCUS_FILES || run.all_diff != run.diff)
        {
            run.facts.set("diff.large");
        }
        let found = if names.is_empty() { "nothing indexed".to_string() } else { names.join(", ") };
        self.emit(run, Event::ToolFinished { title: "Context".into(), ok: true, view: ToolView::Summary(found) });
    }

    /// The code `files` touch, as one block within `room` characters, and
    /// the names of the changed definitions.
    pub(super) fn context_of(&self, context_diff: &[diff::FileDiff], room: usize) -> (Option<String>, Vec<String>) {
        let mut pack = Pack { parts: Vec::new(), room };
        let mut touched = Vec::new();
        let mut outlines = std::collections::BTreeMap::new();
        for file in context_diff {
            let symbols = outlines
                .entry(file.path.clone())
                .or_insert_with(|| diff::outline_symbols(&self.index.outline(&file.path)));
            let changed = diff::changed(symbols, &file.hunks);
            self.add_file(&mut pack, &file.path, &changed);
            touched.extend(changed.into_iter().take(MOST_SYMBOLS).map(|s| (file.path.clone(), s)));
        }
        // Resolve local helpers from the outline we already have. Repeated
        // global lookups for standard-library methods cost seconds per name
        // and can return unrelated same-spelled symbols in a large repository.
        let mut definitions = std::collections::BTreeSet::new();
        let mut external = std::collections::BTreeSet::new();
        for file in context_diff {
            let rendered = diff::render(std::slice::from_ref(file));
            for name in diff::called_in_added(std::slice::from_ref(file)).into_iter().take(32) {
                if touched.iter().any(|(p, s)| p == &file.path && s.name == name) {
                    continue;
                }
                let local: Vec<_> = outlines[&file.path].iter().filter(|s| s.name == name).collect();
                if local.is_empty() {
                    if !rendered.contains(&format!(".{name}(")) {
                        external.insert(name);
                    }
                    continue;
                }
                for symbol in local.into_iter().take(2) {
                    if definitions.len() >= MOST_CALLEES {
                        break;
                    }
                    if definitions.insert((file.path.clone(), symbol.line))
                        && let Some(part) = numbered_definition(&self.config.root, &file.path, symbol.line, self.index)
                    {
                        pack.add(part);
                    }
                }
            }
        }
        for name in external.into_iter().take(MOST_CALLEES) {
            if definitions.len() >= MOST_CALLEES {
                break;
            }
            let hits = self.index.symbol(&name);
            if let [hit] = hits.as_slice()
                && definitions.insert((hit.path.clone(), hit.line))
                && let Some(part) = numbered_definition(&self.config.root, &hit.path, hit.line, self.index)
            {
                pack.add(part);
            }
        }
        for (path, s) in &touched {
            let callers: Vec<String> = self
                .index
                .usages(&s.name)
                .into_iter()
                .filter(|h| !(h.path == *path && h.line == s.line))
                .take(MOST_CALLERS)
                .map(|h| h.describe())
                .collect();
            if !callers.is_empty() {
                pack.add(format!("Where `{}` is used:\n{}", s.name, callers.join("\n")));
            }
        }
        for part in literal_usages(&self.config.root, context_diff) {
            pack.add(part);
        }
        let names = touched.iter().map(|(_, s)| s.name.clone()).collect();
        let mut block = (!pack.parts.is_empty()).then(|| {
            format!(
                "\n\nThe code the changes touch, as it is now (lines numbered). This context is bounded, not exhaustive; \
                 look things up only if a finding depends on code not shown.\n\n{}",
                pack.parts.join("\n\n")
            )
        });
        let asked = questions(context_diff);
        if !asked.is_empty() {
            let list = asked.iter().map(|q| format!("- {q}")).collect::<Vec<_>>().join("\n");
            block.get_or_insert_with(String::new).push_str(&format!(
                "\n\nWhat these changes do calls for these questions; answer each against the code before you conclude \
                 (a finding only where the answer shows a real failure):\n{list}"
            ));
        }
        (block, names)
    }

    /// A changed file: whole when small, else its outline and the changed definitions.
    fn add_file(&self, pack: &mut Pack, path: &str, changed: &[diff::Symbol]) {
        let Ok(text) = std::fs::read_to_string(self.config.root.join(path)) else { return };
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() <= self.config.limits.whole_file_lines {
            pack.add(format!("### {path} (whole file)\n```\n{}\n```", numbered(&lines, 0, lines.len())));
            return;
        }
        pack.add(format!("### {path} outline\n{}", self.index.outline(path).join("\n")));
        for s in changed {
            if let Some(part) = numbered_definition(&self.config.root, path, s.line, self.index) {
                pack.add(part);
            }
        }
    }
}

/// What the changed lines do, by pattern, and the question each calls for.
/// A small model reviews a change better when told where defects of its
/// kind usually hide than when left to wander.
const QUESTIONS: &[(&str, &str)] = &[
    (
        r"\b(rename|symlink|remove_file|remove_dir(_all)?|create_dir(_all)?|hard_link|copy|unlink|rmtree|os\.replace|shutil\.move|fs\.(rename|unlink|rm|symlink|mkdir|writeFile))\b",
        "Several file system steps: if a later step fails after an earlier one succeeded, what state is left on disk, and does the caller get a result that matches it? Is an existing path (a file, a directory, a symlink to somewhere else) trusted without checking what it is or where it points?",
    ),
    (
        r"(\.ok\(\)|let _ =|unwrap_or_default\(\)|except\s*(Exception)?\s*:\s*pass|catch\s*(\(\w*\))?\s*\{\s*\})",
        "An error is dropped here: when that call fails, what does the code do next, and is that what the caller needs?",
    ),
    (
        r"\b(transaction|commit|rollback|BEGIN|lock|Mutex|RwLock|async|await|spawn|thread)\b",
        "State shared over time: what happens if this runs twice, concurrently, or stops half way?",
    ),
];

/// The questions the diff's changed lines call for, each once.
fn questions(files: &[diff::FileDiff]) -> Vec<&'static str> {
    static PATTERNS: std::sync::LazyLock<Vec<(regex::Regex, &'static str)>> = std::sync::LazyLock::new(|| {
        QUESTIONS.iter().map(|(p, q)| (regex::Regex::new(p).expect("valid regex"), *q)).collect()
    });
    let changed: Vec<&str> = files
        .iter()
        .flat_map(|f| f.hunks.iter())
        .flat_map(|h| h.text.lines())
        .filter(|l| (l.starts_with('+') || l.starts_with('-')) && !l.starts_with("+++") && !l.starts_with("---"))
        .collect();
    PATTERNS.iter().filter(|(re, _)| changed.iter().any(|l| re.is_match(l))).map(|(_, q)| *q).collect()
}

/// More changed files than this are reviewed one file at a time.
const FOCUS_FILES: usize = 3;

/// Keys of added table entries searched for, and matches shown for each.
const MOST_KEYS: usize = 8;
const MATCHES_PER_KEY: usize = 6;
const CONFIG: &[&str] = &[".json", ".yaml", ".yml", ".toml", ".ini", ".env", ".properties"];

/// The key of an added line that looks like data: a table entry or a map
/// entry that starts with a string (`("Send …", "…"),`, `"key": …`), or a
/// key in a configuration file (`name = …`, `name: …`). `None` for code.
fn data_key(path: &str, line: &str) -> Option<String> {
    let t = line.trim_start();
    let opened = t.trim_start_matches(['(', '[', '{', ' ']);
    if let Some(quote) = opened.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let rest = &opened[1..];
        let mut key = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    key.push(c);
                    key.extend(chars.next());
                }
                c if c == quote => return (key.chars().filter(|c| c.is_alphabetic()).count() >= 3).then_some(key),
                c => key.push(c),
            }
        }
        return None;
    }
    if CONFIG.iter().any(|e| path.ends_with(e)) {
        let key = t.split([':', '=']).next()?.trim().trim_matches(['"', '\'']);
        return (key.len() >= 3 && key.chars().all(|c| c.is_alphanumeric() || "_-.".contains(c)))
            .then(|| key.to_string());
    }
    None
}

/// For each added table entry or configuration key, where its key is used
/// elsewhere, by an exact text search: so a review sees that a new
/// translation's English is used, without a `Need:` round.
pub fn literal_usages(root: &std::path::Path, files: &[diff::FileDiff]) -> Vec<String> {
    let mut keys: Vec<(String, String)> = Vec::new();
    for file in files {
        for hunk in &file.hunks {
            for line in hunk.text.lines().filter_map(|l| l.strip_prefix('+')) {
                if let Some(key) = data_key(&file.path, line)
                    && !keys.iter().any(|(_, k)| *k == key)
                {
                    keys.push((file.path.clone(), key));
                }
            }
        }
    }
    keys.into_iter()
        .take(MOST_KEYS)
        .map(|(path, key)| {
            let found: Vec<String> = search::text(root, &key, MATCHES_PER_KEY + 4)
                .into_iter()
                .filter(|m| m.path != path)
                .take(MATCHES_PER_KEY)
                .map(|m| format!("{}:{}: {}", m.path, m.line, m.text))
                .collect();
            if found.is_empty() {
                format!("Text search for `{key}` (added in {path}) outside {path}: no match for this exact text in tracked files.")
            } else {
                format!("Where `{key}` (added in {path}) is used, by text search:\n{}", found.join("\n"))
            }
        })
        .collect()
}

static CITED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:bug|risk|nit)(?:\*\*)?\s*`([^`:]+):\d+").expect("valid regex"));

/// The files a review's findings cite that it was not shown: neither in
/// `shown` (the diff and the context) nor anywhere in the conversation.
pub fn uncited(answer: &str, shown: &[String], conversation: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in CITED.captures_iter(answer) {
        let path = c[1].trim().trim_start_matches("./").to_string();
        if !shown.contains(&path) && !conversation.contains(&format!("### {path}")) && !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

/// Parts of a message, as many as fit its room.
struct Pack {
    parts: Vec<String>,
    room: usize,
}

impl Pack {
    fn add(&mut self, part: String) {
        if part.len() <= self.room && !self.parts.contains(&part) {
            self.room -= part.len();
            self.parts.push(part);
        }
    }
}

/// Lines `from..to` (0-based) with their 1-based numbers.
fn numbered(lines: &[&str], from: usize, to: usize) -> String {
    let width = to.to_string().len();
    (from..to.min(lines.len())).map(|i| format!("{:>width$} | {}", i + 1, lines[i])).collect::<Vec<_>>().join("\n")
}

fn numbered_definition(
    root: &std::path::Path,
    path: &str,
    line: u64,
    index: &dyn crate::code_index::CodeIndex,
) -> Option<String> {
    let text = std::fs::read_to_string(root.join(path)).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    let (first, _) = context::definition_span(&lines, line)?;
    let at = usize::try_from(line).ok()?.checked_sub(1)?;
    let indent = |text: &str| text.len() - text.trim_start().len();
    let boundary = diff::outline_symbols(&index.outline(path))
        .iter()
        .filter_map(|symbol| usize::try_from(symbol.line).ok()?.checked_sub(1))
        .filter(|next| *next > at && *next < lines.len() && indent(lines[*next]) <= indent(lines[at]))
        .min()
        .unwrap_or(lines.len());
    let end = boundary.min(at.saturating_add(200));
    let continuation = if end < boundary {
        format!("\nContext truncated at line {end}; continue with Need: {path}:{}-{}", end + 1, boundary.min(end + 200))
    } else {
        String::new()
    };
    Some(format!("### {path}:{line}\n```\n{}\n```{continuation}", numbered(&lines, first, end)))
}

static NEED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*Need:\s*(.+?)\s*$").expect("valid regex"));

/// What a reply asks the harness to fetch: its `Need:` lines.
pub fn needs_of(answer: &str) -> Vec<String> {
    let separated = answer.replace("Need:", "\nNeed:");
    NEED.captures_iter(&separated)
        .flat_map(|c| {
            let text = c[1].trim();
            if text.starts_with(['{', '"', '\'']) {
                return vec![text.to_string()];
            }
            let mut depth = 0_u32;
            text.split(|ch| {
                match ch {
                    '(' => depth += 1,
                    ')' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                matches!(ch, ',' | ';') && depth == 0
            })
            .map(|part| part.trim().trim_matches('`').to_string())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
        })
        .take(MOST_NEEDS)
        .collect()
}

/// A file as a change that adds all of it.
fn whole_file(path: &str, source: &str) -> diff::FileDiff {
    let lines = source.lines().count() as u64;
    diff::FileDiff {
        path: path.into(),
        header: format!("diff --git a/{path} b/{path}\nnew file\n"),
        hunks: vec![diff::Hunk {
            start: 1,
            len: lines,
            text: format!(
                "@@ -0,0 +1,{lines} @@\n{}",
                source.lines().fold(String::new(), |mut out, line| {
                    out.push('+');
                    out.push_str(line);
                    out.push('\n');
                    out
                })
            ),
        }],
    }
}

/// The files a conversation's `read` and `outline` calls opened, in order.
fn opened_files(messages: &[serde_json::Value]) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for call in messages.iter().filter_map(|m| m["tool_calls"].as_array()).flatten() {
        if !matches!(call["function"]["name"].as_str(), Some("read" | "outline")) {
            continue;
        }
        let args: serde_json::Value =
            serde_json::from_str(call["function"]["arguments"].as_str().unwrap_or("{}")).unwrap_or_default();
        if let Some(path) = args["path"].as_str().filter(|p| !paths.iter().any(|x| x == p)) {
            paths.push(path.to_string());
        }
    }
    paths
}

/// The paths a scope answer lists: a JSON list of paths, or of objects with
/// a `path` or `files`.
fn scope_names(answer: &str) -> Vec<String> {
    let (Some(start), Some(end)) = (answer.find('['), answer.rfind(']')) else { return Vec::new() };
    if end < start {
        return Vec::new();
    }
    let Some(serde_json::Value::Array(items)) = crate::model::repair::json(&answer[start..=end]) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for item in items {
        match item {
            serde_json::Value::String(s) => names.push(s),
            serde_json::Value::Object(o) => {
                names.extend(o.get("path").and_then(|p| p.as_str()).map(String::from));
                for f in o.get("files").and_then(|f| f.as_array()).into_iter().flatten() {
                    names.extend(f.as_str().map(String::from));
                }
            }
            _ => {}
        }
    }
    names
}

/// The files and folders of this project that the request writes out: `crates`, `./src/`, `kleene/crates`
/// (from the folder above, named by this one's name) or an absolute path inside it.
fn request_paths(task: &str, root: &std::path::Path) -> Vec<String> {
    let own = root.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let mut found = Vec::new();
    for word in task.split_whitespace() {
        let word = word.trim_matches(|c: char| "`'\"«»“”()[]{},;:!?".contains(c)).trim_end_matches('.');
        if word.is_empty() || !word.contains(|c: char| c.is_ascii_alphanumeric()) || word.contains("://") {
            continue;
        }
        let mut path = word.trim_start_matches("./").trim_end_matches('/').to_string();
        if let Ok(inside) = std::path::Path::new(&path).strip_prefix(root) {
            path = inside.to_string_lossy().into_owned();
        } else if let Some(rest) = path.strip_prefix(&format!("{own}/")).filter(|_| !own.is_empty())
            && !root.join(&path).exists()
        {
            path = rest.to_string();
        }
        if path.is_empty() || path.starts_with('/') || path.split('/').any(|part| part == "..") {
            continue;
        }
        let full = root.join(&path);
        // (A word is a path when it is one here, and looks like one: "review" is no folder named review.)
        if (full.is_dir() || full.is_file()) && (path.contains('/') || path.contains('.') || full.is_dir()) {
            // (A bare word is the request's verb before it is a folder of that name.)
            let verb = ["review", "check", "fix", "look", "read", "explain", "audit", "please"];
            if !word.contains('/') && (path.len() < 3 || verb.contains(&path.to_lowercase().as_str())) {
                continue;
            }
            if !found.contains(&path) {
                found.push(path);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_file_steps_call_for_the_partial_failure_question() {
        let hunk = |text: &str| diff::FileDiff {
            path: "a.rs".into(),
            header: String::new(),
            hunks: vec![diff::Hunk { start: 1, len: 1, text: text.into() }],
        };
        let asked = questions(&[hunk("@@ -1 +1 @@\n+    std::fs::rename(&kept, &moved)?;\n")]);
        assert_eq!(asked.len(), 1);
        assert!(asked[0].contains("later step fails"));
        assert!(questions(&[hunk("@@ -1 +1 @@\n     std::fs::rename(&a, &b)?;\n+    total += 1;\n")]).is_empty());
    }

    #[test]
    fn a_task_may_name_its_base() {
        assert_eq!(named_base("Review the changes against origin/main."), Some("origin/main".into()));
        assert_eq!(named_base("Review my work"), None);
    }

    #[test]
    fn a_task_may_name_a_pull_request() {
        assert_eq!(
            named_pull("download diff https://github.com/wiserfunding/backend/pull/3887/files and review"),
            Some(("wiserfunding/backend".into(), 3887, "https://github.com/wiserfunding/backend/pull/3887".into()))
        );
        assert_eq!(named_pull("Review the changes against origin/main."), None);
        let short = named_pull("review acme/orderdesk#12").unwrap();
        assert_eq!((short.0.as_str(), short.1), ("acme/orderdesk", 12));
        assert_eq!(short.2, "https://github.com/acme/orderdesk/pull/12");
        assert_eq!(named_pull("see notes#3 in the doc"), None, "no owner/repo");
    }

    #[test]
    fn the_folders_and_files_a_request_writes_out_are_found_however_written() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("kleene");
        std::fs::create_dir_all(root.join("crates/core/src")).unwrap();
        std::fs::write(root.join("crates/core/src/lib.rs"), "").unwrap();
        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        std::fs::create_dir_all(root.join("review")).unwrap();
        let found = |task: &str| request_paths(task, &root);
        assert_eq!(found("please review kleene/crates весь код"), ["crates"]);
        assert_eq!(found("review `crates/`, then ./Cargo.toml."), ["crates", "Cargo.toml"]);
        let absolute = format!("review {}/crates/core/src/lib.rs", root.display());
        assert_eq!(found(&absolute), ["crates/core/src/lib.rs"]);
        assert_eq!(found("review the code https://github.com/acme/crates"), Vec::<String>::new());
        assert_eq!(found("review ../kleene and /etc"), Vec::<String>::new());
        assert_eq!(found("review crates/nothing-here"), Vec::<String>::new());
        assert_eq!(found("review crates"), ["crates"]);
        assert_eq!(found("review review/"), ["review"]);
    }

    #[test]
    fn a_remote_names_its_repository_exactly() {
        for url in [
            "git@github.com:acme/api.git",
            "https://github.com/acme/api",
            "https://github.com/acme/api.git\n",
            "ssh://git@github.com/acme/api.git",
        ] {
            assert_eq!(github_repo(url).as_deref(), Some("acme/api"), "{url}");
        }
        assert_eq!(github_repo("git@github.com:acme/api-v2.git").as_deref(), Some("acme/api-v2"));
        assert_eq!(github_repo("https://gitlab.com/acme/api"), None);
    }

    #[test]
    fn need_lines_are_read_and_numbers_line_up() {
        assert_eq!(needs_of("Looks risky.\nNeed: `discounted`\nNeed: src/a.rs:3-9\n"), ["discounted", "src/a.rs:3-9"]);
        assert!(needs_of("No findings.\nOutcome: done").is_empty());
        assert_eq!(numbered(&["a", "b", "c"], 1, 3), "2 | b\n3 | c");
    }

    struct NoSymbols;

    impl crate::code_index::CodeIndex for NoSymbols {
        fn symbol(&self, _: &str) -> Vec<crate::code_index::Hit> {
            Vec::new()
        }
        fn usages(&self, _: &str) -> Vec<crate::code_index::Hit> {
            Vec::new()
        }
        fn implementations(&self, _: &str) -> Vec<crate::code_index::Hit> {
            Vec::new()
        }
        fn outline(&self, _: &str) -> Vec<String> {
            Vec::new()
        }
        fn search(&self, _: &str) -> Vec<crate::code_index::Hit> {
            Vec::new()
        }
    }

    #[test]
    fn review_definitions_extend_past_thirty_lines_and_disclose_their_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let source = format!("fn long() {{\n{}    tail();\n}}\n", "    body();\n".repeat(70));
        std::fs::write(tmp.path().join("long.rs"), source).unwrap();
        assert!(numbered_definition(tmp.path(), "long.rs", 1, &NoSymbols).unwrap().contains("tail();"));
        std::fs::write(tmp.path().join("long.rs"), format!("fn long() {{\n{}}}\n", "    body();\n".repeat(300)))
            .unwrap();
        let context = numbered_definition(tmp.path(), "long.rs", 1, &NoSymbols).unwrap();
        assert!(context.contains("Context truncated at line 200"));
        assert!(context.contains("Need: long.rs:201-302"));
    }

    #[test]
    fn an_added_table_entry_is_shown_where_its_key_is_used() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::write(
            tmp.path().join("src/changes.rs"),
            "fn a() {\n    say(language, \"Send the answers to {name}\");\n}\n",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("src/i18n.rs"),
            "const T: &[(&str, &str)] = &[\n    (\"Send the answers to {name}\", \"Отправьте ответы {name}\"),\n];\n",
        )
        .unwrap();
        let diff = "diff --git a/src/i18n.rs b/src/i18n.rs\n--- a/src/i18n.rs\n+++ b/src/i18n.rs\n@@ -1,2 +1,3 @@\n const T: &[(&str, &str)] = &[\n+    (\"Send the answers to {name}\", \"Отправьте ответы {name}\"),\n ];\n";
        let files = diff::parse(diff);
        let parts = literal_usages(tmp.path(), &files);
        assert_eq!(parts.len(), 1, "{parts:?}");
        assert!(
            parts[0].contains("Send the answers to {name}") && parts[0].contains("src/changes.rs:2"),
            "{}",
            parts[0]
        );
        assert!(!parts[0].contains("src/i18n.rs:2"), "the changed line itself is not a use: {}", parts[0]);
        // Code that only mentions a string is no table.
        let code = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-x\n+    println!(\"hello there\");\n";
        assert!(literal_usages(tmp.path(), &diff::parse(code)).is_empty());
    }

    #[test]
    fn a_finding_must_cite_code_the_review_was_shown() {
        let answer = "- **bug** `src/a.rs:3` — wrong sign\n- **risk** `src/elsewhere.rs:9` — presumably breaks\n";
        assert_eq!(uncited(answer, &["src/a.rs".into()], ""), ["src/elsewhere.rs"]);
        assert!(uncited(answer, &["src/a.rs".into()], "### src/elsewhere.rs\n```").is_empty(), "fetched counts");
        assert!(uncited("No findings.", &[], "").is_empty());
        assert_eq!(uncited("bug `missing.rs:1` Wrong sign.", &[], ""), ["missing.rs"]);
        assert_eq!(uncited("1. risk `missing.rs:1` Wrong sign.", &[], ""), ["missing.rs"]);
    }
}
