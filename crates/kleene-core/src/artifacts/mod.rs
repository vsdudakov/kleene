//! Immutable evidence and explicit ports for the sequential pipeline.
pub mod findings;
pub mod journal;
pub mod snapshot;
pub mod task;
pub mod verification;
use serde::{Deserialize, Serialize};
use snapshot::{Entry, Snapshot};
use std::collections::BTreeMap;
pub use verification::VerifyReport;

pub type ArtifactId = u64;
pub type Bindings = BTreeMap<String, ArtifactId>;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Kind {
    TaskSpec,
    Receipt,
    CheckSpec,
    CheckRun,
    Locations,
    VerifyReport,
    MutationReport,
    Findings,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Trust {
    Proposed,
    Confirmed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum RunOutcome {
    Passed,
    Failed,
    Timeout,
    NotRun,
    Inconclusive,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Execution {
    Completed,
    Interrupted,
    CouldNotStart,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Relevance {
    Uncertain,
    DiagnosticObserved,
    RequirementMatched,
}
/// A model proposal remains untrusted until the harness runs it.
pub type ProposedCheck = crate::process::probe::CheckCommand;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckSpec {
    pub command: String,
    #[serde(default)]
    pub additional: Option<crate::process::probe::CheckCommand>,
    pub base: String,
    pub pins: BTreeMap<String, Entry>,
    pub requirement: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckRun {
    pub spec: ArtifactId,
    pub code: String,
    pub env: String,
    pub outcome: RunOutcome,
    pub execution: Execution,
    pub relevance: Relevance,
    #[serde(default)]
    pub failure: Option<crate::checks::FailureClass>,
    pub excerpt: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MutationReport {
    pub attempted: usize,
    pub killed: usize,
    pub survived: usize,
    pub inconclusive: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Artifact {
    TaskSpec(task::TaskSpec),
    Receipt(task::Receipt),
    CheckSpec(CheckSpec),
    CheckRun(CheckRun),
    Locations(Vec<String>),
    VerifyReport(VerifyReport),
    MutationReport(MutationReport),
    Findings(findings::Findings),
}
impl Artifact {
    pub fn kind(&self) -> Kind {
        match self {
            Self::TaskSpec(_) => Kind::TaskSpec,
            Self::Receipt(_) => Kind::Receipt,
            Self::CheckSpec(_) => Kind::CheckSpec,
            Self::CheckRun(_) => Kind::CheckRun,
            Self::Locations(_) => Kind::Locations,
            Self::VerifyReport(_) => Kind::VerifyReport,
            Self::MutationReport(_) => Kind::MutationReport,
            Self::Findings(_) => Kind::Findings,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Record {
    pub id: ArtifactId,
    pub producer: String,
    pub scope: String,
    pub snapshot: String,
    pub trust: Trust,
    pub depends_on: Vec<ArtifactId>,
    pub value: Artifact,
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct StepResult {
    pub outcome: String,
    pub outputs: Bindings,
}
#[derive(Clone, Copy, Debug)]
pub enum At<'a> {
    Current(&'a str),
    Snapshot(&'a str),
    Historical,
}
#[derive(Debug, thiserror::Error)]
#[error("artifact contract: {0}")]
pub struct Error(pub String);
#[derive(Default, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TaskState {
    records: BTreeMap<ArtifactId, Record>,
    snapshots: BTreeMap<String, Snapshot>,
}
impl TaskState {
    pub fn remember(&mut self, snapshot: Snapshot) {
        self.snapshots.entry(snapshot.id.clone()).or_insert(snapshot);
    }
    pub fn snapshot(&self, id: &str) -> Result<&Snapshot, Error> {
        self.snapshots.get(id).ok_or_else(|| Error("missing recoverable snapshot".into()))
    }
    // Only harness code can publish confirmed records; model JSON never enters here.
    pub(crate) fn confirm(
        &mut self,
        producer: &str,
        snapshot: &str,
        value: Artifact,
        depends_on: Vec<ArtifactId>,
    ) -> ArtifactId {
        let id = self.records.len() as u64 + 1;
        self.records.insert(
            id,
            Record {
                id,
                producer: producer.into(),
                scope: "root".into(),
                snapshot: snapshot.into(),
                trust: Trust::Confirmed,
                depends_on,
                value,
            },
        );
        id
    }
    pub fn resolve(&self, bindings: &Bindings, port: &str, kind: Kind, at: At<'_>) -> Result<&Record, Error> {
        let id = bindings.get(port).ok_or_else(|| Error(format!("unbound port {port}")))?;
        let record = self.records.get(id).ok_or_else(|| Error(format!("unknown artifact {id}")))?;
        if record.value.kind() != kind || record.trust != Trust::Confirmed || record.scope != "root" {
            return Err(Error(format!("wrong type, provenance or scope at {port}")));
        }
        if let At::Current(s) | At::Snapshot(s) = at
            && record.snapshot != s
        {
            return Err(Error(format!("snapshot mismatch at {port}")));
        }
        Ok(record)
    }
    pub fn publish(&self, result: &StepResult, expected: &[(&str, Kind)]) -> Result<Bindings, Error> {
        if result.outputs.len() != expected.len() {
            return Err(Error("output ports do not match contract".into()));
        }
        for (name, kind) in expected {
            self.resolve(&result.outputs, name, *kind, At::Historical)?;
        }
        Ok(result.outputs.clone())
    }
}

impl Kind {
    /// Schemas are generated from the exact Rust types used on the wire.
    pub fn schema(self) -> schemars::Schema {
        match self {
            Self::TaskSpec => schemars::schema_for!(task::TaskSpec),
            Self::Receipt => schemars::schema_for!(task::Receipt),
            Self::CheckSpec => schemars::schema_for!(CheckSpec),
            Self::CheckRun => schemars::schema_for!(CheckRun),
            Self::Locations => schemars::schema_for!(Vec<String>),
            Self::VerifyReport => schemars::schema_for!(VerifyReport),
            Self::MutationReport => schemars::schema_for!(MutationReport),
            Self::Findings => schemars::schema_for!(findings::Findings),
        }
    }
    pub fn decode(self, value: serde_json::Value) -> Result<Artifact, serde_json::Error> {
        match self {
            Self::TaskSpec => serde_json::from_value(value).map(Artifact::TaskSpec),
            Self::Receipt => serde_json::from_value(value).map(Artifact::Receipt),
            Self::CheckSpec => serde_json::from_value(value).map(Artifact::CheckSpec),
            Self::CheckRun => serde_json::from_value(value).map(Artifact::CheckRun),
            Self::Locations => serde_json::from_value(value).map(Artifact::Locations),
            Self::VerifyReport => serde_json::from_value(value).map(Artifact::VerifyReport),
            Self::MutationReport => serde_json::from_value(value).map(Artifact::MutationReport),
            Self::Findings => serde_json::from_value(value).map(Artifact::Findings),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_ports_do_not_pick_the_latest_record_and_history_survives() {
        let mut state = TaskState::default();
        let old = state.confirm("check", "base", Artifact::Locations(vec!["a".into()]), vec![]);
        state.confirm("check", "new", Artifact::Locations(vec!["b".into()]), vec![]);
        let ports = Bindings::from([("locations".into(), old)]);
        assert!(state.resolve(&ports, "locations", Kind::Locations, At::Snapshot("base")).is_ok());
        assert!(state.resolve(&ports, "locations", Kind::Locations, At::Current("new")).is_err());
        assert!(state.resolve(&ports, "locations", Kind::CheckRun, At::Historical).is_err());
        assert!(
            state
                .publish(&StepResult { outcome: "done".into(), outputs: ports }, &[("check", Kind::CheckRun)])
                .is_err()
        );
    }
    #[test]
    fn snapshots_restore_uncommitted_inputs_and_distinguish_modes_and_deletions() {
        use std::os::unix::fs::PermissionsExt;
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("untracked"), "first").unwrap();
        std::fs::write(src.path().join(".env"), "test setting").unwrap();
        let first = Snapshot::capture(src.path()).unwrap();
        std::fs::set_permissions(src.path().join("untracked"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let second = Snapshot::capture(src.path()).unwrap();
        assert_ne!(first.id, second.id);
        std::fs::remove_file(src.path().join("untracked")).unwrap();
        assert_ne!(second.id, Snapshot::capture(src.path()).unwrap().id);
        first.materialize(dst.path()).unwrap();
        assert_eq!(Snapshot::capture(dst.path()).unwrap(), first);
        assert!(first.materialize(dst.path()).is_err());
    }
}
