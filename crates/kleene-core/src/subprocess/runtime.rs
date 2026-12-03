//! Adapter from the typed FSM to a host's concrete subprocess implementation.
use super::{Context, Contract, Error, Port, SnapshotRequirement, Subprocess};
use crate::artifacts::{
    Artifact, At, Bindings, Kind, StepResult,
    snapshot::Snapshot,
    task::{Receipt, TaskSpec},
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Operation {
    Intake,
    Implement,
    Verify,
    SelfReview,
    Repair,
}
impl Operation {
    pub fn name(self) -> &'static str {
        match self {
            Self::Intake => "intake",
            Self::Implement => "implement",
            Self::Verify => "verify",
            Self::SelfReview => "self-review",
            Self::Repair => "repair-finding",
        }
    }
}
pub struct Observation {
    pub task: TaskSpec,
    pub receipt: Receipt,
    pub snapshot: Snapshot,
    pub completed: bool,
    pub retry: bool,
}
/// Implemented by the session host or a deterministic test host. Process types
/// contain no UI references; all task state still crosses explicit artifact ports.
pub trait Executor {
    fn selected_template(&mut self, _source: &str, _description: &str) {}
    fn execute(
        &mut self,
        operation: Operation,
        task: TaskSpec,
        receipt: Receipt,
        expected: &Snapshot,
    ) -> Result<Observation, Error>;
}
pub struct RuntimeSubprocess {
    operation: Operation,
    contract: Contract,
}
impl RuntimeSubprocess {
    pub fn new(operation: Operation) -> Self {
        let outputs = vec![
            Port::new("task", Kind::TaskSpec, SnapshotRequirement::Current),
            Port::new("receipt", Kind::Receipt, SnapshotRequirement::Current),
        ];
        let mut outcomes = BTreeMap::from([("done".into(), outputs.clone()), ("stuck".into(), outputs.clone())]);
        if operation == Operation::SelfReview {
            outcomes.insert("retry".into(), outputs);
        }
        Self {
            operation,
            contract: Contract {
                inputs: vec![
                    Port::new("task", Kind::TaskSpec, SnapshotRequirement::Historical),
                    Port::new("receipt", Kind::Receipt, SnapshotRequirement::Current),
                ],
                outcomes,
            },
        }
    }
}
impl Subprocess for RuntimeSubprocess {
    fn name(&self) -> &str {
        self.operation.name()
    }
    fn contract(&self) -> &Contract {
        &self.contract
    }
    fn run(&self, ctx: &mut Context<'_>, inputs: &Bindings) -> Result<StepResult, Error> {
        self.contract.validate_inputs(ctx, inputs)?;
        let task = match &ctx.state.resolve(inputs, "task", Kind::TaskSpec, At::Historical)?.value {
            Artifact::TaskSpec(task) => task.clone(),
            _ => unreachable!(),
        };
        let receipt = match &ctx.state.resolve(inputs, "receipt", Kind::Receipt, At::Current(&ctx.current.id))?.value {
            Artifact::Receipt(receipt) => receipt.clone(),
            _ => unreachable!(),
        };
        let host = ctx.executor.as_mut().ok_or_else(|| Error("no subprocess execution host".into()))?;
        let observed = host.execute(self.operation, task, receipt, &ctx.current)?;
        ctx.current = observed.snapshot;
        ctx.state.remember(ctx.current.clone());
        let dependencies = inputs.values().copied().collect::<Vec<_>>();
        let task =
            ctx.state.confirm(self.name(), &ctx.current.id, Artifact::TaskSpec(observed.task), dependencies.clone());
        let receipt =
            ctx.state.confirm(self.name(), &ctx.current.id, Artifact::Receipt(observed.receipt), dependencies);
        Ok(StepResult {
            outcome: if observed.retry {
                "retry"
            } else if observed.completed {
                "done"
            } else {
                "stuck"
            }
            .into(),
            outputs: Bindings::from([("task".into(), task), ("receipt".into(), receipt)]),
        })
    }
}
