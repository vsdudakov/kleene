//! What the main agent waits on, sent to the background by the person (Ctrl+B) while the turn goes on.
//!
//! ```text
//!   Ctrl+B ──► Background::send ──► the call that waits returns at once, and the turn goes on:
//!                                     - a command runs on as one of the [`Agents`], under a number of its own;
//!                                     - an agent waited for works on, as it did.
//! ```
//!
//! A message the person types while the turn works is read first, as in Claude Code ([`Background::message`]): what
//! the call at work waits on goes to the background by itself, and the calls after it in the same reply are not run
//! ([`Background::message_first`]), so that the answer to the message is the next thing the person sees, not the
//! end of a long command.

use crate::agents::Agents;
use crate::events::{Event, Status, Stop, TurnResult};
use crate::frontend::{Frontend, Tagged};
use crate::process::{Ended, Output, Running};
use crate::tools::View;
use crate::touched::Watch;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

/// What the model is told with a call that waits no more.
pub const GO_ON: &str = "Go on with what does not need it; `agent_result` with its number gives what came of it.";

/// The call of the main agent that waits, as the person's keys see it.
#[derive(Clone)]
pub struct Background {
    agents: Agents,
    call: Arc<Mutex<Call>>,
}

#[derive(Default)]
struct Call {
    /// A call waits on something that can go on without it.
    waits: bool,
    /// It was told to wait no more.
    sent: bool,
    /// What the person wrote is to be read before anything else is done.
    message_first: bool,
}

/// A call that waits, until it is dropped.
pub struct Waiting<'a>(&'a Background);

impl Waiting<'_> {
    /// The person sent what it waits on to the background.
    pub fn sent(&self) -> bool {
        self.0.call().sent
    }

    /// It went there for a message of the person's to be read, not because they wanted it there.
    pub fn for_message(&self) -> bool {
        self.0.call().message_first
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.call().waits = false;
    }
}

impl std::fmt::Debug for Background {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Background").finish_non_exhaustive()
    }
}

impl Background {
    pub fn new(agents: Agents) -> Background {
        Background { agents, call: Arc::default() }
    }

    fn call(&self) -> std::sync::MutexGuard<'_, Call> {
        self.call.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A call begins to wait. (With a message not read yet, it waits no longer than it takes to see that.)
    pub fn wait(&self) -> Waiting<'_> {
        let mut call = self.call();
        (call.waits, call.sent) = (true, call.message_first);
        drop(call);
        Waiting(self)
    }

    /// Sends what the call at work waits on to the background, if it can go there: whether it did. With
    /// `message_first`, the turn then turns to what the person wrote.
    pub fn send(&self, message_first: bool) -> bool {
        let mut call = self.call();
        if call.waits {
            call.sent = true;
            call.message_first |= message_first;
        }
        call.waits
    }

    /// The person wrote while the turn works: their message is read before anything else is done. What the call at
    /// work waits on goes to the background, and so would what a call begins to wait on before the message is read:
    /// whether a call waited.
    pub fn message(&self) -> bool {
        let mut call = self.call();
        call.message_first = true;
        call.sent |= call.waits;
        call.waits
    }

    /// The message was read, or taken back: nothing is to be read first, and a call that was to make way for it and
    /// has not yet waits on.
    pub fn no_message(&self) {
        let mut call = self.call();
        if std::mem::take(&mut call.message_first) {
            call.sent = false;
        }
    }

    /// Whether the person's message comes before the calls left of this reply; asked once.
    pub fn message_first(&self) -> bool {
        std::mem::take(&mut self.call().message_first)
    }

    /// Lets the command `title` run on in the background: its number there. `quiet`: the person did not send it
    /// there themselves.
    pub fn keep(&self, title: &str, mut running: Running, watch: Option<Watch>, quiet: bool) -> u32 {
        let stop = crate::Interrupt::default();
        let shown = Arc::new(Tagged::new(0, self.agents.frontend()));
        let id = self.agents.adopt_command(title, stop.clone(), Arc::clone(&shown));
        self.agents.frontend().emit(Event::SentToBackground { agent: id, title: title.to_string(), quiet });
        let turn = format!("command-{}-{id}", std::process::id());
        shown.emit(Event::TurnStarted { turn: turn.clone() });
        shown.emit(Event::ToolStarted { title: title.to_string(), waits: false });
        let (agents, title, started) = (self.agents.clone(), title.to_string(), Instant::now());
        std::thread::spawn(move || {
            let (seen, named) = (Arc::clone(&shown), turn.clone());
            let wait = move || {
                let news = running.news();
                let told = || {
                    if let Some(lines) = news.lines() {
                        seen.emit(Event::ToolProgress { lines });
                    }
                    false
                };
                let out = match running.wait(None, &stop, &told) {
                    Ok(Some(out)) => out,
                    Ok(None) => unreachable!("nothing lets it go twice"),
                    Err(e) => Output { ended: Ended::Signalled, text: format!("{}\n{e}", running.said()) },
                };
                drop(running);
                drop(watch);
                let view = View::Lines(out.text.lines().map(String::from).collect());
                seen.emit(Event::ToolFinished { title, ok: out.success(), view });
                ended(named, &out)
            };
            // (A panic here ends the command, dropped with what waits for it, and is said as its failure: left as it
            // was, it would run for ever in the list.)
            let mut result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(wait))
                .unwrap_or_else(|panic| crate::agents::broke(turn, panic.as_ref()));
            result.stats.elapsed_ms = started.elapsed().as_millis() as u64;
            agents.finish(id, result.clone());
            shown.emit(Event::TurnFinished { result });
        });
        id
    }
}

/// How a command in the background ended, as an agent's work is told.
fn ended(turn: String, out: &Output) -> TurnResult {
    let (status, stop) = match out.ended {
        Ended::Exited(0) => (Status::Done, None),
        Ended::Interrupted => (Status::Stopped, Some(Stop::Cancelled)),
        _ => (Status::Failed, None),
    };
    let said = out.text.trim_end();
    TurnResult {
        turn,
        status,
        stop,
        reason: (status != Status::Done).then(|| out.status()),
        answer: format!("{}\n({})", if said.is_empty() { "(no output)" } else { said }, out.status()),
        files_changed: Vec::new(),
        stats: crate::events::Stats::default(),
    }
}
