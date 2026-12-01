//! The harness steps: the work a flow gives to code instead of the model.

pub mod audit;
pub mod candidates;
pub mod check;
pub mod context;
pub mod diagnostics;
pub mod diff;
pub mod gather;
pub mod imports;
pub mod locate;
pub mod mutants;
pub mod review;
pub mod search;
mod split;

use super::{Engine, Run, Stop};
use crate::events::{Event, Tone};
use crate::flow::Harness;
use crate::process;
use crate::tools::ToolView;
use check::Severity;
use std::time::Duration;

/// One run of the check.
#[derive(Clone, Debug)]
pub(crate) struct CheckRun {
    pub output: String,
    pub passes: bool,
    pub severity: Severity,
}

impl Engine<'_> {
    pub(super) fn harness(&mut self, step: Harness, run: &mut Run<'_>) -> Result<(), Stop> {
        match step {
            Harness::Check => self.check(run),
            Harness::Gather => {
                self.gather(run);
                Ok(())
            }
            Harness::Context => {
                self.context(run);
                Ok(())
            }
            Harness::Rollback => {
                self.rollback(run);
                Ok(())
            }
            Harness::Summarize => {
                self.summarize(run);
                Ok(())
            }
            Harness::GatherDiff => self.gather_diff(run),
            Harness::GatherContext => {
                self.gather_context(run);
                Ok(())
            }
            Harness::FetchNeeds => {
                self.fetch_needs(run);
                Ok(())
            }
            Harness::Split => {
                self.split(run);
                Ok(())
            }
            Harness::Merge => {
                self.merge(run);
                Ok(())
            }
            Harness::Target => {
                self.target(run);
                Ok(())
            }
            Harness::Mutants => self.mutants(run),
            Harness::GitState => {
                self.git_state(run);
                Ok(())
            }
            Harness::Audit => {
                self.audit_review(run);
                Ok(())
            }
            Harness::AuditCollect => {
                self.audit(run);
                Ok(())
            }
        }
    }

    fn check_command(&self, run: &mut Run<'_>) -> Result<String, Stop> {
        if let Some(c) = &run.check {
            return Ok(c.clone());
        }
        let found = check::detect(&self.config.root)
            .ok_or_else(|| Stop::Failed("No check found: name one with --check.".into()))?;
        run.check = Some(found.clone());
        Ok(found)
    }

    pub(super) fn check(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        let command = self.check_command(run)?;
        let title = format!("Check({command})");
        self.emit(run, Event::ToolStarted { title: title.clone() });
        let cmd = process::shell(&command, &self.config.root);
        let out = process::run(cmd, self.config.limits.check_timeout, self.interrupt)
            .map_err(|e| Stop::Failed(format!("could not run the check: {e}")))?;
        if out.ended == process::Ended::Interrupted {
            return Err(Stop::Cancelled);
        }
        let passes = out.success();
        let now = CheckRun { severity: check::severity(&out.text, passes), output: out.text, passes };
        let line = check::summary(&now.output);
        self.emit(run, Event::ToolFinished { title, ok: passes, view: ToolView::Summary(line) });
        read_check(&now, run);
        if run.stats.model_calls > 0 {
            let verdict = self.verdict(&command, &now, run);
            run.conversation.tell(&verdict);
        }
        run.last_check = Some(now);
        Ok(())
    }

    /// What the model is told after its edit: the result, and the source of
    /// files the new output names that it has not seen.
    fn verdict(&self, command: &str, now: &CheckRun, run: &mut Run<'_>) -> String {
        if now.passes {
            return format!("The check `{command}` passes.");
        }
        let mut text = format!("The check still fails:\n```\n{}\n```", check::digest(&now.output));
        let unseen: Vec<String> = gather::named_files(&self.config.root, &now.output)
            .into_iter()
            .filter(|f| !run.context.shown.contains(f))
            .collect();
        if !unseen.is_empty() {
            let more =
                gather::shown(&self.config.root, unseen, self.config.limits.whole_file_lines, self.source_chars() / 2);
            for f in &more.files {
                run.context.saw(f);
            }
            if !more.source.is_empty() {
                text.push_str(&format!("\n\nSource it names:\n\n{}", more.source));
            }
        }
        text
    }

    /// How much source the fix context may hold: about half the prompt budget.
    pub(super) fn source_chars(&self) -> usize {
        (self.config.budget.prompt_tokens() * 2).min(40_000)
    }

    fn gather(&mut self, run: &mut Run<'_>) {
        let output = run.last_check.as_ref().map(|c| c.output.clone()).unwrap_or_default();
        let command = run.check.clone().unwrap_or_default();
        self.emit(run, Event::ToolStarted { title: "Context".into() });
        let limits = &self.config.limits;
        let g = gather::gather(
            &self.config.root,
            &run.task,
            &output,
            &command,
            self.index,
            limits.whole_file_lines,
            self.source_chars(),
        );
        for f in &g.files {
            run.context.saw(f);
        }
        let state = if run.last_check.as_ref().is_some_and(|c| c.passes) { "passes" } else { "fails" };
        let message = format!(
            "Task: {}\n\nThe check `{command}` {state}:\n```\n{}\n```\n\nSource:\n\n{}",
            run.task,
            check::digest(&output),
            g.source
        );
        run.conversation.push_user(&message);
        let found = if g.files.is_empty() { "none found".to_string() } else { g.files.join(", ") };
        self.emit(run, Event::ToolFinished { title: "Context".into(), ok: true, view: ToolView::Summary(found) });
    }

    fn context(&mut self, run: &mut Run<'_>) {
        let limits = &self.config.limits;
        let (block, whole) = context::attach(&self.config.root, &run.task, self.index, limits.whole_file_lines);
        for f in &whole {
            run.context.saw(f);
        }
        let recalled = self.memory.recall(&run.task);
        let mut message = run.task.clone();
        if !recalled.is_empty() {
            message.push_str(&format!("\n\nFrom memory:\n{}", recalled.join("\n")));
        }
        if !block.is_empty() {
            message.push_str(&format!("\n\n{block}"));
        }
        if let Some(language) = context::language(&run.task) {
            message.push_str(&format!("\n\n(Answer in {language}.)"));
        }
        run.conversation.push_user(&message);
    }

    /// One mutant per function the task names (at most four), each tried in
    /// a copy of the project of its own and checked there, never in the
    /// project; only a file the gate would let the model edit without
    /// asking (and not protected) is mutated. The mutants the check passes
    /// are told.
    fn mutants(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        run.facts.set("mutants.ran");
        let command = self.check_command(run)?;
        let names = context::mentions(&self.config.root, &run.task).names;
        self.emit(run, Event::ToolStarted { title: "Mutants".into() });
        let (mut tried, mut missed) = (0, Vec::new());
        let scratch = self.config.scratch_dir.clone();
        for name in names.iter().take(4) {
            let Some(scratch) = &scratch else { break };
            let hits = self.index.symbol(name);
            let Some(hit) = hits.iter().find(|h| {
                h.kind.as_deref().is_some_and(|k| ["function", "method"].contains(&k)) && !h.path.contains("test")
            }) else {
                continue;
            };
            let Ok((path, full)) = crate::tools::builtin::files::contained(&self.config.root, &hit.path) else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(&full) else { continue };
            let lines: Vec<&str> = text.lines().collect();
            let Some(span) = context::definition_span(&lines, hit.line) else { continue };
            let Some(m) = mutants::mutant(&text, span) else { continue };
            let args = serde_json::json!({"path": path, "old": text, "new": m.text});
            if !self.quietly_allowed_change("edit", &args, false, run) {
                continue;
            }
            let copy = scratch.join(format!("{}-mutant-{tried}", run.id));
            let checked = super::samples::copy_project(&self.config.root, &copy).is_ok()
                && std::fs::write(copy.join(&path), &m.text).is_ok();
            let passes = checked
                && process::run(process::shell(&command, &copy), self.config.limits.check_timeout, self.interrupt)
                    .is_ok_and(|o| o.success());
            let _ = std::fs::remove_dir_all(&copy);
            if !checked {
                continue;
            }
            tried += 1;
            if passes {
                missed.push(format!("`{name}` in {path} with `{}` changed to `{}` on line {}", m.from, m.to, m.line));
            }
        }
        if let Some(scratch) = &scratch {
            let _ = std::fs::remove_dir(scratch);
        }
        let line = format!("{} of {tried} mistakes caught", tried - missed.len());
        self.emit(
            run,
            Event::ToolFinished { title: "Mutants".into(), ok: missed.is_empty(), view: ToolView::Summary(line) },
        );
        if !missed.is_empty() {
            run.facts.set("mutant.survived");
            run.draft = Some(format!(
                "Your tests still pass when the code is wrong: {}. Add tests that fail on such a change; do not change the code.",
                missed.join("; ")
            ));
        }
        Ok(())
    }

    /// After an operation: the tree's state as git sees it, so the model ends
    /// on what is there rather than on what it meant to do.
    fn git_state(&mut self, run: &mut Run<'_>) {
        run.facts.set("state.shown");
        let git = |args: &[&str]| {
            process::run(process::program("git", args, &self.config.root), Duration::from_secs(30), self.interrupt)
                .ok()
                .filter(process::Output::success)
                .map(|o| o.text.trim().to_string())
        };
        let Some(status) = git(&["status", "-sb", "--untracked-files=all"]) else { return };
        let last = git(&["log", "-1", "--oneline", "--decorate"]).unwrap_or_default();
        let apart = git(&["rev-list", "--left-right", "--count", "HEAD...@{u}"])
            .map(|c| {
                let (ahead, behind) = c.split_once(char::is_whitespace).unwrap_or(("?", "?"));
                format!("\nAgainst its upstream: {} ahead, {} behind.", ahead.trim(), behind.trim())
            })
            .unwrap_or_default();
        run.draft = Some(format!(
            "The working tree now:\n```\n{status}\n```\nLast commit: {last}{apart}\nIf this is what the request asked for, say so in one line; otherwise go on."
        ));
        self.emit(run, Event::ToolFinished { title: "State".into(), ok: true, view: ToolView::Summary(last) });
    }

    /// A review's findings must cite files it was shown (the diff, the
    /// context, what it fetched); "No findings" is a valid review.
    fn audit_review(&mut self, run: &mut Run<'_>) {
        let answer = run.conversation.last_answer().unwrap_or_default();
        let shown: Vec<String> =
            run.diff.iter().map(|f| f.path.clone()).chain(run.context.shown.iter().cloned()).collect();
        let messages = run
            .conversation
            .messages()
            .iter()
            .map(|m| m["content"].as_str().unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\n");
        let uncited = review::uncited(answer, &shown, &messages);
        let line = if uncited.is_empty() {
            "every finding cites code shown".to_string()
        } else {
            format!("not shown: {}", uncited.join(", "))
        };
        self.emit(
            run,
            Event::ToolFinished { title: "Audit".into(), ok: uncited.is_empty(), view: ToolView::Summary(line) },
        );
        if !uncited.is_empty() {
            run.facts.set("review.uncited");
            run.draft = Some(format!(
                "These findings cite code you were not shown: {}. Keep only findings about code shown above (or ask for it with `Need:`), then write the review again.",
                uncited.join(", ")
            ));
        }
    }

    fn target(&mut self, run: &mut Run<'_>) {
        let named = context::mentions(&self.config.root, &run.task);
        let text = context::target_note(&named.paths, &run.context.shown, &named.names);
        run.draft = Some(text);
    }

    fn rollback(&mut self, run: &mut Run<'_>) {
        let restored = run.changes.roll_back(&self.config.root);
        run.last_check = run.check_before_edit.take();
        let text = if restored.is_empty() {
            "Your last edit made the check worse.".to_string()
        } else {
            format!(
                "Your last edit made the check worse, so it was undone: {} are as they were before it.",
                restored.join(", ")
            )
        };
        run.conversation.tell(&format!("{text} Try a different fix."));
        let view = ToolView::Summary(format!(
            "restored {}",
            if restored.is_empty() { "nothing".into() } else { restored.join(", ") }
        ));
        self.emit(run, Event::ToolFinished { title: "Rollback".into(), ok: true, view });
    }

    fn summarize(&mut self, run: &mut Run<'_>) {
        let changed = run.changes.changed(&self.config.root);
        let lines: Vec<String> = changed.iter().map(|(p, a, r)| format!("{p} (+{a} -{r})")).collect();
        if run.summary.is_none() {
            run.summary = Some(if lines.is_empty() {
                "Nothing changed.".into()
            } else {
                format!("Changed {}.", lines.join(", "))
            });
        }
        if !lines.is_empty() {
            self.emit(run, Event::Note { tone: Tone::Info, text: format!("Changed {}", lines.join(", ")) });
        }
    }
}

fn read_check(now: &CheckRun, run: &mut Run<'_>) {
    let before = run.check_before_edit.as_ref().or(run.last_check.as_ref());
    run.facts.checked(now.passes);
    run.facts.set_if("check.broken", now.severity.broken);
    run.facts.count("checks", 1);
    if let Some(before) = before.filter(|_| !now.passes) {
        run.facts.set_if("check.worse", now.severity > before.severity);
    }
    let unchanged = run.last_check.as_ref().is_some_and(|l| !now.passes && l.output == now.output);
    run.facts.set_if("check.unchanged", unchanged);
    if unchanged {
        run.facts.count("stalls", 1);
    } else {
        run.facts.put("stalls", 0);
    }
}
