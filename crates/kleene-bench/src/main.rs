//! `kleene-bench`: benchmarks of coding agents on suites of tasks, for quality and speed.

mod exec;
mod paired;
mod pipeline_gate;
mod record;
mod report;
mod runners;
mod stats;
mod suite;
mod summary;
mod workspace;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use record::Conditions;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Parser)]
#[command(name = "kleene-bench", version, about = "Benchmarks of coding agents: quality and speed")]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Run a suite with one agent and keep its results.
    Run {
        /// A suite name under bench/suites/, or a path to its TOML.
        suite: String,
        /// kleene[:samples=1,effort=high,context=…,flow=…], kleene-process[:…], opencode:<agent>, claude, codex.
        #[arg(long, default_value = "kleene")]
        agent: String,
        #[arg(long, default_value_t = 1)]
        runs: usize,
        /// What these results are called.
        #[arg(long, default_value = "run")]
        label: String,
        /// Runs at once (1 keeps timings faithful; more measures throughput, and is recorded).
        #[arg(long, default_value_t = 1)]
        parallel: usize,
        /// The task order's seed (random when left out).
        #[arg(long)]
        seed: Option<u64>,
        /// Only the tasks whose id contains this.
        #[arg(long)]
        only: Option<String>,
        /// Where results go.
        #[arg(long, default_value = "bench/results")]
        out: PathBuf,
    },
    /// Run two configurations on the same tasks in one session, their runs
    /// shuffled together, and compare them task by task.
    Pair {
        suite: String,
        /// The baseline.
        #[arg(long)]
        a: String,
        /// The candidate.
        #[arg(long)]
        b: String,
        #[arg(long, default_value_t = 3)]
        runs: usize,
        /// Concurrent isolated process runs; use 1 for latency comparisons.
        #[arg(long, default_value_t = 1)]
        parallel: usize,
        #[arg(long, default_value = "pair")]
        label: String,
        #[arg(long)]
        seed: Option<u64>,
        #[arg(long)]
        only: Option<String>,
        #[arg(long, default_value = "bench/results")]
        out: PathBuf,
    },
    /// Compare two results task by task (bootstrap over tasks), with times,
    /// tokens per success and the failure taxonomy.
    Paired { a: PathBuf, b: PathBuf },
    /// Check that every task fails as given and passes with its reference solution.
    Validate { suite: String },
    /// Apply all fixed P0 gates; missing interruption acceptance fails closed.
    PipelineGate {
        a: PathBuf,
        b: PathBuf,
        /// JSON report with passed=true and the exact required interruption cases.
        #[arg(long)]
        recovery: Option<PathBuf>,
    },
    /// Compare results against the first: pass rates and times, flagged beyond the noise.
    Compare { results: Vec<PathBuf> },
    /// A report of results: markdown, or one HTML page with --html.
    Report {
        results: Vec<PathBuf>,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        html: bool,
    },
    /// Fail when the result regresses against the baseline.
    Gate {
        #[arg(long)]
        baseline: PathBuf,
        result: PathBuf,
        /// The largest pass-rate drop allowed, in percentage points.
        #[arg(long, default_value = "5")]
        max_drop: String,
        /// The largest mean-time rise allowed, in percent.
        #[arg(long, default_value = "20")]
        max_slowdown: String,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("kleene-bench: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// The repository kleene-bench was built from.
fn kleene_repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap_or_default()
}

fn suite_path(name: &str) -> PathBuf {
    let direct = PathBuf::from(name);
    if direct.is_file() { direct } else { kleene_repo().join("bench/suites").join(format!("{name}.toml")) }
}

fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Action::Run { suite, agent, runs, label, parallel, seed, only, out } => {
            run_suite(&suite, &agent, runs, &label, parallel, seed, only.as_deref(), &out)
        }
        Action::Pair { suite, a, b, runs, parallel, label, seed, only, out } => {
            run_pair(&suite, [&a, &b], runs, &label, parallel, seed, only.as_deref(), &out)
        }
        Action::Paired { a, b } => {
            let (_, first) = exec::read_records(&a)?;
            let (_, second) = exec::read_records(&b)?;
            print!("{}", paired::markdown(&paired::paired(&first, &second, 4000, 1)));
            Ok(ExitCode::SUCCESS)
        }
        Action::Validate { suite } => validate(&suite),
        Action::Compare { results } => {
            let summaries = load_all(&results)?;
            print!("{}", report::markdown(&summaries));
            Ok(ExitCode::SUCCESS)
        }
        Action::Report { results, out, html } => {
            let summaries = load_all(&results)?;
            let text = if html { report::html(&summaries) } else { report::markdown(&summaries) };
            std::fs::write(&out, text)?;
            println!("wrote {}", out.display());
            Ok(ExitCode::SUCCESS)
        }
        Action::PipelineGate { a, b, recovery } => {
            let (ca, mut ra) = exec::read_records(&a)?;
            let (cb, mut rb) = exec::read_records(&b)?;
            let recovered_statuses =
                pipeline_gate::recover_outcomes(&a, &mut ra) + pipeline_gate::recover_outcomes(&b, &mut rb);
            if recovered_statuses > 0 {
                println!("Recovered {recovered_statuses} explicit final statuses from saved run logs.");
            }
            if ca.suite != cb.suite
                || ca.model != cb.model
                || ca.endpoint != cb.endpoint
                || ca.runs != cb.runs
                || ca.concurrency != cb.concurrency
            {
                bail!("pipeline gate: benchmark conditions do not match");
            }
            let recovered = recovery
                .as_ref()
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|s| serde_json::from_slice::<serde_json::Value>(&s).ok())
                .is_some_and(|r| {
                    r["passed"] == true
                        && ["before_publish", "after_publish", "stale_restart", "cancelled_check"]
                            .iter()
                            .all(|name| r["cases"][name] == true)
                });
            let failures = pipeline_gate::evaluate(&ra, &rb, ca.runs, recovered);
            print!("{}", paired::markdown(&paired::paired(&ra, &rb, 10000, 1201)));
            for failure in &failures {
                println!("pipeline gate: {failure}");
            }
            Ok(if failures.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Action::Gate { baseline, result, max_drop, max_slowdown } => {
            let number =
                |s: &str| s.trim_end_matches(['%', 'p']).parse::<f64>().with_context(|| format!("not a number: {s}"));
            let (a, b) = (load(&baseline)?, load(&result)?);
            let found = summary::gate(&a, &b, number(&max_drop)?, number(&max_slowdown)?);
            if found.is_empty() {
                println!(
                    "gate: no regression ({:.0}% → {:.0}%, {:.1} s → {:.1} s)",
                    a.suite.rate * 100.0,
                    b.suite.rate * 100.0,
                    a.suite.mean_s,
                    b.suite.mean_s
                );
                Ok(ExitCode::SUCCESS)
            } else {
                for f in found {
                    println!("gate: {f}");
                }
                Ok(ExitCode::FAILURE)
            }
        }
    }
}

fn cache_dir() -> PathBuf {
    PathBuf::from(suite::expand("${KLEENE_BENCH_CACHE:-~/.cache/kleene-bench}", Path::new("."), &env))
}

fn validate(name: &str) -> Result<ExitCode> {
    let suite = suite::load(&suite_path(name), &env)?;
    let cache = cache_dir();
    // SAFETY: set before any thread starts.
    unsafe { std::env::set_var("CARGO_TARGET_DIR", cache.join(format!("target-{}", suite.name))) };
    let scratch = scratch_dir(&std::env::temp_dir(), "kleene-bench-validate")?;
    println!("{}: {} tasks", suite.name, suite.tasks.len());
    let problems = exec::validate(&suite, &scratch, &cache);
    let _ = std::fs::remove_dir_all(&scratch);
    if problems.is_empty() {
        println!("all {} tasks are valid", suite.tasks.len());
        Ok(ExitCode::SUCCESS)
    } else {
        println!("{} invalid", problems.len());
        Ok(ExitCode::FAILURE)
    }
}

fn load(path: &Path) -> Result<summary::Summary> {
    let (conditions, records) =
        exec::read_records(path).with_context(|| format!("no results at {}", path.display()))?;
    Ok(summary::summarize(&conditions, &records))
}

fn load_all(paths: &[PathBuf]) -> Result<Vec<summary::Summary>> {
    if paths.is_empty() {
        bail!("name result files (bench/results/*.jsonl)");
    }
    paths.iter().map(|p| load(p)).collect()
}

#[allow(clippy::too_many_arguments)]
fn run_suite(
    name: &str,
    agent: &str,
    runs: usize,
    label: &str,
    parallel: usize,
    seed: Option<u64>,
    only: Option<&str>,
    out: &Path,
) -> Result<ExitCode> {
    let mut suite = suite::load(&suite_path(name), &env)?;
    select(&mut suite, only, runs)?;
    let runner = runners::parse(agent, &kleene_repo().join("target/release/kleene"))?;
    configure_parallel(&[runner.as_ref()], parallel)?;
    if let Err(why) = runner.available() {
        println!("skipped {}: {why}", runner.name());
        return Ok(ExitCode::SUCCESS);
    }
    let cache = PathBuf::from(suite::expand("${KLEENE_BENCH_CACHE:-~/.cache/kleene-bench}", Path::new("."), &env));
    let target = cache.join(format!("target-{}", suite.name));
    // SAFETY: set before any thread starts; every check and agent of this suite shares one build cache.
    unsafe { std::env::set_var("CARGO_TARGET_DIR", &target) };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let seed = seed.unwrap_or(now.as_secs() ^ u64::from(now.subsec_nanos()));
    let conditions = conditions(&suite.name, label, runner.as_ref(), runs, parallel, seed, now.as_secs());
    let (id, checkpoints) =
        claim(out, &format!("{}-{}-{label}", stamp(now.as_secs()), suite.name), &[""], &[&conditions])?;
    let checkpoint = &checkpoints[0];
    let scratch = scratch_dir(&std::env::temp_dir(), "kleene-bench")?;
    let plan = exec::Plan {
        suite: &suite,
        runner: runner.as_ref(),
        runs,
        parallel,
        seed,
        scratch: scratch.clone(),
        cache,
        logs: Some(out.join("logs").join(&id)),
    };
    println!("{} · {} · {} tasks × {runs} · seed {seed}", suite.name, runner.name(), suite.tasks.len());
    let records = exec::run(&plan, &|r| {
        checkpoint.append(r).expect("persist benchmark result before continuing");
        let verdict = if r.passed {
            "pass".to_string()
        } else {
            format!("FAIL {:?}", r.failure.unwrap_or(record::Failure::Crash))
        };
        println!(
            "  {:<14} run {}: {verdict:<20} {:>6.1}s  {} calls  {}",
            r.task, r.run, r.wall_s, r.metrics.model_calls, r.note
        );
    });
    let _ = std::fs::remove_dir_all(&scratch);
    let s = summary::summarize(&conditions, &records);
    let file = out.join(format!("{id}.jsonl"));
    publish(out, &id, |dir| {
        let names = vec![format!("{id}.summary.json"), format!("{id}.jsonl")];
        std::fs::write(dir.join(&names[0]), serde_json::to_string_pretty(&s)?)?;
        exec::write_records(&dir.join(&names[1]), &conditions, &records)?;
        Ok(names)
    })?;
    let a = &s.suite;
    if a.infra > 0 {
        println!("{} runs not measured: the model endpoint failed under every attempt (excluded below)", a.infra);
    }
    println!(
        "{}: {}/{} passed ({:.0}%, 95% CI {:.0}–{:.0}%), mean {:.1}s, median {:.1}s, p90 {:.1}s → {}",
        suite.name,
        a.passes,
        a.runs,
        a.rate * 100.0,
        a.wilson.0 * 100.0,
        a.wilson.1 * 100.0,
        a.mean_s,
        a.median_s,
        a.p90_s,
        file.display()
    );
    Ok(ExitCode::SUCCESS)
}

fn configure_parallel(runners: &[&dyn runners::Runner], parallel: usize) -> Result<()> {
    if parallel == 0 {
        bail!("parallel must be at least 1");
    }
    if parallel > 1 && runners.iter().any(|r| !r.isolated_process()) {
        bail!("parallel comparisons require process runners with isolated build environments; use kleene-process");
    }
    // SAFETY: configured once before benchmark worker threads start.
    unsafe { std::env::set_var("KLEENE_BENCH_ISOLATED_BUILDS", if parallel > 1 { "1" } else { "0" }) };
    Ok(())
}

/// Two configurations on the same tasks in one session, compared task by task.
#[allow(clippy::too_many_arguments)]
fn run_pair(
    name: &str,
    agents: [&str; 2],
    runs: usize,
    label: &str,
    parallel: usize,
    seed: Option<u64>,
    only: Option<&str>,
    out: &Path,
) -> Result<ExitCode> {
    let mut suite = suite::load(&suite_path(name), &env)?;
    select(&mut suite, only, runs)?;
    let binary = kleene_repo().join("target/release/kleene");
    let runners = [runners::parse(agents[0], &binary)?, runners::parse(agents[1], &binary)?];
    configure_parallel(&[runners[0].as_ref(), runners[1].as_ref()], parallel)?;
    for r in &runners {
        if let Err(why) = r.available() {
            anyhow::bail!("{} cannot run: {why}", r.name());
        }
    }
    let cache = build_cache(&suite.name);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let seed = seed.unwrap_or(now.as_secs() ^ u64::from(now.subsec_nanos()));
    let labels = [format!("{label}-a"), format!("{label}-b")];
    let conditions: Vec<_> = runners
        .iter()
        .zip(&labels)
        .map(|(runner, label)| conditions(&suite.name, label, runner.as_ref(), runs, parallel, seed, now.as_secs()))
        .collect();
    let sides = ["-a", "-b"];
    let (id, checkpoints) = claim(
        out,
        &format!("{}-{}-{label}", stamp(now.as_secs()), suite.name),
        &sides,
        &[&conditions[0], &conditions[1]],
    )?;
    let scratch = scratch_dir(&std::env::temp_dir(), "kleene-bench")?;
    let plans: Vec<exec::Plan<'_>> = runners
        .iter()
        .zip(sides)
        .map(|(runner, side)| exec::Plan {
            suite: &suite,
            runner: runner.as_ref(),
            runs,
            parallel,
            seed,
            scratch: scratch.join(side),
            cache: cache.clone(),
            logs: Some(out.join("logs").join(format!("{id}{side}"))),
        })
        .collect();
    println!(
        "{} · {} vs {} · {} tasks × {runs} · seed {seed}",
        suite.name,
        runners[0].name(),
        runners[1].name(),
        suite.tasks.len()
    );
    let records = exec::run_together(&plans, seed, &|plan, r| {
        checkpoints[plan].append(r).expect("persist benchmark result before continuing");
        let verdict = if r.passed { "pass".to_string() } else { format!("FAIL {}", r.taxonomy) };
        println!(
            "  {:<22} {:<14} run {}: {verdict:<20} {:>6.1}s  {} calls",
            r.agent, r.task, r.run, r.wall_s, r.metrics.model_calls
        );
    });
    let _ = std::fs::remove_dir_all(&scratch);
    let text = paired::markdown(&paired::paired(&records[0], &records[1], 4000, seed));
    let files = sides.map(|side| out.join(format!("{id}{side}.jsonl")));
    let report = out.join(format!("{id}.paired.md"));
    publish(out, &id, |dir| {
        let mut names = vec![format!("{id}.paired.md")];
        std::fs::write(dir.join(&names[0]), &text)?;
        let mut results = Vec::new();
        for ((conditions, side), recs) in conditions.iter().zip(sides).zip(&records) {
            let summary = format!("{id}{side}.summary.json");
            std::fs::write(dir.join(&summary), serde_json::to_string_pretty(&summary::summarize(conditions, recs))?)?;
            names.push(summary);
            let result = format!("{id}{side}.jsonl");
            exec::write_records(&dir.join(&result), conditions, recs)?;
            results.push(result);
        }
        names.extend(results);
        Ok(names)
    })?;
    print!("{text}");
    println!("→ {}, {}, {}", files[0].display(), files[1].display(), report.display());
    Ok(ExitCode::SUCCESS)
}

/// Keeps the tasks a run was asked for, and refuses a run that would measure
/// nothing (no repeats, or a filter no task's id contains) before any file is made.
fn select(suite: &mut suite::Suite, only: Option<&str>, runs: usize) -> Result<()> {
    if runs == 0 {
        bail!("runs must be at least 1");
    }
    if let Some(only) = only {
        suite.tasks.retain(|t| t.id.contains(only));
    }
    match (suite.tasks.is_empty(), only) {
        (false, _) => Ok(()),
        (true, Some(only)) => bail!("no task of {} has an id that contains {only:?}", suite.name),
        (true, None) => bail!("{} has no tasks", suite.name),
    }
}

/// A new directory of this run's own under `root`, for its owner only. It is
/// created, never taken over: a directory already there under the name is
/// left alone and another name is tried.
fn scratch_dir(root: &Path, purpose: &str) -> Result<PathBuf> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    for n in 0..1000 {
        let dir = root.join(format!("{purpose}-{}-{nanos:x}-{n}", std::process::id()));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).with_context(|| format!("cannot make {}", dir.display())),
        }
    }
    bail!("no free name for a {purpose} directory in {}", root.display())
}

/// Claims a run's name in `out` and opens a checkpoint for each of its sides
/// (`""` for a single run, `-a` and `-b` for a pair): `base`, or `base-2`,
/// `base-3` and so on when a run of that name is already there (the same
/// suite and label started within the same minute). Every path of the run is
/// made from the name returned.
fn claim(
    out: &Path,
    base: &str,
    sides: &[&str],
    conditions: &[&Conditions],
) -> Result<(String, Vec<exec::Checkpoint>)> {
    std::fs::create_dir_all(out).with_context(|| format!("cannot make {}", out.display()))?;
    'names: for n in 1..=1000 {
        let id = if n == 1 { base.to_string() } else { format!("{base}-{n}") };
        let there = |name: String| out.join(name).symlink_metadata().is_ok();
        if there(staging(&id)) || sides.iter().any(|side| there(format!("{id}{side}.jsonl"))) {
            continue;
        }
        let paths: Vec<PathBuf> = sides.iter().map(|side| out.join(format!("{id}{side}.partial"))).collect();
        let mut checkpoints = Vec::new();
        for (path, conditions) in paths.iter().zip(conditions) {
            match exec::Checkpoint::new(path, conditions) {
                Ok(checkpoint) => checkpoints.push(checkpoint),
                Err(e)
                    if e.downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists) =>
                {
                    // Another run holds this name: give back what was made under it.
                    for mine in &paths[..checkpoints.len()] {
                        let _ = std::fs::remove_file(mine);
                    }
                    continue 'names;
                }
                Err(e) => return Err(e).with_context(|| format!("cannot write {}", path.display())),
            }
        }
        return Ok((id, checkpoints));
    }
    bail!("no free name for {base} in {}", out.display())
}

/// Where a run's final files are written before they are published.
fn staging(id: &str) -> String {
    format!(".{id}.staging")
}

/// Publishes a finished run's final files in `out` together. `write` makes
/// them in the directory it is given and names them in the order they are to
/// appear, the results last (a results file says the run is complete). None
/// appears unless all were written and every name is free.
fn publish(out: &Path, id: &str, write: impl FnOnce(&Path) -> Result<Vec<String>>) -> Result<()> {
    let dir = out.join(staging(id));
    std::fs::create_dir(&dir).with_context(|| format!("cannot make {}", dir.display()))?;
    let done = write(&dir).and_then(|names| {
        if let Some(taken) = names.iter().find(|name| out.join(name).symlink_metadata().is_ok()) {
            bail!("{} is already there", out.join(taken).display());
        }
        for name in &names {
            std::fs::rename(dir.join(name), out.join(name))
                .with_context(|| format!("cannot write {}", out.join(name).display()))?;
        }
        Ok(())
    });
    // This run made the directory itself, so it is this run's to remove.
    let _ = std::fs::remove_dir_all(&dir);
    done.with_context(|| format!("the results were not published (the runs are in the .partial files of {id})"))
}

/// The suite's shared build cache, named in the process's settings before
/// any thread starts (every check and agent of the suite uses it).
fn build_cache(suite: &str) -> PathBuf {
    let cache = PathBuf::from(suite::expand("${KLEENE_BENCH_CACHE:-~/.cache/kleene-bench}", Path::new("."), &env));
    let target = cache.join(format!("target-{suite}"));
    // SAFETY: called before any thread starts.
    unsafe { std::env::set_var("CARGO_TARGET_DIR", &target) };
    cache
}

fn git(args: &[&str]) -> String {
    let out = kleene_core::process::run(
        kleene_core::process::program("git", args, &kleene_repo()),
        std::time::Duration::from_secs(30),
        &kleene_core::Interrupt::default(),
    );
    out.map(|o| o.text.trim().to_string()).unwrap_or_default()
}

fn conditions(
    suite: &str,
    label: &str,
    runner: &dyn runners::Runner,
    runs: usize,
    parallel: usize,
    seed: u64,
    started: u64,
) -> Conditions {
    let base =
        env("KLEENE_BASE_URL").or_else(|| env("SLM_BASE_URL")).unwrap_or_else(|| "http://127.0.0.1:18000/v1".into());
    let model = env("KLEENE_MODEL").or_else(|| env("SLM_MODEL")).unwrap_or_else(|| "inkling-2-mini".into());
    let engine = kleene_core::model::served(&base, &model)
        .map_or_else(|e| e.to_string(), |(_, m)| format!("serves {}", m.join(", ")));
    let host = kleene_core::process::run(
        kleene_core::process::program("uname", &["-sm"], Path::new(".")),
        std::time::Duration::from_secs(5),
        &kleene_core::Interrupt::default(),
    )
    .map(|o| o.text.trim().to_string())
    .unwrap_or_default();
    let cpus = std::thread::available_parallelism().map_or(0, std::num::NonZero::get);
    Conditions {
        suite: suite.into(),
        label: label.into(),
        agent: runner.name(),
        overrides: {
            let mut overrides = runner.overrides();
            overrides.insert("build_output".into(), if parallel > 1 { "per_run" } else { "shared_suite" }.into());
            overrides
        },
        kleene_commit: git(&["rev-parse", "--short", "HEAD"]),
        kleene_dirty: !git(&["status", "--porcelain"]).is_empty(),
        model,
        endpoint: base,
        engine,
        machine: format!("{host}, {cpus} cpus"),
        concurrency: parallel,
        runs,
        seed,
        started,
    }
}

/// `20261201-0315`, UTC.
fn stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let (y, m, d) = civil(days);
    let s = secs % 86_400;
    format!("{y:04}{m:02}{d:02}-{:02}{:02}", s / 3600, (s % 3600) / 60)
}

/// Days since 1970-01-01 as a date (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_are_utc_dates() {
        assert_eq!(stamp(0), "19700101-0000");
        assert_eq!(stamp(1_796_090_000), "20261201-0153");
    }

    fn toy_suite(dir: &Path) -> suite::Suite {
        let path = dir.join("toy.toml");
        std::fs::write(
            &path,
            r#"name = "toy"
[defaults]
kind = "fix"
generate = "mkdir -p {dir}"
check = "true"
[[tasks]]
id = "parse-dates"
[[tasks]]
id = "parse-money"
"#,
        )
        .unwrap();
        suite::load(&path, &|_| None).unwrap()
    }

    #[test]
    fn a_filter_that_matches_no_task_or_zero_runs_is_refused_before_anything_is_measured() {
        let tmp = tempfile::tempdir().unwrap();
        let mut suite = toy_suite(tmp.path());
        select(&mut suite, Some("money"), 1).unwrap();
        assert_eq!(suite.tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["parse-money"]);
        let mut suite = toy_suite(tmp.path());
        select(&mut suite, None, 2).unwrap();
        assert_eq!(suite.tasks.len(), 2);
        let typo = select(&mut suite, Some("mony"), 1).unwrap_err().to_string();
        assert!(typo.contains("mony"), "{typo}");
        let mut suite = toy_suite(tmp.path());
        assert!(select(&mut suite, None, 0).unwrap_err().to_string().contains("runs"));
    }

    #[test]
    fn a_scratch_directory_is_made_new_each_time_and_never_one_that_was_there() {
        let tmp = tempfile::tempdir().unwrap();
        let first = scratch_dir(tmp.path(), "scratch").unwrap();
        std::fs::write(first.join("kept"), "x").unwrap();
        let second = scratch_dir(tmp.path(), "scratch").unwrap();
        assert_ne!(first, second);
        assert!(second.is_dir() && std::fs::read_dir(&second).unwrap().next().is_none());
        assert!(first.join("kept").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(first.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn a_second_run_of_the_same_name_in_the_same_minute_gets_its_own_files() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("results");
        let conditions = Conditions::default();
        let (first, _) = claim(&out, "20261201-0153-toy-run", &[""], &[&conditions]).unwrap();
        let (second, _) = claim(&out, "20261201-0153-toy-run", &[""], &[&conditions]).unwrap();
        assert_eq!((first.as_str(), second.as_str()), ("20261201-0153-toy-run", "20261201-0153-toy-run-2"));
        assert!(out.join("20261201-0153-toy-run.partial").is_file());
        assert!(out.join("20261201-0153-toy-run-2.partial").is_file());
        // A finished run whose checkpoint was cleaned away still holds its name.
        std::fs::write(out.join("20261201-0153-toy-run-3.jsonl"), "").unwrap();
        let (fourth, _) = claim(&out, "20261201-0153-toy-run", &[""], &[&conditions]).unwrap();
        assert_eq!(fourth, "20261201-0153-toy-run-4");
    }

    #[test]
    fn a_pair_claims_both_sides_under_one_name_or_neither() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("results");
        let conditions = Conditions::default();
        let both = [&conditions, &conditions];
        // A single run labelled "pair-b" holds the name of the pair's second side.
        claim(&out, "s-pair-b", &[""], &[&conditions]).unwrap();
        let (id, checkpoints) = claim(&out, "s-pair", &["-a", "-b"], &both).unwrap();
        assert_eq!((id.as_str(), checkpoints.len()), ("s-pair-2", 2));
        assert!(!out.join("s-pair-a.partial").exists(), "a half-claimed name is given back");
        assert!(out.join("s-pair-2-a.partial").is_file() && out.join("s-pair-2-b.partial").is_file());
    }

    #[test]
    fn no_final_file_appears_when_one_of_the_set_cannot_be_written() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path();
        let write = |dir: &Path| {
            std::fs::write(dir.join("r.summary.json"), "{}")?;
            std::fs::write(dir.join("r.jsonl"), "{}\n")?;
            Ok(vec!["r.summary.json".to_string(), "r.jsonl".to_string()])
        };
        // A directory sits where the summary goes.
        std::fs::create_dir(out.join("r.summary.json")).unwrap();
        assert!(publish(out, "r", write).is_err());
        assert!(!out.join("r.jsonl").exists());
        assert!(!out.join(staging("r")).exists());
        // Writing the set itself fails: nothing is published either.
        std::fs::remove_dir(out.join("r.summary.json")).unwrap();
        assert!(publish(out, "r", |_| bail!("disk full")).is_err());
        assert!(!out.join("r.jsonl").exists() && !out.join("r.summary.json").exists());
        publish(out, "r", write).unwrap();
        assert!(out.join("r.summary.json").is_file() && out.join("r.jsonl").is_file());
        assert!(!out.join(staging("r")).exists());
    }
}
