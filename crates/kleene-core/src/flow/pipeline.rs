//! Versioned sequential pipeline policy and compile-time input guarantees.
use super::{Flow, Harness, Step};
use serde::Deserialize;
use std::collections::BTreeSet;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Acceptance {
    #[default]
    Repair,
    Tests,
    Finding,
}
fn one() -> usize {
    1
}
fn full_score() -> usize {
    100
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    #[serde(default)]
    pub acceptance: Acceptance,
    #[serde(default = "one")]
    pub min_mutants: usize,
    #[serde(default = "full_score")]
    pub mutation_percent: usize,
    pub version: u32,
    pub max_calls: u64,
    pub max_tokens: u64,
    pub max_seconds: u64,
    pub max_no_progress: usize,
}
impl Policy {
    pub fn validate(&self, flow: &Flow) -> Vec<String> {
        let mut errors = Vec::new();
        if self.version != 1
            || self.max_calls == 0
            || self.max_tokens == 0
            || self.max_seconds == 0
            || self.max_no_progress == 0
            || self.min_mutants == 0
            || !(1..=100).contains(&self.mutation_percent)
        {
            errors.push("pipeline version must be 1 and all budgets positive".into());
        }
        // Must-analysis over every syntactically reachable path. A model edit
        // consumes fresh locations but preserves the accepted specification.
        let universe = BTreeSet::from(["spec", "locations"]);
        let mut incoming: std::collections::BTreeMap<_, _> = flow
            .states
            .keys()
            .map(|s| (s.clone(), if s == &flow.start { BTreeSet::new() } else { universe.clone() }))
            .collect();
        loop {
            let mut changed = false;
            for rule in &flow.rules {
                let mut out = incoming[&rule.from].clone();
                match flow.states[&rule.from] {
                    Step::Harness(Harness::Check) => {
                        out.insert("spec");
                    }
                    Step::Harness(Harness::Gather) => {
                        out.insert("locations");
                    }
                    _ => (),
                }
                if let crate::flow::Target::State(to) = &rule.to {
                    let next = incoming[to].intersection(&out).copied().collect();
                    if next != incoming[to] {
                        incoming.insert(to.clone(), next);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for (name, step) in &flow.states {
            let needed: &[&str] = match step {
                Step::Harness(Harness::Gather) => &["spec"],
                Step::Model(_) => &["spec", "locations"],
                Step::Harness(Harness::Split | Harness::Merge) => {
                    errors.push(format!("{name}: P0 permits only one changing branch"));
                    &[]
                }
                _ => &[],
            };
            for port in needed {
                if !incoming[name].contains(port) {
                    errors.push(format!("{name}: unbound mandatory port {port}"));
                }
            }
        }
        errors
    }
}
