//! `kleene-bench`: benchmarks of coding agents on suites of tasks, for quality and speed.

mod exec;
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
    /// Check that every task fails as given and passes with its reference solution.
    Validate { suite: String },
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
    let scratch = std::env::temp_dir().join(format!("kleene-bench-validate-{}", std::process::id()));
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
    if let Some(only) = only {
        suite.tasks.retain(|t| t.id.contains(only));
    }
    let runner = runners::parse(agent, &kleene_repo().join("target/release/kleene"))?;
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
    let scratch = std::env::temp_dir().join(format!("kleene-bench-{}", std::process::id()));
    let plan = exec::Plan {
        suite: &suite,
        runner: runner.as_ref(),
        runs,
        parallel,
        seed,
        scratch: scratch.clone(),
        cache,
        logs: Some(out.join("logs").join(format!("{}-{}-{}", stamp(now.as_secs()), suite.name, label))),
    };
    println!("{} · {} · {} tasks × {runs} · seed {seed}", suite.name, runner.name(), suite.tasks.len());
    let records = exec::run(&plan, &|r| {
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
    let file = out.join(format!("{}-{}-{}.jsonl", stamp(now.as_secs()), suite.name, label));
    exec::write_records(&file, &conditions, &records)?;
    let s = summary::summarize(&conditions, &records);
    std::fs::write(file.with_extension("summary.json"), serde_json::to_string_pretty(&s)?)?;
    let a = &s.suite;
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
    let engine = kleene_core::model::http::HttpModel::new(&base, &model)
        .list()
        .map_or_else(|e| e.to_string(), |m| format!("serves {}", m.join(", ")));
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
        overrides: runner.overrides(),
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
}
