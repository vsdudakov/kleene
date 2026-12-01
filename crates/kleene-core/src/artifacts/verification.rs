//! A report references actual executions; it cannot silently shrink obligations.
use super::snapshot::Snapshot;
use super::{Artifact, ArtifactId, At, Bindings, Error, Execution, Kind, RunOutcome, TaskState};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerifyReport {
    pub required: Vec<ArtifactId>,
    pub runs: Vec<ArtifactId>,
}
impl VerifyReport {
    /// Task success is evaluated against the template's obligations, never
    /// against whichever successful checks happened to appear in the report.
    pub fn require_success(
        &self,
        state: &TaskState,
        required: &[ArtifactId],
        current: &Snapshot,
        env: &str,
    ) -> Result<(), Error> {
        let wanted: BTreeSet<_> = required.iter().copied().collect();
        if wanted.is_empty()
            || wanted.len() != required.len()
            || self.required.iter().copied().collect::<BTreeSet<_>>() != wanted
            || self.required.len() != required.len()
            || self.runs.len() != required.len()
        {
            return Err(Error("verification report does not cover every mandatory check exactly once".into()));
        }
        let mut seen = BTreeSet::new();
        for id in &self.runs {
            let ports = Bindings::from([("run".into(), *id)]);
            let record = state.resolve(&ports, "run", Kind::CheckRun, At::Current(&current.id))?;
            let Artifact::CheckRun(run) = &record.value else { unreachable!() };
            if !wanted.contains(&run.spec) || !seen.insert(run.spec) {
                return Err(Error("verification contains a duplicate or unexpected check".into()));
            }
            if run.code != current.id
                || run.env != env
                || run.outcome != RunOutcome::Passed
                || run.execution != Execution::Completed
            {
                return Err(Error(format!("mandatory check {} has no current completed pass", run.spec)));
            }
            let ports = Bindings::from([("spec".into(), run.spec)]);
            let record = state.resolve(&ports, "spec", Kind::CheckSpec, At::Historical)?;
            let Artifact::CheckSpec(spec) = &record.value else { unreachable!() };
            if spec.pins.iter().any(|(path, pin)| current.files.get(path) != Some(pin)) {
                return Err(Error(format!("mandatory check {} changed since acceptance", run.spec)));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifacts::{CheckRun, CheckSpec, Relevance};
    use std::collections::BTreeMap;

    #[test]
    fn every_obligation_needs_its_own_current_run_in_the_same_environment() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("code"), "a").unwrap();
        let snapshot = Snapshot::capture(tmp.path()).unwrap();
        let mut state = TaskState::default();
        state.remember(snapshot.clone());
        let mut specs = Vec::new();
        let mut runs = Vec::new();
        for command in ["unit tests", "typecheck"] {
            let spec = state.confirm(
                "accept-check",
                &snapshot.id,
                Artifact::CheckSpec(CheckSpec {
                    command: command.into(),
                    additional: None,
                    base: snapshot.id.clone(),
                    pins: BTreeMap::new(),
                    requirement: "task".into(),
                }),
                vec![],
            );
            specs.push(spec);
            runs.push(state.confirm(
                "verify",
                &snapshot.id,
                Artifact::CheckRun(CheckRun {
                    spec,
                    code: snapshot.id.clone(),
                    env: "env".into(),
                    outcome: RunOutcome::Passed,
                    execution: Execution::Completed,
                    relevance: Relevance::Uncertain,
                    failure: None,
                    excerpt: String::new(),
                }),
                vec![spec],
            ));
        }
        let report = VerifyReport { required: specs.clone(), runs: runs.clone() };
        report.require_success(&state, &specs, &snapshot, "env").unwrap();
        assert!(report.require_success(&state, &specs, &snapshot, "different toolchain").is_err());
        let missing = VerifyReport { required: vec![specs[0]], runs: vec![runs[0]] };
        assert!(missing.require_success(&state, &specs, &snapshot, "env").is_err());
        let duplicate = VerifyReport { required: specs.clone(), runs: vec![runs[0]; 2] };
        assert!(duplicate.require_success(&state, &specs, &snapshot, "env").is_err());
        std::fs::write(tmp.path().join("code"), "b").unwrap();
        assert!(report.require_success(&state, &specs, &Snapshot::capture(tmp.path()).unwrap(), "env").is_err());
        for outcome in [RunOutcome::Failed, RunOutcome::Timeout, RunOutcome::NotRun, RunOutcome::Inconclusive] {
            let id = state.confirm(
                "verify",
                &snapshot.id,
                Artifact::CheckRun(CheckRun {
                    spec: specs[1],
                    code: snapshot.id.clone(),
                    env: "env".into(),
                    outcome,
                    execution: Execution::Completed,
                    relevance: Relevance::Uncertain,
                    failure: None,
                    excerpt: String::new(),
                }),
                vec![specs[1]],
            );
            let report = VerifyReport { required: specs.clone(), runs: vec![runs[0], id] };
            assert!(report.require_success(&state, &specs, &snapshot, "env").is_err());
        }
    }
}
