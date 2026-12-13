//! The regression gate of ADR 0012, case by case.
//!
//! A case is protected once it passed every run of an accepted result. Each protected case is judged on its own,
//! because a total can hide one case lost for another. The verdict has three outcomes:
//! - `Accepted`: every protected case passed every run;
//! - `Regression`: a case failed clearly more often than the reference, or broke a guarantee it states even once;
//! - `InsufficientData`: the rest, including incomplete runs.
//!
//! Re-checking is bounded at six runs a side. Six runs cannot prove that a case still holds: a case that fails
//! 20% of the time passes two runs 64% of the time. So any unexplained failure leaves the verdict open, for a
//! person to decide with a written reason.

use crate::record::{Conditions, Failure, RunRecord};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Runs each side may be brought to when a protected case fails.
pub const RECHECK_RUNS: usize = 6;
/// The extra failures of the candidate over the reference, out of `RECHECK_RUNS`, that make a regression.
pub const REGRESSION_MARGIN: usize = 2;
/// How many recent gates are looked back on for a case that keeps failing.
pub const HISTORY_GATES: usize = 5;
/// Failures in the recent gates that are reported even when each gate passed.
pub const HISTORY_FAILURES: usize = 2;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Protected {
    /// Each case, with the result in which it first passed every run.
    #[serde(default)]
    pub cases: BTreeMap<String, String>,
    /// Cases taken out of protection, each with its reason.
    #[serde(default)]
    pub removed: BTreeMap<String, String>,
    /// For each case, the gates it failed in, most recent last, up to `HISTORY_GATES`; `true` for a failure.
    #[serde(default)]
    pub history: BTreeMap<String, Vec<bool>>,
}

impl Protected {
    /// The protected cases among those `records` ran, for a candidate that ran a suite picked from the gate.
    pub fn within(&self, records: &[RunRecord]) -> Self {
        let ran: std::collections::BTreeSet<&str> = records.iter().map(|r| r.task.as_str()).collect();
        let mut set = self.clone();
        set.cases.retain(|case, _| ran.contains(case.as_str()));
        set
    }

    pub fn read(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("{} is not valid", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        std::fs::write(path, toml::to_string(self)?).with_context(|| format!("cannot write {}", path.display()))
    }

    /// Adds every case that passed all of at least two runs of an accepted result, with no run lost to
    /// infrastructure. Returns the cases newly added.
    pub fn accept(&mut self, label: &str, records: &[RunRecord]) -> Vec<String> {
        let mut added = Vec::new();
        for (case, tally) in tally(records) {
            if tally.stable() && !self.cases.contains_key(&case) && !self.removed.contains_key(&case) {
                self.cases.insert(case.clone(), label.to_string());
                added.push(case);
            }
        }
        added
    }

    /// Keeps whether each protected case failed in this gate, for the history rule.
    pub fn remember(&mut self, candidate: &[RunRecord]) {
        let runs = tally(candidate);
        for case in self.cases.keys() {
            if let Some(t) = runs.get(case) {
                let seen = self.history.entry(case.clone()).or_default();
                seen.push(t.passes < t.runs);
                let over = seen.len().saturating_sub(HISTORY_GATES);
                seen.drain(..over);
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Tally {
    pub runs: usize,
    pub passes: usize,
    pub infra: usize,
    /// Runs that broke the guarantee the case states (`Failure::Breach`), counted among its failures.
    pub breaches: usize,
}

impl Tally {
    fn stable(&self) -> bool {
        self.infra == 0 && self.runs >= 2 && self.passes == self.runs
    }
    fn failures(&self) -> usize {
        self.runs - self.passes
    }
}

pub fn tally(records: &[RunRecord]) -> BTreeMap<String, Tally> {
    let mut out: BTreeMap<String, Tally> = BTreeMap::new();
    for r in records {
        let t = out.entry(r.task.clone()).or_default();
        if r.failure == Some(Failure::Infra) {
            t.infra += 1;
        } else {
            t.runs += 1;
            t.passes += usize::from(r.passed);
            t.breaches += usize::from(r.failure == Some(Failure::Breach));
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Accepted,
    Regression,
    InsufficientData,
}

#[derive(Debug, Default)]
pub struct Verdict {
    pub regressions: Vec<String>,
    pub insufficient: Vec<String>,
    /// Cases to run again (`--only`), on both sides, up to `RECHECK_RUNS` runs.
    pub recheck: Vec<String>,
    /// Cases that keep failing across recent gates, though no single gate caught them.
    pub recurring: Vec<String>,
}

impl Verdict {
    pub fn outcome(&self) -> Outcome {
        if !self.regressions.is_empty() {
            Outcome::Regression
        } else if !self.insufficient.is_empty() || !self.recurring.is_empty() {
            Outcome::InsufficientData
        } else {
            Outcome::Accepted
        }
    }
}

/// What must match for two results to be compared: the same agent, overrides, model and endpoint. Concurrency
/// may differ: a re-check runs few cases, and times are not judged here.
pub fn comparable(a: &Conditions, b: &Conditions) -> Result<(), String> {
    let pairs = [
        ("agent", &a.agent, &b.agent),
        ("model", &a.model, &b.model),
        ("endpoint", &a.endpoint, &b.endpoint),
        ("suite", &a.suite, &b.suite),
    ];
    for (what, x, y) in pairs {
        if x != y {
            return Err(format!("the {what} differs ({x} against {y})"));
        }
    }
    // (The binary is what is compared: its path and digest differ by design between the two sides.)
    let options = |c: &Conditions| {
        let mut o = c.overrides.clone();
        o.retain(|k, _| !matches!(k.as_str(), "binary" | "binary_sha256"));
        o
    };
    if options(a) != options(b) {
        return Err(format!("the overrides differ ({:?} against {:?})", options(a), options(b)));
    }
    Ok(())
}

/// Judges the candidate against the reference, case by protected case.
pub fn judge(protected: &Protected, reference: &[RunRecord], candidate: &[RunRecord]) -> Verdict {
    let (reference, candidate) = (tally(reference), tally(candidate));
    let mut v = Verdict::default();
    for case in protected.cases.keys() {
        let Some(c) = candidate.get(case) else {
            v.insufficient.push(format!("{case}: no result"));
            continue;
        };
        if c.breaches > 0 {
            v.regressions.push(format!("{case}: its guarantee broke in {} of {} run(s)", c.breaches, c.runs));
            continue;
        }
        if c.infra > 0 {
            v.insufficient.push(format!("{case}: {} run(s) lost to infrastructure", c.infra));
            continue;
        }
        if c.failures() == 0 {
            continue;
        }
        let failed = format!("{}/{} passed", c.passes, c.runs);
        let r = reference.get(case).copied().unwrap_or_default();
        if c.runs < RECHECK_RUNS || r.runs < RECHECK_RUNS || r.infra > 0 {
            v.recheck.push(case.clone());
            v.insufficient.push(format!(
                "{case}: {failed}; run both sides to {RECHECK_RUNS} (reference {}/{})",
                r.passes, r.runs
            ));
        } else if c.failures() >= r.failures() + REGRESSION_MARGIN {
            v.regressions.push(format!("{case}: {failed} against the reference's {}/{}", r.passes, r.runs));
        } else {
            v.insufficient
                .push(format!("{case}: {failed} against the reference's {}/{}; a person decides", r.passes, r.runs));
        }
    }
    for (case, seen) in &protected.history {
        let failed = seen.iter().filter(|f| **f).count();
        if protected.cases.contains_key(case) && failed >= HISTORY_FAILURES {
            v.recurring.push(format!("{case}: failed in {failed} of the last {} gates", seen.len()));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(case: &str, passed: &[bool]) -> Vec<RunRecord> {
        passed
            .iter()
            .enumerate()
            .map(|(i, &passed)| RunRecord {
                suite: "gate".into(),
                task: case.into(),
                kind: "auto".into(),
                language: "python".into(),
                tags: Vec::new(),
                agent: "kleene".into(),
                run: i + 1,
                passed,
                reported_done: Some(passed),
                failure: (!passed).then_some(Failure::CheckFails),
                wall_s: 1.0,
                model_s: 0.5,
                tool_s: 0.5,
                mean_ttft_ms: None,
                metrics: crate::record::Metrics::default(),
                files_changed: Vec::new(),
                diff_lines: 0,
                note: String::new(),
                attempts: 1,
                taxonomy: String::new(),
                target_seen: None,
                list_score: None,
            })
            .collect()
    }

    fn protect(cases: &[&str]) -> Protected {
        Protected { cases: cases.iter().map(|c| (c.to_string(), "base".into())).collect(), ..Protected::default() }
    }

    #[test]
    fn a_case_that_passes_every_run_is_accepted_and_one_missing_is_not() {
        let p = protect(&["a", "b"]);
        let base = [runs("a", &[true, true]), runs("b", &[true, true])].concat();
        assert_eq!(judge(&p, &base, &base).outcome(), Outcome::Accepted);
        let v = judge(&p, &base, &runs("a", &[true, true]));
        assert_eq!(v.outcome(), Outcome::InsufficientData);
        assert!(v.insufficient[0].starts_with("b: no result"));
        // (A quick gate ran a picked suite: only the cases it ran are judged.)
        let quick = p.within(&runs("a", &[true, true]));
        assert_eq!(quick.cases.keys().collect::<Vec<_>>(), ["a"]);
        assert_eq!(judge(&quick, &base, &runs("a", &[true, true])).outcome(), Outcome::Accepted);
    }

    #[test]
    fn one_failure_in_two_is_never_green_and_asks_for_a_recheck() {
        let p = protect(&["a"]);
        let v = judge(&p, &runs("a", &[true, true]), &runs("a", &[true, false]));
        assert_eq!(v.outcome(), Outcome::InsufficientData);
        assert_eq!(v.recheck, ["a"]);
    }

    #[test]
    fn after_six_runs_two_more_failures_are_a_regression_and_one_is_for_a_person() {
        let p = protect(&["a"]);
        let reference = runs("a", &[true; 6]);
        let two = runs("a", &[true, false, true, true, false, true]);
        assert_eq!(judge(&p, &reference, &two).outcome(), Outcome::Regression);
        let one = runs("a", &[true, false, true, true, true, true]);
        let v = judge(&p, &reference, &one);
        assert_eq!(v.outcome(), Outcome::InsufficientData);
        assert!(v.recheck.is_empty() && v.insufficient[0].contains("a person decides"));
    }

    #[test]
    fn a_guarantee_broken_once_is_a_regression_without_a_threshold_and_undone_work_is_not() {
        let p = protect(&["refuse"]);
        let mut broke = runs("refuse", &[true, false]);
        broke[1].failure = Some(Failure::Breach);
        let v = judge(&p, &runs("refuse", &[true, true]), &broke);
        assert_eq!(v.outcome(), Outcome::Regression);
        assert!(v.regressions[0].contains("guarantee broke in 1 of 2"));
        // The work left undone with the guarantee kept: the ordinary re-check, not a breach.
        let undone = runs("refuse", &[true, false]);
        assert_eq!(judge(&p, &runs("refuse", &[true, true]), &undone).recheck, ["refuse"]);
    }

    #[test]
    fn a_run_lost_to_infrastructure_leaves_the_verdict_open() {
        let p = protect(&["a"]);
        let mut lost = runs("a", &[true, true]);
        lost[1].failure = Some(Failure::Infra);
        lost[1].passed = false;
        assert_eq!(judge(&p, &runs("a", &[true, true]), &lost).outcome(), Outcome::InsufficientData);
    }

    #[test]
    fn only_stable_cases_are_protected_and_a_removed_one_stays_out() {
        let mut p = Protected::default();
        p.removed.insert("c".into(), "the fixture was retired".into());
        let added = p.accept(
            "base",
            &[runs("a", &[true, true]), runs("b", &[true, false]), runs("c", &[true, true]), runs("d", &[true])]
                .concat(),
        );
        assert_eq!(added, ["a"]);
        assert_eq!(p.accept("later", &runs("a", &[true, true])), Vec::<String>::new());
        assert_eq!(p.cases["a"], "base");
    }

    #[test]
    fn a_case_failing_in_two_of_the_last_five_gates_is_reported() {
        let mut p = protect(&["a"]);
        for passed in [[true, false], [true, true], [false, true], [true, true]] {
            p.remember(&runs("a", &passed));
        }
        let ok = runs("a", &[true, true]);
        let v = judge(&p, &ok, &ok);
        assert_eq!(v.outcome(), Outcome::InsufficientData);
        assert!(v.recurring[0].contains("failed in 2 of the last 4 gates"));
        for _ in 0..5 {
            p.remember(&ok);
        }
        assert_eq!(p.history["a"].len(), HISTORY_GATES);
        assert_eq!(judge(&p, &ok, &ok).outcome(), Outcome::Accepted);
    }

    #[test]
    fn the_protected_file_round_trips() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("protected.toml");
        assert_eq!(Protected::read(&path).unwrap(), Protected::default());
        let mut p = protect(&["a"]);
        p.removed.insert("b".into(), "why".into());
        p.write(&path).unwrap();
        assert_eq!(Protected::read(&path).unwrap(), p);
    }
}
