//! `kleene`: a terminal coding agent for small local models.

mod headless;
mod markdown;
mod render;
mod settings;
mod term;
mod text;
mod theme;
mod ui;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use headless::{JsonLines, Printer};
use kleene_core::Io;
use kleene_core::events::Status;
use kleene_core::model::Effort;
use kleene_core::{Interrupt, Mode, Session, bench};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[allow(clippy::struct_excessive_bools)]
#[command(name = "kleene", version, about = "A coding agent for small local models")]
struct Cli {
    /// The project to work in.
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    /// Default reasoning effort: none, minimal, low, medium, high, xhigh, max. Flows may choose per stage.
    #[arg(long, global = true, default_value = "medium")]
    effort: Effort,
    /// The model's context per request, in tokens.
    #[arg(long, global = true, default_value_t = 24_000)]
    context_tokens: usize,
    /// Edits and commands go ahead without asking.
    #[arg(long, global = true)]
    auto: bool,
    /// Run the model's commands in a sandbox: writes only in the project, temp and caches; no network unless --web.
    #[arg(long, global = true)]
    sandbox: bool,
    /// Answers asked at once for each fix edit; the first that passes the check is kept.
    #[arg(long, global = true)]
    samples: Option<u32>,
    /// Let the fetch tool reach the web.
    #[arg(long, global = true)]
    web: bool,
    /// Send a tool-calling reply's reasoning back to the model with it.
    #[arg(long, global = true)]
    replay_reasoning: bool,
    /// Never split a task into parallel units.
    #[arg(long, global = true)]
    no_split: bool,
    /// How many agents run at once.
    #[arg(long, global = true, default_value_t = 4)]
    agents: usize,
    /// Isolated changing branches at once (independent of model/agent concurrency).
    #[arg(long, default_value_t = 1)]
    write_branches: usize,
    /// Continue the most recent conversation.
    #[arg(short = 'c', long = "continue")]
    continue_last: bool,
    /// Pick a kept conversation to continue.
    #[arg(short = 'r', long)]
    resume: bool,
    /// Keep the input right after the output instead of on the bottom rows.
    #[arg(long)]
    inline: bool,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// Make a failing check pass: the harness runs the check, the model edits.
    Fix {
        /// What to do; the check's failure says the rest.
        #[arg(default_value = "Make the check pass.")]
        task: String,
        /// The check command (detected from the project when left out).
        #[arg(long)]
        check: Option<String>,
        /// Files no edit may touch (globs), besides test files.
        #[arg(long)]
        protect: Vec<String>,
    },
    /// Review the uncommitted changes, else the branch against its base.
    Review {
        /// The branch to compare with (default: the repository's default branch).
        #[arg(long)]
        base: Option<String>,
        /// Run this check first and add its failures to what is reviewed.
        #[arg(long)]
        check: Option<String>,
    },
    /// Serve the project's code index and memory as MCP tools on stdin and stdout.
    Mcp,
    /// Run any flow headless.
    Run {
        #[arg(long, default_value = "auto")]
        flow: String,
        /// Print every event as a JSON line; answer questions with JSON commands on stdin.
        #[arg(long)]
        json: bool,
        #[arg(long)]
        check: Option<String>,
        /// Files no edit or command may change (repeatable glob).
        #[arg(long)]
        protect: Vec<String>,
        task: String,
    },
    /// Run a flow on every task folder of a bench directory, several times.
    Bench {
        dir: PathBuf,
        #[arg(long, default_value_t = 3)]
        runs: usize,
        #[arg(long, default_value = "fix")]
        flow: String,
        /// The tasks' descriptions (default: <dir>/bench.toml).
        #[arg(long)]
        spec: Option<PathBuf>,
        /// Print each run's steps too.
        #[arg(long)]
        verbose: bool,
    },
}

fn main() -> ExitCode {
    theme::use_truecolor(settings::truecolor());
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("kleene: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let root = match &cli.root {
        Some(r) => r.canonicalize().with_context(|| format!("no directory {}", r.display()))?,
        None => std::env::current_dir()?,
    };
    let choices = |check: Option<String>, protect: Vec<String>, mode| settings::Choices {
        root: root.clone(),
        effort: cli.effort,
        context_tokens: cli.context_tokens,
        check,
        protect,
        mode,
        max_agents: cli.agents,
        write_branches: cli.write_branches,
        replay_reasoning: cli.replay_reasoning,
        web: cli.web,
        sandbox: cli.sandbox,
        samples: cli.samples,
        split: !cli.no_split,
    };
    let moved = settings::migrate(&root);
    if cli.command.is_some() {
        for said in &moved {
            eprintln!("{said}");
        }
    }
    let asked = if cli.auto { Mode::Auto } else { Mode::Ask };
    match cli.command {
        None => {
            let config = settings::config(choices(None, Vec::new(), asked));
            let resume = if cli.resume {
                pick_session(&config)?.map(|id| kleene_core::Command::Resume { id: Some(id) })
            } else {
                cli.continue_last.then_some(kleene_core::Command::Resume { id: None })
            };
            ui::run(config, cli.inline, resume, &moved)?;
            Ok(ExitCode::SUCCESS)
        }
        Some(Action::Fix { task, check, protect }) => {
            // The fix flow's model only edits; its edits need no question.
            let mode = if cli.auto { Mode::Auto } else { Mode::AcceptEdits };
            let result = headless::run(settings::config(choices(check, protect, mode)), "fix", &task);
            Ok(exit(result.status))
        }
        Some(Action::Mcp) => {
            kleene_core::mcp::serve_project(&settings::config(choices(None, Vec::new(), asked)))?;
            Ok(ExitCode::SUCCESS)
        }
        Some(Action::Review { base, check }) => {
            let config = settings::config(choices(check, Vec::new(), asked));
            let result = headless::run(config, "review", &review_task(base.as_deref()));
            Ok(exit(result.status))
        }
        Some(Action::Run { flow, json, check, protect, task }) => {
            let config = settings::config(choices(check, protect, asked));
            let result = if json {
                Session::new(config, Vec::new()).run(
                    &flow,
                    &task,
                    &mut JsonLines { mode: asked },
                    &Interrupt::default(),
                )
            } else {
                let result = headless::run(config, &flow, &task);
                println!("{}", result.report());
                result
            };
            Ok(exit(result.status))
        }
        Some(Action::Bench { dir, runs, flow, spec, verbose }) => {
            let base = settings::config(choices(None, Vec::new(), Mode::AcceptEdits));
            let tasks = bench::tasks(&dir, spec.as_deref()).map_err(anyhow::Error::msg)?;
            if tasks.is_empty() {
                bail!("no task folders in {}", dir.display());
            }
            run_bench(&tasks, runs, &flow, verbose, &base)
        }
    }
}

/// The review task; the flow reads its base from "against <base>".
pub fn review_task(base: Option<&str>) -> String {
    match base {
        Some(b) => format!("Review the changes against {b}."),
        None => "Review the changes.".into(),
    }
}

/// Lists the kept conversations and reads the number of one to continue.
fn pick_session(config: &kleene_core::Config) -> Result<Option<String>> {
    let list = config.sessions_dir.as_deref().map(kleene_core::sessions::list).unwrap_or_default();
    if list.is_empty() {
        println!("No kept conversations.");
        return Ok(None);
    }
    for (i, s) in list.iter().take(20).enumerate() {
        println!("{:>2}. {}  ({} messages, {} model calls)", i + 1, s.title, s.messages, s.model_calls);
    }
    print!("Continue which? ");
    std::io::Write::flush(&mut std::io::stdout())?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim().parse::<usize>().ok().and_then(|n| list.get(n.wrapping_sub(1))).map(|s| s.id.clone()))
}

fn exit(status: Status) -> ExitCode {
    if status == Status::Done { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn run_bench(
    tasks: &[bench::BenchTask],
    runs: usize,
    flow: &str,
    verbose: bool,
    base: &kleene_core::Config,
) -> Result<ExitCode> {
    let scratch = settings::scratch();
    let mut trials = Vec::new();
    for task in tasks {
        for attempt in 1..=runs {
            let mut io = Printer::new(Mode::AcceptEdits, !verbose);
            let mut show = |_: kleene_core::agents::AgentId, e: &kleene_core::Event| io.emit(e.clone());
            let t = bench::trial(task, attempt, flow, base, &scratch, &mut show).map_err(anyhow::Error::msg)?;
            let verdict = if t.passed { "pass" } else { "FAIL" };
            println!(
                "{:<12} run {attempt}: {verdict} ({:<9}) {:>6.1}s  {} model calls",
                t.task,
                t.status.word(),
                t.seconds,
                t.model_calls
            );
            trials.push(t);
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    println!("\n{:<12} {:>6} {:>8}  model calls", "task", "passed", "mean");
    let mut all_passed = true;
    for (name, passed, total, mean, calls) in bench::tally(&trials) {
        all_passed &= passed == total;
        let calls: Vec<String> = calls.iter().map(ToString::to_string).collect();
        println!("{name:<12} {:>6} {mean:>7.1}s  {}", format!("{passed}/{total}"), calls.join(","));
    }
    Ok(if all_passed { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

#[cfg(test)]
mod argument_tests {
    use super::{Action, Cli, Parser};

    #[test]
    fn headless_runs_accept_multiple_protected_globs() {
        let cli = Cli::try_parse_from([
            "kleene",
            "run",
            "--flow",
            "work",
            "--protect",
            "tests/*",
            "--protect",
            "schema/*",
            "Implement a feature",
        ])
        .unwrap();
        let Some(Action::Run { protect, .. }) = cli.command else {
            panic!("expected run");
        };
        assert_eq!(protect, ["tests/*", "schema/*"]);
    }
}
