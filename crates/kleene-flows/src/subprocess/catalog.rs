//! Versioned task templates, compiled by the same contract-checking FSM.
use super::{
    Error, Registry,
    runtime::{Operation, RuntimeSubprocess},
};
use crate::artifacts::task::TaskKind;
use std::{path::PathBuf, sync::Arc};

pub fn registry() -> Result<Registry, Error> {
    let mut registry = Registry::default();
    for operation in
        [Operation::Intake, Operation::Implement, Operation::Verify, Operation::SelfReview, Operation::Repair]
    {
        registry.register(Arc::new(RuntimeSubprocess::new(operation)))?;
    }
    Ok(registry)
}
/// A fix is accepted on its check: a failing test that now passes says what a
/// review of the patch would. A feature has no such test, so it is reviewed.
pub fn stages(kind: TaskKind) -> &'static [Operation] {
    match kind {
        TaskKind::Bug => &[Operation::Intake, Operation::Implement, Operation::Verify],
        TaskKind::Feature => &[Operation::Intake, Operation::Implement, Operation::Verify, Operation::SelfReview],
    }
}
pub fn name(kind: TaskKind) -> &'static str {
    match kind {
        TaskKind::Bug => "fix",
        TaskKind::Feature => "implement",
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
    Ok(Template { text: builtin(kind), source: format!("builtin:{file}@2") })
}
fn builtin(kind: TaskKind) -> String {
    let stages = stages(kind);
    let last = stages.len() - 1;
    let mut text = format!(
        r#"name = "task-{}"
start = "s0"
[contract]
inputs = [{{name="task", kind="TaskSpec", snapshot="historical"}}, {{name="receipt", kind="Receipt", snapshot="current"}}]
[contract.outcomes]
done = [{{name="task", kind="TaskSpec", snapshot="current"}}, {{name="receipt", kind="Receipt", snapshot="current"}}]
stuck = []
[returns.done]
task = "current.task"
receipt = "current.receipt"
[returns.stuck]
"#,
        name(kind)
    );
    for (i, stage) in stages.iter().enumerate() {
        let source = "current";
        let target = if i == last { "end:done".into() } else { format!("s{}", i + 1) };
        let retry = if *stage == Operation::SelfReview { "retry = \"repair\"\n" } else { "" };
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
{retry}"#,
            stage.name()
        ));
    }
    if stages.contains(&Operation::SelfReview) {
        text.push_str(&format!(
            r#"
[states.repair]
process = "repair-finding"
[states.repair.inputs]
task = "current.task"
receipt = "current.receipt"
[states.repair.on]
done = "reverify"
stuck = "end:stuck"
[states.reverify]
process = "verify"
[states.reverify.inputs]
task = "current.task"
receipt = "current.receipt"
[states.reverify.on]
done = "s{last}"
stuck = "end:stuck"
"#
        ));
    }
    text
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_builtin_template_compiles_against_actual_process_contracts() {
        for kind in [TaskKind::Bug, TaskKind::Feature] {
            super::super::machine::FlowSubprocess::compile(&builtin(kind), registry().unwrap()).unwrap();
        }
    }
}
