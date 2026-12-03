//! Task meaning and accumulated evidence, independent of UI and model provider.
use super::{CheckSpec, findings::Findings};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Bug,
    Feature,
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskSpec {
    /// Retained verbatim. The host chooses the workflow independently.
    pub requirement: String,
    pub kind: TaskKind,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub required: Vec<CheckSpec>,
    pub findings: Option<Findings>,
    pub summary: String,
    pub changed: Vec<String>,
    pub review_rounds: usize,
    pub reviewed_snapshot: Option<String>,
    pub verified_snapshot: Option<String>,
}
