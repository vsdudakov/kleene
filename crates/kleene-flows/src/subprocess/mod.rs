//! Shared contracts and execution for narrow state machines. Implementations own
//! their algorithm; this layer owns typed ports, provenance and publication.
pub mod adapters;
pub mod catalog;
pub mod machine;
pub mod runtime;
use crate::artifacts::snapshot::Snapshot;
use crate::artifacts::{Artifact, At, Bindings, Kind, StepResult, TaskState};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotRequirement {
    Current,
    Base,
    Historical,
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Port {
    pub name: String,
    pub kind: Kind,
    pub snapshot: SnapshotRequirement,
}
impl Port {
    pub fn new(name: &str, kind: Kind, snapshot: SnapshotRequirement) -> Self {
        Self { name: name.into(), kind, snapshot }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub inputs: Vec<Port>,
    pub outcomes: BTreeMap<String, Vec<Port>>,
}
#[derive(Debug, thiserror::Error)]
#[error("subprocess: {0}")]
pub struct Error(pub String);
impl From<crate::artifacts::Error> for Error {
    fn from(e: crate::artifacts::Error) -> Self {
        Self(e.to_string())
    }
}
pub struct Context<'a> {
    pub executor: Option<&'a mut dyn runtime::Executor>,
    pub state: &'a mut TaskState,
    pub current: Snapshot,
    pub base: Option<String>,
    /// A shared transition budget, including nested machines.
    pub remaining_steps: &'a mut usize,
    pub interrupt: &'a crate::Interrupt,
}
impl Context<'_> {
    pub fn advance(&mut self) -> Result<(), Error> {
        if self.interrupt.is_raised() {
            return Err(Error("interrupted".into()));
        }
        *self.remaining_steps =
            self.remaining_steps.checked_sub(1).ok_or_else(|| Error("task transition budget exhausted".into()))?;
        Ok(())
    }
    fn validate(&self, bindings: &Bindings, ports: &[Port]) -> Result<(), Error> {
        if bindings.len() != ports.len() {
            return Err(Error("port set does not match contract".into()));
        }
        for p in ports {
            let at = match p.snapshot {
                SnapshotRequirement::Current => At::Current(&self.current.id),
                SnapshotRequirement::Base => {
                    At::Snapshot(self.base.as_deref().ok_or_else(|| Error("missing baseline".into()))?)
                }
                SnapshotRequirement::Historical => At::Historical,
            };
            self.state.resolve(bindings, &p.name, p.kind, at)?;
        }
        Ok(())
    }
}
impl Contract {
    /// Validate the schema itself before accepting a plugin or loading a flow.
    pub fn validate_definition(&self) -> Result<(), Error> {
        fn ports(ports: &[Port]) -> Result<(), Error> {
            let mut names = BTreeSet::new();
            for port in ports {
                if !valid_name(&port.name) || !names.insert(&port.name) {
                    return Err(Error(format!("invalid or duplicate port {}", port.name)));
                }
            }
            Ok(())
        }
        ports(&self.inputs)?;
        if self.outcomes.is_empty() {
            return Err(Error("contract needs at least one outcome".into()));
        }
        for (name, output) in &self.outcomes {
            if !valid_name(name) {
                return Err(Error(format!("invalid outcome {name}")));
            }
            ports(output)?;
        }
        Ok(())
    }
    pub fn validate_inputs(&self, ctx: &Context<'_>, inputs: &Bindings) -> Result<(), Error> {
        self.validate_definition()?;
        ctx.validate(inputs, &self.inputs)
    }
    pub fn validate_result(&self, ctx: &Context<'_>, result: &StepResult) -> Result<(), Error> {
        let ports = self
            .outcomes
            .get(&result.outcome)
            .ok_or_else(|| Error(format!("undeclared outcome {}", result.outcome)))?;
        ctx.validate(&result.outputs, ports)
    }
    /// Public handshake: contract plus the schema for each payload kind.
    pub fn schema(&self) -> serde_json::Value {
        let schemas: BTreeMap<_, _> = self
            .inputs
            .iter()
            .chain(self.outcomes.values().flatten())
            .map(|p| (format!("{:?}", p.kind), p.kind.schema()))
            .collect();
        serde_json::json!({"version":1,"contract":self,"payloads":schemas})
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Common interface implemented by both a narrow process and a whole pipeline.
pub trait Subprocess: Send + Sync {
    fn name(&self) -> &str;
    fn contract(&self) -> &Contract;
    fn run(&self, ctx: &mut Context<'_>, inputs: &Bindings) -> Result<StepResult, Error>;
}

/// Enforces one execution protocol for any implementation, including custom ones.
pub struct Checked<S>(pub S);
impl<S: Subprocess> Subprocess for Checked<S> {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn contract(&self) -> &Contract {
        self.0.contract()
    }
    fn run(&self, ctx: &mut Context<'_>, inputs: &Bindings) -> Result<StepResult, Error> {
        ctx.advance()?;
        self.contract().validate_inputs(ctx, inputs)?;
        let result = self.0.run(ctx, inputs)?;
        self.contract().validate_result(ctx, &result)?;
        Ok(result)
    }
}

/// Harness-specific work returns typed values. Common publication creates IDs,
/// records dependencies and validates output shape before publishing any value.
pub struct ProducedArtifact {
    pub snapshot: String,
    pub value: Artifact,
}
impl ProducedArtifact {
    pub fn on(snapshot: &Snapshot, value: Artifact) -> Self {
        Self { snapshot: snapshot.id.clone(), value }
    }
}
pub struct Produced {
    pub outcome: String,
    pub values: BTreeMap<String, ProducedArtifact>,
}
pub trait HarnessStep: Send + Sync {
    fn execute(&self, ctx: &Context<'_>, inputs: &Bindings) -> Result<Produced, Error>;
}
pub struct HarnessSubprocess<S> {
    pub name: String,
    pub contract: Contract,
    pub step: S,
}
impl<S: HarnessStep> Subprocess for HarnessSubprocess<S> {
    fn name(&self) -> &str {
        &self.name
    }
    fn contract(&self) -> &Contract {
        &self.contract
    }
    fn run(&self, ctx: &mut Context<'_>, inputs: &Bindings) -> Result<StepResult, Error> {
        self.contract.validate_inputs(ctx, inputs)?;
        let produced = self.step.execute(ctx, inputs)?;
        let ports =
            self.contract.outcomes.get(&produced.outcome).ok_or_else(|| Error("undeclared harness outcome".into()))?;
        if produced.values.len() != ports.len()
            || ports.iter().any(|p| produced.values.get(&p.name).is_none_or(|a| a.value.kind() != p.kind))
        {
            return Err(Error("harness output does not match schema".into()));
        }
        // Validate every snapshot before publishing any output. Historical
        // observations must explicitly name a retained snapshot, never get
        // silently relabelled as observations of the current tree.
        for port in ports {
            let observed = &produced.values[&port.name];
            let matches = match port.snapshot {
                SnapshotRequirement::Current => observed.snapshot == ctx.current.id,
                SnapshotRequirement::Base => ctx.base.as_deref() == Some(observed.snapshot.as_str()),
                SnapshotRequirement::Historical => true,
            };
            if !matches {
                return Err(Error(format!("output snapshot mismatch at {}", port.name)));
            }
            if observed.snapshot != ctx.current.id {
                ctx.state.snapshot(&observed.snapshot)?;
            }
        }
        ctx.state.remember(ctx.current.clone());
        let outputs = produced
            .values
            .into_iter()
            .map(|(name, observed)| {
                let id = ctx.state.confirm(
                    &self.name,
                    &observed.snapshot,
                    observed.value,
                    inputs.values().copied().collect(),
                );
                (name, id)
            })
            .collect();
        Ok(StepResult { outcome: produced.outcome, outputs })
    }
}

#[derive(Default, Clone)]
pub struct Registry {
    processes: BTreeMap<String, Arc<dyn Subprocess>>,
}
impl Registry {
    pub fn register(&mut self, process: Arc<dyn Subprocess>) -> Result<(), Error> {
        if !valid_name(process.name()) {
            return Err(Error("invalid subprocess name".into()));
        }
        process.contract().validate_definition()?;
        if self.processes.contains_key(process.name()) {
            return Err(Error(format!("duplicate subprocess {}", process.name())));
        }
        self.processes.insert(process.name().into(), process);
        Ok(())
    }
    pub fn get(&self, name: &str) -> Result<&dyn Subprocess, Error> {
        self.processes.get(name).map(AsRef::as_ref).ok_or_else(|| Error(format!("unknown subprocess {name}")))
    }
}

/// Publishes already observed harness values through the same protocol as other
/// subprocesses. Model replies never call this path.
pub(crate) fn publish_observation(
    state: &mut TaskState,
    current: &Snapshot,
    producer: &str,
    inputs: &Bindings,
    input_ports: Vec<Port>,
    values: BTreeMap<String, Artifact>,
) -> Result<Bindings, Error> {
    struct Observation(BTreeMap<String, Artifact>);
    impl HarnessStep for Observation {
        fn execute(&self, ctx: &Context<'_>, _: &Bindings) -> Result<Produced, Error> {
            Ok(Produced {
                outcome: "done".into(),
                values: self
                    .0
                    .iter()
                    .map(|(name, value)| (name.clone(), ProducedArtifact::on(&ctx.current, value.clone())))
                    .collect(),
            })
        }
    }
    let outputs =
        values.iter().map(|(name, value)| Port::new(name, value.kind(), SnapshotRequirement::Current)).collect();
    let step = Checked(HarnessSubprocess {
        name: producer.into(),
        contract: Contract { inputs: input_ports, outcomes: BTreeMap::from([("done".into(), outputs)]) },
        step: Observation(values),
    });
    let mut remaining = 1;
    let interrupt = crate::Interrupt::default();
    let mut ctx = Context {
        executor: None,
        state,
        current: current.clone(),
        base: None,
        remaining_steps: &mut remaining,
        interrupt: &interrupt,
    };
    step.run(&mut ctx, inputs).map(|result| result.outputs)
}

#[cfg(test)]
mod tests;
