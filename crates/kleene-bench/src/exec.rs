//! Running a suite with one agent: fresh copies, warm-ups, a shuffled order,
//! N at once when asked, and a record per run written as it ends.

use crate::record::{Conditions, Failure, RunRecord};
use crate::runners::Runner;
use crate::stats::{Rng, mean};
use crate::suite::{Kind, Suite, Task};
use crate::workspace;
use anyhow::Result;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct Plan<'a> {
    pub suite: &'a Suite,
    pub runner: &'a dyn Runner,
    pub runs: usize,
    pub parallel: usize,
    pub seed: u64,
    /// Where the copies go.
    pub scratch: PathBuf,
    /// Archives unpacked and repositories cloned once.
    pub cache: PathBuf,
    /// Where each run's own log is kept, when the agent writes one.
    pub logs: Option<PathBuf>,
}

/// Runs every task `runs` times; `on_record` sees each record as it is made.
pub fn run(plan: &Plan<'_>, on_record: &(dyn Fn(&RunRecord) + Sync)) -> Vec<RunRecord> {
    let mut order: Vec<(usize, usize)> =
        (0..plan.suite.tasks.len()).flat_map(|t| (1..=plan.runs).map(move |r| (t, r))).collect();
    Rng::new(plan.seed).shuffle(&mut order);
    let queue = Mutex::new(order);
    let records = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..plan.parallel.max(1) {
            scope.spawn(|| {
                loop {
                    let next = queue.lock().ok().and_then(|mut q| q.pop());
                    let Some((t, r)) = next else { break };
                    let record = one(plan, &plan.suite.tasks[t], r);
                    on_record(&record);
                    if let Ok(mut all) = records.lock() {
                        all.push(record);
                    }
                }
            });
        }
    });
    records.into_inner().unwrap_or_default()
}

/// Runs several configurations on the same tasks in one session, their runs
/// shuffled together (so a slow hour or a busy endpoint hits each alike);
/// each configuration's records, in the order of `plans`. `on_record` sees
/// each record as it is made, with the index of the plan it belongs to (two
/// plans may run agents of the same name).
pub fn run_together(
    plans: &[Plan<'_>],
    seed: u64,
    on_record: &(dyn Fn(usize, &RunRecord) + Sync),
) -> Vec<Vec<RunRecord>> {
    let mut order: Vec<(usize, usize, usize)> = Vec::new();
    for (p, plan) in plans.iter().enumerate() {
        for t in 0..plan.suite.tasks.len() {
            order.extend((1..=plan.runs).map(|r| (p, t, r)));
        }
    }
    Rng::new(seed).shuffle(&mut order);
    let queue = Mutex::new(order);
    let records: Vec<Mutex<Vec<RunRecord>>> = plans.iter().map(|_| Mutex::new(Vec::new())).collect();
    let parallel = plans.first().map_or(1, |p| p.parallel.max(1));
    std::thread::scope(|scope| {
        for _ in 0..parallel {
            scope.spawn(|| {
                loop {
                    let next = queue.lock().ok().and_then(|mut q| q.pop());
                    let Some((p, t, r)) = next else { break };
                    let record = one(&plans[p], &plans[p].suite.tasks[t], r);
                    on_record(p, &record);
                    if let Ok(mut all) = records[p].lock() {
                        all.push(record);
                    }
                }
            });
        }
    });
    records.into_iter().map(|m| m.into_inner().unwrap_or_default()).collect()
}

/// How many times a run is started when the endpoint fails under it.
const ATTEMPTS: usize = 3;
/// How long a run waits for the endpoint to answer before it starts.
const READY_WAIT: Duration = Duration::from_mins(15);
const READY_POLL: Duration = Duration::from_secs(5);
/// Wall-clock time lost to a suspended process beyond which a run is not a measurement.
const SLEPT: Duration = Duration::from_secs(5);

fn one(plan: &Plan<'_>, task: &Task, run: usize) -> RunRecord {
    one_with(plan, task, run, READY_WAIT)
}

/// One run of a task, started again from a fresh copy while what failed was
/// the endpoint or the machine (a tunnel dropped, the computer slept) and not
/// the agent: such an attempt measures nothing and is discarded. A run whose
/// every attempt failed so is recorded as `Infra`, apart from the agent's failures.
fn one_with(plan: &Plan<'_>, task: &Task, run: usize, patience: Duration) -> RunRecord {
    let mut record = blank(plan, task, run);
    for attempt in 1..=ATTEMPTS {
        if let Err(why) = wait_ready(plan.runner, patience) {
            record.note = format!("the model endpoint did not come back: {why}").chars().take(300).collect();
            break;
        }
        let (tried, infra) = attempt_one(plan, task, run);
        record = tried;
        record.attempts = attempt;
        let Some(why) = infra else { return record };
        record.note = why.chars().take(300).collect();
        if attempt < ATTEMPTS {
            println!("  {:<14} run {run}: not a result ({}); starting again", task.id, record.note);
        }
    }
    record.passed = false;
    record.failure = Some(Failure::Infra);
    record.taxonomy = crate::paired::taxonomy(record.failure, true, None, 0).to_string();
    record
}

/// Waits until the runner's endpoint answers, at most `patience`.
fn wait_ready(runner: &dyn Runner, patience: Duration) -> Result<(), String> {
    let started = Instant::now();
    let mut told = false;
    loop {
        match runner.ready() {
            Ok(()) => return Ok(()),
            Err(why) if started.elapsed() >= patience => return Err(why),
            Err(why) => {
                if !std::mem::replace(&mut told, true) {
                    println!("  waiting for the model endpoint: {why}");
                }
                std::thread::sleep(READY_POLL.min(patience));
            }
        }
    }
}

fn blank(plan: &Plan<'_>, task: &Task, run: usize) -> RunRecord {
    RunRecord {
        suite: plan.suite.name.clone(),
        task: task.id.clone(),
        kind: format!("{:?}", task.kind).to_lowercase(),
        language: task.language.clone(),
        tags: task.tags.clone(),
        agent: plan.runner.name(),
        run,
        passed: false,
        reported_done: None,
        failure: None,
        wall_s: 0.0,
        model_s: 0.0,
        tool_s: 0.0,
        mean_ttft_ms: None,
        metrics: crate::record::Metrics::default(),
        files_changed: Vec::new(),
        diff_lines: 0,
        note: String::new(),
        attempts: 1,
        taxonomy: String::new(),
        target_seen: None,
        list_score: None,
    }
}

/// One attempt: its record, and why it is not a result when the endpoint or
/// the machine failed under it.
fn attempt_one(plan: &Plan<'_>, task: &Task, run: usize) -> (RunRecord, Option<String>) {
    let mut record = blank(plan, task, run);
    let dir = workspace::run_dir(&plan.scratch, &task.id, &record.agent, run);
    let _ = std::fs::remove_dir_all(&dir);
    if !task.then.is_empty() && !plan.runner.follows_up() {
        record.failure = Some(Failure::Crash);
        record.note = "this agent does not continue a session over further messages".into();
        record.taxonomy = crate::paired::taxonomy(record.failure, true, None, 0).to_string();
        return (record, None);
    }
    if let Err(e) = workspace::prepare(task, &dir, &plan.cache) {
        record.failure = Some(Failure::Crash);
        record.note = format!("setup failed: {e:#}");
        record.taxonomy = crate::paired::taxonomy(record.failure, true, None, 0).to_string();
        return (record, None);
    }
    workspace::warm_up(task, &dir);
    let before = workspace::fingerprint(task, &dir);
    let started = Instant::now();
    let clock = std::time::SystemTime::now();
    workspace::hide_start(&dir);
    let outcome = plan.runner.run(task, &dir, Duration::from_secs(task.timeout_secs));
    record.wall_s = started.elapsed().as_secs_f64();
    workspace::restore_start(&dir);
    // The monotonic clock stands still while the computer sleeps; the wall
    // clock does not. A run the machine slept through timed nothing and
    // usually lost its connection too.
    let slept = clock.elapsed().unwrap_or_default().saturating_sub(started.elapsed());
    let infra = outcome.infra.clone().or_else(|| {
        (slept > SLEPT).then(|| format!("the computer was suspended for {}s during the run", slept.as_secs()))
    });
    let (files, lines) = workspace::changes(&dir);
    record.failure = if infra.is_some() {
        Some(Failure::Infra)
    } else if let Some(crash) = &outcome.crash {
        record.note = crash.chars().take(300).collect();
        Some(Failure::Crash)
    } else if outcome.timed_out {
        Some(Failure::Timeout)
    } else {
        workspace::judge(task, &dir, &outcome.answer, &files, &before).or(outcome.gave_up.then_some(Failure::Refused))
    };
    record.passed = record.failure.is_none();
    record.reported_done = outcome.reported_done;
    record.model_s = outcome.metrics.model_ms as f64 / 1000.0;
    record.tool_s = (record.wall_s - record.model_s).max(0.0);
    let ttft: Vec<f64> = outcome.metrics.ttft_ms.iter().map(|t| *t as f64).collect();
    record.mean_ttft_ms = (!ttft.is_empty()).then(|| mean(&ttft));
    record.metrics = outcome.metrics;
    record.files_changed = files;
    record.diff_lines = lines;
    let (seen, invalid) = trace(&dir, &targets(&workspace::hidden(&dir).join("solution")));
    record.target_seen = seen;
    record.list_score = task.pass.list.as_deref().and_then(|l| workspace::list_score(l, &dir, &outcome.answer));
    record.taxonomy = crate::paired::taxonomy(record.failure, outcome.gave_up, seen, invalid).to_string();
    if let Some(logs) = &plan.logs {
        keep_logs(&dir, &logs.join(format!("{}-run{run}", task.id)), record.passed);
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(workspace::hidden(&dir));
    (record, infra)
}

/// The files a reference solution changes, relative to it.
fn targets(solution: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else if let Ok(rel) = path.strip_prefix(root) {
                out.push(rel.to_string_lossy().to_string());
            }
        }
    }
    let mut out = Vec::new();
    walk(solution, solution, &mut out);
    out
}

/// From the agent's run logs: whether any target file entered its context
/// (`None` without logs or targets), and how many tool calls were invalid
/// (a tool not offered, a path outside, an `old` that does not occur).
fn trace(dir: &Path, targets: &[String]) -> (Option<bool>, usize) {
    let logs: String = std::fs::read_dir(dir.join(".kleene").join("runs"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .collect();
    if logs.is_empty() {
        return (None, 0);
    }
    let invalid = logs
        .lines()
        .filter(|l| {
            l.contains("\"ok\":false")
                && ["No tool", "not a path inside", "occurs 0 times", "Give "].iter().any(|m| l.contains(m))
        })
        .count();
    let seen = (!targets.is_empty()).then(|| targets.iter().any(|t| logs.contains(t.as_str())));
    (seen, invalid)
}

/// Copies the agent's run logs (`.kleene/runs/*.jsonl`) and, when the hidden
/// grading passed, the trajectories of its checked runs
/// (`.kleene/trajectories/*.json`) out of a copy before it is removed.
fn keep_logs(dir: &Path, to: &Path, graded_pass: bool) {
    // A trajectory is kept only when the hidden grading passed too.
    let kinds: &[(&str, &str)] =
        if graded_pass { &[("runs", "jsonl"), ("trajectories", "json")] } else { &[("runs", "jsonl")] };
    for &(from, extension) in kinds {
        let Ok(entries) = std::fs::read_dir(dir.join(".kleene").join(from)) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == extension) && std::fs::create_dir_all(to).is_ok() {
                let _ = std::fs::copy(&path, to.join(entry.file_name()));
            }
        }
    }
}

/// Checks every task the way it will be graded: it must fail as given and
/// pass with its reference solution (a review must have a change to review).
/// Returns the problems, one per task that is not right.
pub fn validate(suite: &Suite, scratch: &Path, cache: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    for task in &suite.tasks {
        let dir = workspace::run_dir(scratch, &task.id, "validate", 0);
        let _ = std::fs::remove_dir_all(&dir);
        let verdict = check_task(task, &dir, cache);
        println!("  {:<22} {}", task.id, verdict.as_ref().map_or_else(|e| format!("INVALID: {e}"), |()| "ok".into()));
        if let Err(e) = verdict {
            problems.push(format!("{}: {e}", task.id));
        }
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(workspace::hidden(&dir));
    }
    problems
}

fn check_task(task: &Task, dir: &Path, cache: &Path) -> Result<(), String> {
    let quiet = kleene_core::Interrupt::default();
    workspace::prepare(task, dir, cache).map_err(|e| format!("setup: {e:#}"))?;
    if matches!(task.kind, Kind::Review | Kind::SelfReview) {
        if let Some(place) = task.pass.review.as_deref().filter(|p| *p != "none") {
            let (path, line) = place.rsplit_once(':').ok_or("review oracle needs path:line")?;
            let source = std::fs::read_to_string(dir.join(path)).map_err(|e| e.to_string())?;
            if line.parse::<usize>().map_or(true, |n| n == 0 || n > source.lines().count()) {
                return Err("review oracle points outside source".into());
            }
        }
        return Ok(());
    }
    // (A request answered in words is graded by its answer. With a reference answer beside it
    // (`{hidden}/answer.ref`), that grading is checked as a fix's is: the reference passes it, an answer
    // that says nothing does not, and every `answer_contains` is in the reference. Without one, only the
    // answer is judged, as a chat's is.)
    let reference = workspace::hidden(dir).join("answer.ref");
    if reference.is_file() {
        let said = std::fs::read_to_string(&reference).map_err(|e| e.to_string())?;
        if let Some(missing) = task.pass.answer_contains.iter().find(|e| !said.contains(e.as_str())) {
            return Err(format!("the reference answer lacks `{missing}`"));
        }
        if task.pass.grade.is_some() {
            if workspace::grade_with(task, dir, Some("")) {
                return Err("an empty answer passes its grading".into());
            }
            if !workspace::grade_with(task, dir, Some(&said)) {
                return Err("the reference answer fails its grading".into());
            }
        }
        return Ok(());
    }
    if !task.pass.answer_contains.is_empty()
        && matches!(task.kind, Kind::Chat | Kind::Spike | Kind::Service | Kind::Auto)
    {
        return Ok(());
    }
    if let Some(list) = &task.pass.list {
        // A list task: every expected place is a line of the copy.
        let path = list.replace("{hidden}", &workspace::hidden(dir).to_string_lossy());
        let expected = std::fs::read_to_string(&path).map_err(|e| format!("no expected list: {e}"))?;
        for place in expected.lines().filter(|l| !l.trim().is_empty()) {
            let (file, line) = place.rsplit_once(':').ok_or(format!("not path:line: {place}"))?;
            let lines = std::fs::read_to_string(dir.join(file)).map_err(|_| format!("no file {file}"))?.lines().count();
            if line.parse::<usize>().map_or(true, |n| n == 0 || n > lines) {
                return Err(format!("no line {place}"));
            }
        }
        // An empty list is a valid clean audit, used to measure false positives.
        return Ok(());
    }
    let before = workspace::fingerprint(task, dir);
    if !workspace::guarantee_holds(task, dir) {
        return Err("its guarantee is broken before any run".into());
    }
    if workspace::grade(task, dir) {
        return Err("passes its grading before any fix".into());
    }
    let solution = workspace::hidden(dir).join("solution");
    let copy = format!("cp -R '{}/.' '{}'", solution.display(), dir.display());
    kleene_core::process::run(kleene_core::process::shell(&copy, dir), Duration::from_secs(60), &quiet)
        .map_err(|e| e.to_string())?;
    // Work done by commands has its reference as commands too.
    let commands = workspace::hidden(dir).join("solution.sh");
    if commands.is_file() {
        let run = format!("sh '{}'", commands.display());
        kleene_core::process::run(kleene_core::process::shell(&run, dir), Duration::from_secs(60), &quiet)
            .map_err(|e| e.to_string())?;
    }
    if !workspace::grade(task, dir) {
        return Err("fails its grading with the reference solution".into());
    }
    if !workspace::guarantee_holds(task, dir) {
        return Err("the reference solution breaks its guarantee".into());
    }
    if task.category() != "tests" && workspace::fingerprint(task, dir) != before {
        return Err("the reference solution changes protected files".into());
    }
    Ok(())
}

/// Writes a run's records as JSON lines, with its conditions as the first line.
pub fn write_records(path: &Path, conditions: &Conditions, records: &[RunRecord]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::File::create(path)?;
    writeln!(file, "{}", serde_json::json!({"conditions": conditions}))?;
    for r in records {
        writeln!(file, "{}", serde_json::to_string(r)?)?;
    }
    Ok(())
}

/// Durable per-run progress. Only the final .jsonl file denotes a completed suite.
pub struct Checkpoint(Mutex<std::fs::File>);
impl Checkpoint {
    pub fn new(path: &Path, conditions: &Conditions) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
        writeln!(file, "{}", serde_json::json!({"conditions": conditions}))?;
        file.sync_data()?;
        Ok(Self(Mutex::new(file)))
    }
    pub fn append(&self, record: &RunRecord) -> Result<()> {
        let mut file = self.0.lock().map_err(|e| anyhow::anyhow!("checkpoint lock: {e}"))?;
        writeln!(file, "{}", serde_json::to_string(record)?)?;
        file.sync_data()?;
        Ok(())
    }
}

/// The staging directory of the run `path` is a results file of, when it is
/// still there: the run was interrupted while its final files were being put
/// in place, so the set (a pair's other side, the summaries) may be incomplete.
fn unpublished(path: &Path) -> Option<std::path::PathBuf> {
    let name = path.file_name()?.to_str()?;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path()).find(|entry| {
        let id = entry.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix('.')?.strip_suffix(".staging"));
        id.and_then(|id| name.strip_prefix(id)).is_some_and(|rest| [".jsonl", "-a.jsonl", "-b.jsonl"].contains(&rest))
    })
}

/// A results file: its conditions and records. A file of a run whose final
/// files were not all published is refused.
pub fn read_records(path: &Path) -> Result<(Conditions, Vec<RunRecord>)> {
    if let Some(staging) = unpublished(path) {
        anyhow::bail!(
            "{} is of a run whose files were not all published ({} is still there): its runs are in the .partial files",
            path.display(),
            staging.display()
        );
    }
    let text = std::fs::read_to_string(path)?;
    let mut lines = text.lines();
    let head: serde_json::Value = serde_json::from_str(lines.next().unwrap_or("{}"))?;
    let conditions = serde_json::from_value(head["conditions"].clone()).unwrap_or_default();
    let records = lines.filter_map(|l| serde_json::from_str(l).ok()).collect();
    Ok((conditions, records))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runners::AgentRun;
    use crate::suite::{Pass, Source};

    /// A fake agent: writes `fixed` into a.txt, or does nothing.
    struct Fake {
        fixes: bool,
    }

    impl Runner for Fake {
        fn name(&self) -> String {
            "fake".into()
        }
        fn available(&self) -> Result<(), String> {
            Ok(())
        }
        fn run(&self, _: &Task, dir: &Path, _: Duration) -> AgentRun {
            if self.fixes {
                std::fs::write(dir.join("a.txt"), "fixed\n").unwrap();
            }
            AgentRun { answer: "done".into(), ..AgentRun::default() }
        }
    }

    fn suite(archive: &Path) -> Suite {
        let task = |id: &str| Task {
            id: id.into(),
            kind: Kind::Fix,
            language: "sh".into(),
            tags: Vec::new(),
            source: Source::Archive { archive: archive.to_path_buf(), folder: "proj".into() },
            setup: None,
            text: "fix".into(),
            then: Vec::new(),
            check: Some("grep -q fixed a.txt".into()),
            protect: Vec::new(),
            pass: Pass {
                answer_contains: Vec::new(),
                check: true,
                files: vec!["a.txt".into()],
                review: None,
                command: None,
                guarantee: None,
                grade: None,
                edits: true,
                list: None,
            },
            dirty: false,
            timeout_secs: 30,
        };
        Suite { name: "s".into(), dir: PathBuf::new(), tasks: vec![task("one"), task("two")] }
    }

    #[test]
    fn a_suite_runs_with_a_fake_agent_and_its_records_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src/proj");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.txt"), "broken\n").unwrap();
        let tgz = tmp.path().join("b.tgz");
        kleene_core::process::run(
            kleene_core::process::shell(
                &format!("tar czf '{}' -C '{}' proj", tgz.display(), tmp.path().join("src").display()),
                tmp.path(),
            ),
            Duration::from_secs(30),
            &kleene_core::Interrupt::default(),
        )
        .unwrap();
        let s = suite(&tgz);
        for (fixes, passed) in [(true, 4), (false, 0)] {
            let runner = Fake { fixes };
            let plan = Plan {
                suite: &s,
                runner: &runner,
                runs: 2,
                parallel: 2,
                seed: 1,
                scratch: tmp.path().join("runs"),
                logs: None,
                cache: tmp.path().join("cache"),
            };
            let records = run(&plan, &|_| {});
            assert_eq!(records.len(), 4);
            assert_eq!(
                records.iter().filter(|r| r.passed).count(),
                passed,
                "{:?}",
                records.iter().map(|r| (r.failure, r.note.clone())).collect::<Vec<_>>()
            );
            if !fixes {
                assert!(records.iter().all(|r| r.failure == Some(Failure::NoEdit)));
            }
        }
        let path = tmp.path().join("results/r.jsonl");
        let runner = Fake { fixes: true };
        let plan = Plan {
            suite: &s,
            runner: &runner,
            runs: 1,
            parallel: 1,
            seed: 1,
            scratch: tmp.path().join("runs"),
            logs: None,
            cache: tmp.path().join("cache"),
        };
        let records = run(&plan, &|_| {});
        let conditions = Conditions { suite: "s".into(), label: "l".into(), ..Conditions::default() };
        let partial = path.with_extension("partial");
        let checkpoint = Checkpoint::new(&partial, &conditions).unwrap();
        for (i, record) in records.iter().enumerate() {
            checkpoint.append(record).unwrap();
            assert_eq!(read_records(&partial).unwrap().1.len(), i + 1);
        }
        write_records(&path, &conditions, &records).unwrap();
        let (back, again) = read_records(&path).unwrap();
        assert_eq!(back.label, "l");
        assert_eq!(again, records);
    }

    #[test]
    fn two_plans_with_agents_of_the_same_name_have_each_record_handed_over_with_its_own_plan() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = generated(tmp.path());
        s.tasks.push(Task { id: "two".into(), ..s.tasks[0].clone() });
        // The baseline does nothing and the candidate fixes; both are called "fake".
        let runners = [Fake { fixes: false }, Fake { fixes: true }];
        let plans: Vec<Plan<'_>> = runners
            .iter()
            .zip(["a", "b"])
            .map(|(runner, side)| Plan {
                suite: &s,
                runner,
                runs: 2,
                parallel: 2,
                seed: 1,
                scratch: tmp.path().join("runs").join(side),
                cache: tmp.path().join("cache"),
                logs: None,
            })
            .collect();
        let seen = Mutex::new(Vec::new());
        let records = run_together(&plans, 1, &|plan, r| seen.lock().unwrap().push((plan, r.clone())));
        let seen = seen.into_inner().unwrap();
        assert_eq!(seen.len(), 8);
        for (plan, passed) in [(0, false), (1, true)] {
            let mine: Vec<&RunRecord> = seen.iter().filter(|(p, _)| *p == plan).map(|(_, r)| r).collect();
            assert_eq!(mine.len(), 4);
            assert!(mine.iter().all(|r| r.agent == "fake" && r.passed == passed), "{mine:?}");
            assert_eq!(records[plan].len(), 4);
            assert!(records[plan].iter().all(|r| r.passed == passed));
        }
    }

    /// An agent whose endpoint fails under its first `failing` runs.
    struct Flaky {
        failing: usize,
        runs: std::sync::atomic::AtomicUsize,
        up: bool,
        follows_up: bool,
    }
    impl Runner for Flaky {
        fn name(&self) -> String {
            "flaky".into()
        }
        fn available(&self) -> Result<(), String> {
            Ok(())
        }
        fn ready(&self) -> Result<(), String> {
            if self.up { Ok(()) } else { Err("connection refused".into()) }
        }
        fn follows_up(&self) -> bool {
            self.follows_up
        }
        fn run(&self, task: &Task, dir: &Path, _: Duration) -> AgentRun {
            let n = self.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n < self.failing {
                // What it wrote before the connection went must not reach the next attempt.
                std::fs::write(dir.join("half.txt"), "partial\n").unwrap();
                return AgentRun {
                    gave_up: true,
                    infra: Some("Cannot reach model server: EOF".into()),
                    ..AgentRun::default()
                };
            }
            assert!(!dir.join("half.txt").exists(), "an attempt starts from a fresh copy");
            std::fs::write(dir.join("a.txt"), "fixed\n").unwrap();
            AgentRun { answer: format!("done after {}", task.then.len()), ..AgentRun::default() }
        }
    }

    fn generated(tmp: &Path) -> Suite {
        let mut s = suite(Path::new("unused"));
        s.tasks.truncate(1);
        s.tasks[0].source = Source::Generate { command: "mkdir -p {dir} && echo broken > {dir}/a.txt".into() };
        let _ = tmp;
        s
    }

    #[test]
    fn a_run_the_endpoint_failed_under_is_started_again_and_never_graded() {
        let tmp = tempfile::tempdir().unwrap();
        let s = generated(tmp.path());
        let flaky = |failing, up| Flaky { failing, runs: 0.into(), up, follows_up: false };
        let plan = |runner| Plan {
            suite: &s,
            runner,
            runs: 1,
            parallel: 1,
            seed: 1,
            scratch: tmp.path().join("runs"),
            cache: tmp.path().join("cache"),
            logs: None,
        };
        // The connection drops twice; the third attempt is the result.
        let runner = flaky(2, true);
        let record = one_with(&plan(&runner), &s.tasks[0], 1, Duration::ZERO);
        assert!(record.passed, "{record:?}");
        assert_eq!((record.attempts, record.failure), (3, None));
        // It never holds: an infrastructure record, not a missing edit.
        let runner = flaky(usize::MAX, true);
        let record = one_with(&plan(&runner), &s.tasks[0], 1, Duration::ZERO);
        assert_eq!(
            (record.attempts, record.failure, record.taxonomy.as_str()),
            (3, Some(Failure::Infra), "infra_error")
        );
        assert!(record.note.contains("Cannot reach model server"));
        // The endpoint is down before the run: nothing is started.
        let runner = flaky(0, false);
        let record = one_with(&plan(&runner), &s.tasks[0], 1, Duration::ZERO);
        assert_eq!(record.failure, Some(Failure::Infra));
        assert_eq!(runner.runs.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(record.note.contains("did not come back"));
    }

    #[test]
    fn further_messages_need_an_agent_that_continues_its_session() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = generated(tmp.path());
        s.tasks[0].then = vec!["and now the other one".into()];
        for (follows_up, passed) in [(false, false), (true, true)] {
            let runner = Flaky { failing: 0, runs: 0.into(), up: true, follows_up };
            let plan = Plan {
                suite: &s,
                runner: &runner,
                runs: 1,
                parallel: 1,
                seed: 1,
                scratch: tmp.path().join("runs"),
                cache: tmp.path().join("cache"),
                logs: None,
            };
            let record = one_with(&plan, &s.tasks[0], 1, Duration::ZERO);
            assert_eq!(record.passed, passed, "{record:?}");
            assert_eq!(record.failure, (!passed).then_some(Failure::Crash));
        }
    }

    #[test]
    fn an_unfinished_review_cannot_pass_with_a_clean_answer() {
        struct Reviewer(bool);
        impl Runner for Reviewer {
            fn name(&self) -> String {
                "reviewer".into()
            }
            fn available(&self) -> Result<(), String> {
                Ok(())
            }
            fn run(&self, _: &Task, _: &Path, _: Duration) -> AgentRun {
                AgentRun {
                    answer: "No findings.".into(),
                    gave_up: !self.0,
                    reported_done: Some(self.0),
                    ..AgentRun::default()
                }
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let mut s = suite(Path::new("unused"));
        s.tasks.truncate(1);
        let task = &mut s.tasks[0];
        task.kind = Kind::Review;
        task.check = None;
        task.source = Source::Generate { command: "mkdir -p {dir} && echo base > {dir}/a.txt".into() };
        task.pass.check = false;
        task.pass.edits = false;
        task.pass.review = Some("none".into());
        for done in [false, true] {
            let runner = Reviewer(done);
            let plan = Plan {
                suite: &s,
                runner: &runner,
                runs: 1,
                parallel: 1,
                seed: 1,
                scratch: tmp.path().join("runs"),
                cache: tmp.path().join("cache"),
                logs: None,
            };
            let records = run(&plan, &|_| {});
            assert_eq!(records[0].passed, done, "{:?}", records[0]);
            assert_eq!(records[0].failure, (!done).then_some(Failure::Refused));
        }
    }
}
