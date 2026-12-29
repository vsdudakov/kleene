//! `kleene-bench`: coding agents measured on suites of tasks, for quality and speed.
//!
//! - `run <suite> --agent A`: one agent; a table of its pass rate, times, tokens and failures.
//! - `pair <suite> --a A --b B`: two agents on the same tasks in one shuffled session, and the difference task by
//!   task with its 95% interval. A change is accepted against the version before it this way.
//! - `validate <suite>`: every task fails as given and passes with its reference solution.
//!
//! A suite is `bench/suites/<name>.toml`; its tasks are in `bench/tasks`. Results go to
//! `bench/results/<when>-<suite>-<label>.jsonl` (the conditions, then a record per run as it ends) and `.md`
//! (the table), the agents' logs to `bench/results/logs/<when>-<suite>-<label>/`.

mod exec;
mod record;
mod report;
mod runners;
mod suite;
mod workspace;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use record::Conditions;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Parser)]
#[command(name = "kleene-bench", version, about = "Coding agents measured on suites of tasks: quality and speed")]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Run a suite with one agent.
    Run {
        /// kleene[:effort=high,binary=…], opencode:<agent>, claude, codex.
        #[arg(long, default_value = "kleene")]
        agent: String,
        #[command(flatten)]
        how: How,
    },
    /// Run two agents on the same tasks in one session and compare them task by task.
    Pair {
        /// The reference.
        #[arg(long)]
        a: String,
        /// The candidate.
        #[arg(long)]
        b: String,
        #[command(flatten)]
        how: How,
    },
    /// Check that every task fails as given and passes with its reference solution.
    Validate {
        suite: String,
        #[arg(long, default_value_t = 4)]
        parallel: usize,
    },
}

#[derive(Args)]
struct How {
    /// dev, art, smoke (bench/suites), or a path to a suite's TOML.
    suite: String,
    /// Runs of each task by each agent.
    #[arg(long, default_value_t = 1)]
    runs: usize,
    /// Runs at once.
    #[arg(long, default_value_t = 4)]
    parallel: usize,
    /// What the results are called.
    #[arg(long, default_value = "run")]
    label: String,
    /// The order's seed (random when left out).
    #[arg(long)]
    seed: Option<u64>,
    /// Only the tasks whose id contains one of these (comma-separated).
    #[arg(long)]
    only: Option<String>,
    #[arg(long, default_value = "bench/results")]
    out: PathBuf,
}

/// Runs the action asked; names Homebrew's Java first, when `JAVA_HOME` names none.
fn main() -> ExitCode {
    // A Java runtime Homebrew installed where macOS's /usr/bin/java does not look (a Gradle task needs one).
    if std::env::var_os("JAVA_HOME").is_none()
        && let Some(home) = brewed_java(&[Path::new("/opt/homebrew/opt"), Path::new("/usr/local/opt")])
    {
        // SAFETY: nothing else runs yet.
        unsafe { std::env::set_var("JAVA_HOME", home) };
    }
    let done = match Cli::parse().action {
        Action::Run { agent, how } => bench(&[agent], &how),
        Action::Pair { a, b, how } => bench(&[a, b], &how),
        Action::Validate { suite, parallel } => validate(&suite, parallel),
    };
    done.unwrap_or_else(|e| {
        eprintln!("kleene-bench: {e:#}");
        ExitCode::FAILURE
    })
}

/// The home of an `OpenJDK` that Homebrew installed under one of `roots`.
fn brewed_java(roots: &[&Path]) -> Option<PathBuf> {
    roots
        .iter()
        .flat_map(|root| ["openjdk@17", "openjdk@21", "openjdk"].map(|name| root.join(name)))
        .find(|home| home.join("bin/java").is_file())
}

/// The repository kleene-bench was built from.
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap_or_default()
}

/// The suite of the file `name`, else of `bench/suites/<name>.toml`.
///
/// # Errors
///
/// When the suite is not there or does not read.
fn load_suite(name: &str) -> Result<suite::Suite> {
    let direct = PathBuf::from(name);
    let path = if direct.is_file() { direct } else { repo().join("bench/suites").join(format!("{name}.toml")) };
    suite::load(&path, &|name| std::env::var(name).ok())
}

/// Archives unpacked and repositories cloned once, for every run.
fn cache() -> PathBuf {
    PathBuf::from(suite::expand("${KLEENE_BENCH_CACHE:-~/.cache/kleene-bench}", Path::new("."), &|name| {
        std::env::var(name).ok()
    }))
}

/// A new directory of this process's own, for its owner only.
fn scratch(purpose: &str) -> Result<tempfile::TempDir> {
    tempfile::Builder::new().prefix(&format!("{purpose}-")).tempdir().context("cannot make a scratch directory")
}

/// `validate`: checks every task of a suite, and prints those that are invalid.
///
/// # Errors
///
/// When the suite cannot be read or the scratch folder made.
fn validate(name: &str, parallel: usize) -> Result<ExitCode> {
    let suite = load_suite(name)?;
    let scratch = scratch("kleene-bench-validate")?;
    println!("{}: {} tasks", suite.name, suite.tasks.len());
    let problems = exec::validate(&suite, scratch.path(), &cache(), parallel);
    if problems.is_empty() {
        println!("all {} tasks are valid", suite.tasks.len());
        return Ok(ExitCode::SUCCESS);
    }
    println!("{} invalid:", problems.len());
    for problem in problems {
        println!("  {problem}");
    }
    Ok(ExitCode::FAILURE)
}

/// `run` and `pair`: runs the suite with each agent and reports what was measured.
///
/// # Errors
///
/// When `runs` or `parallel` is 0, no task matches `only`, or the run cannot be set up.
fn bench(specs: &[String], how: &How) -> Result<ExitCode> {
    if how.runs == 0 || how.parallel == 0 {
        bail!("runs and parallel are at least 1");
    }
    let mut suite = load_suite(&how.suite)?;
    if let Some(only) = &how.only {
        let wanted: Vec<&str> = only.split(',').map(str::trim).filter(|w| !w.is_empty()).collect();
        suite.tasks.retain(|t| wanted.iter().any(|w| t.id.contains(w)));
        if suite.tasks.is_empty() {
            bail!("no task of {} has an id that contains {only:?}", suite.name);
        }
    }
    let binary = repo().join(format!("target/release/kleene{}", std::env::consts::EXE_SUFFIX));
    let agents = specs.iter().map(|spec| runners::parse(spec, &binary)).collect::<Result<Vec<_>>>()?;
    let names: Vec<String> = agents.iter().map(|a| a.name()).collect();
    if names.len() == 2 && names[0] == names[1] {
        bail!("the two agents are the same ({}): their runs could not be told apart", names[0]);
    }
    for agent in &agents {
        agent.available().map_err(|why| anyhow::anyhow!("{} cannot run: {why}", agent.name()))?;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let seed = how.seed.unwrap_or(now.as_secs() ^ u64::from(now.subsec_nanos()));
    let conditions = Conditions {
        suite: suite.name.clone(),
        label: how.label.clone(),
        agents: names.clone(),
        kleene_commit: git(&["rev-parse", "--short", "HEAD"]),
        kleene_dirty: !git(&["status", "--porcelain"]).is_empty(),
        model: runners::model(),
        endpoint: runners::base_url(),
        machine: format!(
            "{} {}, {} cpus",
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::thread::available_parallelism().map_or(0, std::num::NonZero::get)
        ),
        parallel: how.parallel,
        runs: how.runs,
        seed,
        started: now.as_secs(),
    };
    std::fs::create_dir_all(&how.out).with_context(|| format!("cannot make {}", how.out.display()))?;
    let id = name_of(&format!("{}-{}-{}", stamp(now.as_secs()), suite.name, how.label));
    let file = how.out.join(format!("{id}.jsonl"));
    let results = exec::Results::create(&file, &conditions)?;
    let scratch = scratch("kleene-bench")?;
    let plan = exec::Bench {
        suite: &suite,
        agents: &agents,
        runs: how.runs,
        parallel: how.parallel,
        seed,
        scratch: scratch.path().to_path_buf(),
        cache: cache(),
        logs: Some(how.out.join("logs").join(&id)),
    };
    println!("{} · {} · {} tasks × {} · seed {seed}", suite.name, names.join(" vs "), suite.tasks.len(), how.runs);
    let records = exec::run(&plan, &|r| {
        if let Err(e) = results.append(r) {
            eprintln!("kleene-bench: a record was not written: {e:#}");
        }
        let verdict = if r.passed { "pass".to_string() } else { format!("FAIL {}", r.taxonomy) };
        println!(
            "  {:<24} {:<36} run {}: {verdict:<22} {:>6.1}s  {} calls",
            r.agent, r.task, r.run, r.wall_s, r.metrics.model_calls
        );
    });
    let table = report::markdown(&records, &names, seed);
    let md = how.out.join(format!("{id}.md"));
    std::fs::write(&md, format!("# {id}\n\n```json\n{}\n```\n\n{table}", serde_json::to_string_pretty(&conditions)?))?;
    print!("\n{table}");
    println!("→ {}, {}", file.display(), md.display());
    Ok(ExitCode::SUCCESS)
}

/// What git prints for `args` in the repository; empty when it fails.
fn git(args: &[&str]) -> String {
    let out = kleene_core::process::run(
        kleene_core::process::program("git", args, &repo()),
        std::time::Duration::from_secs(30),
        &kleene_core::Interrupt::default(),
    );
    out.map(|o| o.text.trim().to_string()).unwrap_or_default()
}

/// One file name whatever a label holds: letters, digits, `-`, `_` and `.` stay, the rest become `_`.
fn name_of(text: &str) -> String {
    text.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect()
}

/// `20261201-015320`, UTC, to the second.
fn stamp(secs: u64) -> String {
    let (y, m, d) = civil((secs / 86_400) as i64);
    let s = secs % 86_400;
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", s / 3600, (s % 3600) / 60, s % 60)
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
    fn a_java_runtime_is_found_where_homebrew_put_it_and_none_is_made_up() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(brewed_java(&[dir.path()]), None);
        let home = dir.path().join("openjdk");
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::write(home.join("bin/java"), "").unwrap();
        assert_eq!(brewed_java(&[Path::new("/nowhere"), dir.path()]), Some(home));
    }

    #[test]
    fn results_are_named_by_utc_time_and_a_label_is_one_file_name() {
        assert_eq!(stamp(0), "19700101-000000");
        assert_eq!(stamp(1_796_090_000), "20261201-015320");
        assert_eq!(name_of("x-dev-nightly/linux"), "x-dev-nightly_linux");
    }

    #[test]
    fn every_suite_of_the_repository_loads() {
        for name in ["dev", "art", "smoke"] {
            let suite = load_suite(name).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            assert!(!suite.tasks.is_empty(), "{name}");
        }
        assert_eq!(load_suite("smoke").unwrap().tasks.len(), 13);
    }
}
