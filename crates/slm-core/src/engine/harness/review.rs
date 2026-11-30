//! The review's harness steps: the changes to review, then what they touch.

use super::{check, context, diff};
use crate::engine::{Engine, Run, Stop};
use crate::events::Event;
use crate::interrupt::Interrupt;
use crate::process;
use crate::tools::ToolView;
use regex::Regex;
use std::sync::LazyLock;
use std::time::Duration;

const GIT_TIMEOUT: Duration = Duration::from_secs(60);
const MOST_SYMBOLS: usize = 8;
const MOST_CALLERS: usize = 5;

static AGAINST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bagainst\s+([\w./@^~-]+)").expect("valid regex"));

/// The base a task names (`… against <ref>`), if any.
pub fn named_base(task: &str) -> Option<String> {
    AGAINST.captures(task).map(|c| c[1].trim_end_matches('.').to_string())
}

impl Engine<'_> {
    fn git(&self, args: &[&str]) -> Option<String> {
        let out =
            process::run(process::program("git", args, &self.config.root), GIT_TIMEOUT, &Interrupt::default()).ok()?;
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
        let uncommitted = self.git(&["diff", "-U5", "HEAD"]).unwrap_or_default();
        let (what, text) = if uncommitted.trim().is_empty() {
            let base = named_base(&run.task).unwrap_or_else(|| self.default_branch());
            let range = format!("{base}...HEAD");
            let text = self.git(&["diff", "-U5", &range]).unwrap_or_default();
            (format!("the branch against {base}"), text)
        } else {
            ("the uncommitted changes".to_string(), uncommitted)
        };
        let files = diff::parse(&text);
        if files.iter().all(|f| f.hunks.is_empty()) {
            run.facts.set("diff.empty");
            let view = ToolView::Summary(format!("nothing to review in {what}"));
            self.emit(run, Event::ToolFinished { title: "Diff".into(), ok: true, view });
            run.summary = Some(format!("No changes to review in {what}."));
            return Ok(());
        }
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
        run.diff = shown;
        run.draft = Some(message);
        Ok(())
    }

    pub(super) fn gather_context(&mut self, run: &mut Run<'_>) {
        self.emit(run, Event::ToolStarted { title: "Context".into() });
        let budget = self.source_chars() / 2;
        let mut parts = Vec::new();
        let mut size = 0;
        let mut names = Vec::new();
        for file in &run.diff {
            let symbols = diff::outline_symbols(&self.index.outline(&file.path));
            for s in diff::changed(&symbols, &file.hunks) {
                if names.len() == MOST_SYMBOLS {
                    break;
                }
                let mut part = context::snippet(&self.config.root, &file.path, s.line).unwrap_or_default();
                let callers: Vec<String> = self
                    .index
                    .usages(&s.name)
                    .into_iter()
                    .filter(|h| !(h.path == file.path && h.line == s.line))
                    .take(MOST_CALLERS)
                    .map(|h| h.describe())
                    .collect();
                if !callers.is_empty() {
                    part.push_str(&format!("\nUsed at:\n{}", callers.join("\n")));
                }
                if size + part.len() > budget {
                    break;
                }
                size += part.len();
                parts.push(part);
                names.push(s.name);
            }
        }
        if !parts.is_empty() {
            let block = format!("\n\nWhat the changes touch, as it is now:\n\n{}", parts.join("\n\n"));
            run.draft.get_or_insert_with(String::new).push_str(&block);
        }
        let found = if names.is_empty() { "nothing indexed".to_string() } else { names.join(", ") };
        self.emit(run, Event::ToolFinished { title: "Context".into(), ok: true, view: ToolView::Summary(found) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_may_name_its_base() {
        assert_eq!(named_base("Review the changes against origin/main."), Some("origin/main".into()));
        assert_eq!(named_base("Review my work"), None);
    }
}
