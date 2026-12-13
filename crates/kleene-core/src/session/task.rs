//! User tasks executed through the common contract-checked subprocess FSM.
use super::stages::{StageIo, absorb};
use super::{Event, Interrupt, Io, Mode, Model, RunResult, Session, Stats, Status, Tone};
use crate::artifacts::{
    Artifact, At, Bindings, CheckSpec, Kind, TaskState, journal,
    snapshot::Snapshot,
    task::{Receipt, TaskKind, TaskSpec},
};
use crate::subprocess::{
    Context, Error, Subprocess, catalog,
    machine::FlowSubprocess,
    runtime::{Executor, Observation, Operation},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

struct Host<'a> {
    session: &'a mut Session,
    io: &'a mut dyn Io,
    interrupt: &'a Interrupt,
    model: &'a dyn Model,
    result: &'a mut RunResult,
    base: Snapshot,
    visited: BTreeSet<Operation>,
    /// The change as it was first verified, before its self-review: what the task is finished with when the
    /// repairs of what that review found fail (see [`Host::fall_back`]).
    verified: Option<(Snapshot, Receipt)>,
}
impl Session {
    pub(super) fn run_task(&mut self, request: &str, flow: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        interrupt.reset();
        let started = Instant::now();
        let bounded = interrupt.clone();
        // (The workflow's own model, where the settings name one.)
        let chosen = self.flow_model(flow).unwrap_or_else(|| self.shared.model());
        let model = crate::model::budgeted::Budgeted::new(chosen, self.config.limits.model_calls);
        let run = format!(
            "task-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
        );
        let mut result = RunResult {
            run: run.clone(),
            flow: flow.into(),
            status: Status::Stuck,
            reason: None,
            summary: String::new(),
            answer: String::new(),
            findings: None,
            checks: Vec::new(),
            patch: None,
            files_changed: Vec::new(),
            before: BTreeMap::new(),
            stats: Stats::default(),
        };
        io.emit(Event::RunStarted { run, flow: result.flow.clone() });
        let only_plan = io.mode() == Mode::Plan;
        let completed = self.execute_task(request, only_plan, io, &bounded, &model, &mut result);
        match completed {
            Ok(()) => result.status = Status::Done,
            // (Each nesting of a subprocess said its prefix again: "subprocess: subprocess: …" is said once.)
            Err(error) => {
                let text = error.to_string();
                let mut own = text.as_str();
                while let Some(inner) = own.strip_prefix("subprocess: ") {
                    own = inner;
                }
                result.reason = Some(own.to_string());
            }
        }
        if bounded.is_raised() {
            result.status = Status::Cancelled;
        }
        result.stats.elapsed_ms = started.elapsed().as_millis() as u64;
        io.emit(Event::RunFinished { result: result.clone() });
        result
    }

    fn execute_task(
        &mut self,
        request: &str,
        only_plan: bool,
        io: &mut dyn Io,
        interrupt: &Interrupt,
        model: &dyn Model,
        result: &mut RunResult,
    ) -> Result<(), Error> {
        let explicit_kind = match result.flow.as_str() {
            "fix" => TaskKind::Bug,
            "implement" => TaskKind::Feature,
            _ => return Err(Error("Unknown development workflow".into())),
        };
        let base = Snapshot::capture(&self.config.root).map_err(|e| Error(e.to_string()))?;
        let mut state = TaskState::default();
        state.remember(base.clone());
        let task = state.confirm(
            "request",
            &base.id,
            Artifact::TaskSpec(TaskSpec { requirement: request.into(), kind: explicit_kind }),
            vec![],
        );
        let receipt = state.confirm("request", &base.id, Artifact::Receipt(Receipt::default()), vec![]);
        let inputs = Bindings::from([("task".into(), task), ("receipt".into(), receipt)]);
        let mut routes = BTreeMap::new();
        for file in &self.config.settings_files {
            if let Ok(bytes) = std::fs::read(file) {
                let settings: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| Error(e.to_string()))?;
                if let Some(values) = settings.get("subprocess_backends") {
                    let values: BTreeMap<String, String> =
                        serde_json::from_value(values.clone()).map_err(|e| Error(e.to_string()))?;
                    routes.extend(values);
                }
            }
        }
        let adapters = self.shared.adapters.read().map_err(|_| Error("adapter registry unavailable".into()))?.clone();
        let registry = adapters.route(catalog::registry()?, &routes)?;
        let mut remaining = self.config.limits.max_transitions;
        let root = self.config.root.clone();
        let dirs = self.config.flow_dirs.clone();
        let run = result.run.clone();
        let mut host = Host {
            session: self,
            io,
            interrupt,
            model,
            result,
            base: base.clone(),
            visited: BTreeSet::new(),
            verified: None,
        };
        let outcome = (|| {
            let mut ctx = Context {
                executor: Some(&mut host),
                state: &mut state,
                current: base,
                base: None,
                remaining_steps: &mut remaining,
                interrupt,
            };
            let spec = match &ctx.state.resolve(&inputs, "task", Kind::TaskSpec, At::Current(&ctx.current.id))?.value {
                Artifact::TaskSpec(spec) => spec.clone(),
                _ => unreachable!(),
            };
            let template = catalog::load(spec.kind, &dirs)?;
            let machine = FlowSubprocess::compile(&template.text, registry.clone())?;
            let preview = format!("{}: {}", template.source, machine.describe());
            if let Some(executor) = &mut ctx.executor {
                executor.selected_template(&template.source, &machine.describe());
            }
            if only_plan {
                return Ok((spec, None, preview));
            }
            let done = machine.run(&mut ctx, &inputs)?;
            if done.outcome != "done" {
                return Err(Error("A subprocess stopped before task acceptance".into()));
            }
            let receipt = match &ctx
                .state
                .resolve(&done.outputs, "receipt", Kind::Receipt, At::Current(&ctx.current.id))?
                .value
            {
                Artifact::Receipt(receipt) => receipt.clone(),
                _ => unreachable!(),
            };
            let accepted_task =
                match &ctx.state.resolve(&done.outputs, "task", Kind::TaskSpec, At::Current(&ctx.current.id))?.value {
                    Artifact::TaskSpec(task) => task.clone(),
                    _ => unreachable!(),
                };
            Ok((accepted_task, Some(receipt), preview))
        })();
        journal::save(&root.join(".kleene/tasks").join(format!("{run}.json")), &state)
            .map_err(|e| Error(e.to_string()))?;
        if let Ok(current) = Snapshot::capture(&root) {
            let patch = crate::workspace::Patch::between(&host.base, &current);
            host.result.files_changed = patch.changes.keys().cloned().collect();
            host.result.patch = Some(patch);
        }
        match outcome {
            Ok((_spec, None, preview)) => {
                host.result.summary = format!("Plan: {preview}. No implementation or verification steps executed.");
                Ok(())
            }
            Ok((spec, Some(receipt), _)) => match host.accept_task(&spec, &receipt) {
                Err(e) => host.fall_back(e),
                accepted => accepted,
            },
            Err(e) => host.fall_back(Error(host.result.reason.clone().unwrap_or(e.to_string()))),
        }
    }
}

impl Host<'_> {
    fn child(&mut self, flow: &str, task: &str) -> RunResult {
        // A review by another model than the one that made the change, where one is named.
        let reviewer = if flow == "self-review" { self.session.reviewer.clone() } else { None };
        let child = self.session.run_primitive(
            flow,
            task,
            None,
            &mut StageIo { inner: self.io, stage: flow },
            self.interrupt,
            Some(reviewer.as_deref().unwrap_or(self.model)),
        );
        absorb(self.result, &child);
        child
    }
    fn accept_task(&mut self, task: &TaskSpec, receipt: &Receipt) -> Result<(), Error> {
        for required in catalog::stages(task.kind) {
            if !self.visited.contains(required) {
                return Err(Error(format!("Template omitted required subprocess {}", required.name())));
            }
        }
        let current = Snapshot::capture(&self.session.config.root).map_err(|e| Error(e.to_string()))?;
        let patch = crate::workspace::Patch::between(&self.base, &current);
        if patch.changes.is_empty() {
            return Err(Error("Requested change produced no patch".into()));
        }
        if receipt.required.is_empty() || receipt.verified_snapshot.as_ref() != Some(&current.id) {
            return Err(Error("Final snapshot has not passed all mandatory checks".into()));
        }
        let reviewed = catalog::stages(task.kind).contains(&Operation::SelfReview);
        if reviewed
            && (receipt.reviewed_snapshot.as_ref() != Some(&current.id)
                || receipt.findings.as_ref().is_none_or(|f| f.bugs().next().is_some()))
        {
            return Err(Error("Final snapshot has not passed self-review".into()));
        }
        self.result.files_changed = patch.changes.keys().cloned().collect();
        self.result.patch = Some(patch);
        self.result.findings.clone_from(&receipt.findings);
        self.result.checks.clone_from(&receipt.required);
        self.result.summary.clone_from(&receipt.summary);
        self.result.summary.push_str(if reviewed {
            " All mandatory checks and self-review passed on the final snapshot."
        } else {
            " All mandatory checks passed on the final snapshot."
        });
        Ok(())
    }
}

impl Host<'_> {
    /// The repairs of what the self-review found failed (or went on finding more): the task is finished with
    /// the change as it first passed its checks, and what the review found is said, not hidden. Without that
    /// change, or when the person stopped the run, the failure stands.
    fn fall_back(&mut self, failure: Error) -> Result<(), Error> {
        let Some((verified, receipt)) = self.verified.take() else { return Err(failure) };
        if self.interrupt.is_raised() {
            return Err(failure);
        }
        let root = self.session.config.root.clone();
        let current = Snapshot::capture(&root).map_err(|e| Error(e.to_string()))?;
        restore(&root, &current, &verified)
            .map_err(|e| Error(format!("{} (and restoring the verified change failed: {e})", failure.0)))?;
        let now = Snapshot::capture(&root).map_err(|e| Error(e.to_string()))?;
        if now.id != verified.id {
            return Err(failure);
        }
        let patch = crate::workspace::Patch::between(&self.base, &now);
        if patch.changes.is_empty() {
            return Err(failure);
        }
        let found: Vec<String> = self
            .result
            .findings
            .iter()
            .chain(receipt.findings.iter())
            .flat_map(crate::artifacts::findings::Findings::bugs)
            .map(|f| format!("{}:{}: {}", f.proposal.path, f.proposal.line, f.proposal.message))
            .fold(Vec::new(), |mut all, line| {
                if !all.contains(&line) {
                    all.push(line);
                }
                all
            });
        let why = failure.0.trim().to_string();
        self.io.emit(Event::Note {
            tone: Tone::Warning,
            text: format!(
                "The repairs after self-review did not finish ({why}): kept the change as it passed its checks."
            ),
        });
        self.result.reason = None;
        self.result.files_changed = patch.changes.keys().cloned().collect();
        self.result.patch = Some(patch);
        self.result.checks.clone_from(&receipt.required);
        let mut summary = receipt.summary.clone();
        summary.push_str(" All mandatory checks passed on the final snapshot.");
        if found.is_empty() {
            summary.push_str(&format!(" Self-review did not finish: {why}"));
        } else {
            summary.push_str("\n\nSelf-review raised these, not repaired (check whether they matter):");
            for line in found.iter().take(6) {
                summary.push_str(&format!("\n- {}", line.chars().take(400).collect::<String>()));
            }
        }
        self.result.summary = summary;
        Ok(())
    }
}

/// Puts the files of `to` back where `from` is now: rewrites what differs, removes what `to` did not have.
fn restore(root: &std::path::Path, from: &Snapshot, to: &Snapshot) -> std::io::Result<()> {
    for path in from.files.keys().filter(|p| !to.files.contains_key(*p)) {
        std::fs::remove_file(root.join(path))?;
    }
    for (path, entry) in &to.files {
        if from.files.get(path) == Some(entry) || entry.link {
            continue;
        }
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&full, &entry.bytes)?;
        crate::process::set_mode(&full, entry.mode)?;
    }
    Ok(())
}

impl Executor for Host<'_> {
    fn selected_template(&mut self, _source: &str, _description: &str) {}
    fn execute(
        &mut self,
        operation: Operation,
        task: TaskSpec,
        mut receipt: Receipt,
        expected: &Snapshot,
    ) -> Result<Observation, Error> {
        let mut before = Snapshot::capture(&self.session.config.root).map_err(|e| Error(e.to_string()))?;
        if before.id != expected.id {
            return Err(Error("Task inputs changed between subprocesses; verification must restart".into()));
        }
        self.io.emit(Event::StateEntered { state: operation.name().into() });
        let mut retry = false;
        let completed = match operation {
            Operation::Intake => {
                if receipt.required.is_empty() {
                    let command = if let Some(command) = &self.session.config.check {
                        command.clone()
                    } else {
                        let (plan, child) = self.session.scope_change(
                            &task.requirement,
                            &mut StageIo { inner: self.io, stage: "task-scope" },
                            self.interrupt,
                            self.model,
                        )?;
                        absorb(self.result, &child);
                        let plan = plan?;
                        self.io.emit(Event::Note {
                            tone: Tone::Info,
                            text: format!("Task scope: {}. Check: {}", plan.files.join(", "), plan.check),
                        });
                        // Nothing of the task is written yet: what the person changed while
                        // the scope was read is where the task starts, not part of its patch.
                        let now = Snapshot::capture(&self.session.config.root).map_err(|e| Error(e.to_string()))?;
                        if now.id != before.id {
                            self.base = now.clone();
                            before = now;
                        }
                        let command = plan.check.clone();
                        receipt.plan = Some(plan);
                        command
                    };
                    receipt.required.push(CheckSpec {
                        command,
                        additional: None,
                        base: before.id.clone(),
                        pins: BTreeMap::new(),
                        requirement: task.requirement.clone(),
                    });
                }
                true
            }
            Operation::Verify => {
                let report = crate::checks::batch::verify(&self.session.config, &receipt.required, self.interrupt)
                    .map_err(Error)?;
                report.require_success().map_err(Error)?;
                journal::save(
                    &self.session.config.root.join(".kleene/tasks").join(format!("{}.verify.json", self.result.run)),
                    &report,
                )
                .map_err(|e| Error(e.to_string()))?;
                receipt.verified_snapshot = Some(before.id.clone());
                true
            }
            Operation::SelfReview => {
                if receipt.changed.is_empty() {
                    return Err(Error("No task changes to review".into()));
                }
                if self.verified.is_none() && receipt.verified_snapshot.as_ref() == Some(&before.id) {
                    self.verified = Some((before.clone(), receipt.clone()));
                }
                let mut combined =
                    crate::artifacts::findings::Findings { snapshot: before.id.clone(), entries: vec![] };
                for path in &receipt.changed {
                    let original = self
                        .base
                        .files
                        .get(path)
                        .and_then(|e| std::str::from_utf8(&e.bytes).ok())
                        .unwrap_or("(file did not exist)");
                    let request = format!(
                        "{}\n\nSelf-review this task change and its integration. Check acceptance scenarios, boundaries and error paths. Read callers and contracts as needed. Distinguish task regressions from pre-existing code.\nFiles: {}\n\nSource before this task (historical, not the current checkout):\n{}",
                        task.requirement, path, original
                    );
                    let child = self.child("self-review", &request);
                    if child.status != Status::Done {
                        return Err(Error(
                            child.reason.unwrap_or_else(|| format!("Self-review incomplete for {path}")),
                        ));
                    }
                    let findings =
                        child.findings.ok_or_else(|| Error(format!("No structured self-review for {path}")))?;
                    if findings.snapshot != before.id {
                        return Err(Error("Self-review changed or lost its input snapshot".into()));
                    }
                    for finding in findings.entries {
                        if !combined.entries.contains(&finding) {
                            combined.entries.push(finding);
                        }
                    }
                }
                receipt.review_rounds += 1;
                // (What the first review found of the verified change is what a fall back says.)
                if let Some((_, kept)) = self.verified.as_mut().filter(|(v, _)| v.id == before.id) {
                    kept.findings = Some(combined.clone());
                }
                retry = combined.bugs().next().is_some();
                receipt.reviewed_snapshot = (!retry).then(|| before.id.clone());
                receipt.findings = Some(combined);
                !retry
            }
            Operation::Repair => {
                let findings = receipt.findings.as_ref().ok_or_else(|| Error("No findings to repair".into()))?;
                if findings.snapshot != before.id {
                    return Err(Error("Finding is stale; re-review is required before repair".into()));
                }
                let finding = &findings.bugs().next().ok_or_else(|| Error("No bug finding to repair".into()))?.proposal;
                let request = format!(
                    "{}\n\nReproduce and repair {}:{}: {}",
                    task.requirement, finding.path, finding.line, finding.message
                );
                let previous = self.session.config.check.clone();
                self.session.config.check = receipt.required.first().map(|c| c.command.clone());
                let child = self.child("fix", &request);
                self.session.config.check = previous;
                for check in &child.checks {
                    if !receipt.required.contains(check) {
                        receipt.required.push(check.clone());
                    }
                }
                receipt.reviewed_snapshot = None;
                if child.status != Status::Done {
                    self.result.reason = child.reason;
                }
                child.status == Status::Done
            }
            Operation::Implement => {
                let flow = match receipt.plan.as_ref().map(|p| &p.approach) {
                    Some(super::intake::Approach::Change) => "implement",
                    Some(super::intake::Approach::Repair) => "fix",
                    None => match task.kind {
                        TaskKind::Bug => "fix",
                        TaskKind::Feature => "implement",
                    },
                };
                let request = receipt.plan.as_ref().map_or_else(|| task.requirement.clone(), |plan| format!(
                    "{}\n\nWhere to start (found while reading, not a limit: change any file the request needs, the source a test exercises included): {}\nAcceptance: {}\nTargeted verification: {}\nKeep unrelated failures and user changes outside this task. Do not broaden the repair to make unrelated tests pass.", task.requirement, plan.files.join(", "), plan.acceptance.join("; "), plan.check));
                let previous = self.session.config.check.clone();
                self.session.config.check = receipt.required.first().map(|c| c.command.clone());
                let child = self.child(flow, &request);
                self.session.config.check = previous;
                for spec in &child.checks {
                    if !receipt.required.contains(spec) {
                        receipt.required.push(spec.clone());
                    }
                }
                if child.findings.is_some() {
                    receipt.findings.clone_from(&child.findings);
                }
                receipt.summary = if child.summary.is_empty() { child.answer.clone() } else { child.summary.clone() };
                if child.status == Status::Done {
                    true
                } else {
                    self.result.reason = child.reason;
                    false
                }
            }
        };
        let snapshot = Snapshot::capture(&self.session.config.root).map_err(|e| Error(e.to_string()))?;
        receipt.changed = crate::workspace::Patch::between(&self.base, &snapshot).changes.keys().cloned().collect();
        if completed {
            self.visited.insert(operation);
        }
        if !completed && !retry && self.result.reason.is_none() {
            self.result.reason = Some(receipt.summary.clone());
        }
        Ok(Observation { task, receipt, snapshot, completed, retry })
    }
}
