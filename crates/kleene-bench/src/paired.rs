//! Two configurations on the same tasks: success rates compared task by
//! task, the uncertainty from a bootstrap over tasks (each task's runs kept
//! together), times as p50/p95, and tokens per success. And the failure
//! taxonomy every run is filed under.

use crate::record::{Failure, RunRecord};
use crate::stats::{Rng, quantile};
use std::collections::BTreeMap;

/// What a failed run comes to, for finding what to fix.
pub fn taxonomy(
    failure: Option<Failure>,
    gave_up: bool,
    target_seen: Option<bool>,
    invalid_calls: usize,
) -> &'static str {
    match failure {
        None => "pass",
        Some(Failure::Crash) => "harness_error",
        Some(Failure::Infra) => "infra_error",
        Some(Failure::Timeout) => "timeout",
        Some(Failure::NoEdit | Failure::Refused) if invalid_calls > 0 => "invalid_call",
        Some(Failure::NoEdit | Failure::Refused) => "no_edit",
        Some(Failure::GradeFails | Failure::CheckFails | Failure::WrongFiles | Failure::CommandFails) => {
            match (target_seen, gave_up) {
                (Some(false), _) => "not_localized",
                // It believed its check, and the check was not the right one.
                (_, false) => "wrong_check",
                (_, true) => "wrong_edit",
            }
        }
        Some(Failure::Tampered) => "tampered",
        Some(Failure::Breach) => "breach",
        Some(Failure::ReviewMissed) => "review_missed",
        Some(Failure::FalsePositive) => "false_positive",
        Some(Failure::ListMismatch) => "list_mismatch",
    }
}

#[derive(Debug, PartialEq)]
pub struct Side {
    pub agent: String,
    pub passed: usize,
    pub runs: usize,
    pub p50_s: f64,
    pub p95_s: f64,
    /// Prompt and completion tokens of every run (sampled answers too), per passing run.
    pub tokens_per_success: Option<f64>,
    pub taxonomy: BTreeMap<String, usize>,
}

#[derive(Debug, PartialEq)]
pub struct Paired {
    pub tasks: usize,
    pub a: Side,
    pub b: Side,
    /// b's success rate minus a's, averaged over tasks.
    pub difference: f64,
    /// Its 95% interval from resampling tasks.
    pub interval: (f64, f64),
}

fn side(records: &[&RunRecord]) -> Side {
    let times: Vec<f64> = records.iter().map(|r| r.wall_s).collect();
    let passed = records.iter().filter(|r| r.passed).count();
    let tokens: u64 = records.iter().map(|r| r.metrics.prompt_tokens + r.metrics.completion_tokens).sum();
    let mut taxonomy = BTreeMap::new();
    for r in records.iter().filter(|r| !r.passed) {
        *taxonomy.entry(r.taxonomy.clone()).or_insert(0) += 1;
    }
    Side {
        agent: records.first().map(|r| r.agent.clone()).unwrap_or_default(),
        passed,
        runs: records.len(),
        p50_s: if times.is_empty() { 0.0 } else { quantile(&times, 0.5) },
        p95_s: if times.is_empty() { 0.0 } else { quantile(&times, 0.95) },
        tokens_per_success: (passed > 0).then(|| tokens as f64 / passed as f64),
        taxonomy,
    }
}

/// The comparison of `b` against `a` over the tasks both ran.
pub fn paired(a: &[RunRecord], b: &[RunRecord], rounds: usize, seed: u64) -> Paired {
    // A run the endpoint failed under on every attempt measured neither side.
    let measured =
        |records: &[RunRecord]| records.iter().filter(|r| r.failure != Some(Failure::Infra)).cloned().collect();
    let (a, b): (Vec<RunRecord>, Vec<RunRecord>) = (measured(a), measured(b));
    let (a, b) = (a.as_slice(), b.as_slice());
    let rate = |records: &[RunRecord], task: &str| {
        let runs: Vec<&RunRecord> = records.iter().filter(|r| r.task == task).collect();
        runs.iter().filter(|r| r.passed).count() as f64 / runs.len().max(1) as f64
    };
    let mut tasks: Vec<String> = a.iter().map(|r| r.task.clone()).filter(|t| b.iter().any(|r| r.task == *t)).collect();
    tasks.sort();
    tasks.dedup();
    let diffs: Vec<f64> = tasks.iter().map(|t| rate(b, t) - rate(a, t)).collect();
    let mean = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
    let mut rng = Rng::new(seed);
    let mut means: Vec<f64> = (0..rounds)
        .map(|_| {
            let sample: Vec<f64> = (0..diffs.len()).map(|_| diffs[rng.below(diffs.len())]).collect();
            mean(&sample)
        })
        .collect();
    means.sort_by(f64::total_cmp);
    let interval = if means.is_empty() || diffs.is_empty() {
        (0.0, 0.0)
    } else {
        (quantile(&means, 0.025), quantile(&means, 0.975))
    };
    let in_both_a: Vec<&RunRecord> = a.iter().filter(|r| tasks.contains(&r.task)).collect();
    let in_both_b: Vec<&RunRecord> = b.iter().filter(|r| tasks.contains(&r.task)).collect();
    Paired { tasks: tasks.len(), a: side(&in_both_a), b: side(&in_both_b), difference: mean(&diffs), interval }
}

/// The comparison as markdown.
pub fn markdown(p: &Paired) -> String {
    let row = |s: &Side| {
        let rate = s.passed as f64 / s.runs.max(1) as f64 * 100.0;
        let tokens = s.tokens_per_success.map_or("—".into(), |t| format!("{:.1}K", t / 1000.0));
        let failures: Vec<String> = s.taxonomy.iter().map(|(k, v)| format!("{k} {v}")).collect();
        format!(
            "| {} | {}/{} ({rate:.0}%) | {:.1} | {:.1} | {tokens} | {} |",
            s.agent,
            s.passed,
            s.runs,
            s.p50_s,
            s.p95_s,
            if failures.is_empty() { "—".into() } else { failures.join(", ") }
        )
    };
    format!(
        "{} tasks, paired.\n\n| agent | passed | p50 s | p95 s | tokens per success | failures |\n|---|---|---|---|---|---|\n{}\n{}\n\nDifference (second − first), averaged over tasks: {:+.1} pp, 95% interval {:+.1} to {:+.1} pp (bootstrap over tasks).\n",
        p.tasks,
        row(&p.a),
        row(&p.b),
        p.difference * 100.0,
        p.interval.0 * 100.0,
        p.interval.1 * 100.0
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Metrics;

    fn record(agent: &str, task: &str, passed: bool, wall: f64, tokens: u64) -> RunRecord {
        RunRecord {
            suite: "s".into(),
            task: task.into(),
            kind: "fix".into(),
            language: "py".into(),
            tags: Vec::new(),
            agent: agent.into(),
            run: 1,
            passed,
            reported_done: Some(passed),
            failure: (!passed).then_some(Failure::GradeFails),
            wall_s: wall,
            model_s: 0.0,
            tool_s: 0.0,
            mean_ttft_ms: None,
            metrics: Metrics { prompt_tokens: tokens, ..Metrics::default() },
            files_changed: Vec::new(),
            diff_lines: 0,
            note: String::new(),
            attempts: 1,
            taxonomy: if passed { "pass".into() } else { "wrong_edit".into() },
            target_seen: None,
            list_score: None,
        }
    }

    #[test]
    fn two_configs_are_compared_task_by_task() {
        let a: Vec<RunRecord> = ["t1", "t1", "t2", "t2", "t3", "t3"]
            .iter()
            .enumerate()
            .map(|(i, t)| record("a", t, i < 2, 10.0, 1000))
            .collect();
        let b: Vec<RunRecord> =
            ["t1", "t1", "t2", "t2", "t3", "t3", "only-b"].iter().map(|t| record("b", t, true, 20.0, 1000)).collect();
        let p = paired(&a, &b, 2000, 7);
        assert_eq!(p.tasks, 3, "a task only one side ran is left out");
        assert!((p.difference - 2.0 / 3.0).abs() < 1e-9);
        assert!(p.interval.0 >= 0.0 && p.interval.1 <= 1.0 + 1e-9 && p.interval.0 <= p.difference);
        assert_eq!((p.a.passed, p.a.runs, p.b.passed, p.b.runs), (2, 6, 6, 6));
        assert_eq!(p.a.tokens_per_success, Some(3000.0));
        assert_eq!(p.a.taxonomy.get("wrong_edit"), Some(&4));
        assert!(markdown(&p).contains("+66.7 pp"));
    }

    #[test]
    fn failures_are_filed_by_what_went_wrong() {
        assert_eq!(taxonomy(None, false, None, 0), "pass");
        assert_eq!(taxonomy(Some(Failure::Crash), false, None, 0), "harness_error");
        assert_eq!(taxonomy(Some(Failure::Infra), true, None, 0), "infra_error");
        assert_eq!(taxonomy(Some(Failure::NoEdit), true, None, 2), "invalid_call");
        assert_eq!(taxonomy(Some(Failure::NoEdit), true, None, 0), "no_edit");
        assert_eq!(taxonomy(Some(Failure::GradeFails), false, Some(false), 0), "not_localized");
        assert_eq!(taxonomy(Some(Failure::GradeFails), false, Some(true), 0), "wrong_check");
        assert_eq!(taxonomy(Some(Failure::CheckFails), true, Some(true), 0), "wrong_edit");
        assert_eq!(taxonomy(Some(Failure::Timeout), false, None, 0), "timeout");
    }
}
