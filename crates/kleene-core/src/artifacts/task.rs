//! Task meaning and a subprocess receipt, independent of the UI or provider.
use super::{CheckSpec, findings::Findings};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Unknown,
    Bug,
    Bulk,
    Feature,
    Refactor,
    Tests,
    Audit,
    Review,
    Explore,
    Environment,
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LiteralRule {
    pub from: String,
    pub to: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskSpec {
    /// The person's request is retained verbatim; a planner cannot rewrite it.
    pub requirement: String,
    pub kind: TaskKind,
    pub files: Vec<String>,
    pub replacement: Option<LiteralRule>,
    pub docs_required: bool,
    pub uncertainties: Vec<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub required: Vec<CheckSpec>,
    pub findings: Option<Findings>,
    pub summary: String,
    pub changed: Vec<String>,
}
