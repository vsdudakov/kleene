//! A bounded FSM of subprocesses. TOML wires are `input.name` or `state.port`;
//! transitions select a state or `end:<outcome>`. Contracts are checked on every
//! reachable edge, including failure paths, before the machine can run.
use super::{Context, Contract, Error, Registry, Subprocess};
use crate::artifacts::{Bindings, Kind, StepResult};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Node {
    process: String,
    #[serde(default)]
    inputs: BTreeMap<String, String>,
    on: BTreeMap<String, String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Template {
    name: String,
    start: String,
    max_steps: Option<usize>,
    contract: Contract,
    states: BTreeMap<String, Node>,
    returns: BTreeMap<String, BTreeMap<String, String>>,
}
pub struct FlowSubprocess {
    template: Template,
    registry: Registry,
}
impl FlowSubprocess {
    pub fn compile(text: &str, registry: Registry) -> Result<Self, Error> {
        let template: Template = toml::from_str(text).map_err(|e| Error(format!("invalid pipeline TOML: {e}")))?;
        let machine = Self { template, registry };
        machine.validate()?;
        Ok(machine)
    }
    pub fn describe(&self) -> String {
        self.template
            .states
            .iter()
            .map(|(name, node)| {
                format!(
                    "{name}: {} ({})",
                    node.process,
                    node.on
                        .iter()
                        .map(|(outcome, target)| format!("{outcome} → {target}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
    fn validate(&self) -> Result<(), Error> {
        let t = &self.template;
        t.contract.validate_definition()?;
        if !super::valid_name(&t.name) {
            return Err(Error("invalid machine name".into()));
        }
        if t.returns.keys().collect::<BTreeSet<_>>() != t.contract.outcomes.keys().collect() {
            return Err(Error("return bindings must match declared machine outcomes".into()));
        }
        if t.max_steps == Some(0) || !t.states.contains_key(&t.start) {
            return Err(Error("machine needs a start and positive transition budget".into()));
        }
        let mut incoming: BTreeMap<String, BTreeMap<String, Kind>> = BTreeMap::from([(
            t.start.clone(),
            t.contract
                .inputs
                .iter()
                .flat_map(|p| [(format!("input.{}", p.name), p.kind), (format!("current.{}", p.name), p.kind)])
                .collect(),
        )]);
        for (name, node) in &t.states {
            if name.contains('.') || name.starts_with("end:") || matches!(name.as_str(), "input" | "current") {
                return Err(Error(format!("reserved state name {name}")));
            }
            let contract = self.registry.get(&node.process)?.contract();
            if node.on.keys().collect::<BTreeSet<_>>() != contract.outcomes.keys().collect() {
                return Err(Error(format!("{name}: every subprocess outcome needs exactly one transition")));
            }
            if node.inputs.keys().cloned().collect::<BTreeSet<_>>()
                != contract.inputs.iter().map(|p| p.name.clone()).collect()
            {
                return Err(Error(format!("{name}: input port set differs from subprocess contract")));
            }
            for target in node.on.values() {
                if let Some(outcome) = target.strip_prefix("end:") {
                    if !t.contract.outcomes.contains_key(outcome) {
                        return Err(Error(format!("undeclared machine outcome {outcome}")));
                    }
                } else if !t.states.contains_key(target) {
                    return Err(Error(format!("unknown target {target}")));
                }
            }
        }
        // A bounded runtime still must not accept a statically closed cycle.
        let mut terminating = BTreeSet::new();
        loop {
            let before = terminating.len();
            for (name, node) in &t.states {
                if node.on.values().any(|target| target.starts_with("end:") || terminating.contains(target)) {
                    terminating.insert(name.clone());
                }
            }
            if terminating.len() == before {
                break;
            }
        }
        if let Some(name) = t.states.keys().find(|name| !terminating.contains(*name)) {
            return Err(Error(format!("state {name} has no path to a terminal outcome")));
        }
        loop {
            let mut changed = false;
            for (name, node) in &t.states {
                let Some(before) = incoming.get(name).cloned() else { continue };
                let contract = self.registry.get(&node.process)?.contract();
                for (outcome, target) in &node.on {
                    let mut after = before.clone();
                    after.retain(|wire, _| !wire.starts_with(&format!("{name}.")) && !wire.starts_with("current."));
                    for port in &contract.outcomes[outcome] {
                        after.insert(format!("{name}.{}", port.name), port.kind);
                        after.insert(format!("current.{}", port.name), port.kind);
                    }
                    if target.starts_with("end:") {
                        continue;
                    }
                    let next = incoming.get(target).map_or_else(
                        || after.clone(),
                        |known| {
                            known
                                .iter()
                                .filter(|(wire, kind)| after.get(*wire) == Some(*kind))
                                .map(|(w, k)| (w.clone(), *k))
                                .collect()
                        },
                    );
                    if incoming.get(target) != Some(&next) {
                        incoming.insert(target.clone(), next);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for (name, node) in &t.states {
            let before = incoming.get(name).ok_or_else(|| Error(format!("unreachable state {name}")))?;
            let contract = self.registry.get(&node.process)?.contract();
            for port in &contract.inputs {
                if before.get(&node.inputs[&port.name]) != Some(&port.kind) {
                    return Err(Error(format!("{name}: {} is not guaranteed on every incoming path", port.name)));
                }
            }
            for (outcome, target) in &node.on {
                if let Some(end) = target.strip_prefix("end:") {
                    let mut after = before.clone();
                    after.retain(|wire, _| !wire.starts_with(&format!("{name}.")) && !wire.starts_with("current."));
                    for port in &contract.outcomes[outcome] {
                        after.insert(format!("{name}.{}", port.name), port.kind);
                        after.insert(format!("current.{}", port.name), port.kind);
                    }
                    let outputs =
                        t.returns.get(end).ok_or_else(|| Error(format!("missing return bindings for {end}")))?;
                    let expected = &t.contract.outcomes[end];
                    if outputs.len() != expected.len()
                        || expected
                            .iter()
                            .any(|p| outputs.get(&p.name).and_then(|wire| after.get(wire)) != Some(&p.kind))
                    {
                        return Err(Error(format!("{name}: invalid output bindings for {end}")));
                    }
                }
            }
        }
        Ok(())
    }
}
fn bind(wires: &BTreeMap<String, String>, pool: &Bindings) -> Result<Bindings, Error> {
    wires
        .iter()
        .map(|(port, wire)| {
            pool.get(wire).copied().map(|id| (port.clone(), id)).ok_or_else(|| Error(format!("unbound wire {wire}")))
        })
        .collect()
}
impl Subprocess for FlowSubprocess {
    fn name(&self) -> &str {
        &self.template.name
    }
    fn contract(&self) -> &Contract {
        &self.template.contract
    }
    fn run(&self, ctx: &mut Context<'_>, inputs: &Bindings) -> Result<StepResult, Error> {
        self.contract().validate_inputs(ctx, inputs)?;
        let mut pool: Bindings =
            inputs.iter().flat_map(|(n, id)| [(format!("input.{n}"), *id), (format!("current.{n}"), *id)]).collect();
        let mut state = self.template.start.clone();
        for _ in 0..self.template.max_steps.unwrap_or(*ctx.remaining_steps) {
            ctx.advance()?;
            let node = &self.template.states[&state];
            let process = self.registry.get(&node.process)?;
            let inputs = bind(&node.inputs, &pool)?;
            process.contract().validate_inputs(ctx, &inputs)?;
            let result = process.run(ctx, &inputs)?;
            if ctx.interrupt.is_raised() {
                return Err(Error("interrupted".into()));
            }
            process.contract().validate_result(ctx, &result)?;
            pool.retain(|wire, _| !wire.starts_with(&format!("{state}.")) && !wire.starts_with("current."));
            pool.extend(
                result
                    .outputs
                    .into_iter()
                    .flat_map(|(name, id)| [(format!("{state}.{name}"), id), (format!("current.{name}"), id)]),
            );
            let target = &node.on[&result.outcome];
            if let Some(outcome) = target.strip_prefix("end:") {
                let result =
                    StepResult { outcome: outcome.into(), outputs: bind(&self.template.returns[outcome], &pool)? };
                self.contract().validate_result(ctx, &result)?;
                return Ok(result);
            }
            state.clone_from(target);
        }
        Err(Error("machine transition budget exhausted".into()))
    }
}
