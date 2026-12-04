//! Results summed up: per task and per suite, comparisons between results,
//! and the gate that refuses a regression.

use crate::record::{Conditions, Failure, RunRecord};
use crate::stats::{mean, pass_at_k, quantile, rates_differ, times_differ, wilson};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Aggregate {
    /// Runs that measured the agent. Those the endpoint or the machine failed
    /// under on every attempt are counted in `infra` and nowhere else.
    pub runs: usize,
    #[serde(default)]
    pub infra: usize,
    pub passes: usize,
    pub rate: f64,
    pub wilson: (f64, f64),
    /// pass@k with k the runs per task (the chance at least one of k runs passes).
    pub pass_at_k: Option<(usize, f64)>,
    pub mean_s: f64,
    pub median_s: f64,
    pub p90_s: f64,
    pub mean_model_calls: f64,
    pub mean_ttft_ms: Option<f64>,
    pub tokens_per_pass: Option<f64>,
    pub cached_share: Option<f64>,
    pub failures: BTreeMap<String, usize>,
    #[serde(skip)]
    pub times: Vec<f64>,
}

pub fn aggregate(records: &[&RunRecord]) -> Aggregate {
    let infra = records.iter().filter(|r| r.failure == Some(Failure::Infra)).count();
    let records: Vec<&RunRecord> = records.iter().copied().filter(|r| r.failure != Some(Failure::Infra)).collect();
    let records = records.as_slice();
    let runs = records.len();
    let passes = records.iter().filter(|r| r.passed).count();
    let times: Vec<f64> = records.iter().map(|r| r.wall_s).collect();
    let tokens: u64 = records.iter().map(|r| r.metrics.prompt_tokens + r.metrics.completion_tokens).sum();
    let prompt: u64 = records.iter().map(|r| r.metrics.prompt_tokens).sum();
    let cached: u64 = records.iter().map(|r| r.metrics.cached_tokens).sum();
    let ttft: Vec<f64> = records.iter().filter_map(|r| r.mean_ttft_ms).collect();
    let mut failures = BTreeMap::new();
    for r in records {
        if let Some(f) = r.failure {
            *failures.entry(format!("{f:?}")).or_insert(0) += 1;
        }
    }
    let mut by_task: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for r in records {
        let e = by_task.entry(&r.task).or_default();
        e.0 += 1;
        e.1 += usize::from(r.passed);
    }
    let k = by_task.values().map(|(n, _)| *n).min().unwrap_or(0);
    let pass_at_k = (k > 1).then(|| {
        let each: Vec<f64> = by_task.values().map(|(n, c)| pass_at_k(*n, *c, k)).collect();
        (k, mean(&each))
    });
    Aggregate {
        runs,
        infra,
        passes,
        rate: if runs == 0 { 0.0 } else { passes as f64 / runs as f64 },
        wilson: wilson(passes, runs),
        pass_at_k,
        mean_s: mean(&times),
        median_s: quantile(&times, 0.5),
        p90_s: quantile(&times, 0.9),
        mean_model_calls: mean(&records.iter().map(|r| f64::from(r.metrics.model_calls)).collect::<Vec<_>>()),
        mean_ttft_ms: (!ttft.is_empty()).then(|| mean(&ttft)),
        tokens_per_pass: (passes > 0 && tokens > 0).then(|| tokens as f64 / passes as f64),
        cached_share: (prompt > 0).then(|| cached as f64 / prompt as f64),
        failures,
        times,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub conditions: Conditions,
    pub suite: Aggregate,
    pub tasks: BTreeMap<String, Aggregate>,
}

pub fn summarize(conditions: &Conditions, records: &[RunRecord]) -> Summary {
    let all: Vec<&RunRecord> = records.iter().collect();
    let mut tasks = BTreeMap::new();
    let mut ids: Vec<&str> = records.iter().map(|r| r.task.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        let mine: Vec<&RunRecord> = records.iter().filter(|r| r.task == id).collect();
        tasks.insert(id.to_string(), aggregate(&mine));
    }
    Summary { conditions: conditions.clone(), suite: aggregate(&all), tasks }
}

/// One row of a comparison of B against A.
#[derive(Clone, Debug, PartialEq)]
pub struct Delta {
    pub what: String,
    pub a: Aggregate,
    pub b: Aggregate,
    /// Pass-rate change in percentage points.
    pub rate_pp: f64,
    pub rate_differs: bool,
    /// Mean-time change in percent.
    pub time_pct: f64,
    pub time_differs: bool,
}

fn delta(what: &str, a: &Aggregate, b: &Aggregate) -> Delta {
    Delta {
        what: what.into(),
        a: a.clone(),
        b: b.clone(),
        rate_pp: (b.rate - a.rate) * 100.0,
        rate_differs: rates_differ((a.passes, a.runs), (b.passes, b.runs)),
        time_pct: if a.mean_s > 0.0 { (b.mean_s / a.mean_s - 1.0) * 100.0 } else { 0.0 },
        time_differs: times_differ(&a.times, &b.times),
    }
}

/// The suite and each task both have, B against A.
pub fn compare(a: &Summary, b: &Summary) -> Vec<Delta> {
    let mut rows = vec![delta("suite", &a.suite, &b.suite)];
    for (task, ta) in &a.tasks {
        if let Some(tb) = b.tasks.get(task) {
            rows.push(delta(task, ta, tb));
        }
    }
    rows
}

/// The regressions of `current` against `baseline`, in words; none passes the gate.
pub fn gate(baseline: &Summary, current: &Summary, max_drop_pp: f64, max_slowdown_pct: f64) -> Vec<String> {
    let d = delta("suite", &baseline.suite, &current.suite);
    let mut found = Vec::new();
    if -d.rate_pp > max_drop_pp {
        let noise = if d.rate_differs { "beyond the noise" } else { "within the noise, but over the limit" };
        found.push(format!(
            "pass rate fell {:.1} pp ({:.0}% → {:.0}%), {noise}",
            -d.rate_pp,
            d.a.rate * 100.0,
            d.b.rate * 100.0
        ));
    }
    if d.time_pct > max_slowdown_pct {
        found.push(format!("mean time rose {:.0}% ({:.1} s → {:.1} s)", d.time_pct, d.a.mean_s, d.b.mean_s));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Failure, Metrics};

    fn record(task: &str, passed: bool, wall: f64) -> RunRecord {
        RunRecord {
            suite: "s".into(),
            task: task.into(),
            kind: "fix".into(),
            language: "rust".into(),
            tags: Vec::new(),
            agent: "a".into(),
            run: 1,
            passed,
            reported_done: Some(passed),
            failure: (!passed).then_some(Failure::CheckFails),
            wall_s: wall,
            model_s: wall / 2.0,
            tool_s: wall / 2.0,
            mean_ttft_ms: Some(300.0),
            metrics: Metrics {
                model_calls: 2,
                prompt_tokens: 1000,
                completion_tokens: 100,
                cached_tokens: 800,
                ..Metrics::default()
            },
            files_changed: Vec::new(),
            diff_lines: 0,
            note: String::new(),
            attempts: 1,
            taxonomy: String::new(),
            target_seen: None,
            list_score: None,
        }
    }

    #[test]
    fn runs_the_endpoint_failed_under_are_counted_apart() {
        let mut lost = record("a", false, 1.0);
        lost.failure = Some(Failure::Infra);
        let rs = vec![record("a", true, 10.0), record("a", false, 20.0), lost];
        let s = summarize(&Conditions::default(), &rs);
        assert_eq!((s.suite.runs, s.suite.passes, s.suite.infra), (2, 1, 1));
        assert!((s.suite.rate - 0.5).abs() < 1e-9);
        assert!((s.suite.mean_s - 15.0).abs() < 1e-9, "a lost run's time is no measurement");
        assert!(!s.suite.failures.contains_key("Infra"));
    }

    #[test]
    fn suites_and_tasks_are_summed_up() {
        let rs =
            vec![record("a", true, 10.0), record("a", false, 20.0), record("b", true, 30.0), record("b", true, 40.0)];
        let s = summarize(&Conditions::default(), &rs);
        assert_eq!((s.suite.runs, s.suite.passes), (4, 3));
        assert!((s.suite.mean_s - 25.0).abs() < 1e-9);
        assert_eq!(s.suite.pass_at_k.map(|(k, _)| k), Some(2));
        assert!((s.suite.pass_at_k.unwrap().1 - 1.0).abs() < 1e-9, "each task passed at least once");
        assert_eq!(s.tasks["a"].failures["CheckFails"], 1);
        assert!((s.suite.cached_share.unwrap() - 0.8).abs() < 1e-9);
        assert!((s.suite.tokens_per_pass.unwrap() - 4400.0 / 3.0).abs() < 1e-6);
    }

    #[test]
    fn the_gate_refuses_a_drop_and_a_slowdown() {
        let base: Vec<RunRecord> = (0..20).map(|i| record(&format!("t{i}"), i < 18, 10.0)).collect();
        let worse: Vec<RunRecord> = (0..20).map(|i| record(&format!("t{i}"), i < 8, 15.0)).collect();
        let (a, b) = (summarize(&Conditions::default(), &base), summarize(&Conditions::default(), &worse));
        let found = gate(&a, &b, 5.0, 20.0);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("beyond the noise"));
        assert!(gate(&a, &a, 5.0, 20.0).is_empty());
        let rows = compare(&a, &b);
        assert!(rows[0].rate_differs && (rows[0].rate_pp + 50.0).abs() < 1e-9);
    }
}
