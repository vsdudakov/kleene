//! A bounded review/repair task. Child completion never completes its parent.
use super::{Event, Interrupt, Io, Mode, Model, RunResult, Session, Stats, Status, SystemTime, Tone, UNIX_EPOCH};
use crate::artifacts::snapshot::Snapshot;
use crate::artifacts::{CheckSpec, journal};
use crate::events::Answer;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Child events share the caller's permissions but not its task lifecycle.
pub(super) struct StageIo<'a> {
    pub(super) inner: &'a mut dyn Io,
    pub(super) stage: &'a str,
}
impl Io for StageIo<'_> {
    fn emit(&mut self, event: Event) {
        match event {
            Event::RunStarted { .. } | Event::RunFinished { .. } => (),
            Event::StateEntered { state } => {
                self.inner.emit(Event::StateEntered { state: format!("{} / {state}", self.stage) });
            }
            event => self.inner.emit(event),
        }
    }
    fn answer(&mut self, id: u64) -> Answer {
        self.inner.answer(id)
    }
    fn mode(&mut self) -> Mode {
        self.inner.mode()
    }
}

pub(super) fn absorb(parent: &mut RunResult, child: &RunResult) {
    parent.stats.model_calls += child.stats.model_calls;
    parent.stats.tool_calls += child.stats.tool_calls;
    parent.stats.tokens_sent += child.stats.tokens_sent;
    parent.stats.tokens_received += child.stats.tokens_received;
    for (path, before) in &child.before {
        parent.before.entry(path.clone()).or_insert_with(|| before.clone());
    }
    for path in &child.files_changed {
        if !parent.files_changed.contains(path) {
            parent.files_changed.push(path.clone());
        }
    }
    for spec in &child.checks {
        if !parent.checks.contains(spec) {
            parent.checks.push(spec.clone());
        }
    }
}

impl Session {
    pub(super) fn repair_review(&mut self, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        let started = Instant::now();
        let bounded = interrupt.with_timeout(Duration::from_secs(600));
        let model = crate::model::budgeted::Budgeted::new(self.shared.model(), 48, 500_000);
        let id = format!(
            "review-fix-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
        );
        let mut result = RunResult {
            run: id.clone(),
            flow: "review-fix".into(),
            status: Status::Stuck,
            reason: None,
            summary: String::new(),
            answer: String::new(),
            findings: None,
            checks: Vec::new(),
            patch: None,
            files_changed: Vec::new(),
            stats: Stats::default(),
            before: BTreeMap::new(),
        };
        io.emit(Event::RunStarted { run: id, flow: result.flow.clone() });
        if io.mode() == Mode::Plan {
            result.status = Status::Done;
            result.summary = "Plan: review → reproduce each bug → fix → re-review → verify all retained checks. No checks or edits executed.".into();
            io.emit(Event::RunFinished { result: result.clone() });
            return result;
        }
        let outcome = self.review_loop(task, io, &bounded, &model, &mut result);
        match outcome {
            Ok(()) => {
                result.status = Status::Done;
                result.summary =
                    "Review completed with no unresolved bugs; every accumulated check passed on the final snapshot."
                        .into();
            }
            Err(reason) => {
                result.reason = Some(reason);
            }
        }
        if bounded.is_raised() {
            result.status = Status::Cancelled;
        }
        result.stats.elapsed_ms = started.elapsed().as_millis() as u64;
        io.emit(Event::RunFinished { result: result.clone() });
        result
    }

    pub(super) fn review_loop(
        &mut self,
        task: &str,
        io: &mut dyn Io,
        interrupt: &Interrupt,
        model: &dyn Model,
        parent: &mut RunResult,
    ) -> Result<(), String> {
        let initial = Snapshot::capture(&self.config.root).map_err(|e| e.to_string())?;
        let command = self
            .config
            .check
            .clone()
            .or_else(|| self.config.languages.detect_check(&self.config.root))
            .ok_or("Review repair requires a check (--check)")?;
        parent.checks.push(CheckSpec {
            command,
            additional: None,
            base: initial.id.clone(),
            pins: BTreeMap::new(),
            requirement: task.into(),
        });
        for round in 0..=2 {
            if interrupt.is_raised() {
                return Err("Task cancelled or its time budget exhausted".into());
            }
            let review = self.run_primitive(
                "review-findings",
                task,
                None,
                &mut StageIo { inner: io, stage: "review" },
                interrupt,
                Some(model),
            );
            absorb(parent, &review);
            if review.status != Status::Done {
                return Err(review.reason.unwrap_or("Review did not complete".into()));
            }
            let findings = review.findings.ok_or("Review produced no structured findings")?;
            let current = Snapshot::capture(&self.config.root).map_err(|e| e.to_string())?;
            if findings.snapshot != current.id {
                return Err("Review became stale before repair".into());
            }
            let bugs: Vec<_> = findings.bugs().cloned().collect();
            parent.findings = Some(findings);
            if bugs.is_empty() {
                let report = crate::checks::batch::verify(&self.config, &parent.checks, interrupt)?;
                if let Some(dir) = &self.config.runs_dir {
                    journal::save(&dir.join(format!("{}.verification.json", parent.run)), &report)
                        .map_err(|e| e.to_string())?;
                }
                return report.require_success();
            }
            if round == 2 || bugs.len() > 4 {
                return Err("Review repair budget exhausted; unresolved bug findings remain".into());
            }
            // Re-review after every edit: other findings' citations may have moved.
            let finding = &bugs[0].proposal;
            let task =
                format!("{task}\n\nFix this review finding in {}:{}: {}", finding.path, finding.line, finding.message);
            let repaired = self.run_primitive(
                "fix-pipeline",
                &task,
                None,
                &mut StageIo { inner: io, stage: "reproduce and fix" },
                interrupt,
                Some(model),
            );
            absorb(parent, &repaired);
            if repaired.status != Status::Done {
                if repaired.status != Status::Stuck || interrupt.is_raised() {
                    return Err(repaired.reason.unwrap_or("Finding repair did not complete".into()));
                }
                io.emit(Event::Note { tone: Tone::Warning, text: "No accepted reproduction. Trying bounded finding repair; acceptance requires another review and all checks, with requirement relevance left uncertain.".into() });
                let fallback = self.run_primitive(
                    "fix-finding",
                    &task,
                    None,
                    &mut StageIo { inner: io, stage: "fix finding (uncertain relevance)" },
                    interrupt,
                    Some(model),
                );
                absorb(parent, &fallback);
                if fallback.status != Status::Done {
                    return Err(fallback.reason.unwrap_or("Finding remains unresolved".into()));
                }
                parent.summary = "Some findings were repaired without an assertion reproducing them; requirement relevance remains uncertain. ".into();
            }
        }
        Err("Review repair budget exhausted".into())
    }
}
