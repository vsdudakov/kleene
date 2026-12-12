//! Running without the interactive UI: events printed as styled lines
//! (`kleene fix`, `kleene bench`) or as JSON lines (`kleene run --json`).

use crate::render::{self, Options};
use crate::term;
use kleene_core::events::{Answer, Command, Event};
use kleene_core::{Io, Mode};
use std::io::{self, BufRead, IsTerminal, Write};

/// Prints what a run leaves in the scrollback. Questions are answered by the mode.
pub struct Printer {
    pub mode: Mode,
    pub quiet: bool,
    color: bool,
}

impl Printer {
    pub fn new(mode: Mode, quiet: bool) -> Printer {
        Printer { mode, quiet, color: io::stdout().is_terminal() }
    }
}

impl Io for Printer {
    fn emit(&mut self, event: Event) {
        if self.quiet {
            return;
        }
        let mut lines = render::event(&event, Options::default());
        if self.color
            && let Ok((columns, _)) = crossterm::terminal::size()
        {
            lines = render::wrap(&lines, usize::from(columns));
        }
        let mut out = io::stdout().lock();
        let _ = term::write_lines(&mut out, &lines, self.color);
        let _ = out.flush();
    }

    fn answer(&mut self, _: u64) -> Answer {
        if self.mode == Mode::Auto {
            Answer::Yes
        } else {
            Answer::No { say: Some(kleene_core::agents::NOBODY_TO_ASK.into()) }
        }
    }

    fn mode(&mut self) -> Mode {
        self.mode
    }
}

/// Prints every event as a JSON line; answers come as JSON commands on stdin.
pub struct JsonLines {
    pub mode: Mode,
}

/// Whether a session takes its next message after a turn that ended this
/// way: a person goes on after an unfinished turn, never after one that
/// could not run or was stopped.
fn goes_on(status: kleene_core::Status) -> bool {
    !matches!(status, kleene_core::Status::Failed | kleene_core::Status::Cancelled)
}

/// JSON uses the same supervisor. Nested events are tagged so a child's
/// answer or completion cannot be mistaken for the parent's final result.
/// Each message of `then` is a further turn of the same session, started
/// when the turn before it ended; the result is the last turn's.
pub fn run_json(config: kleene_core::Config, flow: &str, task: &str, then: &[String]) -> kleene_core::RunResult {
    let mode = config.mode;
    let shared = kleene_core::Shared::new(&config);
    let mut agents = kleene_core::agents::Agents::new(config, shared);
    let root = agents.start(flow, task, None);
    let mut output = JsonLines { mode };
    let mut input = JsonLines { mode };
    let mut turns = then.iter();
    loop {
        let result = agents
            .wait(
                root,
                &mut |id, event| {
                    if id == root {
                        output.emit(event.clone());
                    } else {
                        let line = serde_json::json!({"type":"agent_event", "agent":id, "parent":root, "event":event});
                        let mut out = io::stdout().lock();
                        let _ = writeln!(out, "{line}");
                        let _ = out.flush();
                    }
                },
                &mut |event| match event {
                    Event::PermissionAsked { .. } if mode == Mode::Auto => Answer::Yes,
                    Event::PermissionAsked { id, .. } | Event::PersonAsked { id, .. } => input.answer(*id),
                    _ => Answer::No { say: None },
                },
            )
            .expect("supervised run always has a terminal result");
        match turns.next().filter(|_| goes_on(result.status)) {
            Some(next) => agents.run(root, flow, next),
            None => return result,
        }
    }
}

impl Io for JsonLines {
    fn emit(&mut self, event: Event) {
        if let Ok(line) = serde_json::to_string(&event) {
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
    }

    fn answer(&mut self, id: u64) -> Answer {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            match serde_json::from_str::<Command>(&line) {
                Ok(Command::Answer { id: got, answer }) if got == id => return answer,
                Ok(Command::Cancel) => break,
                _ => {}
            }
        }
        Answer::No { say: None }
    }

    fn mode(&mut self) -> Mode {
        self.mode
    }
}

/// Runs a flow through the agents supervisor, so its units can run in
/// parallel; prints the run's own events and one line per unit. Each message
/// of `then` is a further turn of the same session; the result is the last turn's.
pub fn run(config: kleene_core::Config, flow: &str, task: &str, then: &[String]) -> kleene_core::RunResult {
    let mode = config.mode;
    let shared = kleene_core::Shared::new(&config);
    let mut agents = kleene_core::agents::Agents::new(config, shared);
    let root = agents.start(flow, task, None);
    let mut printer = Printer::new(mode, false);
    let mut turns = then.iter();
    loop {
        let mut show = |id: kleene_core::agents::AgentId, e: &Event| {
            if id == root {
                printer.emit(e.clone());
            } else if let Event::RunFinished { result } = e {
                let text = format!("unit {}: {}", result.flow, result.status.word());
                printer.emit(Event::Note { tone: kleene_core::events::Tone::Info, text });
            }
        };
        let answer = &mut |e: &Event| kleene_core::agents::headless_answer(mode, e);
        let result = agents.wait(root, &mut show, answer).unwrap_or_else(|| kleene_core::RunResult {
            run: String::new(),
            flow: flow.to_string(),
            status: kleene_core::Status::Failed,
            reason: Some("the run ended without a result".into()),
            summary: String::new(),
            answer: String::new(),
            findings: None,
            checks: Vec::new(),
            patch: None,
            files_changed: Vec::new(),
            before: std::collections::BTreeMap::new(),
            stats: kleene_core::Stats::default(),
        });
        match turns.next().filter(|_| goes_on(result.status)) {
            Some(next) => agents.run(root, flow, next),
            None => return result,
        }
    }
}
