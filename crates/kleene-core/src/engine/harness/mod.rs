//! The harness steps: the work a flow gives to code instead of the model.

pub use crate::project::candidates;
pub use crate::project::check;
pub use crate::project::context;
pub use crate::project::diagnostics;
pub use crate::project::diff;
pub use crate::project::gather;
pub use crate::project::imports;
pub use crate::project::locate;
pub use crate::project::mutants;
mod hygiene;
pub mod review;
pub(super) mod review_context;
mod review_files;
mod review_pull;
mod review_report;
pub use crate::project::search;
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
            Harness::Message => {
                run.conversation.push_user(&run.task);
                // (A pull request named by its link is the change to review: nothing here is looked for.)
                if self.unit.is_none() && review::named_pull(&run.task).is_some() {
                    run.facts.set("task.pull");
                }
                Ok(())
            }
            Harness::Check => self.check(run),
            Harness::Gather => {
                self.gather(run);
                if let Some(p) = &mut run.pipeline {
                    let snapshot = crate::artifacts::snapshot::Snapshot::capture(&self.config.root)
                        .map_err(|e| Stop::Stuck(e.to_string()))?;
                    p.locations(snapshot, run.context.shown.clone())?;
                }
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
            Harness::GatherScope => self.gather_scope(run),
            Harness::CollectReviewContext => self.collect_review_context(run),
            Harness::GatherContext => {
                self.gather_context(run);
                Ok(())
            }
            Harness::Split => {
                self.split(run);
                Ok(())
            }
            Harness::Merge => self.merge(run),
            Harness::Target => {
                self.target(run);
                Ok(())
            }
            Harness::Mutants => self.mutants(run),
            Harness::GitState => {
                self.git_state(run);
                Ok(())
            }
            Harness::Audit => self.audit_review(run),
            Harness::PublishReview => self.publish_review(run),
            Harness::Hygiene => {
                self.hygiene(run);
                Ok(())
            }
            Harness::AssetBegin => {
                self.asset_begin();
                Ok(())
            }
            Harness::AssetBrief => {
                self.asset_brief(run);
                Ok(())
            }
            Harness::AssetCheck => {
                self.asset_check(run);
                Ok(())
            }
            Harness::ReviewFiles => self.review_files(run),
        }
    }

    fn check_command(&self, run: &mut Run<'_>) -> Result<String, Stop> {
        if let Some(c) = &run.check {
            return Ok(c.clone());
        }
        let found = self
            .config
            .languages
            .detect_check(&self.config.root)
            .ok_or_else(|| Stop::Failed("No check found: name one with --check.".into()))?;
        run.check = Some(found.clone());
        Ok(found)
    }

    pub(super) fn check(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        if let Some(proposal) = run.context.proposed_check.take() {
            let pipeline =
                run.pipeline.as_ref().ok_or_else(|| Stop::Stuck("check proposal outside a pipeline".into()))?;
            if pipeline.evidence.base_run.is_some() {
                return Err(Stop::Stuck("accepted check cannot be replaced".into()));
            }
            run.additional_check = Some(proposal);
        }
        let command = self.check_command(run)?;
        let label = run
            .additional_check
            .as_ref()
            .map_or(command.clone(), |extra| format!("{command}; then {}", extra.display()));
        let title = format!("Check({label})");
        self.emit(run, Event::ToolStarted { title: title.clone() });
        let snapshot = if run.pipeline.is_some() {
            Some(
                crate::artifacts::snapshot::Snapshot::capture(&self.config.root)
                    .map_err(|e| Stop::Stuck(e.to_string()))?,
            )
        } else {
            None
        };
        let protected = self.protected_files();
        let cmd = match &self.config.sandbox {
            Some(sandbox) => sandbox.shell(&command, &self.config.root),
            None => process::shell(&command, &self.config.root),
        };
        let result = process::run(cmd, self.config.limits.check_timeout, self.interrupt).and_then(|mut original| {
            if original.success()
                && let Some(extra) = &run.additional_check
            {
                let additional = extra.run(
                    &self.config.root,
                    self.config.sandbox.as_ref(),
                    self.config.limits.check_timeout,
                    self.interrupt,
                )?;
                original.text.push_str(&format!("\nAdditional check {}:\n{}", extra.display(), additional.text));
                original.ended = additional.ended;
            }
            Ok(original)
        });
        let undone = self.undo_protected(&protected);
        if !undone.is_empty() {
            return Err(Stop::Stuck(format!("check changed protected inputs, restored: {}", undone.join(", "))));
        }
        let out = result.map_err(|e| Stop::Failed(format!("could not run the check: {e}")))?;
        if out.ended == process::Ended::Interrupted {
            return Err(Stop::Cancelled);
        }
        if let (Some(pipeline), Some(before)) = (&mut run.pipeline, snapshot) {
            let after = crate::artifacts::snapshot::Snapshot::capture(&self.config.root)
                .map_err(|e| Stop::Stuck(e.to_string()))?;
            pipeline.check(&before, &after, &command, run.additional_check.as_ref(), &out, &run.task)?;
            if pipeline.evidence.base_run.is_some() {
                run.context.pinned = pipeline.spec()?.pins.keys().cloned().collect();
            }
        }
        let assessment = crate::checks::assess(&out);
        let passes = out.success();
        let now = CheckRun { severity: check::severity(&out.text, passes), output: out.text, passes };
        let line = check::summary(&now.output);
        self.emit(run, Event::ToolFinished { title, ok: passes, view: ToolView::Summary(line) });
        read_check(&now, run);
        if let Some(class) = assessment.failure {
            run.facts.set(class.flag());
        }
        run.facts.set_if("check.accepted", run.pipeline.as_ref().is_some_and(|p| p.evidence.base_run.is_some()));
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
        let unseen: Vec<String> = gather::named_files_with(&self.config.languages, &self.config.root, &now.output)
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
        let fresh = run.pipeline.as_mut().is_some_and(super::pipeline::Pipeline::begin_repair_context);
        if fresh {
            run.conversation.truncate(1);
            run.conversation.shown.clear();
            run.context.shown.clear();
            // Results from the previous stage are no longer in the prompt.
            // Keep task budgets/counters, but permit necessary reads again.
            run.seen_calls.clear();
            run.told.clear();
        }
        self.emit(run, Event::ToolStarted { title: "Context".into() });
        let limits = &self.config.limits;
        let g = gather::Gatherer {
            root: &self.config.root,
            index: self.index,
            languages: &self.config.languages,
            whole_lines: limits.whole_file_lines,
            max_chars: self.source_chars(),
        }
        .gather(&run.task, &output, &command);
        for f in &g.files {
            run.context.saw(f);
        }
        let state = if run.last_check.as_ref().is_some_and(|c| c.passes) { "passes" } else { "fails" };
        let project = self.config.languages.describe_project(&self.config.root).join("\n");
        let accepted = run.pipeline.as_ref().and_then(|pipeline| pipeline.spec().ok())
            .and_then(|spec| spec.additional.as_ref()).map(|extra| format!(
                "\n\nThe harness also runs this accepted regression check (literal program arguments):\n{}\nRepair the implementation; keep the accepted check unchanged.",
                serde_json::to_string(extra).unwrap_or_default())).unwrap_or_default();
        let message = format!(
            "Task: {}\n\nThe check `{command}` {state}:\n```\n{}\n```{accepted}\n\nProject:\n{project}\n\nSource:\n\n{}",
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
        let (block, whole) = context::attach_with(
            &self.config.languages,
            &self.config.root,
            &run.task,
            self.index,
            limits.whole_file_lines,
        );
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
        if self.unit.is_none() && self.config.split.enabled && whole.len() >= 3 {
            let graph = crate::split::graph::Graph::build(&self.config.root, &whole, &[], self.index);
            let encoded = serde_json::to_string(&graph).unwrap_or_default();
            if encoded.len() <= self.source_chars() / 2 {
                message.push_str(&format!(
                    "\n\nCode graph for planning (bounded evidence, not proof of independence):\n{encoded}"
                ));
            }
        }
        if let Some(language) = context::language(&run.task) {
            message.push_str(&format!("\n\n(Answer in {language}.)"));
        }
        // The pictures the message names are before the model as the message is.
        for (path, marker) in crate::model::images::named_in(&self.config.root, &run.task) {
            message.push_str(&format!("\n\nThe picture {path}, shown:\n{marker}"));
        }
        run.conversation.push_user(&message);
    }

    /// What the run's changes must not leave behind (see [`hygiene`]); sets
    /// `hygiene.clean`, or `hygiene.fails` with the places told to the model.
    fn hygiene(&mut self, run: &mut Run<'_>) {
        let mut found = Vec::new();
        for (path, before) in run.changes.originals() {
            if let Ok(after) = std::fs::read_to_string(self.config.root.join(path)) {
                found.extend(hygiene::left_behind(path, before.as_deref().unwrap_or(""), &after));
            }
        }
        if found.is_empty() {
            run.facts.set("hygiene.clean");
            return;
        }
        run.facts.set("hygiene.fails");
        let title = "Hygiene".to_string();
        self.emit(run, Event::ToolStarted { title: title.clone() });
        run.draft = Some(format!(
            "Your change leaves behind what must not be committed:\n{}\nRemove each (a secret is read from the environment or a settings file, never written into the code), then answer again. If one is meant to be there, say why in your answer.",
            found.join("\n")
        ));
        self.emit(run, Event::ToolFinished { title, ok: false, view: ToolView::Lines(found) });
    }

    /// Before an artist's work: the brief of the work before it is not this one's.
    fn asset_begin(&mut self) {
        let _ = std::fs::remove_file(self.config.root.join(crate::art::brief::KEPT));
    }

    /// Whether the model recorded what its work is accepted on; sets `brief.kept`.
    fn asset_brief(&mut self, run: &mut Run<'_>) {
        if crate::art::brief::Brief::load(&self.config.root).is_some() {
            run.facts.set("brief.kept");
        }
    }

    /// Measures the work against its brief and puts the measures, the
    /// pictures of the result and the references before the model; sets
    /// `asset.passes` or `asset.fails`, and `asset.references` when the
    /// brief names pictures to compare with.
    fn asset_check(&mut self, run: &mut Run<'_>) {
        use crate::art::brief;
        let title = "Accept".to_string();
        self.emit(run, Event::ToolStarted { title: title.clone() });
        let Some(wants) = brief::Brief::load(&self.config.root) else {
            run.facts.set("asset.fails");
            run.draft = Some("There is no brief to accept the work on.".into());
            self.emit(run, Event::ToolFinished { title, ok: false, view: ToolView::Summary("no brief".into()) });
            return;
        };
        let report = brief::check(&self.config.root, &wants, self.config.limits.check_timeout, self.interrupt);
        run.facts.set(if report.passes { "asset.passes" } else { "asset.fails" });
        let mut told = if report.passes {
            format!("The harness measured the work against the brief: every requirement holds.\n{}", report.told())
        } else {
            format!(
                "The harness measured the work against the brief and it is not accepted yet. Correct what FAIL names (the brief stands as it is), then answer again.\n{}",
                report.told()
            )
        };
        if report.passes && !wants.references.is_empty() {
            run.facts.set("asset.references");
            for reference in &wants.references {
                if let Ok(picture) = crate::model::images::keep(&self.config.root, &self.config.root.join(reference)) {
                    told.push_str(&format!("\nThe reference {reference}:\n{}", picture.marker()));
                }
            }
        }
        run.draft = Some(told);
        self.emit(run, Event::ToolFinished { title, ok: report.passes, view: ToolView::Lines(report.lines) });
    }

    /// One mutant per function the task names (at most four), each tried in
    /// a copy of the project of its own and checked there, never in the
    /// project; only a file the gate would let the model edit without
    /// asking (and not protected) is mutated. The mutants the check passes
    /// are told.
    fn mutants(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        run.facts.set("mutants.ran");
        let strict =
            run.pipeline.as_ref().is_some_and(|p| p.policy.acceptance == crate::flow::pipeline::Acceptance::Tests);
        let before = if strict {
            let snapshot = crate::artifacts::snapshot::Snapshot::capture(&self.config.root)
                .map_err(|e| Stop::Stuck(e.to_string()))?;
            let p = run.pipeline.as_ref().expect("strict mutation pipeline");
            let record = p
                .evidence
                .state
                .resolve(
                    &p.evidence.ports,
                    "report",
                    crate::artifacts::Kind::VerifyReport,
                    crate::artifacts::At::Current(&snapshot.id),
                )
                .map_err(|e| Stop::Stuck(e.to_string()))?;
            let crate::artifacts::Artifact::VerifyReport(report) = &record.value else { unreachable!() };
            report
                .require_success(
                    &p.evidence.state,
                    &[p.evidence.spec.ok_or_else(|| Stop::Stuck("missing check".into()))?],
                    &snapshot,
                    &p.evidence.env,
                )
                .map_err(|e| Stop::Stuck(e.to_string()))?;
            Some(snapshot)
        } else {
            None
        };
        let mut evidence = crate::artifacts::MutationReport::default();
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
            let Ok((path, full)) = crate::workspace::paths::contained(&self.config.root, &hit.path) else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(&full) else { continue };
            let lines: Vec<&str> = text.lines().collect();
            let Some(span) = context::definition_span(&lines, hit.line) else { continue };
            let Some(m) = self.config.languages.for_path(&path).and_then(|language| language.mutant(&text, span))
            else {
                continue;
            };
            let args = serde_json::json!({"path": path, "old": text, "new": m.text});
            // Test-writing mutates only its disposable checker copy. The model
            // still cannot change implementation in the real workspace.
            if !strict && !self.quietly_allowed_change("edit", &args, false, run) {
                continue;
            }
            let copy = scratch.join(format!("{}-mutant-{tried}", run.id));
            let checked = super::samples::copy_project(&self.config.root, &copy).is_ok()
                && std::fs::write(copy.join(&path), &m.text).is_ok();
            let output = if checked {
                let cmd = self
                    .config
                    .sandbox
                    .as_ref()
                    .map_or_else(|| process::shell(&command, &copy), |sandbox| sandbox.shell(&command, &copy));
                process::run(cmd, self.config.limits.check_timeout, self.interrupt).ok()
            } else {
                None
            };
            let _ = std::fs::remove_dir_all(&copy);
            if self.interrupt.is_raised() {
                return Err(Stop::Cancelled);
            }
            evidence.attempted += 1;
            let passes = output.as_ref().is_some_and(process::Output::success);
            let killed = output.as_ref().is_some_and(|out| {
                crate::checks::assess(out).failure == Some(crate::checks::FailureClass::Regression)
                    && !check::severity(&out.text, false).broken
                    && self.config.languages.for_path(&path).is_some_and(|language| language.mutation_failed(&out.text))
            });
            run.log.record(
                "mutation",
                &serde_json::json!({
                    "path": path, "line": m.line, "from": m.from, "to": m.to,
                    "outcome": if passes { "survived" } else if killed { "killed" } else { "inconclusive" },
                    "diagnostic": output.as_ref().map(|out| check::digest(&out.text)),
                }),
            );
            if passes {
                evidence.survived += 1;
            } else if killed {
                evidence.killed += 1;
            } else {
                evidence.inconclusive += 1;
            }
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
        run.facts.put("mutants_attempted", evidence.attempted as i64);
        run.facts.put("mutants_killed", evidence.killed as i64);
        run.facts.put("mutants_inconclusive", evidence.inconclusive as i64);
        let line = format!(
            "{} of {} mutants killed; {} survived; {} inconclusive",
            evidence.killed, evidence.attempted, evidence.survived, evidence.inconclusive
        );
        self.emit(
            run,
            Event::ToolFinished {
                title: "Mutants".into(),
                ok: evidence.killed > 0 && evidence.survived == 0 && evidence.inconclusive == 0,
                view: ToolView::Summary(line),
            },
        );
        if let (Some(before), Some(pipeline)) = (before, &mut run.pipeline) {
            let after = crate::artifacts::snapshot::Snapshot::capture(&self.config.root)
                .map_err(|e| Stop::Stuck(e.to_string()))?;
            if before != after {
                return Err(Stop::Stuck("mutation checking changed the source workspace".into()));
            }
            pipeline.mutations(&after, evidence)?;
        }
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
    fn audit_review(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        let answer = run.conversation.last_answer().unwrap_or_default();
        let needs = review::needs_of(answer);
        if !needs.is_empty() {
            run.review_context.pending = needs.into_iter().map(review_context::Need::from).collect();
            run.facts.set("model.needs");
            return Ok(());
        }
        let has_report = answer.lines().any(|line| {
            let line = line.trim();
            !line.is_empty() && !line.starts_with("Outcome:") && !line.starts_with("Need:")
        });
        if !has_report {
            return Err(Stop::Stuck(
                "Review did not produce a final report; required evidence may still be missing.".into(),
            ));
        }
        self.check_review_report(run)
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
    run.facts.put("since_edit", 0);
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
