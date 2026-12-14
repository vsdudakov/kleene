//! `kleene`: a coding agent in the terminal, with voice (ADR 0013).
//!
//! - `kleene`: the chat, in the terminal ([`ui`]).
//! - `kleene run "<message>"`: the chat with nobody at the screen ([`headless`]), for scripts and the bench.
//! - `kleene art mcp`, `kleene browser mcp`: kleene's own MCP servers, which a chat starts from this program.
//! - `kleene browser install`, `kleene voice reset|say`: their setup.

mod browser;
mod commands;
mod headless;
mod markdown;
mod render;
mod settings;
mod term;
mod text;
mod theme;
mod ui;
mod voice;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use kleene_core::events::{Mode, Status};
use kleene_core::model::Effort;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[allow(clippy::struct_excessive_bools)]
#[command(name = "kleene", version, about = "A coding agent in the terminal, with voice")]
struct Cli {
    /// The project to work in.
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    /// The model, for the agent and every agent it starts: one the endpoint serves, or claude,
    /// claude:opus, codex, `codex:<model>` run under your own login. Else `KLEENE_MODEL`, else codex.
    #[arg(long, global = true)]
    model: Option<String>,
    /// How hard the model thinks: auto (low, medium where a step needs more), none, minimal, low, medium, high,
    /// xhigh, max.
    #[arg(long, global = true, default_value = "auto")]
    effort: Effort,
    /// The model's context per request, in tokens.
    #[arg(long, global = true, default_value_t = 120_000)]
    context_tokens: usize,
    /// Changes and commands go ahead without asking: how kleene starts unless told to ask.
    #[arg(long, global = true, conflicts_with = "ask")]
    auto: bool,
    /// Ask before every change and every command that may change something (also `"mode": "ask"` in settings).
    #[arg(long, global = true)]
    ask: bool,
    /// Run the model's commands in a sandbox: writes only in the project, temp and caches; no network unless --web.
    #[arg(long, global = true)]
    sandbox: bool,
    /// Let sandboxed commands reach the network.
    #[arg(long, global = true)]
    web: bool,
    /// Continue the most recent conversation.
    #[arg(short = 'c', long = "continue")]
    continue_last: bool,
    /// Pick a kept conversation to continue.
    #[arg(short = 'r', long)]
    resume: bool,
    /// Start with the voice on (`/voice` turns it on and off).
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
    /// The chat with nobody at the screen: each message a turn, in order.
    Run {
        /// Print every event as a JSON line.
        #[arg(long)]
        json: bool,
        /// A further message, sent when the turn before it ends (repeatable).
        #[arg(long = "then", value_name = "MESSAGE")]
        then: Vec<String>,
        message: String,
    },
    /// An artist's tools (pictures, Blender, Unity, the brief a work is accepted on): `mcp` (served as MCP tools).
    Art {
        #[arg(default_value = "mcp")]
        what: String,
    },
    /// Your Chrome as kleene's tools: `install` (how to load the extension) or `mcp` (served as MCP tools).
    Browser {
        #[arg(default_value = "install")]
        what: String,
    },
    /// The voice: `reset` (its template put back), or `say` a text into a sound file.
    Voice {
        what: String,
        text: Option<String>,
        #[arg(long, default_value = "voice.wav")]
        out: PathBuf,
    },
}

fn main() -> ExitCode {
    theme::use_truecolor(settings::truecolor());
    let code = match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("kleene: {e:#}");
            ExitCode::FAILURE
        }
    };
    kleene_core::process::remove_scratch();
    code
}

fn run(cli: Cli) -> Result<ExitCode> {
    match &cli.command {
        Some(Action::Browser { what }) => return browser_command(what),
        Some(Action::Voice { what, text, out }) => return voice_command(what, text.as_deref(), out),
        _ => {}
    }
    let root = match &cli.root {
        Some(r) => r.canonicalize().with_context(|| format!("no directory {}", r.display()))?,
        None => std::env::current_dir()?,
    };
    anyhow::ensure!(root.is_dir(), "{} is not a directory", root.display());
    let moved = settings::migrate(&root);
    // Changes and commands go ahead unless the person asked to be asked: on the command line, or in the settings.
    let auto = cli.auto || !(cli.ask || settings::asks(&root));
    let choices = settings::Choices {
        root: root.clone(),
        model: cli.model.clone(),
        effort: cli.effort,
        context_tokens: cli.context_tokens,
        mode: if auto { Mode::Auto } else { Mode::Ask },
        sandbox: cli.sandbox,
        web: cli.web,
    };
    match cli.command {
        None => {
            let setup = settings::setup(&choices);
            let resume = if cli.resume {
                pick_session(&setup)?.map(ui::Resume::Chosen)
            } else {
                cli.continue_last.then_some(ui::Resume::Latest)
            };
            ui::run(setup, cli.inline, resume, &moved, (settings::voice(), cli.voice))?;
            Ok(ExitCode::SUCCESS)
        }
        Some(Action::Run { json, then, message }) => {
            for said in &moved {
                eprintln!("{said}");
            }
            let messages: Vec<String> = std::iter::once(message).chain(then).collect();
            // (What it did is printed as it goes, its end included.)
            let result = headless::run(settings::setup(&choices), &messages, json)
                .context("the run's output could not be written")?;
            Ok(if result.status == Status::Done { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Some(Action::Art { what }) => art_command(&what, &choices),
        Some(Action::Browser { .. } | Action::Voice { .. }) => Ok(ExitCode::SUCCESS),
    }
}

/// `kleene art mcp`: the artist's tools, for the project at the root, served to the chat that started it.
fn art_command(what: &str, choices: &settings::Choices) -> Result<ExitCode> {
    match what {
        "mcp" => {
            kleene_art::serve::configure(&settings::files(&choices.root));
            kleene_art::serve::serve(&choices.root, std::io::stdin().lock(), std::io::stdout().lock())?;
        }
        other => anyhow::bail!("`kleene art {other}`: it is `kleene art mcp`"),
    }
    Ok(ExitCode::SUCCESS)
}

fn browser_command(what: &str) -> Result<ExitCode> {
    match what {
        "mcp" => browser::serve(std::io::stdin().lock(), std::io::stdout().lock())?,
        "install" => {
            for said in browser::install(&settings::config_dir().join("settings.json")).map_err(anyhow::Error::msg)? {
                println!("{said}");
            }
        }
        other => anyhow::bail!("`kleene browser {other}`: it is `kleene browser install` or `mcp`"),
    }
    Ok(ExitCode::SUCCESS)
}

fn voice_command(what: &str, text: Option<&str>, out: &std::path::Path) -> Result<ExitCode> {
    match (what, text) {
        ("reset", None) => {
            for said in settings::install_voice().map_err(anyhow::Error::msg)? {
                println!("{said}");
            }
        }
        ("say", Some(text)) => {
            voice::say_to(&settings::voice(), text, out, &mut |said| println!("{said}")).map_err(anyhow::Error::msg)?;
            println!("{}", out.display());
        }
        _ => anyhow::bail!("it is `kleene voice reset` or `kleene voice say \"a text\" [--out file.wav]`"),
    }
    Ok(ExitCode::SUCCESS)
}

/// Lists the kept conversations and reads the number of one to continue.
fn pick_session(setup: &kleene_core::chat::Setup) -> Result<Option<String>> {
    let list = setup.sessions_dir.as_deref().map(kleene_core::sessions::list).unwrap_or_default();
    if list.is_empty() {
        println!("No kept conversations.");
        return Ok(None);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_takes_its_further_messages_in_order() {
        let cli = Cli::try_parse_from(["kleene", "run", "--json", "--then", "and post it", "fix it"]).unwrap();
        let Some(Action::Run { json, then, message }) = cli.command else { panic!("expected run") };
        assert!(json);
        assert_eq!((message.as_str(), then), ("fix it", vec!["and post it".to_string()]));
    }

    #[test]
    fn what_cannot_be_done_is_refused_before_anything_is_written() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("README.md");
        std::fs::write(&file, "a file").unwrap();
        let fails = |args: &[&str]| run(Cli::try_parse_from(args).unwrap()).unwrap_err().to_string();
        assert!(fails(&["kleene", "--root", file.to_str().unwrap(), "art"]).contains("is not a directory"));
        assert!(fails(&["kleene", "voice", "rest"]).contains("kleene voice reset"));
        assert!(fails(&["kleene", "--root", tmp.path().to_str().unwrap(), "art", "rest"]).contains("kleene art mcp"));
    }
}
