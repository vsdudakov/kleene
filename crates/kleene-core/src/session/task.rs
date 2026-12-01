//! User tasks executed through the common contract-checked subprocess FSM.
use super::review_repair::{StageIo, absorb};
use super::{Event, Interrupt, Io, Mode, Model, RunResult, Session, Stats, Status, Tone};
use crate::artifacts::{
    Artifact, At, Bindings, CheckSpec, Kind, TaskState, journal,
    snapshot::Snapshot,
    task::{Receipt, TaskKind, TaskSpec},
};
use crate::events::Answer;
use crate::planning::{ModelPlanner, Planner, RulesPlanner};
use crate::subprocess::{
    Context, Error, Subprocess, catalog,
    machine::FlowSubprocess,
    runtime::{Executor, Observation, Operation},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod bulk;

struct Host<'a> {
    session: &'a mut Session,
    io: &'a mut dyn Io,
    interrupt: &'a Interrupt,
    model: &'a dyn Model,
    result: &'a mut RunResult,
    base: Snapshot,
    visited: BTreeSet<Operation>,
    idle: usize,
}
impl Session {
    pub(super) fn run_task(&mut self, request: &str, flow: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        interrupt.reset();
        let started = Instant::now();
        let bounded = interrupt.with_timeout(Duration::from_mins(15));
        let model = crate::model::budgeted::Budgeted::new(self.shared.model(), 64, 800_000);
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
        let only_plan = flow == "task-plan" || io.mode() == Mode::Plan;
        let completed = self.execute_task(request, only_plan, io, &bounded, &model, &mut result);
        match completed {
            Ok(()) => result.status = Status::Done,
            Err(error) => result.reason = Some(error.to_string()),
        }
        if bounded.is_raised() {
            result.status = Status::Cancelled;
        }
        result.stats.elapsed_ms = started.elapsed().as_millis() as u64;
        io.emit(Event::RunFinished { result: result.clone() });
        result
    }

    pub(super) fn recover_commit(&mut self, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        interrupt.reset();
        let mut result = RunResult {
            run: format!("recover-{task}"),
            flow: "recover-commit".into(),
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
        io.emit(Event::RunStarted { run: result.run.clone(), flow: result.flow.clone() });
        if io.mode() == Mode::Plan {
            result.status = Status::Done;
            result.summary = format!(
                "Plan: inspect commit intent {task}, verify its tree when unpublished, reconcile the recorded reference and index. No writes executed."
            );
        } else if self.permissions.rules.decide("Shell", "git commit") == Some(false) {
            result.reason = Some("Commit recovery denied by a permission rule".into());
        } else {
            let mut lease = super::LeaseKeeper {
                leases: self.shared.leases.clone(),
                holder: self.holder,
                scope: crate::leases::Scope::Whole,
                held: None,
            };
            if crate::engine::io::WriteAccess::ensure(&mut lease, io, interrupt) {
                match crate::commit::Committer::new(&self.config, interrupt).resume(task.trim()) {
                    Ok(intent) => {
                        result.status = Status::Done;
                        result.summary = format!(
                            "Recovered commit {}; target reference and index reconciled.",
                            intent.commit.unwrap_or_default()
                        );
                    }
                    Err(e) => result.reason = Some(e.to_string()),
                }
            } else {
                result.status = Status::Cancelled;
            }
        }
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
        let should_commit = result.flow == "task-commit";
        let base = Snapshot::capture(&self.config.root).map_err(|e| Error(e.to_string()))?;
        let mut state = TaskState::default();
        state.remember(base.clone());
        let task = state.confirm(
            "request",
            &base.id,
            Artifact::TaskSpec(TaskSpec {
                requirement: request.into(),
                kind: TaskKind::Unknown,
                files: Vec::new(),
                replacement: None,
                docs_required: false,
                uncertainties: Vec::new(),
                investigations: Vec::new(),
            }),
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
        let plan = registry.get("plan")?;
        let mut remaining = 64;
        let root = self.config.root.clone();
        let dirs = self.config.flow_dirs.clone();
        let run = result.run.clone();
        let mut host =
            Host { session: self, io, interrupt, model, result, base: base.clone(), visited: BTreeSet::new(), idle: 0 };
        let outcome = (|| {
            let mut ctx = Context {
                executor: Some(&mut host),
                state: &mut state,
                current: base,
                base: None,
                remaining_steps: &mut remaining,
                interrupt,
            };
            let planned = plan.run(&mut ctx, &inputs)?;
            if planned.outcome != "done" {
                return Err(Error("Planning needs input; see the recorded uncertainty".into()));
            }
            let spec =
                match &ctx.state.resolve(&planned.outputs, "task", Kind::TaskSpec, At::Current(&ctx.current.id))?.value
                {
                    Artifact::TaskSpec(spec) => spec.clone(),
                    _ => unreachable!(),
                };
            let template = catalog::load(spec.kind, &dirs)?;
            let machine = FlowSubprocess::compile(&template.text, registry.clone())?;
            let preview = format!(
                "{}: {}{}",
                template.source,
                machine.describe(),
                if should_commit { "; then commit" } else { "" }
            );
            if let Some(executor) = &mut ctx.executor {
                executor.selected_template(&template.source, &machine.describe());
            }
            if only_plan {
                return Ok((spec, None, preview));
            }
            let done = machine.run(&mut ctx, &planned.outputs)?;
            if done.outcome != "done" {
                return Err(Error("A subprocess stopped before task acceptance".into()));
            }
            let done = if should_commit { registry.get("commit")?.run(&mut ctx, &done.outputs)? } else { done };
            if done.outcome != "done" {
                return Err(Error("Commit did not complete".into()));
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
            Ok((spec, None, preview)) => {
                host.result.summary = format!("Plan: {preview}. No implementation or verification steps executed.");
                if !spec.investigations.is_empty() {
                    host.result.summary.push_str(&format!(" Investigate: {}", spec.investigations.join("; ")));
                }
                if !spec.uncertainties.is_empty() {
                    host.result.summary.push_str(&format!(" Unresolved: {}", spec.uncertainties.join("; ")));
                }
                Ok(())
            }
            Ok((spec, Some(receipt), _)) => host.accept_task(&spec, &receipt),
            Err(e) => Err(Error(host.result.reason.clone().unwrap_or(e.to_string()))),
        }
    }
}

impl Host<'_> {
    fn child(&mut self, flow: &str, task: &str) -> RunResult {
        let child = self.session.run_primitive(
            flow,
            task,
            None,
            &mut StageIo { inner: self.io, stage: flow },
            self.interrupt,
            Some(self.model),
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
        if !catalog::changes_code(task.kind) && !patch.changes.is_empty() {
            return Err(Error("Read-only task changed its input snapshot".into()));
        }
        if catalog::changes_code(task.kind) {
            if task.kind != TaskKind::Environment && patch.changes.is_empty() {
                return Err(Error("Requested change produced no patch".into()));
            }
            crate::checks::batch::verify(&self.session.config, &receipt.required, self.interrupt)
                .map_err(Error)?
                .require_success()
                .map_err(Error)?;
            if matches!(task.kind, TaskKind::Feature | TaskKind::Refactor | TaskKind::Bulk) {
                let findings = receipt.findings.as_ref().ok_or_else(|| Error("Missing final review".into()))?;
                if findings.snapshot != current.id || findings.bugs().next().is_some() {
                    return Err(Error("Final review is stale or has unresolved bugs".into()));
                }
            }
        }
        self.result.files_changed = patch.changes.keys().cloned().collect();
        self.result.patch = Some(patch);
        self.result.findings.clone_from(&receipt.findings);
        self.result.checks.clone_from(&receipt.required);
        self.result.summary.clone_from(&receipt.summary);
        if catalog::changes_code(task.kind) {
            self.result.summary.push_str(" All mandatory checks passed on the final snapshot.");
        }
        Ok(())
    }
    fn environment(&mut self, task: &TaskSpec, receipt: &mut Receipt) -> Result<bool, Error> {
        let command = receipt.required.first().ok_or_else(|| Error("No environment check".into()))?.command.clone();
        let cmd = self.session.config.sandbox.as_ref().map_or_else(
            || crate::process::shell(&command, &self.session.config.root),
            |sandbox| sandbox.shell(&command, &self.session.config.root),
        );
        let output = crate::process::run(cmd, self.session.config.limits.check_timeout, self.interrupt)
            .map_err(|e| Error(e.to_string()))?;
        if output.success() {
            receipt.summary = "The configured environment check passes.".into();
            return Ok(true);
        }
        let text = output.text.to_lowercase();
        if self.session.config.root.join("Cargo.toml").exists()
            && text.contains("lock file")
            && text.contains("needs to be updated")
        {
            let recipe = "cargo generate-lockfile --offline";
            if crate::workspace::paths::is_protected("Cargo.lock", &self.session.config.protect) {
                return Err(Error("Cargo.lock is protected".into()));
            }
            let spec = self.session.tools.find("shell").cloned().ok_or_else(|| Error("No command tool".into()))?;
            let mut id = 900_001;
            let mut waited = Duration::ZERO;
            let mut access = super::LeaseKeeper {
                leases: self.session.shared.leases.clone(),
                holder: self.session.holder,
                scope: crate::leases::Scope::Files(vec!["Cargo.lock".into()]),
                held: None,
            };
            let mut gate = crate::engine::io::Asker {
                io: self.io,
                permissions: &mut self.session.permissions,
                next_id: &mut id,
                waited: &mut waited,
                read_only: false,
                scope: None,
                access: &mut access,
                interrupt: self.interrupt,
                root: &self.session.config.root,
                log: &mut |_| {},
            };
            if !matches!(
                crate::tools::Gate::admit(
                    &mut gate,
                    &spec,
                    "Repair Cargo.lock",
                    &serde_json::json!({"command": recipe})
                ),
                crate::tools::Admission::Allow
            ) {
                return Ok(false);
            }
            let cmd = self.session.config.sandbox.as_ref().map_or_else(
                || crate::process::shell(recipe, &self.session.config.root),
                |s| s.shell(recipe, &self.session.config.root),
            );
            let repaired = crate::process::run(cmd, self.session.config.limits.check_timeout, self.interrupt)
                .map_err(|e| Error(e.to_string()))?;
            receipt.summary = "Applied the offline Cargo.lock regeneration recipe; verification follows.".into();
            return Ok(repaired.success());
        }
        if crate::checks::assess(&output).failure == Some(crate::checks::FailureClass::Regression) {
            let child = self.child("fix-pipeline", &task.instructions());
            for spec in child.checks {
                if !receipt.required.contains(&spec) {
                    receipt.required.push(spec);
                }
            }
            receipt.summary = child.summary;
            if child.status != Status::Done {
                self.result.reason = child.reason;
            }
            return Ok(child.status == Status::Done);
        }
        receipt.summary = format!(
            "Environment diagnosis; no known automatic recipe: {}",
            output.text.chars().take(1000).collect::<String>()
        );
        self.result.reason = Some(receipt.summary.clone());
        Ok(false)
    }
}
impl Executor for Host<'_> {
    fn selected_template(&mut self, source: &str, description: &str) {
        self.io.emit(Event::Note { tone: Tone::Info, text: format!("Template {source}: {description}") });
    }
    fn execute(
        &mut self,
        operation: Operation,
        mut task: TaskSpec,
        mut receipt: Receipt,
        expected: &Snapshot,
    ) -> Result<Observation, Error> {
        let before = Snapshot::capture(&self.session.config.root).map_err(|e| Error(e.to_string()))?;
        if before.id != expected.id {
            return Err(Error("Task inputs changed between subprocesses; verification must restart".into()));
        }
        if !catalog::changes_code(task.kind)
            && matches!(
                operation,
                Operation::Implement
                    | Operation::Refactor
                    | Operation::Tests
                    | Operation::Docs
                    | Operation::Bulk
                    | Operation::ReviewRepair
                    | Operation::Environment
                    | Operation::Commit
            )
        {
            return Err(Error("Read-only task cannot invoke a changing subprocess".into()));
        }
        self.io.emit(Event::StateEntered { state: operation.name().into() });
        let completed = match operation {
            Operation::Plan => {
                let files = before.files.keys().cloned().collect::<Vec<_>>();
                let mut plan =
                    RulesPlanner.plan(&task.requirement, &files, self.interrupt).map_err(|e| Error(e.to_string()))?;
                if plan.slots.kind == TaskKind::Unknown {
                    self.io.emit(Event::ModelStarted { effort: crate::model::Effort::Medium });
                    let started = Instant::now();
                    let proposal = ModelPlanner(self.model).plan(&task.requirement, &files, self.interrupt);
                    let (usage, calls) = match &proposal {
                        Ok(p) => (p.usage, p.calls),
                        Err(e) => (e.usage, e.calls),
                    };
                    self.result.stats.model_calls += calls;
                    if let Some(usage) = usage {
                        self.result.stats.tokens_sent += usage.prompt;
                        self.result.stats.tokens_received += usage.completion;
                        self.io.emit(Event::ModelUsage {
                            ttft_ms: 0,
                            ms: started.elapsed().as_millis() as u64,
                            prompt: usage.prompt,
                            cached: usage.cached,
                            completion: usage.completion,
                        });
                    }
                    plan = proposal.map_err(|e| Error(e.to_string()))?;
                }
                task.kind = plan.slots.kind;
                task.files = plan.slots.files;
                task.replacement = plan.slots.replacement;
                task.docs_required = plan.slots.docs_required;
                task.uncertainties = plan.slots.uncertainties;
                task.investigations = plan.slots.investigations;
                if task.kind == TaskKind::Unknown {
                    self.result.reason = Some(format!("needs_input: {}", task.uncertainties.join("; ")));
                    false
                } else {
                    true
                }
            }
            Operation::Intake => {
                // Every unresolved decision needs its own answer. Answering one
                // question must not silently confirm the remaining preferences.
                let pending = task.uncertainties.clone();
                for (index, question) in pending.iter().enumerate() {
                    if self.interrupt.is_raised() {
                        return Err(Error("Intake interrupted".into()));
                    }
                    let id = 900_000 + index as u64;
                    self.io.emit(Event::PersonAsked { id, question: question.clone() });
                    match self.io.answer(id) {
                        Answer::Text { text } if !text.trim().is_empty() => {
                            task.requirement.push_str(&format!("\nClarification ({question}): {text}"));
                            task.uncertainties.remove(0);
                        }
                        _ => return Err(Error("needs_input: unresolved task decision".into())),
                    }
                }
                if catalog::changes_code(task.kind) && receipt.required.is_empty() {
                    let command = self
                        .session
                        .config
                        .check
                        .clone()
                        .or_else(|| self.session.config.languages.detect_check(&self.session.config.root))
                        .ok_or_else(|| Error("needs_input: provide a verification command with --check".into()))?;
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
                true
            }
            Operation::ReviewRepair => {
                self.result.checks.clone_from(&receipt.required);
                let answer =
                    self.session.review_loop(&task.instructions(), self.io, self.interrupt, self.model, self.result);
                receipt.required.clone_from(&self.result.checks);
                receipt.findings.clone_from(&self.result.findings);
                if let Err(reason) = answer {
                    self.result.reason = Some(reason);
                    false
                } else {
                    true
                }
            }
            Operation::Commit => {
                if self.result.flow != "task-commit" {
                    return Err(Error("Commit requires the explicit task-commit entry point".into()));
                }
                // The explicit task-commit entry point authorizes this local
                // action. Permission deny rules still take precedence.
                if self.session.permissions.rules.decide("Shell", "git commit") == Some(false) {
                    return Err(Error("Commit denied by a permission rule".into()));
                }
                let mut lease = super::LeaseKeeper {
                    leases: self.session.shared.leases.clone(),
                    holder: self.session.holder,
                    scope: crate::leases::Scope::Whole,
                    held: None,
                };
                if !crate::engine::io::WriteAccess::ensure(&mut lease, self.io, self.interrupt) {
                    return Err(Error("Commit interrupted while waiting for the workspace".into()));
                }
                self.accept_task(&task, &receipt)?;
                let patch = self.result.patch.as_ref().ok_or_else(|| Error("Missing task patch".into()))?;
                let message =
                    task.requirement.lines().next().unwrap_or("Complete task").chars().take(100).collect::<String>();
                let intent = crate::commit::Committer::new(&self.session.config, self.interrupt)
                    .commit(&self.result.run, &message, patch, &receipt.required)
                    .map_err(|e| Error(e.to_string()))?;
                receipt.summary.push_str(&format!(
                    " Created commit {} from the verified task tree.",
                    intent.commit.unwrap_or_default()
                ));
                true
            }
            Operation::Bulk => self.bulk(&task, &receipt)?,
            Operation::Environment => self.environment(&task, &mut receipt)?,
            Operation::Docs if !task.docs_required => true,
            operation => {
                let flow = match operation {
                    Operation::Implement => "fix-pipeline",
                    Operation::Refactor => "refactor",
                    Operation::Tests => "test-write",
                    Operation::Docs => "docs",
                    Operation::Review => "review-findings",
                    Operation::Audit => "audit",
                    Operation::Explore => "explore",
                    _ => return Err(Error("Unsupported process dispatch".into())),
                };
                let child = self.child(flow, &task.instructions());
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
        let new_obligation = completed && self.visited.insert(operation);
        if snapshot.id != before.id || new_obligation {
            self.idle = 0;
        } else {
            self.idle += 1;
        }
        if self.idle >= 6 {
            return Err(Error("Task made no progress across subprocess boundaries".into()));
        }
        if !completed && self.result.reason.is_none() {
            self.result.reason = Some(receipt.summary.clone());
        }
        Ok(Observation { task, receipt, snapshot, completed })
    }
}
