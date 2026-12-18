//! `kleene run`: a chat with nobody at the screen. Its events are printed as styled lines, or as JSON lines
//! (`--json`); a question is answered "nobody is here" ([`Answer::Nobody`]), so only what the mode and the
//! person's rules allow is done.

use crate::render::{self, Options};
use crate::term;
use kleene_core::chat::{Chat, Setup};
use kleene_core::events::{Answer, Event, Mode, Status, Stop, TurnResult};
use kleene_core::frontend::{Frontend, Question};
use std::io::{self, IsTerminal, Write};
use std::sync::{Arc, Mutex, PoisonError};

/// Prints what a chat does.
pub struct Printer {
    mode: Mode,
    json: bool,
    color: bool,
    /// The first event that could not be written: the run is told of it at its end.
    failed: Mutex<Option<io::Error>>,
}

impl Printer {
    pub fn new(mode: Mode, json: bool) -> Printer {
        Printer { mode, json, color: !json && io::stdout().is_terminal(), failed: Mutex::new(None) }
    }

    fn print(&self, event: &Event) -> io::Result<()> {
        let mut out = io::stdout().lock();
        if self.json {
            writeln!(out, "{}", serde_json::to_string(event).unwrap_or_default())?;
            return out.flush();
        }
        let mut lines = render::event(event, Options::default());
        if self.color
            && let Ok((columns, _)) = crossterm::terminal::size()
        {
            lines = render::wrap(&lines, usize::from(columns));
        }
        term::write_lines(&mut out, &lines, self.color)?;
        out.flush()
    }
}

impl Frontend for Printer {
    fn emit(&self, event: Event) {
        if let Err(e) = self.print(&event) {
            self.failed.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(e);
        }
    }

    fn ask(&self, _: Question) -> Answer {
        Answer::Nobody
    }

    fn mode(&self) -> Mode {
        self.mode
    }

    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Runs `messages` as turns of one chat, each after the one before ends; the last turn's result. A turn that
/// failed or was stopped by the person ends the run: nobody would go on after it.
pub fn run(mut setup: Setup, messages: &[String], json: bool) -> io::Result<TurnResult> {
    // (A run with nobody at it: what it asks in its answer is never answered.)
    setup.alone = true;
    let printer = Arc::new(Printer::new(setup.mode, json));
    let mut chat = Chat::new(setup, Arc::clone(&printer) as Arc<dyn Frontend>);
    let mut last = None;
    for message in messages {
        // (`/flow …` is the person's: run as they typed it, as in the terminal.)
        let result =
            match message.trim().strip_prefix("/flow").filter(|r| r.is_empty() || r.starts_with(char::is_whitespace)) {
                Some(args) => chat.flow(args),
                None => chat.say(message),
            };
        let ends = result.status == Status::Failed || result.stop == Some(Stop::Cancelled);
        last = Some(result);
        if ends {
            break;
        }
    }
    // (As in the terminal, what a background agent made of its work is read by the main agent, a turn of its own,
    // though it ended after the main agent's last answer.)
    let mut done = last.as_ref().is_some_and(|r| r.status == Status::Failed || r.stop == Some(Stop::Cancelled));
    while !done && let Some(report) = chat.agents().next_report(std::time::Duration::from_mins(30), &|| false) {
        let result = chat.say_ended(&report);
        done = result.status == Status::Failed || result.stop == Some(Stop::Cancelled);
        last = Some(result);
    }
    chat.agents().stop_all();
    if let Some(e) = printer.failed.lock().unwrap_or_else(PoisonError::into_inner).take() {
        return Err(e);
    }
    last.ok_or_else(|| io::Error::other("no message to run"))
}
