//! Running without the interactive UI: events printed as styled lines
//! (`slm fix`, `slm bench`) or as JSON lines (`slm run --json`).

use crate::render::{self, Options};
use crate::term;
use slm_core::events::{Answer, Command, Event};
use slm_core::{Io, Mode};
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
        if self.mode == Mode::Auto { Answer::Yes } else { Answer::No { say: Some("Not allowed in this mode.".into()) } }
    }

    fn mode(&mut self) -> Mode {
        self.mode
    }
}

/// Prints every event as a JSON line; answers come as JSON commands on stdin.
pub struct JsonLines {
    pub mode: Mode,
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
