//! Versioned task templates, compiled by the same contract-checking FSM.
use super::{
    Error, Registry,
    runtime::{Operation, RuntimeSubprocess},
};
use crate::artifacts::task::TaskKind;
use std::{path::PathBuf, sync::Arc};

pub fn registry() -> Result<Registry, Error> {
    let mut registry = Registry::default();
    for operation in [
        Operation::Plan,
        Operation::Intake,
        Operation::Implement,
        Operation::Bulk,
        Operation::Commit,
        Operation::Refactor,
        Operation::Tests,
        Operation::Docs,
        Operation::Verify,
        Operation::Review,
        Operation::ReviewRepair,
        Operation::Audit,
        Operation::Explore,
        Operation::Environment,
    ] {
        registry.register(Arc::new(RuntimeSubprocess::new(operation)))?;
    }
    Ok(registry)
}
pub fn stages(kind: TaskKind) -> &'static [Operation] {
    use Operation::{
        Audit, Bulk, Docs, Environment, Explore, Implement, Intake, Plan, Refactor, Review, ReviewRepair, Tests, Verify,
    };
    match kind {
        TaskKind::Bug => &[Intake, Implement, Verify],
        TaskKind::Bulk => &[Intake, Bulk, Verify, ReviewRepair, Verify],
        TaskKind::Feature => &[Intake, Implement, Verify, Docs, Verify, ReviewRepair, Verify],
        TaskKind::Refactor => &[Intake, Refactor, Verify, ReviewRepair, Verify],
        TaskKind::Tests => &[Intake, Tests, Verify],
        TaskKind::Review => &[Intake, Review],
        TaskKind::Audit => &[Intake, Audit],
        TaskKind::Explore => &[Intake, Explore],
        TaskKind::Environment => &[Intake, Environment, Verify],
        TaskKind::Unknown => &[Plan],
    }
}
pub fn changes_code(kind: TaskKind) -> bool {
    !matches!(kind, TaskKind::Unknown | TaskKind::Review | TaskKind::Audit | TaskKind::Explore)
}
pub fn name(kind: TaskKind) -> &'static str {
    match kind {
        TaskKind::Unknown => "plan",
        TaskKind::Bug => "bug",
        TaskKind::Bulk => "bulk",
        TaskKind::Feature => "feature",
        TaskKind::Refactor => "refactor",
        TaskKind::Tests => "tests",
        TaskKind::Review => "review",
        TaskKind::Audit => "audit",
        TaskKind::Explore => "explore",
        TaskKind::Environment => "environment",
    }
}
pub struct Template {
    pub text: String,
    pub source: String,
}
pub fn load(kind: TaskKind, dirs: &[PathBuf]) -> Result<Template, Error> {
    let file = format!("task-{}.toml", name(kind));
    for dir in dirs {
        let path = dir.join(&file);
        if path.exists() {
            return std::fs::read_to_string(&path)
                .map(|text| Template { text, source: path.display().to_string() })
                .map_err(|e| Error(e.to_string()));
        }
    }
    Ok(Template { text: builtin(kind), source: format!("builtin:{file}@1") })
}
fn builtin(kind: TaskKind) -> String {
    let stages = stages(kind);
    let last = stages.len() - 1;
    let mut text = format!(
        r#"name = "task-{}"
start = "s0"
max_steps = 24
[contract]
inputs = [{{name="task", kind="TaskSpec", snapshot="historical"}}, {{name="receipt", kind="Receipt", snapshot="current"}}]
[contract.outcomes]
done = [{{name="task", kind="TaskSpec", snapshot="current"}}, {{name="receipt", kind="Receipt", snapshot="current"}}]
stuck = []
[returns.done]
task = "s{last}.task"
receipt = "s{last}.receipt"
[returns.stuck]
"#,
        name(kind)
    );
    for (i, stage) in stages.iter().enumerate() {
        let source = if i == 0 { "input".into() } else { format!("s{}", i - 1) };
        let target = if i == last { "end:done".into() } else { format!("s{}", i + 1) };
        text.push_str(&format!(
            r#"
[states.s{i}]
process = "{}"
[states.s{i}.inputs]
task = "{source}.task"
receipt = "{source}.receipt"
[states.s{i}.on]
done = "{target}"
stuck = "end:stuck"
"#,
            stage.name()
        ));
    }
    text
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_builtin_template_compiles_against_actual_process_contracts() {
        for kind in [
            TaskKind::Unknown,
            TaskKind::Bug,
            TaskKind::Bulk,
            TaskKind::Feature,
            TaskKind::Refactor,
            TaskKind::Tests,
            TaskKind::Review,
            TaskKind::Audit,
            TaskKind::Explore,
            TaskKind::Environment,
        ] {
            super::super::machine::FlowSubprocess::compile(&builtin(kind), registry().unwrap()).unwrap();
        }
    }
}
