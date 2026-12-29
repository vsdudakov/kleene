//! `kleene run`: a chat with nobody at the screen. Its events are printed as styled lines, or as JSON lines
//! (`--json`); a question is answered "nobody is here" ([`Answer::Nobody`]), so only what the mode and the
//! person's rules allow is done.

use crate::render::{self, Options};
use crate::term;
use kleene_core::chat::{Chat, Setup};
use kleene_core::events::{Answer, Command, Event, Mode, Status, Stop, Tone, TurnResult};
use kleene_core::frontend::{Frontend, Question};
use std::io::{self, IsTerminal, Write};
use std::sync::{Arc, Mutex, PoisonError};

/// How long a chat told to shut is waited for, to keep its last turn.
const LEAVING: std::time::Duration = std::time::Duration::from_secs(10);

/// Prints what a chat does.
pub struct Printer {
    mode: Mode,
    json: bool,
    color: bool,
    /// The first event that could not be written: the run is told of it at its end.
    failed: Mutex<Option<io::Error>>,
}

impl Printer {
    /// A printer of a run in `mode`: JSON lines when `json`, else styled lines, coloured only on a terminal.
    pub fn new(mode: Mode, json: bool) -> Printer {
        Printer { mode, json, color: !json && io::stdout().is_terminal(), failed: Mutex::new(None) }
    }

    /// Writes one event to stdout, wrapped to the terminal's width when it is one.
    ///
    /// # Errors
    ///
    /// When stdout cannot be written.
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

/// Whether nothing goes on after a turn that ended so: it failed, the person stopped it, or it reached a limit of
/// the run (`--max-turns`, `--max-budget-usd`).
fn ends(result: &TurnResult) -> bool {
    result.status == Status::Failed || result.stop.is_some_and(|stop| stop == Stop::Cancelled || stop.is_limit())
}

/// Runs `messages` as turns of one chat, each after the one before ends; the last turn's result. A turn that
/// failed, was stopped by the person or reached a limit of the run ends the run: nobody would go on after it.
pub fn run(mut setup: Setup, messages: &[String], json: bool, resume: Option<&str>) -> io::Result<TurnResult> {
    // (A run with nobody at it: what it asks in its answer is never answered.)
    setup.alone = true;
    let printer = Arc::new(Printer::new(setup.mode, json));
    let mut chat = Chat::new(setup, Arc::clone(&printer) as Arc<dyn Frontend>);
    if let Some(id) = resume {
        chat.resume_for_run(id)?;
    }
    let mut last = None;
    for message in messages {
        // (`/flow …` is the person's: run as they typed it, as in the terminal.)
        let result =
            match message.trim().strip_prefix("/flow").filter(|r| r.is_empty() || r.starts_with(char::is_whitespace)) {
                Some(args) => chat.flow(args),
                None => chat.say(message),
            };
        let ended = ends(&result);
        last = Some(result);
        if ended {
            break;
        }
    }
    // (As in the terminal, what a background agent made of its work is read by the main agent, a turn of its own,
    // though it ended after the main agent's last answer.)
    let mut done = last.as_ref().is_some_and(ends);
    while !done {
        let Some(report) = chat.agents().next_report(std::time::Duration::from_mins(30), &|| false) else {
            // (No report yet from one still at work, a render of an hour: waited for on, not stopped as if done.)
            if chat.agents().list().iter().any(|(_, _, done)| !*done) {
                continue;
            }
            break;
        };
        let result = chat.say_ended(&report);
        done = ends(&result);
        last = Some(result);
    }
    chat.agents().stop_all();
    if let Some(e) = printer.failed.lock().unwrap_or_else(PoisonError::into_inner).take() {
        return Err(e);
    }
    last.ok_or_else(|| io::Error::other("no message to run"))
}

/// `kleene run --commands`: the run with a program at its other end. Each event is a JSON line out; each line in is
/// a [`Command`] (`{"type":"answer","id":3,"answer":{"type":"yes"}}`, `{"type":"cancel"}`, `{"type":"say",…}`,
/// `{"type":"flow","args":"resume <run> approved"}`, `{"type":"shutdown"}`), so the questions are the program's to
/// answer. Once its input is closed, what is asked is answered "nobody is here", and the run ends when no turn and
/// no agent works.
pub fn talk(mut setup: Setup, messages: &[String], resume: Option<&str>) -> io::Result<TurnResult> {
    setup.alone = false;
    let handle = kleene_core::session::spawn_resuming(setup, resume)?;
    let (commands, (closed, input_closed)) = (handle.commands.clone(), std::sync::mpsc::channel::<()>());
    let out = Arc::new(Mutex::new(()));
    let print = {
        let out = Arc::clone(&out);
        move |event: &Event| -> io::Result<()> {
            let _held = out.lock().unwrap_or_else(PoisonError::into_inner);
            let mut stdout = io::stdout().lock();
            writeln!(stdout, "{}", serde_json::to_string(event).unwrap_or_default())?;
            stdout.flush()
        }
    };
    let told = print.clone();
    std::thread::spawn(move || {
        for line in io::stdin().lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let sent = match serde_json::from_str::<Command>(&line) {
                Ok(command) => commands.send(command).is_ok(),
                Err(e) => {
                    told(&Event::Note { tone: Tone::Warning, text: format!("Not a command: {e}: {line}") }).is_ok()
                }
            };
            if !sent {
                break;
            }
        }
        let _ = closed.send(());
    });
    let say = |message: &String| {
        let command =
            match message.trim().strip_prefix("/flow").filter(|r| r.is_empty() || r.starts_with(char::is_whitespace)) {
                Some(args) => Command::Flow { args: args.trim().to_string() },
                None => Command::Say { text: message.clone() },
            };
        let _ = handle.commands.send(command);
    };
    let mut queue = messages.iter();
    if let Some(first) = queue.next() {
        say(first);
    }
    let (mut turns, mut agents, mut asked, mut nobody, mut last) =
        (0usize, std::collections::BTreeSet::new(), Vec::new(), false, None::<TurnResult>);
    loop {
        let mut quiet = false;
        match handle.events.recv_timeout(std::time::Duration::from_secs(1)) {
            Ok(event) => {
                print(&event)?;
                match &event {
                    Event::TurnStarted { .. } => turns += 1,
                    Event::TurnFinished { result } => {
                        turns = turns.saturating_sub(1);
                        // (As without --commands, a turn that failed or was stopped ends what was to follow it.)
                        if ends(result) {
                            queue.by_ref().for_each(drop);
                        } else if let Some(next) = queue.next() {
                            say(next);
                        }
                        last = Some(result.clone());
                    }
                    Event::AgentStarted { agent, .. } | Event::SentToBackground { agent, .. } => {
                        agents.insert(*agent);
                    }
                    Event::AgentFinished { agent } => {
                        agents.remove(agent);
                    }
                    _ => {}
                }
                if let Some(id) = asked_in(&event) {
                    asked.push(id);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => quiet = true,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        nobody |= input_closed.try_recv().is_ok();
        if nobody {
            for id in asked.drain(..) {
                let _ = handle.commands.send(Command::Answer { id, answer: Answer::Nobody });
            }
            // (After a quiet second: a background agent that just ended would have started a turn by now.)
            if quiet && turns == 0 && agents.is_empty() && queue.len() == 0 {
                let _ = handle.commands.send(Command::Shutdown);
                // (Until the chat is let go of: its last turn is kept before that, and this program ends after
                // it. What the chat still says is printed.)
                let until = std::time::Instant::now() + LEAVING;
                while let Ok(event) =
                    handle.events.recv_timeout(until.saturating_duration_since(std::time::Instant::now()))
                {
                    print(&event)?;
                }
                break;
            }
        }
    }
    last.ok_or_else(|| io::Error::other("no message to run"))
}

/// The id of the question `event` asks, the main agent's or a background agent's.
fn asked_in(event: &Event) -> Option<u64> {
    match event {
        Event::PermissionAsked { id, .. } | Event::QuestionAsked { id, .. } | Event::PlanAsked { id, .. } => Some(*id),
        Event::Agent { event, .. } => asked_in(event),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_stopped_at_a_limit_of_the_run_ends_the_run_and_one_the_person_was_refused_in_does_not() {
        let ended = |status, stop| {
            ends(&TurnResult {
                turn: "t".into(),
                status,
                stop,
                reason: None,
                answer: String::new(),
                files_changed: Vec::new(),
                stats: kleene_core::events::Stats::default(),
            })
        };
        assert!(ended(Status::Stopped, Some(Stop::MaxTurns)) && ended(Status::Stopped, Some(Stop::MaxBudget)));
        assert!(ended(Status::Failed, None) && ended(Status::Stopped, Some(Stop::Cancelled)));
        // (A step that was refused, or an answer cut short: the messages after it are still sent.)
        assert!(!ended(Status::Done, None) && !ended(Status::Stopped, Some(Stop::Refused)));
        assert!(!ended(Status::Stopped, Some(Stop::CutOff)));
    }
}
