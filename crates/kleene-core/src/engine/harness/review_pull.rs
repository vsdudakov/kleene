//! What a review does at GitHub besides reading the diff: the instruction files of the pull request's
//! own repository, read before the review, and the finished report posted as a comment when the
//! request asked for that.

use super::review::github_repo;
use crate::engine::io::Asker;
use crate::engine::{Engine, Run, Stop};
use crate::events::{Event, Tone};
use crate::instructions;
use crate::process;
use crate::tools::{Admission, Effect, Gate, ToolSpec, ToolView};
use serde_json::json;

/// The most instruction files fetched for one pull request.
const MOST_FILES: usize = 12;

/// What a project's own text about reviews is found by, in its instructions and the files they link.
const REVIEW_WORDS: &[&str] = &["review", "reviews", "reviewer"];
/// The most of the project's guidance a posted text is written from.
const OUTWARD_CHARS: usize = 30_000;
const POSTED_RULES: &str = "Write the comment this review posts on the pull request, in the shape the project's instructions give a review comment (its verdict line, one line per finding, folded checks, a machine marker: whatever they ask), in the language the project writes in (English when unsure).\n- Every finding of the report goes in, with its file, line, problem and fix; add none, drop none, change no meaning. No findings is the verdict the instructions give a clean review.\n- Claim nothing the review did not do: a check it did not run is not run (N/A, with why), never passed. Fill a field from the facts given; one with no fact for it is left out.\n- No preamble, no mention of the conversation; identifiers, paths and errors exactly as they are.\nReturn JSON only: {\"body\": the comment's Markdown}.";

const FOREIGN_RULES: &str = "The project instructions in the system prompt belong to the checkout here, which is another repository: do not apply them to this change.";

impl Engine<'_> {
    /// The instruction files that speak for the reviewed files and are not in the system prompt: in a
    /// checkout, those beside the changed files; for a pull request reviewed by its link, those of its
    /// own repository at its base. A review of another repository's pull request was given the
    /// instructions of the folder kleene was started in, and none of its own.
    pub(super) fn gather_instructions(&mut self, run: &mut Run<'_>) {
        let changed: Vec<String> = run.all_diff.iter().map(|f| f.path.clone()).collect();
        if changed.is_empty() {
            return;
        }
        if run.no_source.is_none() {
            run.instructions = instructions::beside(&self.config.root, &changed, &self.config.instructions);
            run.instructions_given.extend(run.instructions.iter().map(|(path, _)| path.clone()));
            return;
        }
        let Some((repo, number, _)) = run.pull.clone() else { return };
        self.emit(run, Event::ToolStarted { title: "Instructions".into() });
        let here = self.gh_text("git", &["remote", "get-url", "origin"]).ok().and_then(|url| github_repo(&url));
        let foreign = here.as_deref() != Some(repo.as_str());
        match self.pull_instructions(&repo, number, &changed) {
            Ok(mut files) => {
                let mut known = Vec::new();
                if !foreign {
                    // (This checkout is that repository: the root's own are in the system prompt already.)
                    let root = &self.config.root;
                    files.retain(|(path, _)| {
                        let there = self.config.instructions.contains(&root.join(path));
                        if there {
                            known.push(format!("{path} (in the system prompt)"));
                        }
                        !there
                    });
                }
                let mut named: Vec<String> = files.iter().map(|(path, _)| path.clone()).collect();
                named.extend(known);
                let found = if named.is_empty() {
                    format!("{repo} has no instruction files for these files")
                } else {
                    named.join(", ")
                };
                run.instructions = files;
                run.instructions_note = foreign.then_some(FOREIGN_RULES);
                self.emit(
                    run,
                    Event::ToolFinished { title: "Instructions".into(), ok: true, view: ToolView::Summary(found) },
                );
            }
            Err(why) => {
                // The review goes on, and says what it did not have.
                run.instructions_note = foreign.then_some(FOREIGN_RULES);
                let why = format!("The instruction files of {repo} could not be read: {why}");
                let view = ToolView::Summary(why.clone());
                self.emit(run, Event::ToolFinished { title: "Instructions".into(), ok: false, view });
                self.emit(run, Event::Note { tone: Tone::Warning, text: why });
            }
        }
    }

    /// The gathered instruction files that speak for `files`, as the block a review prompt ends with.
    pub(super) fn instructions_for(&self, run: &Run<'_>, files: &[&str]) -> String {
        let apply: Vec<(String, String)> = run
            .instructions
            .iter()
            .filter(|(path, _)| files.iter().any(|file| instructions::applies(path, file)))
            .cloned()
            .collect();
        let parts = instructions::parts(&apply, self.config.budget.instructions_chars);
        let mut block = String::new();
        if !parts.is_empty() {
            let whose = if run.no_source.is_some() { "the pull request's repository" } else { "the changed files" };
            block.push_str(&format!(
                "\n\n# Instructions of {whose}\n\nThe change is to keep these rules; a rule it breaks is a finding, cited at the changed line.\n\n{parts}"
            ));
        }
        if let Some(note) = run.instructions_note {
            block.push_str("\n\n");
            block.push_str(note);
        }
        block
    }

    /// The instruction files of `repo` at the pull request's base that speak for `changed`: the base
    /// and not the head, so a change cannot write the rules it is reviewed by.
    fn pull_instructions(&self, repo: &str, number: u64, changed: &[String]) -> Result<Vec<(String, String)>, String> {
        let number = number.to_string();
        let base = self
            .gh_text("gh", &["pr", "view", &number, "--repo", repo, "--json", "baseRefOid", "--jq", ".baseRefOid"])?;
        // (Output and errors arrive as one text: the commit is the line that is one.)
        let Some(base) =
            base.lines().map(str::trim).find(|l| l.len() >= 40 && l.chars().all(|c| c.is_ascii_hexdigit()))
        else {
            return Err(format!(
                "`gh pr view` gave no base commit: {}",
                base.trim().chars().take(200).collect::<String>()
            ));
        };
        let tree = self
            .gh_text("gh", &["api", &format!("repos/{repo}/git/trees/{base}?recursive=1"), "--jq", &tree_filter()])?;
        let mut out = Vec::new();
        for path in applicable(&tree, changed) {
            let text = self.gh_text(
                "gh",
                &[
                    "api",
                    &format!("repos/{repo}/contents/{path}?ref={base}"),
                    "-H",
                    "Accept: application/vnd.github.raw",
                ],
            )?;
            out.push((path, text));
        }
        Ok(out)
    }

    fn gh_text(&self, program: &str, args: &[&str]) -> Result<String, String> {
        match process::run(
            process::program(program, args, &self.config.root),
            self.config.limits.shell_timeout,
            self.interrupt,
        ) {
            Ok(out) if out.success() => Ok(out.text),
            Ok(out) => Err(out.text.trim().chars().take(400).collect()),
            Err(e) => Err(format!("{e} (is GitHub's `gh` installed and signed in?)")),
        }
    }

    /// The request asked for the review to be posted: its report becomes one comment on the pull
    /// request it names. The person's own `gh` posts it, after the permission gate (it is a write
    /// outside this computer). A review that was to be posted and was not is not done: the run stops
    /// as stuck with the reason, and the report stays its answer.
    pub(super) fn publish_review(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        let title = "Comment".to_string();
        self.emit(run, Event::ToolStarted { title: title.clone() });
        let not_posted = |engine: &mut Self, run: &mut Run<'_>, why: String| {
            let why = format!("The review is finished, but its comment was not posted: {why}");
            let view = ToolView::Summary(why.clone());
            engine.emit(run, Event::ToolFinished { title: "Comment".into(), ok: false, view });
            Err(Stop::Stuck(why))
        };
        let Some((repo, number, url)) = run.pull.clone() else {
            let why = "the request names no pull request by its link. Name it, or post the report yourself.";
            return not_posted(self, run, why.into());
        };
        let Some(report) = run.review_report.clone().filter(|r| !r.trim().is_empty()) else {
            return not_posted(self, run, "there is no report to post.".into());
        };
        // (Posted in the shape the project gives a review comment, when it gives one: its harness asked for a
        // verdict, one line per finding and a marker, and got "No confirmed findings. Outcome: done".)
        let report = self.posted_comment(run, &repo, number, &report).unwrap_or(report);
        let dir = self.config.scratch_dir.clone().unwrap_or_else(std::env::temp_dir);
        let file = dir.join(format!("kleene-review-{}.md", run.id));
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, &report)) {
            return not_posted(self, run, format!("the report could not be written to {}: {e}", file.display()));
        }
        let body = file.display().to_string();
        let number = number.to_string();
        let args = comment_args(&repo, &number, &body);
        let command = format!("gh {}", args.join(" "));
        let allowed = self.admit_publication(run, &command, &format!("Comment({url})"));
        let outcome = match allowed {
            Admission::Allow => self.gh_text("gh", &args).map_err(|why| format!("`gh pr comment` failed: {why}")),
            Admission::Refuse(why) => Err(format!(
                "{why} Say yes when kleene asks, or allow it with a permission rule `Shell(gh pr comment:*)`."
            )),
        };
        let _ = std::fs::remove_file(&file);
        match outcome {
            Ok(out) => {
                // (`gh` prints the comment's address.)
                let at =
                    out.lines().rev().find(|l| l.trim().starts_with("https://")).map_or(url, |l| l.trim().to_string());
                let view = ToolView::Summary(format!("posted: {at}"));
                self.emit(run, Event::ToolFinished { title, ok: true, view });
                run.summary = Some(format!("The review is posted as a comment: {at}"));
                Ok(())
            }
            Err(why) => not_posted(self, run, why),
        }
    }

    /// The gate a model's `gh pr comment` in the shell would pass: the mode, the rules, else the person.
    /// The review `report` as the comment the project's instructions ask a review to post on a pull request
    /// (their shape, their language); `None` when they give no shape or the model wrote nothing usable.
    fn posted_comment(&mut self, run: &mut Run<'_>, repo: &str, number: u64, report: &str) -> Option<String> {
        let here = self.gh_text("git", &["remote", "get-url", "origin"]).ok().and_then(|url| github_repo(&url));
        let mut rules = String::new();
        if here.as_deref() == Some(repo) {
            let files = &self.config.instructions;
            rules.push_str(&instructions::section(files, &self.config.root, OUTWARD_CHARS / 3));
            rules.push_str("\n\n");
            rules.push_str(&crate::outward::guidance(files, &self.config.root, REVIEW_WORDS, OUTWARD_CHARS));
        } else {
            rules.push_str(&instructions::parts(&run.instructions, OUTWARD_CHARS));
        }
        if !REVIEW_WORDS.iter().any(|w| rules.to_lowercase().contains(w)) {
            return None;
        }
        let number = number.to_string();
        let head = self
            .gh_text("gh", &["pr", "view", &number, "--repo", repo, "--json", "headRefOid", "--jq", ".headRefOid"])
            .unwrap_or_default();
        let shown = format!(
            "{rules}\n\n# The pull request\n{repo}#{number}, head commit {}\n\n# The reviewer\nkleene on the model {}. It read the diff and the source; it ran no tests and no lint.\n\n# The review report\n{report}",
            head.trim(),
            self.model.name()
        );
        let messages = [json!({"role": "system", "content": POSTED_RULES}), json!({"role": "user", "content": shown})];
        let schema = json!({"type": "object", "properties": {"body": {"type": "string"}}, "required": ["body"], "additionalProperties": false});
        let none = json!([]);
        let request = crate::model::Request {
            messages: &messages,
            tools: &none,
            effort: crate::model::Effort::Low,
            max_tokens: 4096,
            require_tool: false,
            schema: Some(("review_comment", &schema)),
        };
        let reply = self.ask_once(&request, run).ok()?;
        let text = reply.content.trim();
        let json = text.get(text.find('{')?..=text.rfind('}')?)?;
        let body: String = serde_json::from_str::<serde_json::Value>(json).ok()?.get("body")?.as_str()?.trim().into();
        (!body.is_empty()).then_some(body)
    }

    fn admit_publication(&mut self, run: &mut Run<'_>, command: &str, title: &str) -> Admission {
        let spec = self.tools.find("shell").cloned().unwrap_or_else(|| ToolSpec {
            name: "shell".into(),
            label: "Shell".into(),
            description: String::new(),
            parameters: serde_json::Value::Null,
            effect: Effect::Execute,
            subject: Some("command".into()),
        });
        let log = &mut run.log;
        let mut write = |e: &Event| log.write(e);
        let mut asker = Asker {
            io: &mut *self.io,
            permissions: &mut *self.permissions,
            next_id: &mut run.next_id,
            waited: &mut run.waited,
            read_only: false,
            scope: None,
            access: &mut *self.access,
            interrupt: self.interrupt,
            root: &self.config.root,
            log: &mut write,
        };
        asker.admit(&spec, title, &json!({ "command": command }))
    }
}

/// `gh`'s arguments that post the file `body` as a comment on pull request `number` of `repo`.
fn comment_args<'a>(repo: &'a str, number: &'a str, body: &'a str) -> [&'a str; 7] {
    ["pr", "comment", number, "--repo", repo, "--body-file", body]
}

/// The `jq` filter that leaves of a repository's tree the paths of its instruction files.
fn tree_filter() -> String {
    let names: Vec<String> = instructions::NAMES.iter().map(|name| regex::escape(name)).collect();
    let pattern = format!("(^|/)({})$", names.join("|")).replace('\\', "\\\\");
    format!(r#".tree[] | select(.type == "blob") | .path | select(test("{pattern}"))"#)
}

/// Of the instruction files in `tree` (a path a line), those that speak for a `changed` file, the
/// outermost first; a path that is not plainly one is left out, and so is what is past [`MOST_FILES`].
fn applicable(tree: &str, changed: &[String]) -> Vec<String> {
    let plain = |path: &str| path.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c));
    let mut paths: Vec<String> = tree
        .lines()
        .map(str::trim)
        .filter(|path| plain(path) && !path.split('/').any(|part| part == ".."))
        .filter(|path| changed.iter().any(|file| instructions::applies(path, file)))
        .map(String::from)
        .collect();
    paths.sort_by_key(|path| (path.matches('/').count(), path.clone()));
    paths.dedup();
    paths.truncate(MOST_FILES);
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_is_posted_from_a_file_to_the_named_pull_request_and_is_a_publication() {
        let args = comment_args("acme/api", "7", "/tmp/r.md");
        assert_eq!(args.join(" "), "pr comment 7 --repo acme/api --body-file /tmp/r.md");
        assert!(crate::authority::publication_command(&format!("gh {}", args.join(" "))));
    }

    #[test]
    fn of_a_repository_s_tree_the_instruction_files_above_the_changed_files_are_taken() {
        let filter = tree_filter();
        assert!(filter.contains(r"CLAUDE\\.md|CLAUDE\\.local\\.md|AGENTS\\.md"), "{filter}");
        assert!(filter.contains(r"\\.github/copilot\\-instructions\\.md"), "{filter}");
        let tree = "frontend/AGENTS.md\nbackend/app/CLAUDE.md\nAGENTS.md\nbackend/AGENTS.md\n../AGENTS.md\nbackend/a b/AGENTS.md\nbackend/README.md\n";
        let changed = ["backend/app/main.py".to_string(), "backend/a b/x.py".to_string()];
        assert_eq!(applicable(tree, &changed), ["AGENTS.md", "backend/AGENTS.md", "backend/app/CLAUDE.md"]);
        assert_eq!(applicable(tree, &["docs/x.md".to_string()]), ["AGENTS.md"]);
    }
}
