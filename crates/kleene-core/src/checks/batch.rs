//! Recheck the complete set of parent obligations on one immutable input state.
use crate::artifacts::snapshot::Snapshot;
use crate::artifacts::{Artifact, CheckRun, CheckSpec, TaskState, VerifyReport};
use crate::{Interrupt, config::Config, process};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct VerifiedBatch {
    state: TaskState,
    report: VerifyReport,
    snapshot: Snapshot,
    env: String,
}
impl VerifiedBatch {
    pub fn require_success(&self) -> Result<(), String> {
        self.report
            .require_success(&self.state, &self.report.required, &self.snapshot, &self.env)
            .map_err(|e| e.to_string())
    }
}

pub fn verify(config: &Config, specs: &[CheckSpec], interrupt: &Interrupt) -> Result<VerifiedBatch, String> {
    let snapshot = Snapshot::capture(&config.root).map_err(|e| e.to_string())?;
    let mut state = TaskState::default();
    state.remember(snapshot.clone());
    // Results are deliberately not transferable across verification invocations.
    let env = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
    );
    let mut report = VerifyReport { required: Vec::new(), runs: Vec::new() };
    for spec in specs {
        if interrupt.is_raised() {
            return Err("Verification interrupted".into());
        }
        if spec.pins.iter().any(|(path, pin)| snapshot.files.get(path) != Some(pin)) {
            return Err("Accepted check changed; reacceptance on its saved baseline is required".into());
        }
        let id = state.confirm("accept-check", &snapshot.id, Artifact::CheckSpec(spec.clone()), vec![]);
        report.required.push(id);
        let command = match &config.sandbox {
            Some(sandbox) => sandbox.shell(&spec.command, &config.root),
            None => process::shell(&spec.command, &config.root),
        };
        let mut output = process::run(command, config.limits.check_timeout, interrupt).map_err(|e| e.to_string())?;
        if output.success()
            && let Some(extra) = &spec.additional
        {
            output = extra
                .run(&config.root, config.sandbox.as_ref(), config.limits.check_timeout, interrupt)
                .map_err(|e| e.to_string())?;
        }
        if Snapshot::capture(&config.root).map_err(|e| e.to_string())?.id != snapshot.id {
            return Err("Verification modified its input snapshot; results invalidated".into());
        }
        let assessment = super::assess(&output);
        let run = state.confirm(
            "verify",
            &snapshot.id,
            Artifact::CheckRun(CheckRun {
                spec: id,
                code: snapshot.id.clone(),
                env: env.clone(),
                outcome: assessment.outcome,
                execution: assessment.execution,
                relevance: assessment.relevance,
                failure: assessment.failure,
                excerpt: output.text.chars().take(2000).collect(),
            }),
            vec![id],
        );
        report.runs.push(run);
    }
    Ok(VerifiedBatch { state, report, snapshot, env })
}
