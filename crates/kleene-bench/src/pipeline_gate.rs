//! Fixed P0 acceptance gates. No intersection-only comparison or missing evidence.
use crate::{paired, record::RunRecord};
use std::collections::{BTreeMap, BTreeSet};

/// `runs` is the number of repeats both results declare: every task must hold
/// exactly the runs 1 to `runs` on both sides (two results that lost the same
/// run are not complete because they match).
pub fn evaluate(a: &[RunRecord], b: &[RunRecord], runs: usize, recovery: bool) -> Vec<String> {
    let mut failures = Vec::new();
    let groups = |rows: &[RunRecord]| {
        let mut groups: BTreeMap<(&str, &str), BTreeSet<usize>> = BTreeMap::new();
        for r in rows {
            groups.entry((&r.suite, &r.task)).or_default().insert(r.run);
        }
        groups.into_iter().map(|((s, t), runs)| ((s.to_string(), t.to_string()), runs)).collect::<BTreeMap<_, _>>()
    };
    let (ga, gb) = (groups(a), groups(b));
    let declared: BTreeSet<usize> = (1..=runs).collect();
    if ga.is_empty()
        || ga != gb
        || ga.values().any(|runs| runs.len() < 3)
        || ga.values().map(BTreeSet::len).sum::<usize>() != a.len()
        || gb.values().map(BTreeSet::len).sum::<usize>() != b.len()
    {
        failures.push("matching nonempty tasks with at least three distinct paired runs are required".into());
        return failures;
    }
    if ga.values().any(|held| *held != declared) {
        failures.push(format!("every task needs exactly the {runs} declared runs on both sides"));
        return failures;
    }
    if a.iter().chain(b).any(|r| r.reported_done.is_none()) {
        failures.push("explicit final status is required to measure false done".into());
        return failures;
    }
    let p = paired::paired(a, b, 10000, 1201);
    if p.difference < -0.02 || p.interval.0 < -0.05 {
        failures.push(format!("success difference {:.3}, 95% lower bound {:.3}", p.difference, p.interval.0));
    }
    let false_done = |r: &[RunRecord]| {
        r.iter().filter(|r| r.reported_done == Some(true) && !r.passed).count() as f64 / r.len() as f64
    };
    if false_done(b) > false_done(a) {
        failures.push("false-done rate increased".into());
    }
    match (p.a.tokens_per_success, p.b.tokens_per_success) {
        (Some(a), Some(b)) if b <= a * 1.2 => (),
        _ => failures.push("tokens of all runs per success exceed +20% or have no denominator".into()),
    }
    if p.b.p50_s > p.a.p50_s * 1.25 {
        failures.push("p50 exceeds +25%".into());
    }
    if p.b.p95_s > p.a.p95_s * 1.4 {
        failures.push("p95 exceeds +40%".into());
    }
    if !recovery {
        failures.push("interruption recovery acceptance has not passed".into());
    }
    failures
}

/// Legacy measurements can recover an explicit final status from their saved
/// run logs. Never infer success from a failure taxonomy or missing log entries.
pub fn recover_outcomes(results: &std::path::Path, rows: &mut [RunRecord]) -> usize {
    let Some(label) = results.file_stem() else { return 0 };
    let logs = results.parent().unwrap_or(std::path::Path::new(".")).join("logs").join(label);
    let mut recovered = 0;
    for row in rows.iter_mut().filter(|r| r.reported_done.is_none()) {
        let flow = row
            .agent
            .split_once(':')
            .and_then(|(_, options)| options.split(',').find_map(|o| o.strip_prefix("flow=")))
            .unwrap_or(&row.kind);
        let dir = logs.join(format!("{}-run{}", row.task, row.run));
        let mut statuses = Vec::new();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.path().extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
            for line in text.lines() {
                let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else { continue };
                let event = &value["event"];
                if event["type"] == "run_finished"
                    && event["result"]["flow"] == flow
                    && let Some(status) = event["result"]["status"].as_str()
                {
                    statuses.push(status.to_string());
                }
            }
        }
        if let [status] = statuses.as_slice()
            && ["done", "stuck", "failed", "cancelled", "needs_input"].contains(&status.as_str())
        {
            row.reported_done = Some(status == "done");
            recovered += 1;
        }
    }
    recovered
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rows() -> Vec<RunRecord> {
        (1..=3)
            .map(|run| RunRecord {
                suite: "suite".into(),
                task: "task".into(),
                kind: "fix".into(),
                language: "rust".into(),
                tags: Vec::new(),
                agent: "kleene:flow=fix".into(),
                run,
                passed: true,
                reported_done: Some(true),
                failure: None,
                wall_s: 10.0,
                model_s: 1.0,
                tool_s: 9.0,
                mean_ttft_ms: None,
                metrics: crate::record::Metrics { prompt_tokens: 100, ..crate::record::Metrics::default() },
                files_changed: Vec::new(),
                diff_lines: 0,
                note: String::new(),
                attempts: 1,
                taxonomy: "pass".into(),
                target_seen: None,
                list_score: None,
            })
            .collect()
    }
    #[test]
    fn a_done_without_edits_is_still_a_false_done_when_the_task_failed() {
        let mut baseline = rows();
        baseline[2].passed = false;
        baseline[2].failure = Some(crate::record::Failure::NoEdit);
        baseline[2].taxonomy = "no_edit".into();
        baseline[2].reported_done = Some(false);
        let mut candidate = baseline.clone();
        candidate[2].reported_done = Some(true);
        assert_eq!(evaluate(&baseline, &candidate, 3, true), ["false-done rate increased"]);
    }
    #[test]
    fn acceptance_requires_complete_paired_status_evidence() {
        let baseline = rows();
        assert!(evaluate(&baseline, &baseline, 3, true).is_empty());
        let mut incomplete = baseline.clone();
        incomplete[2].reported_done = None;
        assert!(evaluate(&baseline, &incomplete, 3, true).iter().any(|e| e.contains("final status")));
        let mut duplicate = baseline.clone();
        duplicate[2].run = 1;
        assert!(evaluate(&baseline, &duplicate, 3, true).iter().any(|e| e.contains("distinct paired runs")));
        assert!(evaluate(&baseline, &baseline, 3, false).iter().any(|e| e.contains("interruption")));
    }
    #[test]
    fn legacy_status_is_recovered_only_from_one_matching_final_event() {
        let tmp = tempfile::tempdir().unwrap();
        let result = tmp.path().join("pair.jsonl");
        let mut rows = rows();
        for row in &mut rows {
            row.reported_done = None;
        }
        let dir = tmp.path().join("logs/pair/task-run1");
        std::fs::create_dir_all(&dir).unwrap();
        let event =
            serde_json::json!({"event":{"type":"run_finished","result":{"flow":"fix","status":"done"}}}).to_string();
        std::fs::write(dir.join("run.jsonl"), &event).unwrap();
        assert_eq!(recover_outcomes(&result, &mut rows), 1);
        assert_eq!(rows[0].reported_done, Some(true));
        assert_eq!(rows[1].reported_done, None);
        rows[0].reported_done = None;
        std::fs::write(dir.join("another.jsonl"), &event).unwrap();
        assert_eq!(recover_outcomes(&result, &mut rows), 0);
        assert_eq!(rows[0].reported_done, None);
    }
    #[test]
    fn empty_measurements_are_not_acceptance() {
        assert!(!super::evaluate(&[], &[], 3, true).is_empty());
    }
    #[test]
    fn two_results_that_both_lack_a_declared_run_are_not_acceptance() {
        let three = rows();
        assert!(evaluate(&three, &three, 3, true).is_empty());
        // Both files declare four repeats and hold the same three.
        assert!(evaluate(&three, &three, 4, true).iter().any(|e| e.contains("4 declared runs")));
        // Three runs on both sides, but not the runs 1 to 3.
        let mut shifted = rows();
        shifted[2].run = 4;
        assert!(evaluate(&shifted, &shifted, 3, true).iter().any(|e| e.contains("3 declared runs")));
        // Conditions that declare no repeats (a file without them) are not evidence.
        assert!(!evaluate(&three, &three, 0, true).is_empty());
    }
}
