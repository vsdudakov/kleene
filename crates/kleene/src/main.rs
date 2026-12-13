//! `kleene`: a terminal coding agent for small local models.

mod browser;
mod headless;
mod markdown;
mod render;
mod settings;
mod term;
mod text;
mod theme;
mod ui;
mod voice;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use headless::Printer;
use kleene_core::Io;
use kleene_core::events::Status;
use kleene_core::model::Effort;
use kleene_core::{Mode, bench};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[allow(clippy::struct_excessive_bools)]
#[command(name = "kleene", version, about = "A coding agent for small local models")]
struct Cli {
    /// The project to work in.
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    /// The model: one the endpoint serves, or an agent run headless under your own login: claude, claude:opus, codex, `codex:<model>`. Else `KLEENE_MODEL`, else codex.
    #[arg(long, global = true)]
    model: Option<String>,
    /// The model that reviews a finished change in place of the one that made it (`--model claude --reviewer codex`). Else `KLEENE_REVIEWER`.
    #[arg(long, global = true)]
    reviewer: Option<String>,
    /// Default reasoning effort: none, minimal, low, medium, high, xhigh, max. Flows may choose per stage.
    #[arg(long, global = true, default_value = "medium")]
    effort: Effort,
    /// The model's context per request, in tokens.
    #[arg(long, global = true, default_value_t = 120_000)]
    context_tokens: usize,
    /// Edits and commands go ahead without asking: how kleene starts unless told to ask.
    #[arg(long, global = true, conflicts_with = "ask")]
    auto: bool,
    /// Ask before every edit and every command that may change something (also `"mode": "ask"` in settings.json).
    #[arg(long, global = true)]
    ask: bool,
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
    /// How many agents run at once (the local server serves 24 streams).
    #[arg(long, global = true, default_value_t = 24)]
    agents: usize,
    /// Isolated changing branches at once (each in its own copy, merged and checked after).
    #[arg(long, global = true, default_value_t = 4)]
    write_branches: usize,
    /// Maximum model calls in a task, shared by its subprocesses. Tokens are not capped across calls.
    #[arg(long, global = true, default_value = "128")]
    max_model_calls: std::num::NonZeroUsize,
    /// Timeout of an individual shell or MCP call, in seconds.
    #[arg(long, global = true, default_value = "120")]
    tool_timeout: std::num::NonZeroU64,
    /// Timeout of an individual verification command, in seconds.
    #[arg(long, global = true, default_value = "900")]
    check_timeout: std::num::NonZeroU64,
    /// Continue the most recent conversation.
    #[arg(short = 'c', long = "continue")]
    continue_last: bool,
    /// Pick a kept conversation to continue.
    #[arg(short = 'r', long)]
    resume: bool,
    /// Start with the voice on (`/voice` turns it on and off): say a model's name, «Клод» or «Кодекс», then what to do.
    #[arg(long)]
    voice: bool,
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
    /// Review a described process, local diff, or GitHub PR through MCP.
    Review {
        /// Description of code to review, or a GitHub PR URL. Defaults to changes.
        #[arg(conflicts_with = "base")]
        task: Option<String>,
        /// The branch to compare with (default: the repository's default branch).
        #[arg(long)]
        base: Option<String>,
        /// Run this check first and add its failures to what is reviewed.
        #[arg(long)]
        check: Option<String>,
    },
    /// Investigate a described bug without publishing edits.
    Spike { task: String },
    /// Implement a feature, verify it and review the result.
    Implement {
        task: String,
        #[arg(long)]
        check: Option<String>,
        #[arg(long)]
        protect: Vec<String>,
    },
    /// Perform the requested Git operation through configured MCP clients.
    Git { task: String },
    /// Query or operate a configured MCP service.
    Service { task: String },
    /// Serve the project's code index and memory as MCP tools on stdin and stdout.
    Mcp,
    /// Your Chrome as MCP tools for kleene (tabs, reading, clicking, typing, screenshots), through kleene's
    /// extension. `kleene browser install` names it in your settings and says how to load the extension.
    Browser {
        /// `install`; nothing serves the tools on stdin and stdout (as kleene starts it).
        what: Option<String>,
    },
    /// The voice's template put back as it came (`reset`).
    Voice {
        /// `reset`, or `say` with a text: it is said into a sound file, to hear a voice or a rule of speech.
        what: String,
        text: Option<String>,
        /// Where `say` writes the sound.
        #[arg(long, default_value = "voice.wav")]
        out: PathBuf,
    },
    /// The workflows there are (`list`), or their templates put back as they came (`reset`).
    Flows {
        #[arg(default_value = "list")]
        what: String,
    },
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
        /// A further message of the same session, sent when the turn before it ends (repeatable).
        #[arg(long = "then", value_name = "MESSAGE")]
        then: Vec<String>,
        task: String,
    },
    /// Run a flow on every task folder of a bench directory, several times.
    Bench {
        dir: PathBuf,
        /// How many times each task is run (at least once).
        #[arg(long, default_value = "3")]
        runs: std::num::NonZeroUsize,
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

/// `kleene flows`: what there is to choose and run, by category, and where each comes from.
fn flows_command(what: &str, dir: &std::path::Path, root: &std::path::Path) -> anyhow::Result<ExitCode> {
    match what {
        "reset" => {
            for said in kleene_core::flow::install(dir, true).map_err(anyhow::Error::msg)? {
                println!("{said}");
            }
            println!("The templates are in {} as they came.", dir.display());
        }
        "list" => {
            for said in kleene_core::flow::install(dir, false).map_err(anyhow::Error::msg)? {
                println!("{said}");
            }
            let library = kleene_core::flow::Library::new(vec![root.join(".kleene/flows"), dir.to_path_buf()]);
            let mut category = None;
            for flow in library.catalog() {
                if category.as_ref() != Some(&flow.category) {
                    println!("\n{}", if flow.category.is_empty() { "(no category)" } else { &flow.category });
                    category = Some(flow.category.clone());
                }
                let about = flow.description.as_deref().unwrap_or("run by name only: it is not chosen for a request");
                let about: String = about.chars().take(110).collect();
                println!("  {:<12} {about}", flow.name);
            }
            println!("\nYours: {}. A project's own: <project>/.kleene/flows.", dir.display());
        }
        other => anyhow::bail!("`kleene flows {other}`: it is `kleene flows list` or `kleene flows reset`"),
    }
    Ok(ExitCode::SUCCESS)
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
    // (The browser's server needs no project, settings or session: kleene starts it as a program.)
    if let Some(Action::Browser { what }) = &cli.command {
        match what.as_deref() {
            None | Some("serve") => {
                browser::serve(std::io::stdin().lock(), std::io::stdout().lock())?;
            }
            Some("install") => {
                let home =
                    std::env::var_os("HOME").map_or_else(|| std::path::PathBuf::from("."), std::path::PathBuf::from);
                for said in browser::install(&home.join(".config/kleene/settings.json")).map_err(anyhow::Error::msg)? {
                    println!("{said}");
                }
            }
            Some(other) => {
                anyhow::bail!("`kleene browser {other}`: it is `kleene browser install`, or `kleene browser` alone")
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    let root = match &cli.root {
        Some(r) => r.canonicalize().with_context(|| format!("no directory {}", r.display()))?,
        None => std::env::current_dir()?,
    };
    // (A file is no project: `--root README.md voice reset` reset the voice and said nothing.)
    anyhow::ensure!(root.is_dir(), "{} is not a directory", root.display());
    // (What cannot be done is said before anything is moved or written: a mistyped `voice rest` moved
    // the old settings folder and then failed.)
    if let Some(Action::Flows { what }) = &cli.command {
        anyhow::ensure!(
            matches!(what.as_str(), "list" | "reset"),
            "`kleene flows {what}`: it is `kleene flows list` or `kleene flows reset`"
        );
    }
    if let Some(Action::Voice { what, text, .. }) = &cli.command {
        anyhow::ensure!(
            matches!((what.as_str(), text), ("reset", None) | ("say", Some(_))),
            "it is `kleene voice reset` or `kleene voice say \"a text\" [--out file.wav]`"
        );
    }
    let choices = |check: Option<String>, protect: Vec<String>, mode| settings::Choices {
        root: root.clone(),
        model: cli.model.clone(),
        reviewer: cli.reviewer.clone(),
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
        limits: kleene_core::Limits {
            model_calls: cli.max_model_calls.get(),
            max_transitions: cli.max_model_calls.get().saturating_mul(4),
            shell_timeout: std::time::Duration::from_secs(cli.tool_timeout.get()),
            check_timeout: std::time::Duration::from_secs(cli.check_timeout.get()),
            ..Default::default()
        },
    };
    // (A folder that could not be moved is said with the ones that were: its settings are not read.)
    let mut moved = settings::migrate(&root);
    // The workflows are a person's own files: the ones this program carries are written out, once.
    let flows = settings::flows_dir();
    // (These two are answered before a session is made: what the move said, a failure too, is said before them.)
    if matches!(cli.command, Some(Action::Flows { .. } | Action::Voice { .. })) {
        for said in &moved {
            eprintln!("{said}");
        }
    }
    if let Some(Action::Flows { what }) = &cli.command {
        return flows_command(what, &flows, &root);
    }
    if let Some(Action::Voice { what, text, out }) = &cli.command {
        match (what.as_str(), text) {
            ("reset", None) => {
                for said in settings::install_voice(true).map_err(anyhow::Error::msg)? {
                    println!("{said}");
                }
            }
            ("say", Some(text)) => {
                for said in settings::install_voice(false).map_err(anyhow::Error::msg)? {
                    println!("{said}");
                }
                voice::say_to(&settings::voice(), text, out, &mut |said| println!("{said}"))
                    .map_err(anyhow::Error::msg)?;
                println!("{}", out.display());
            }
            _ => anyhow::bail!("it is `kleene voice reset` or `kleene voice say \"a text\" [--out file.wav]`"),
        }
        return Ok(ExitCode::SUCCESS);
    }
    match settings::install_voice(false) {
        Ok(said) => moved.extend(said),
        Err(e) => moved.push(format!("The voice could not be written out ({e}).")),
    }
    match kleene_core::flow::install(&flows, false) {
        Ok(said) => moved.extend(said),
        Err(e) => moved.push(format!("The workflows could not be written out ({e}): the built-in ones are used.")),
    }
    if cli.command.is_some() {
        for said in &moved {
            eprintln!("{said}");
        }
    }
    // Changes and commands go ahead unless the person asked to be asked: on the command line, or in the settings.
    let auto = cli.auto || !(cli.ask || settings::asks(&root));
    let asked = if auto { Mode::Auto } else { Mode::Ask };
    match cli.command {
        None => {
            let config = settings::config(choices(None, Vec::new(), asked));
            let resume = if cli.resume {
                pick_session(&config)?.map(|id| kleene_core::Command::Resume { id: Some(id) })
            } else {
                cli.continue_last.then_some(kleene_core::Command::Resume { id: None })
            };
            ui::run(config, cli.inline, resume, &moved, (settings::voice(), cli.voice))?;
            Ok(ExitCode::SUCCESS)
        }
        Some(Action::Fix { task, check, protect }) => {
            // The fix flow's model only edits; its edits need no question.
            let mode = unattended(auto, cli.ask);
            let result = headless::run(settings::config(choices(check, protect, mode)), "fix", &task, &[]);
            Ok(exit(result.status))
        }
        Some(Action::Implement { task, check, protect }) => {
            let mode = unattended(auto, cli.ask);
            let result = headless::run(settings::config(choices(check, protect, mode)), "implement", &task, &[]);
            Ok(exit(result.status))
        }
        Some(action @ (Action::Spike { .. } | Action::Git { .. } | Action::Service { .. })) => {
            let (flow, task) = match action {
                Action::Spike { task } => ("spike", task),
                Action::Git { task } => ("git", task),
                Action::Service { task } => ("service", task),
                _ => unreachable!(),
            };
            let result = headless::run(settings::config(choices(None, Vec::new(), asked)), flow, &task, &[]);
            Ok(exit(result.status))
        }
        // (Answered before the session was made.)
        Some(Action::Flows { .. } | Action::Voice { .. } | Action::Browser { .. }) => Ok(ExitCode::SUCCESS),
        Some(Action::Mcp) => {
            kleene_core::mcp::serve_project(&settings::config(choices(None, Vec::new(), asked)))?;
            Ok(ExitCode::SUCCESS)
        }
        Some(Action::Review { task, base, check }) => {
            let config = settings::config(choices(check, Vec::new(), asked));
            let request = task.unwrap_or_else(|| review_task(base.as_deref()));
            let result = headless::run(config, "review", &request, &[]);
            Ok(exit(result.status))
        }
        Some(Action::Run { flow, json, check, protect, then, task }) => {
            let config = settings::config(choices(check, protect, asked));
            let result = if json {
                headless::run_json(config, &flow, &task, &then).context("the run's JSON output could not be written")?
            } else {
                let result = headless::run(config, &flow, &task, &then);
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
            run_bench(&tasks, runs.get(), &flow, verbose, &base)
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
    // (What may be chosen is what was shown: 21 opened a conversation that was not in the list.)
    let list = &list[..list.len().min(20)];
    for (i, s) in list.iter().enumerate() {
        println!("{:>2}. {}  ({} messages, {} model calls)", i + 1, s.title, s.messages, s.model_calls);
    }
    print!("Continue which? ");
    std::io::Write::flush(&mut std::io::stdout())?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim().parse::<usize>().ok().and_then(|n| list.get(n.wrapping_sub(1))).map(|s| s.id.clone()))
}

/// How a run with nobody at the screen may act. Its edits need no question, since editing is what was
/// asked: unless the person wrote `--ask` on this very command line, and then they are asked.
fn unattended(auto: bool, asked: bool) -> Mode {
    match (auto, asked) {
        (true, _) => Mode::Auto,
        (false, true) => Mode::Ask,
        (false, false) => Mode::AcceptEdits,
    }
}

fn exit(status: Status) -> ExitCode {
    if status == Status::Done { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// The bench's folder of copies, which this run made: removed when the run is over.
struct Scratch(PathBuf);

impl Scratch {
    /// Removed now, at the run's ordinary end.
    ///
    /// # Errors
    /// It could not be removed: the folder and why.
    fn remove(mut self) -> Result<(), String> {
        // (Taken: its drop has nothing left to remove.)
        let dir = std::mem::take(&mut self.0);
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // (A run that ends early says its own error, not this one.)
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn run_bench(
    tasks: &[bench::BenchTask],
    runs: usize,
    flow: &str,
    verbose: bool,
    base: &kleene_core::Config,
) -> Result<ExitCode> {
    // (A folder of this run alone, made new: it is removed however the run ends, and nothing else is.)
    let scratch = Scratch(settings::scratch().context("no folder for the bench's copies")?);
    let mut trials = Vec::new();
    for task in tasks {
        for attempt in 1..=runs {
            let mut io = Printer::new(Mode::AcceptEdits, !verbose);
            let mut show = |_: kleene_core::agents::AgentId, e: &kleene_core::Event| io.emit(e.clone());
            let t = bench::trial(task, attempt, flow, base, &scratch.0, &mut show).map_err(anyhow::Error::msg)?;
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
    if let Err(why) = scratch.remove() {
        eprintln!("kleene: the bench's folder of copies could not be removed ({why})");
    }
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
    fn a_run_with_nobody_at_the_screen_asks_only_when_told_to_on_its_command_line() {
        use super::{Mode, unattended};
        assert!(matches!(unattended(true, true), Mode::Auto));
        assert!(matches!(unattended(false, true), Mode::Ask));
        assert!(matches!(unattended(false, false), Mode::AcceptEdits));
    }

    #[test]
    fn what_cannot_be_done_is_refused_before_anything_is_moved_or_written() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("README.md");
        std::fs::write(&file, "a file").unwrap();
        let at = |args: &[&str]| {
            let mut all = vec!["kleene", "--root"];
            all.extend(args);
            super::run(Cli::try_parse_from(all).unwrap()).unwrap_err().to_string()
        };
        assert!(at(&[file.to_str().unwrap(), "voice", "reset"]).contains("is not a directory"));
        let dir = tmp.path().to_str().unwrap();
        assert!(at(&[dir, "voice", "rest"]).contains("kleene voice reset"));
        assert!(at(&[dir, "flows", "rest"]).contains("kleene flows list"));
    }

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

    #[test]
    fn write_branches_is_taken_after_the_subcommand_as_the_bench_runner_passes_it() {
        let cli = Cli::try_parse_from(["kleene", "run", "--flow", "work", "--json", "--write-branches", "2", "A task"])
            .unwrap();
        assert_eq!(cli.write_branches, 2);
        let cli = Cli::try_parse_from(["kleene", "--write-branches", "3", "run", "A task"]).unwrap();
        assert_eq!(cli.write_branches, 3);
        assert_eq!(Cli::try_parse_from(["kleene", "run", "A task"]).unwrap().write_branches, 4);
    }

    #[test]
    fn a_bench_of_zero_runs_is_refused_and_three_is_the_number_unless_said() {
        assert!(Cli::try_parse_from(["kleene", "bench", "tasks", "--runs", "0"]).is_err());
        let Some(Action::Bench { runs, .. }) = Cli::try_parse_from(["kleene", "bench", "tasks"]).unwrap().command
        else {
            panic!("expected bench");
        };
        assert_eq!(runs.get(), 3);
    }

    #[test]
    fn the_benchs_folder_is_removed_with_its_owner_and_nothing_beside_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        let kept = tmp.path().join("kept");
        std::fs::create_dir(&kept).unwrap();
        let scratch = super::Scratch(crate::settings::scratch_in(tmp.path()).unwrap());
        let made = scratch.0.clone();
        std::fs::write(made.join("copy"), "x").unwrap();
        drop(scratch);
        assert!(!made.exists() && kept.is_dir());
    }

    #[test]
    fn the_benchs_folder_removed_at_the_end_says_a_failure_with_its_path() {
        let tmp = tempfile::tempdir().unwrap();
        let scratch = super::Scratch(crate::settings::scratch_in(tmp.path()).unwrap());
        let made = scratch.0.clone();
        std::fs::write(made.join("copy"), "x").unwrap();
        assert_eq!(scratch.remove(), Ok(()));
        assert!(!made.exists() && tmp.path().is_dir());
        // (Gone already: it cannot be removed, and that is said, not passed over.)
        let why = super::Scratch(made.clone()).remove().unwrap_err();
        assert!(why.starts_with(&format!("{}: ", made.display())), "{why}");
    }
}
