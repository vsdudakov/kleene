//! What a benchmark comes to: each agent's pass rate, times, tokens and failures, and for two agents the
//! difference task by task, with its 95% interval from resampling tasks (each task's runs kept together).

use crate::record::{Failure, RunRecord};
use std::collections::BTreeMap;

/// The `q` quantile (0..=1) by linear interpolation.
pub fn quantile(values: &[f64], q: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let (lo, hi) = (at.floor() as usize, at.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (at - lo as f64)
}

/// The mean; 0 of no values.
fn mean(values: &[f64]) -> f64 {
    if values.is_empty() { 0.0 } else { values.iter().sum::<f64>() / values.len() as f64 }
}

/// A small deterministic generator (xorshift): a shuffle or a bootstrap is repeated from its recorded seed.
pub struct Rng(u64);

impl Rng {
    /// A generator from a seed; 0 is taken as 1, where xorshift would stay.
    pub fn new(seed: u64) -> Rng {
        Rng(seed.max(1))
    }

    /// The next number, below `n` (xorshift).
    pub fn below(&mut self, n: usize) -> usize {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x % n.max(1) as u64) as usize
    }

    /// Shuffles in place (Fisher-Yates).
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i + 1);
            items.swap(i, j);
        }
    }
}

/// The runs that measured the agent: a run the endpoint failed under every time measured nothing.
fn measured<'a>(records: &'a [RunRecord], agent: &str) -> Vec<&'a RunRecord> {
    records.iter().filter(|r| r.agent == agent && r.failure != Some(Failure::Infra)).collect()
}

/// An agent's row of the report: passed, times, tokens, model calls, and failures by kind.
fn row(agent: &str, runs: &[&RunRecord], lost: usize) -> String {
    let passed = runs.iter().filter(|r| r.passed).count();
    let times: Vec<f64> = runs.iter().map(|r| r.wall_s).collect();
    let tokens: u64 = runs.iter().map(|r| r.metrics.tokens()).sum();
    let calls: Vec<f64> = runs.iter().map(|r| f64::from(r.metrics.model_calls)).collect();
    let mut failures: BTreeMap<&str, usize> = BTreeMap::new();
    for r in runs.iter().filter(|r| !r.passed) {
        *failures.entry(r.taxonomy.as_str()).or_default() += 1;
    }
    let mut failures: Vec<String> = failures.iter().map(|(k, v)| format!("{k} {v}")).collect();
    if lost > 0 {
        failures.push(format!("not measured {lost}"));
    }
    format!(
        "| {agent} | {passed}/{} ({:.0}%) | {:.0} | {:.0} | {:.0} | {} | {:.1} | {} |",
        runs.len(),
        passed as f64 * 100.0 / runs.len().max(1) as f64,
        quantile(&times, 0.5),
        quantile(&times, 0.95),
        mean(&times),
        if passed == 0 { "—".to_string() } else { format!("{:.0}K", tokens as f64 / passed as f64 / 1000.0) },
        mean(&calls),
        if failures.is_empty() { "—".to_string() } else { failures.join(", ") },
    )
}

/// `b`'s pass rate minus `a`'s, averaged over the tasks both ran, and its 95% interval.
pub fn difference(a: &[&RunRecord], b: &[&RunRecord], seed: u64) -> Option<(usize, f64, (f64, f64))> {
    let rate = |runs: &[&RunRecord], task: &str| {
        let of: Vec<_> = runs.iter().filter(|r| r.task == task).collect();
        (!of.is_empty()).then(|| of.iter().filter(|r| r.passed).count() as f64 / of.len() as f64)
    };
    let mut tasks: Vec<&str> = a.iter().map(|r| r.task.as_str()).collect();
    tasks.sort_unstable();
    tasks.dedup();
    let diffs: Vec<f64> = tasks.iter().filter_map(|t| Some(rate(b, t)? - rate(a, t)?)).collect();
    if diffs.is_empty() {
        return None;
    }
    let mut rng = Rng::new(seed);
    let means: Vec<f64> =
        (0..4000).map(|_| mean(&(0..diffs.len()).map(|_| diffs[rng.below(diffs.len())]).collect::<Vec<_>>())).collect();
    Some((diffs.len(), mean(&diffs), (quantile(&means, 0.025), quantile(&means, 0.975))))
}

/// The report of a benchmark, as markdown.
pub fn markdown(records: &[RunRecord], agents: &[String], seed: u64) -> String {
    let mut out = String::from(
        "| agent | passed | p50 s | p95 s | mean s | tokens per pass | model calls per run | failures |\n|---|---|---|---|---|---|---|---|\n",
    );
    for agent in agents {
        let lost = records.iter().filter(|r| r.agent == *agent && r.failure == Some(Failure::Infra)).count();
        out.push_str(&row(agent, &measured(records, agent), lost));
        out.push('\n');
    }
    if let [a, b] = agents
        && let Some((tasks, diff, (lo, hi))) = difference(&measured(records, a), &measured(records, b), seed)
    {
        out.push_str(&format!(
            "\n{b} − {a}, over {tasks} tasks: {:+.1} pp, 95% interval {:+.1} to {:+.1} pp.\n",
            diff * 100.0,
            lo * 100.0,
            hi * 100.0
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Metrics;

    fn record(agent: &str, task: &str, passed: bool, wall: f64, tokens: u64) -> RunRecord {
        RunRecord {
            task: task.into(),
            agent: agent.into(),
            run: 1,
            passed,
            failure: (!passed).then_some(Failure::GradeFails),
            taxonomy: if passed { "pass" } else { "wrong_edit" }.into(),
            wall_s: wall,
            metrics: Metrics { prompt_tokens: tokens, model_calls: 2, ..Metrics::default() },
            files_changed: Vec::new(),
            diff_lines: 0,
            note: String::new(),
            attempts: 1,
        }
    }

    #[test]
    fn two_agents_are_compared_task_by_task_and_unmeasured_runs_are_left_out() {
        let mut records: Vec<RunRecord> = ["t1", "t1", "t2", "t2", "t3", "t3"]
            .iter()
            .enumerate()
            .map(|(i, t)| record("a", t, i < 2, 10.0, 1000))
            .collect();
        records.extend(["t1", "t1", "t2", "t2", "t3", "t3", "only-b"].iter().map(|t| record("b", t, true, 20.0, 1000)));
        let mut lost = record("a", "t1", false, 1.0, 0);
        lost.failure = Some(Failure::Infra);
        records.push(lost);
        let text = markdown(&records, &["a".into(), "b".into()], 7);
        assert!(text.contains("| a | 2/6 (33%) | 10 | 10 | 10 | 3K | 2.0 | wrong_edit 4, not measured 1 |"), "{text}");
        assert!(text.contains("| b | 7/7 (100%)"), "{text}");
        assert!(text.contains("b − a, over 3 tasks: +66.7 pp"), "{text}");
    }

    #[test]
    fn quantiles_interpolate_and_a_shuffle_repeats_from_its_seed() {
        assert!((quantile(&[4.0, 1.0, 3.0, 2.0], 0.5) - 2.5).abs() < 1e-9);
        assert!((quantile(&[4.0, 1.0, 3.0, 2.0], 0.9) - 3.7).abs() < 1e-9);
        let shuffled = |seed| {
            let mut v: Vec<u32> = (0..20).collect();
            Rng::new(seed).shuffle(&mut v);
            v
        };
        assert_eq!(shuffled(3), shuffled(3));
        assert_ne!(shuffled(3), shuffled(4));
    }
}
