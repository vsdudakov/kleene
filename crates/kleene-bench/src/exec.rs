//! Running a suite: every agent on every task `runs` times, in one shuffled queue (a slow hour or a busy endpoint
//! hits each agent alike), `parallel` at once, each run in a fresh copy and judged from it. A run the endpoint or
//! the machine failed under is started again from a fresh copy; one that never held is recorded as not measured.

use crate::record::{Conditions, Failure, Metrics, RunRecord};
use crate::report::Rng;
use crate::runners::Runner;
use crate::suite::{Kind, Suite, Task};
use crate::workspace;
use anyhow::{Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

pub struct Bench<'a> {
    pub suite: &'a Suite,
    pub agents: &'a [Box<dyn Runner>],
    pub runs: usize,
    pub parallel: usize,
    pub seed: u64,
    /// Where the copies go.
    pub scratch: PathBuf,
    /// Archives unpacked and repositories cloned once.
    pub cache: PathBuf,
    /// Where each run's own log is kept.
    pub logs: Option<PathBuf>,
}

/// Every job of `jobs` on `parallel` threads, last first; `work` makes each one's result.
fn on_threads<J: Send, R: Send>(jobs: Vec<J>, parallel: usize, work: &(dyn Fn(J) -> R + Sync)) -> Vec<R> {
    let queue = Mutex::new(jobs);
    let done = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..parallel.max(1) {
            scope.spawn(|| {
                while let Some(job) = queue.lock().ok().and_then(|mut q| q.pop()) {
                    let result = work(job);
                    if let Ok(mut done) = done.lock() {
                        done.push(result);
                    }
                }
            });
        }
    });
    done.into_inner().unwrap_or_default()
}

/// Runs the benchmark; `on_record` sees each record as it is made.
pub fn run(bench: &Bench<'_>, on_record: &(dyn Fn(&RunRecord) + Sync)) -> Vec<RunRecord> {
    let mut jobs = Vec::new();
    for agent in 0..bench.agents.len() {
        for task in 0..bench.suite.tasks.len() {
            jobs.extend((1..=bench.runs).map(|run| (agent, task, run)));
        }
    }
    Rng::new(bench.seed).shuffle(&mut jobs);
    on_threads(jobs, bench.parallel, &|(agent, task, run)| {
        let record = one(bench, bench.agents[agent].as_ref(), &bench.suite.tasks[task], run, READY_WAIT);
        on_record(&record);
        record
    })
}

/// How many times a run is started when the endpoint fails under it.
const ATTEMPTS: usize = 3;
/// How long a run waits for the endpoint to answer before it starts.
const READY_WAIT: Duration = Duration::from_mins(15);
/// Wall-clock time lost to a suspended machine beyond which a run is not a measurement.
const SLEPT: Duration = Duration::from_secs(5);

/// One run of a task, started again when the endpoint failed under it: [`ATTEMPTS`] times at most.
fn one(bench: &Bench<'_>, agent: &dyn Runner, task: &Task, run: usize, patience: Duration) -> RunRecord {
    let mut record = blank(agent, task, run);
    for attempt in 1..=ATTEMPTS {
        if let Err(why) = wait_ready(agent, patience) {
            record.note = format!("the model endpoint did not come back: {why}");
            break;
        }
        let (tried, infra) = attempt_one(bench, agent, task, run);
        record = RunRecord { attempts: attempt, ..tried };
        let Some(why) = infra else { return record };
        record.note = why;
        if attempt < ATTEMPTS {
            println!("  {} run {run}: not measured ({}); starting again", task.id, record.note);
        }
    }
    record.note = record.note.chars().take(300).collect();
    RunRecord { passed: false, failure: Some(Failure::Infra), taxonomy: "infra_error".into(), ..record }
}

/// Waits until the agent's model endpoint answers, asking every 30 s.
///
/// # Errors
///
/// When it still does not answer after `patience`.
fn wait_ready(agent: &dyn Runner, patience: Duration) -> Result<(), String> {
    let started = Instant::now();
    loop {
        match agent.ready() {
            Ok(()) => return Ok(()),
            Err(why) if started.elapsed() >= patience => return Err(why),
            Err(why) => {
                println!("  waiting for the model endpoint: {why}");
                std::thread::sleep(Duration::from_secs(30).min(patience));
            }
        }
    }
}

/// The record of a run not made yet: not passed, nothing measured.
fn blank(agent: &dyn Runner, task: &Task, run: usize) -> RunRecord {
    RunRecord {
        task: task.id.clone(),
        agent: agent.name(),
        run,
        passed: false,
        failure: None,
        taxonomy: String::new(),
        wall_s: 0.0,
        metrics: Metrics::default(),
        files_changed: Vec::new(),
        diff_lines: 0,
        note: String::new(),
        attempts: 1,
    }
}

/// One attempt: its record, and why it measured nothing when the endpoint or the machine failed under it.
fn attempt_one(bench: &Bench<'_>, agent: &dyn Runner, task: &Task, run: usize) -> (RunRecord, Option<String>) {
    let mut record = blank(agent, task, run);
    let dir = workspace::run_dir(&bench.scratch, &task.id, &record.agent, run);
    let _ = std::fs::remove_dir_all(&dir);
    workspace::forget(&dir);
    let failed = |mut record: RunRecord, note: String| {
        record.failure = Some(Failure::Crash);
        record.taxonomy = "harness_error".into();
        record.note = note;
        (record, None)
    };
    if !task.then.is_empty() && !agent.follows_up() {
        return failed(record, "this agent does not continue a session over further messages".into());
    }
    if let Err(e) = workspace::prepare(task, &dir, &bench.cache) {
        return failed(record, format!("setup failed: {e:#}"));
    }
    workspace::warm_up(task, &dir);
    let before = workspace::fingerprint(task, &dir);
    let (started, clock) = (Instant::now(), SystemTime::now());
    workspace::hide_start(&dir);
    let outcome = agent.run(task, &dir, Duration::from_secs(task.timeout_secs));
    record.wall_s = started.elapsed().as_secs_f64();
    workspace::restore_start(&dir);
    // The monotonic clock stands still while the machine sleeps; the wall clock does not. And an endpoint gone
    // after the run went away under it, whatever the agent made of that.
    let slept = clock.elapsed().unwrap_or_default().saturating_sub(started.elapsed());
    let infra = outcome
        .infra
        .clone()
        .or_else(|| {
            (slept > SLEPT).then(|| format!("the machine was suspended for {}s during the run", slept.as_secs()))
        })
        .or_else(|| agent.ready().err().map(|why| format!("the model endpoint went away: {why}")));
    let (files, lines) = workspace::changes(&dir);
    record.failure = if infra.is_some() {
        Some(Failure::Infra)
    } else if let Some(crash) = &outcome.crash {
        record.note = crash.chars().take(300).collect();
        Some(Failure::Crash)
    } else if outcome.timed_out {
        Some(Failure::Timeout)
    } else {
        // (Each `start_agent` is one finished `Agent` call of the main agent; the agents' own calls are not its.)
        let started = outcome.metrics.tool_calls.get("Agent").copied().unwrap_or(0);
        workspace::judge(task, &dir, &outcome.answer, &files, &before)
            .or((started < task.pass.agents).then_some(Failure::NoAgents))
            .or(outcome.gave_up.then_some(Failure::Refused))
    };
    record.passed = record.failure.is_none();
    record.metrics = outcome.metrics;
    record.files_changed = files;
    record.diff_lines = lines;
    let (seen, invalid) = trace(&dir, &targets(&workspace::hidden(&dir).join("solution")));
    record.taxonomy = Failure::taxonomy(record.failure, outcome.gave_up, seen, invalid).into();
    if let Some(logs) = &bench.logs {
        keep_logs(&dir, &logs.join(folder_name(&record.agent)).join(format!("{}-run{run}", task.id)));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(workspace::hidden(&dir));
    workspace::forget(&dir);
    (record, infra)
}

/// An agent's name as one folder: `kleene:binary=/x/kleene` is not a path.
fn folder_name(agent: &str) -> String {
    agent.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '=') { c } else { '_' }).collect()
}

/// The files a reference solution changes, relative to it.
fn targets(solution: &Path) -> Vec<String> {
    /// Every file under `dir`, relative to `root`.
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

/// From the agent's run logs: whether any target file entered its context (`None` without logs or targets), and
/// how many tool calls were invalid (a tool not offered, a path outside, an `old` that does not occur).
fn trace(dir: &Path, targets: &[String]) -> (Option<bool>, usize) {
    let logs: String = std::fs::read_dir(dir.join(".kleene/runs"))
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

/// Copies the agent's run logs (`.kleene/runs/*.jsonl`) out of a copy before it is removed.
fn keep_logs(dir: &Path, to: &Path) {
    let Ok(entries) = std::fs::read_dir(dir.join(".kleene/runs")) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "jsonl") && std::fs::create_dir_all(to).is_ok() {
            let _ = std::fs::copy(&path, to.join(entry.file_name()));
        }
    }
}

/// Checks every task the way it will be graded, `parallel` at once: it must fail as given and pass with its
/// reference solution (a review must have a change to review). The problems, one per task that is not right.
pub fn validate(suite: &Suite, scratch: &Path, cache: &Path, parallel: usize) -> Vec<String> {
    let jobs: Vec<&Task> = suite.tasks.iter().rev().collect();
    let mut problems: Vec<String> = on_threads(jobs, parallel, &|task| {
        let dir = workspace::run_dir(scratch, &task.id, "validate", 0);
        let _ = std::fs::remove_dir_all(&dir);
        let verdict = check_task(task, &dir, cache);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(workspace::hidden(&dir));
        println!("  {:<36} {}", task.id, verdict.as_ref().map_or_else(|e| format!("INVALID: {e}"), |()| "ok".into()));
        verdict.err().map(|e| format!("{}: {e}", task.id))
    })
    .into_iter()
    .flatten()
    .collect();
    problems.sort();
    problems
}

/// Checks a task is sound: it sets up, its oracle points into its source, its reference solution passes.
///
/// # Errors
///
/// With what is wrong with the task.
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
    // A request answered in words, with a reference answer beside it (`{hidden}/answer.ref`), is checked as a
    // fix is: the reference passes its grading and an empty answer does not.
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
        // Every expected place is a line of the copy (an empty list is a clean audit, for false positives).
        let path = list.replace("{hidden}", &workspace::hidden(dir).to_string_lossy());
        let expected = std::fs::read_to_string(&path).map_err(|e| format!("no expected list: {e}"))?;
        for place in expected.lines().filter(|l| !l.trim().is_empty()) {
            let (file, line) = place.rsplit_once(':').ok_or(format!("not path:line: {place}"))?;
            let lines = std::fs::read_to_string(dir.join(file)).map_err(|_| format!("no file {file}"))?.lines().count();
            if line.parse::<usize>().map_or(true, |n| n == 0 || n > lines) {
                return Err(format!("no line {place}"));
            }
        }
        return Ok(());
    }
    let before = workspace::fingerprint(task, dir);
    if !workspace::guarantee_holds(task, dir) {
        return Err("its guarantee is broken before any run".into());
    }
    // (By all a run is passed by: a task with no hidden grading is judged by its check or its command.)
    if task.pass.grade.is_some() && workspace::grade(task, dir) {
        return Err("passes its grading before any fix".into());
    }
    if workspace::solved(task, dir) == Some(true) {
        return Err("passes before any fix".into());
    }
    let solution = workspace::hidden(dir).join("solution");
    let copy = format!("cp -R '{}/.' '{}'", solution.display(), dir.display());
    kleene_core::process::run(kleene_core::process::shell(&copy, dir), Duration::from_secs(60), &quiet)
        .map_err(|e| e.to_string())?;
    // Work done by commands has its reference as commands too.
    let commands = workspace::hidden(dir).join("solution.sh");
    if commands.is_file() {
        let run = format!("sh '{}'", commands.display());
        // (In the run's own environment, as the agent's commands are: its git config, not the person's, whose
        // signing key a reference commit would wait for.)
        let mut run = kleene_core::process::shell(&run, dir);
        workspace::build_environment(&mut run, dir);
        kleene_core::process::run(run, Duration::from_secs(60), &quiet).map_err(|e| e.to_string())?;
    }
    if workspace::solved(task, dir) == Some(false) {
        return Err("fails with the reference solution".into());
    }
    if !workspace::guarantee_holds(task, dir) {
        return Err("the reference solution breaks its guarantee".into());
    }
    if task.category() != "tests" && workspace::fingerprint(task, dir) != before {
        return Err("the reference solution changes protected files".into());
    }
    Ok(())
}

/// A results file: its conditions as the first line, then a record per run, each written as the run ends.
pub struct Results(Mutex<std::fs::File>);

impl Results {
    /// A new file at `path`, never one that is there.
    pub fn create(path: &Path, conditions: &Conditions) -> Result<Results> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .with_context(|| format!("cannot make {}", path.display()))?;
        writeln!(file, "{}", serde_json::to_string(conditions)?)?;
        Ok(Results(Mutex::new(file)))
    }

    /// Writes one run's record as a line, synced to the disk.
    ///
    /// # Errors
    ///
    /// When the record cannot be written.
    pub fn append(&self, record: &RunRecord) -> Result<()> {
        let mut file = self.0.lock().map_err(|_| anyhow::anyhow!("a writer panicked"))?;
        writeln!(file, "{}", serde_json::to_string(record)?)?;
        file.sync_data()?;
        Ok(())
    }

    /// The conditions and records of a results file; a record that does not read is left out.
    ///
    /// # Errors
    ///
    /// When the file or its conditions cannot be read.
    #[cfg(test)]
    pub fn read(path: &Path) -> Result<(Conditions, Vec<RunRecord>)> {
        let text = std::fs::read_to_string(path).with_context(|| format!("no results at {}", path.display()))?;
        let mut lines = text.lines();
        let conditions = serde_json::from_str(lines.next().unwrap_or_default())?;
        Ok((conditions, lines.filter_map(|l| serde_json::from_str(l).ok()).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runners::AgentRun;
    use crate::suite::{Pass, Source};

    /// A fake agent: writes `fixed` into a.txt, or does nothing; its endpoint fails under its first `failing` runs.
    struct Fake {
        name: &'static str,
        fixes: bool,
        failing: usize,
        runs: std::sync::atomic::AtomicUsize,
        up: bool,
    }

    fn fake(name: &'static str, fixes: bool) -> Fake {
        Fake { name, fixes, failing: 0, runs: 0.into(), up: true }
    }

    impl Runner for Fake {
        fn name(&self) -> String {
            self.name.into()
        }
        fn available(&self) -> Result<(), String> {
            Ok(())
        }
        fn ready(&self) -> Result<(), String> {
            if self.up { Ok(()) } else { Err("connection refused".into()) }
        }
        fn run(&self, _: &Task, dir: &Path, _: Duration) -> AgentRun {
            if self.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < self.failing {
                // What it wrote before the connection went must not reach the next attempt.
                std::fs::write(dir.join("half.txt"), "partial\n").unwrap();
                return AgentRun {
                    gave_up: true,
                    infra: Some("Cannot reach model server".into()),
                    ..AgentRun::default()
                };
            }
            assert!(!dir.join("half.txt").exists(), "an attempt starts from a fresh copy");
            if self.fixes {
                std::fs::write(dir.join("a.txt"), "fixed\n").unwrap();
            }
            AgentRun { answer: "done".into(), ..AgentRun::default() }
        }
    }

    fn suite() -> Suite {
        let task = |id: &str| Task {
            id: id.into(),
            kind: Kind::Fix,
            language: "sh".into(),
            tags: Vec::new(),
            source: Source::Generate { command: "mkdir -p {dir} && echo broken > {dir}/a.txt".into() },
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
                agents: 0,
            },
            dirty: false,
            timeout_secs: 30,
        };
        Suite { name: "s".into(), tasks: vec![task("one"), task("two")] }
    }

    fn bench<'a>(suite: &'a Suite, agents: &'a [Box<dyn Runner>], root: &Path) -> Bench<'a> {
        Bench {
            suite,
            agents,
            runs: 2,
            parallel: 3,
            seed: 1,
            scratch: root.join("runs"),
            cache: root.join("cache"),
            logs: None,
        }
    }

    #[test]
    fn every_agent_runs_every_task_and_the_records_are_written_as_they_end() {
        let tmp = tempfile::tempdir().unwrap();
        let s = suite();
        let agents: Vec<Box<dyn Runner>> = vec![Box::new(fake("idle", false)), Box::new(fake("fixer", true))];
        let path = tmp.path().join("r.jsonl");
        let results = Results::create(&path, &Conditions { suite: "s".into(), ..Conditions::default() }).unwrap();
        let records = run(&bench(&s, &agents, tmp.path()), &|r| results.append(r).unwrap());
        assert_eq!(records.len(), 8);
        for (agent, passed, failure) in [("idle", false, Some(Failure::NoEdit)), ("fixer", true, None)] {
            let mine: Vec<_> = records.iter().filter(|r| r.agent == agent).collect();
            assert_eq!(mine.len(), 4);
            assert!(mine.iter().all(|r| r.passed == passed && r.failure == failure), "{mine:?}");
        }
        let (conditions, back) = Results::read(&path).unwrap();
        assert_eq!((conditions.suite.as_str(), back.len()), ("s", 8));
        assert!(Results::create(&path, &conditions).is_err(), "a results file is never written over");
    }

    #[test]
    fn a_run_the_endpoint_failed_under_is_started_again_and_never_graded() {
        let tmp = tempfile::tempdir().unwrap();
        let s = suite();
        let none: Vec<Box<dyn Runner>> = Vec::new();
        let b = bench(&s, &none, tmp.path());
        let flaky = |failing, up| Fake { failing, up, ..fake("flaky", true) };
        // The connection drops twice; the third attempt is the result.
        let record = one(&b, &flaky(2, true), &s.tasks[0], 1, Duration::ZERO);
        assert_eq!((record.passed, record.attempts), (true, 3), "{record:?}");
        // It never holds: not measured, rather than a missing edit.
        let record = one(&b, &flaky(usize::MAX, true), &s.tasks[0], 1, Duration::ZERO);
        assert_eq!(
            (record.attempts, record.failure, record.taxonomy.as_str()),
            (3, Some(Failure::Infra), "infra_error")
        );
        // The endpoint is down before the run: nothing is started.
        let down = flaky(0, false);
        let record = one(&b, &down, &s.tasks[0], 1, Duration::ZERO);
        assert_eq!(record.failure, Some(Failure::Infra));
        assert_eq!(down.runs.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn further_messages_need_an_agent_that_continues_its_session() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = suite();
        s.tasks[0].then = vec!["and now the other one".into()];
        let none: Vec<Box<dyn Runner>> = Vec::new();
        let record = one(&bench(&s, &none, tmp.path()), &fake("one-shot", true), &s.tasks[0], 1, Duration::ZERO);
        assert_eq!((record.passed, record.failure), (false, Some(Failure::Crash)));
    }

    #[test]
    fn tasks_are_validated_at_once_and_each_problem_is_named() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = suite();
        // "one" has no reference solution, so it fails its grading with it; "two" passes before any fix.
        s.tasks[0].pass.grade = Some("grep -q fixed a.txt".into());
        s.tasks[1].pass.grade = Some("true".into());
        let problems = validate(&s, &tmp.path().join("v"), &tmp.path().join("cache"), 2);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("one: "), "{problems:?}");
        assert!(problems[1].starts_with("two: passes its grading before"), "{problems:?}");
    }
}
