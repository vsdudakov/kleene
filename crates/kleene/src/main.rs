//! `kleene`: a coding agent in the terminal, with voice (ADR 0003).
//!
//! - `kleene`: the chat, in the terminal ([`ui`]).
//! - `kleene run "<message>"`: the chat with nobody at the screen ([`headless`]), for scripts and the bench.
//! - `kleene art mcp`, `kleene browser mcp`: kleene's own MCP servers, which a chat starts from this program.
//! - `kleene browser install`, `kleene voice reset|say`: their setup.

mod browser;
mod commands;
mod glibc;
mod headless;
mod markdown;
mod render;
mod settings;
mod term;
mod text;
mod theme;
mod ui;
mod update;
mod voice;

use anyhow::{Context, Result};
use clap::builder::styling::{Ansi256Color, Style, Styles};
use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{ArgAction, Parser, Subcommand};
use kleene_core::events::{Mode, Status};
use kleene_core::model::Effort;
use std::path::PathBuf;
use std::process::ExitCode;

/// The help's colours: kleene's teal for headings and flags, grey for placeholders (256-colour, so every
/// terminal shows them; clap leaves them out where colour is off or the output is not a terminal).
fn help_styles() -> Styles {
    let teal = Style::new().fg_color(Some(Ansi256Color(37).into()));
    Styles::styled()
        .header(teal.bold())
        .usage(teal.bold())
        .literal(Style::new().fg_color(Some(Ansi256Color(116).into())).bold())
        .placeholder(Style::new().fg_color(Some(Ansi256Color(245).into())))
        .valid(Style::new().fg_color(Some(Ansi256Color(114).into())))
        .invalid(Style::new().fg_color(Some(Ansi256Color(221).into())))
        .error(Style::new().fg_color(Some(Ansi256Color(203).into())).bold())
}

const HELP_TEMPLATE: &str = "\
{name} {version} \u{2014} {about}

{usage-heading} {usage}

{all-args}{after-help}";

const EXAMPLES: &str = "\
Examples:
  kleene                              Chat in this folder
  kleene -c                           Continue the last chat
  kleene --model claude:opus          Chat with Claude Opus, under your own login
  kleene run \"fix the failing test\"   One task, no one at the screen
  kleene browser install [firefox]    Load the extension in Chrome, or in Firefox";

/// A command that takes none of the chat's options: its own arguments, and nothing else (`{options}` would list
/// every option of the chat, which it ignores).
const SUB_TEMPLATE: &str = "\
{about}

{usage-heading} {usage}

{positionals}{after-help}
";

const EFFORTS: [&str; 8] = ["auto", "none", "minimal", "low", "medium", "high", "xhigh", "max"];

#[derive(Parser)]
#[allow(clippy::struct_excessive_bools)]
#[command(
    name = "kleene",
    version,
    about = "a coding agent in the terminal, with voice",
    help_template = HELP_TEMPLATE,
    after_help = EXAMPLES,
    styles = help_styles(),
    max_term_width = 100,
    disable_help_subcommand = true,
    disable_help_flag = true,
    disable_version_flag = true
)]
struct Cli {
    /// claude, claude:opus, codex, codex:<model>, cursor, cursor:<model>, or a model your endpoint serves
    // (The long help is an attribute, not a doc paragraph: rustdoc's backticks would show in the terminal.)
    #[arg(
        long,
        global = true,
        value_name = "MODEL",
        help_heading = "Model",
        long_help = "claude, claude:opus, codex, codex:<model>, cursor, cursor:<model>, or a model your endpoint \
                     serves\n\n\
                     claude, codex and cursor alone (or :auto) choose one of their models for each request; \
                     claude:default, codex:default and cursor:default are the model the agent itself picks; \
                     cursor:<model> is one of cursor-agent --list-models. \
                     Used by the agent and every agent it starts; claude, codex and cursor run under your own \
                     login. Unset: $KLEENE_MODEL, else codex."
    )]
    model: Option<String>,
    /// How hard the model thinks: auto, or none … max
    ///
    /// none, minimal, low, medium, high, xhigh or max; auto is low, and medium where a step needs more.
    #[arg(
        long,
        global = true,
        default_value = "auto",
        value_name = "LEVEL",
        hide_possible_values = true,
        value_parser = PossibleValuesParser::new(EFFORTS).map(|s| s.parse::<Effort>().unwrap_or(Effort::Auto)),
        help_heading = "Model"
    )]
    effort: Effort,
    /// Context per request, in tokens
    ///
    /// Unset: 120,000, and 200,000 with Claude Code, Codex or Cursor's agent as the model.
    #[arg(long, global = true, value_name = "N", help_heading = "Model")]
    context_tokens: Option<usize>,
    /// Changes and commands go ahead without asking (the default)
    #[arg(long, global = true, conflicts_with_all = ["ask", "permission_mode"], help_heading = "Permissions")]
    auto: bool,
    /// Ask before every change, and every command that may change something: manual mode
    #[arg(long, global = true, conflicts_with = "permission_mode", help_heading = "Permissions")]
    ask: bool,
    /// What goes ahead without asking: manual, acceptEdits, plan or auto
    ///
    /// manual asks before every change and command; acceptEdits asks before commands; plan changes nothing and
    /// presents a plan to approve; auto (the default) asks before a push, a post and what cannot be undone.
    /// Shift+Tab changes it as you work. Also "mode" in the settings.
    #[arg(long, global = true, value_name = "MODE", help_heading = "Permissions")]
    permission_mode: Option<Mode>,
    /// Run commands in a sandbox: writes only in the project, temp and caches
    ///
    /// No network unless --web (on Windows the network is not cut).
    #[arg(long, global = true, help_heading = "Permissions")]
    sandbox: bool,
    /// Let sandboxed commands reach the network
    #[arg(long, global = true, help_heading = "Permissions")]
    web: bool,
    /// The project to work in [default: this folder]
    #[arg(long, global = true, value_name = "DIR", help_heading = "Session")]
    root: Option<PathBuf>,
    /// Continue the last chat
    #[arg(short = 'c', long = "continue", help_heading = "Session")]
    continue_last: bool,
    /// Continue a kept chat: the one with this id, or one picked from a list
    #[arg(short = 'r', long, value_name = "ID", num_args = 0..=1, default_missing_value = "", help_heading = "Session")]
    resume: Option<String>,
    /// Start with the voice on (Ctrl+F or /voice toggles it)
    #[arg(long, help_heading = "Display")]
    voice: bool,
    /// Keep the input right after the output, not on the bottom rows
    #[arg(long, help_heading = "Display")]
    inline: bool,
    /// Print help (more with --help)
    #[arg(short = 'h', long, global = true, action = ArgAction::Help, help_heading = "Other")]
    help: Option<bool>,
    /// Print the version
    #[arg(short = 'V', long, action = ArgAction::Version, help_heading = "Other")]
    version: Option<bool>,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// One task with no one at the screen: each message a turn, in order
    Run {
        /// Continue a kept chat by its ID
        #[arg(long = "resume", value_name = "ID")]
        resume: Option<String>,
        /// Print every event as a JSON line
        #[arg(long)]
        json: bool,
        /// Read commands as JSON lines on stdin (answers to questions, stop, messages, flows) and print every event
        /// as a JSON line: a program answers what a person would
        #[arg(long)]
        commands: bool,
        /// A further message, sent when the turn before it ends (repeatable)
        #[arg(long = "then", value_name = "MESSAGE")]
        then: Vec<String>,
        /// The most model calls the work on one message may take; then it stops, and the run fails
        // (The long help is an attribute, not a doc paragraph: rustdoc's backticks would show in the terminal.)
        #[arg(
            long,
            value_name = "N",
            value_parser = settings::max_turns,
            long_help = "The most model calls the work on one message may take; then it stops, and the run fails\n\n\
                         A model call is what Claude Code names a turn. The calls of the background agents count \
                         too. Each message (--then, a say of --commands) has N again. The turn ends as stopped, \
                         with stop \"max_turns\" in its turn_finished, and the run exits with 1. Also \
                         $KLEENE_MAX_TURNS, and \"max_turns\" in the settings."
        )]
        max_turns: Option<u32>,
        /// The most dollars the run's model calls may cost; then it stops, and the run fails
        #[arg(
            long,
            value_name = "USD",
            value_parser = settings::max_budget_usd,
            long_help = "The most dollars the run's model calls may cost; then it stops, and the run fails\n\n\
                         Counted from what each model call says it cost, the background agents' too, over all the \
                         messages of the run; the call that passes the budget is the last. Claude Code says its \
                         cost (claude, claude:<model>), and keeps to what is left within its own turn; Codex, \
                         Cursor and most endpoints tell tokens only: with them the run says at its start that \
                         the budget cannot bound it, and nothing is priced in their place. The turn ends as \
                         stopped, with stop \"max_budget_usd\", and the run exits with 1. Also \
                         $KLEENE_MAX_BUDGET_USD, and \"max_budget_usd\" in the settings."
        )]
        max_budget_usd: Option<f64>,
        /// The first message; `-` reads it from stdin, to its end (not with --commands, whose stdin is commands)
        message: String,
    },
    /// The artist's tools (Blender, pictures, Unity) served over MCP, or the project's assets checked for a build
    #[command(help_template = SUB_TEMPLATE, override_usage = "kleene art [mcp|check|install [blender|godot|unity]]")]
    Art {
        /// `mcp`: serve the tools over MCP. `check`: measure every asset the rules of .kleene/art.json name,
        /// list those that break one, and fail when any does. `install`: put kleene's bridge into your Blender, or
        /// into the Godot or Unity project here, so that kleene sees and works in the one you have open
        #[arg(default_value = "mcp", value_parser = ["mcp", "check", "install"], value_name = "mcp|check|install", hide_possible_values = true)]
        what: String,
        /// For `install`: the program the bridge is for (godot, unity: a plugin, a package of the project at the root)
        #[arg(
            default_value = "blender",
            value_parser = ["blender", "godot", "unity"],
            value_name = "blender|godot|unity",
            hide_possible_values = true,
            hide_default_value = true
        )]
        program: String,
    },
    /// Your browser as kleene's tools: install the extension, or serve it over MCP
    #[command(help_template = SUB_TEMPLATE, override_usage = "kleene browser [install [chrome|firefox]|mcp]")]
    Browser {
        /// install: how to load the extension · mcp: serve it over MCP
        #[arg(
            default_value = "install",
            value_parser = ["install", "mcp"],
            value_name = "install|mcp",
            hide_possible_values = true,
            hide_default_value = true
        )]
        what: String,
        /// The browser the extension is for
        #[arg(
            default_value = "chrome",
            value_parser = ["chrome", "firefox"],
            value_name = "chrome|firefox",
            hide_possible_values = true,
            hide_default_value = true
        )]
        browser: String,
    },
    /// The voice: put its template back, or say a text into a sound file
    #[command(
        help_template = SUB_TEMPLATE,
        override_usage = "kleene voice reset\n       kleene voice say <TEXT> [--out <FILE>]",
        after_help = "  --out <FILE>  The sound file say writes [default: voice.wav]"
    )]
    Voice {
        /// reset: put the voice's template back · say: speak TEXT into --out
        #[arg(value_parser = ["reset", "say"], value_name = "reset|say", hide_possible_values = true)]
        what: String,
        /// What to say
        text: Option<String>,
        /// The sound file to write
        #[arg(long, default_value = "voice.wav", value_name = "FILE")]
        out: PathBuf,
    },
}

/// Ended by a signal (the terminal closed, `kill`, Ctrl+C with no one at the screen), kleene ends as it does itself:
/// the commands it runs are stopped, and its scratch folder removed. Each command is in a process group of its own,
/// which the signal does not reach: left alone, a server it started would run on, on a port the next kleene wants.
#[cfg(unix)]
fn end_on_signals() {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGHUP, SIGINT, SIGTERM]) else { return };
    std::thread::spawn(move || {
        if let Some(signal) = signals.forever().next() {
            kleene_core::process::stop_all();
            kleene_core::process::remove_scratch();
            // (As the shell says of a program a signal ended.)
            std::process::exit(128 + signal);
        }
    });
}

/// No such signals outside Unix: nothing to do.
#[cfg(not(unix))]
fn end_on_signals() {}

/// Runs kleene and, however it ended, stops its commands and removes its scratch folder.
fn main() -> ExitCode {
    kleene_core::sandbox::enter();
    end_on_signals();
    theme::use_truecolor(settings::truecolor());
    let code = match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("kleene: {e:#}");
            ExitCode::FAILURE
        }
    };
    kleene_core::process::stop_all();
    kleene_core::process::remove_scratch();
    update::start_again();
    code
}

/// Does what the command line asks: a subcommand, a run with nobody at the screen, or the chat.
///
/// # Errors
///
/// When the folder is not there, a setting does not read, or what was asked fails.
fn run(cli: Cli) -> Result<ExitCode> {
    match &cli.command {
        Some(Action::Browser { what, browser }) => return browser_command(what, browser),
        Some(Action::Voice { what, text, out }) => return voice_command(what, text.as_deref(), out),
        _ => {}
    }
    let root = match &cli.root {
        Some(r) => r.canonicalize().with_context(|| format!("no directory {}", r.display()))?,
        None => std::env::current_dir()?,
    };
    anyhow::ensure!(root.is_dir(), "{} is not a directory", root.display());
    // (Asked before anything of the folder is read or moved: a no leaves it as it was.)
    let said_yes = cli.command.is_none() && !settings::trusted(&root);
    if said_yes && !ask_trust(&root)? {
        return Ok(ExitCode::FAILURE);
    }
    let moved = settings::migrate(&root);
    // (The yes is kept after the old folders are moved: kept first, it would make the folder they move to.)
    if said_yes && settings::keeps_trust(&root) {
        settings::trust(&root).map_err(anyhow::Error::msg)?;
    }
    settings::sound(&root).map_err(anyhow::Error::msg)?;
    // Changes and commands go ahead unless the person asked to be asked: on the command line, or in the settings.
    let mode = match cli.permission_mode {
        Some(mode) => mode,
        None if cli.auto => Mode::Auto,
        None if cli.ask => Mode::Manual,
        None => settings::mode(&root).map_err(anyhow::Error::msg)?.unwrap_or(Mode::Auto),
    };
    let mut choices = settings::Choices {
        root: root.clone(),
        model: cli.model.clone(),
        endpoint: None,
        effort: cli.effort,
        context_tokens: cli.context_tokens,
        mode,
        sandbox: cli.sandbox,
        web: cli.web,
    };
    let mut moved = moved;
    if let Err(why) = settings::search() {
        moved.push(why);
    }
    if !settings::in_git(&root) {
        moved.push(NOT_GIT.into());
    }
    match cli.command {
        None => {
            // (No model named anywhere: kleene asks once, and keeps the answer.)
            if !settings::model_named(&choices) && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                let base_url = settings::base_url(&settings::files(&root));
                if let Some(ui::Picked { model, endpoint }) = ui::choose_model(&base_url)? {
                    let kept = endpoint.as_ref().map(|(url, key)| (url.as_str(), key.as_ref()));
                    if let Err(why) = settings::keep_model(&model, kept) {
                        moved.push(format!("Not kept for the next start: {why}"));
                    }
                    (choices.model, choices.endpoint) = (Some(model), endpoint);
                }
            }
            // (After an update: the bridges an older kleene installed are this one's, with nothing to run.)
            moved.extend(kleene_art::refresh_bridges(&root));
            let setup = settings::setup(&choices);
            let resume = match cli.resume {
                Some(id) if id.is_empty() => pick_session(&setup)?.map(ui::Resume::Chosen),
                Some(id) => Some(ui::Resume::Chosen(kept_session(&setup, id)?)),
                None => cli.continue_last.then_some(ui::Resume::Latest),
            };
            let voice = (settings::voice(&settings::files(&root)), cli.voice);
            if let Some(id) = ui::run(setup, cli.inline, resume, &moved, voice)? {
                println!("Continue this chat: {}", resume_command(cli.root.as_deref(), &id));
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Action::Run { json, commands, then, max_turns, max_budget_usd, message, resume }) => {
            if !settings::trusted(&root) {
                moved.push(format!(
                    "kleene: {} is not a folder you trusted (kleene in it, once, asks); `kleene run` applies its \
                     settings, hooks and MCP servers as it was told to run here.",
                    settings::trust_key(&root).display()
                ));
            }
            for said in &moved {
                eprintln!("{said}");
            }
            let message = first_message(message, commands, std::io::stdin().lock())?;
            let messages: Vec<String> = std::iter::once(message).chain(then).collect();
            // (The limits are of a run with nobody at it: at the screen the person stops the agent themselves.)
            let mut setup = settings::setup(&choices);
            let (turns, usd) = settings::limits(&root).map_err(anyhow::Error::msg)?;
            (setup.max_turns, setup.max_budget_usd) = (max_turns.or(turns), max_budget_usd.or(usd));
            // (What it did is printed as it goes, its end included.)
            let result = if commands {
                headless::talk(setup, &messages, resume.as_deref())
            } else {
                headless::run(setup, &messages, json, resume.as_deref())
            }
            .context("could not complete the run")?;
            Ok(if result.status == Status::Done { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Some(Action::Art { what, program }) => art_command(&what, &program, &choices),
        Some(Action::Browser { .. } | Action::Voice { .. }) => Ok(ExitCode::SUCCESS),
    }
}

/// The first message of `kleene run`: `-` is what `input` holds to its end, so a long task or one that is nobody
/// else's to read (a process's arguments are anyone's) goes in through stdin.
fn first_message(message: String, commands: bool, mut input: impl std::io::Read) -> Result<String> {
    if message != "-" {
        return Ok(message);
    }
    anyhow::ensure!(
        !commands,
        "`kleene run --commands -`: with --commands stdin holds commands, so the first message is an argument"
    );
    let mut text = String::new();
    input.read_to_string(&mut text).context("the first message could not be read from stdin")?;
    anyhow::ensure!(!text.trim().is_empty(), "`kleene run -`: stdin held no message");
    Ok(text)
}

/// Said at the start in a folder that is not in a Git repository.
const NOT_GIT: &str = "Not a Git repository: /rewind puts back what a turn changed, for as long as this session \
                       goes on; after it there is no history to go back to.";

/// Asks the person, before anything of the folder is read, whether they trust it. Whether to go on.
fn ask_trust(root: &std::path::Path) -> Result<bool> {
    use std::io::IsTerminal;
    // (Asked at the terminal even when stdin is not it, as the screen is drawn there; with no terminal, no yes.)
    let input = std::io::stdin().is_terminal() || std::fs::File::open("/dev/tty").is_ok();
    if !input {
        eprintln!(
            "kleene: {} is not a folder you trusted, and there is no terminal to ask at; `kleene run` works without \
             asking.",
            settings::trust_key(root).display()
        );
        return Ok(false);
    }
    if ui::ask_trust(&settings::trust_key(root))? {
        return Ok(true);
    }
    eprintln!("Not trusted: kleene exits.");
    Ok(false)
}

/// `kleene art mcp`: the artist's tools, for the project at the root, served to the chat that started it.
fn art_command(what: &str, program: &str, choices: &settings::Choices) -> Result<ExitCode> {
    match what {
        "mcp" => {
            // (Started in an agent's worktree, it works on the files there, with the tools the project's settings
            // name: those are not in the worktree.)
            let mut files = settings::files(&settings::project_of(&choices.root));
            for file in settings::files(&choices.root) {
                if !files.contains(&file) {
                    files.push(file);
                }
            }
            kleene_art::serve::configure(&files);
            kleene_art::serve::serve(&choices.root, std::io::stdin().lock(), std::io::stdout().lock())?;
        }
        // (For a build: it fails when a file breaks a rule, and says which.)
        "check" => {
            kleene_art::serve::configure(&settings::files(&choices.root));
            let go = kleene_core::Interrupt::default();
            let rules = kleene_art::models::rules::load(&choices.root, None).map_err(anyhow::Error::msg)?;
            let wait = std::time::Duration::from_secs(600);
            let report =
                kleene_art::models::rules::check(&choices.root, &rules, None, wait, &go).map_err(anyhow::Error::msg)?;
            println!("{}", report.told());
            if !report.passes() {
                return Ok(ExitCode::FAILURE);
            }
        }
        // (The bridge into the person's open Blender: put among its add-ons and turned on, with the secret beside it.)
        "install" => {
            kleene_art::serve::configure(&settings::files(&choices.root));
            let go = kleene_core::Interrupt::default();
            let editor = kleene_art::product::editor(program).map_err(anyhow::Error::msg)?;
            let wait = std::time::Duration::from_secs(120);
            for said in editor.install(&choices.root, wait, &go).map_err(anyhow::Error::msg)? {
                println!("{said}");
            }
        }
        other => anyhow::bail!("`kleene art {other}`: it is `kleene art mcp`, `check` or `install`"),
    }
    Ok(ExitCode::SUCCESS)
}

/// `kleene browser mcp` and `kleene browser install`.
///
/// # Errors
///
/// When `what` is neither, or the server or the installation fails.
fn browser_command(what: &str, browser: &str) -> Result<ExitCode> {
    let config = settings::config_dir();
    match what {
        "mcp" => browser::serve(std::io::stdin().lock(), std::io::stdout().lock())?,
        "install" => {
            let kind = if browser == "firefox" { browser::Kind::Firefox } else { browser::Kind::Chrome };
            let secret = browser::token(&config).map_err(anyhow::Error::msg)?;
            let dir = browser::extension_dir(kind);
            for said in
                browser::install(&config.join("settings.json"), &dir, kind, &secret).map_err(anyhow::Error::msg)?
            {
                println!("{said}");
            }
        }
        other => anyhow::bail!("`kleene browser {other}`: it is `kleene browser install` or `mcp`"),
    }
    Ok(ExitCode::SUCCESS)
}

/// `kleene voice reset` and `kleene voice say`.
///
/// # Errors
///
/// When it is neither, or the voice's files cannot be written or the text said.
fn voice_command(what: &str, text: Option<&str>, out: &std::path::Path) -> Result<ExitCode> {
    match (what, text) {
        ("reset", None) => {
            for said in settings::install_voice().map_err(anyhow::Error::msg)? {
                println!("{said}");
            }
        }
        ("say", Some(text)) => {
            let setup = settings::voice(&settings::files(&std::env::current_dir()?));
            voice::say_to(&setup, text, out, &mut |said| println!("{said}")).map_err(anyhow::Error::msg)?;
            println!("{}", out.display());
        }
        _ => anyhow::bail!("it is `kleene voice reset` or `kleene voice say \"a text\" [--out file.wav]`"),
    }
    Ok(ExitCode::SUCCESS)
}

/// The command that continues the conversation `id`, for the same project: `root`, as it was given.
fn resume_command(root: Option<&std::path::Path>, id: &str) -> String {
    let Some(root) = root else { return format!("kleene --resume {id}") };
    let root = root.display().to_string();
    let plain = |c: char| c.is_alphanumeric() || "/._-".contains(c) || (cfg!(windows) && r"\:".contains(c));
    let root = if !root.is_empty() && root.chars().all(plain) {
        root
    } else if cfg!(windows) && root.contains(['$', '`']) {
        // (PowerShell reads both inside the other quotes.)
        format!("'{}'", root.replace('\'', "''"))
    } else if cfg!(windows) {
        // (A backslash before the closing quote would be read as one of the quote.)
        format!("\"{}\"", root.trim_end_matches('\\'))
    } else {
        format!("'{}'", root.replace('\'', r"'\''"))
    };
    // (Joined: a folder may be named as an option is.)
    format!("kleene --root={root} --resume {id}")
}

/// `id`, when a conversation is kept under it.
fn kept_session(setup: &kleene_core::chat::Setup, id: String) -> Result<String> {
    let kept = setup.sessions.as_ref().and_then(|sessions| sessions.load(&id));
    anyhow::ensure!(kept.is_some(), "no chat is kept here under `{id}` (`kleene --resume` lists them)");
    Ok(id)
}

/// Lists the kept conversations and reads the number of one to continue.
fn pick_session(setup: &kleene_core::chat::Setup) -> Result<Option<String>> {
    let list = setup.sessions.as_ref().map(kleene_core::sessions::Kept::list).unwrap_or_default();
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
        let Some(Action::Run { json, then, message, .. }) = cli.command else { panic!("expected run") };
        assert!(json);
        assert_eq!((message.as_str(), then), ("fix it", vec!["and post it".to_string()]));
    }

    #[test]
    fn a_runs_first_message_dash_is_read_from_stdin() {
        let first = |message: &str, commands: bool, input: &str| {
            first_message(message.into(), commands, input.as_bytes()).map_err(|e| e.to_string())
        };
        assert_eq!(first("fix it", false, "ignored").unwrap(), "fix it");
        assert_eq!(first("-", false, "fix it\nwith care\n").unwrap(), "fix it\nwith care\n");
        assert!(first("-", false, " \n").unwrap_err().contains("no message"));
        assert!(first("-", true, "fix it").unwrap_err().contains("--commands"));
    }

    #[test]
    fn a_run_takes_its_limits_and_none_that_is_not_one() {
        let run = |args: &[&str]| {
            let all = ["kleene", "run"].iter().chain(args).chain(&["fix it"]);
            Cli::try_parse_from(all).map(|cli| match cli.command {
                Some(Action::Run { max_turns, max_budget_usd, .. }) => (max_turns, max_budget_usd),
                _ => panic!("expected run"),
            })
        };
        assert_eq!(run(&[]).unwrap(), (None, None));
        assert_eq!(run(&["--max-turns", "30", "--max-budget-usd", "2.5"]).unwrap(), (Some(30), Some(2.5)));
        // (Taken for no limit, a run would cost what it was to be kept from.)
        for wrong in
            [["--max-turns", "0"], ["--max-turns", "many"], ["--max-budget-usd", "0"], ["--max-budget-usd", "-1"]]
        {
            assert!(run(&wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_chat_is_resumed_by_its_id_or_picked_from_the_list() {
        let resume = |args: &[&str]| Cli::try_parse_from(args).unwrap().resume;
        assert_eq!(resume(&["kleene"]), None);
        assert_eq!(resume(&["kleene", "-r"]), Some(String::new()));
        assert_eq!(resume(&["kleene", "--resume", "17-4"]), Some("17-4".into()));
    }

    #[test]
    fn the_command_that_continues_a_chat_names_its_project() {
        let command = |root: &str| resume_command(Some(std::path::Path::new(root)), "17-4");
        assert_eq!(resume_command(None, "17-4"), "kleene --resume 17-4");
        assert_eq!(command("../other"), "kleene --root=../other --resume 17-4");
        #[cfg(unix)]
        assert_eq!(command("/my it's"), r"kleene --root='/my it'\''s' --resume 17-4");
        #[cfg(windows)]
        assert_eq!(command(r"C:\my it"), r#"kleene --root="C:\my it" --resume 17-4"#);
        #[cfg(windows)]
        assert_eq!(command(r"C:\my it\"), r#"kleene --root="C:\my it" --resume 17-4"#);
    }

    #[test]
    fn what_cannot_be_done_is_refused_before_anything_is_written() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("README.md");
        std::fs::write(&file, "a file").unwrap();
        let fails = |args: &[&str]| run(Cli::try_parse_from(args).unwrap()).unwrap_err().to_string();
        assert!(fails(&["kleene", "--root", file.to_str().unwrap(), "art"]).contains("is not a directory"));
    }

    #[test]
    fn an_unknown_action_is_refused_with_the_ones_there_are() {
        let refused = |args: &[&str]| Cli::try_parse_from(args).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused(&["kleene", "voice", "rest"]).contains("reset, say"));
        assert!(refused(&["kleene", "art", "rest"]).contains("mcp"));
        assert!(refused(&["kleene", "browser", "instal"]).contains("install, mcp"));
        assert!(refused(&["kleene", "--effort", "hi"]).contains("high"));
    }
}
