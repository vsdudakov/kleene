//! Facts: what the steps of a run have found, as the rules read them.
//! Flags are true or absent; counters are whole numbers.

use std::collections::{BTreeMap, BTreeSet};

/// Flags a step may set. `model.outcome:<word>` is open-ended.
pub const FLAGS: &[&str] = &[
    "discovery.stalled",
    "work.planned",
    "work.continue",
    "work.experiment",
    "work.done",
    "work.blocked",
    "check.regression",
    "check.environment",
    "check.external",
    "check.inconclusive",
    "check.proposed",
    "check.accepted",
    "check.passes",
    "check.fails",
    "check.worse",
    "check.unchanged",
    "edit.applied",
    "edit.refused",
    "model.called_tools",
    "tool.failed",
    "model.answered",
    "loop.detected",
    "person.answered",
    "person.declined",
    "diff.empty",
    "scope.changes",
    "diff.large",
    "model.needs",
    "split.ran",
    "task.asked",
    "task.pull",
    "task.publish",
    "task.changes",
    "check.given",
    "task.tests",
    "task.operation",
    "task.read",
    "shell.tests_failed",
    "check.broken",
    "state.shown",
    "review.uncited",
    "review.reported",
    "mutants.ran",
    "mutant.survived",
    "hygiene.clean",
    "hygiene.fails",
    "brief.kept",
    "asset.passes",
    "asset.fails",
    "asset.references",
];

/// Counters the engine keeps for a run.
/// `tries`: visits to the current state in the whole run.
/// `streak`: visits to it in a row, so a retry limit holds for each attempt.
/// `since_edit`: model calls since the last edit that applied (or since the
/// start): it catches reading that never ends even when no call repeats.
pub const COUNTERS: &[&str] = &[
    "discovery_idle",
    "tries",
    "streak",
    "turns",
    "edits",
    "checks",
    "loops",
    "repeats",
    "stalls",
    "since_edit",
    "mutants_attempted",
    "mutants_killed",
    "mutants_inconclusive",
];

pub const OUTCOME_PREFIX: &str = "model.outcome:";

/// Flags that describe the last check and last until the next one.
const LASTING: &[&str] = &[
    "check.passes",
    "check.fails",
    "check.worse",
    "check.unchanged",
    "check.broken",
    "check.regression",
    "check.environment",
    "check.external",
    "check.inconclusive",
    // (What was found clean is so until the files change again.)
    "hygiene.clean",
];

/// Flags set once, when a run starts, that hold to its end.
const RUN_LONG: &[&str] = &[
    "task.asked",
    "task.changes",
    "check.given",
    "task.tests",
    "mutants.ran",
    "task.operation",
    "task.read",
    "task.publish",
    "state.shown",
];

pub fn is_known(name: &str) -> bool {
    name == "true"
        || FLAGS.contains(&name)
        || COUNTERS.contains(&name)
        || name.strip_prefix(OUTCOME_PREFIX).is_some_and(|w| !w.is_empty())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    flags: BTreeSet<String>,
    counters: BTreeMap<String, i64>,
}

impl Facts {
    pub fn flag(&self, name: &str) -> bool {
        name == "true" || self.flags.contains(name)
    }

    pub fn counter(&self, name: &str) -> i64 {
        self.counters.get(name).copied().unwrap_or(0)
    }

    pub fn set(&mut self, name: &str) {
        self.flags.insert(name.to_string());
    }

    pub fn unset(&mut self, name: &str) {
        self.flags.remove(name);
    }

    pub fn set_if(&mut self, name: &str, on: bool) {
        if on {
            self.set(name);
        }
    }

    pub fn count(&mut self, name: &str, by: i64) {
        *self.counters.entry(name.to_string()).or_insert(0) += by;
    }

    pub fn put(&mut self, name: &str, value: i64) {
        self.counters.insert(name.to_string(), value);
    }

    /// Starts a new step: the last step's flags go, the last check's stay.
    pub fn next_step(&mut self) {
        self.flags.retain(|f| LASTING.contains(&f.as_str()) || RUN_LONG.contains(&f.as_str()));
    }

    /// Files changed: what the last check said no longer holds, so a rule
    /// that wants a passing check needs a new one.
    pub fn changed(&mut self) {
        self.flags.retain(|f| !LASTING.contains(&f.as_str()));
    }

    /// A check ran: its flags replace the last check's.
    pub fn checked(&mut self, passes: bool) {
        // (A check changes no file: what was found clean stays so.)
        self.flags.retain(|f| !LASTING.contains(&f.as_str()) || f == "hygiene.clean");
        self.set(if passes { "check.passes" } else { "check.fails" });
    }

    pub fn flags(&self) -> impl Iterator<Item = &str> {
        self.flags.iter().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_flags_go_and_check_flags_stay_until_the_next_check() {
        let mut f = Facts::default();
        f.set("check.fails");
        f.set("edit.applied");
        f.count("turns", 2);
        f.next_step();
        assert!(f.flag("check.fails") && !f.flag("edit.applied") && f.flag("true"));
        assert_eq!(f.counter("turns"), 2);
        f.checked(true);
        assert!(!f.flag("check.fails") && f.flag("check.passes"));
        assert!(is_known("model.outcome:done") && !is_known("model.outcome:") && !is_known("check.pass"));
    }

    #[test]
    fn what_the_task_asks_holds_for_the_whole_run() {
        let mut f = Facts::default();
        f.set("task.asked");
        f.next_step();
        f.checked(true);
        f.next_step();
        assert!(f.flag("task.asked") && f.flag("check.passes"));
        f.changed();
        assert!(!f.flag("check.passes") && !f.flag("check.fails") && f.flag("task.asked"));
    }
}
