//! What an agent waits on, sent to the background by the person (Ctrl+B) while the turn goes on.
//!
//! ```text
//!   Ctrl+B ──► Background::send ──► the call that waits returns at once, and the turn goes on:
//!                                     - a command or an MCP call runs on as one of the [`Agents`], under a number
//!                                       of its own;
//!                                     - an agent waited for works on, as it did.
//! ```
//!
//! A message the person types while the turn works is read first, as in Claude Code ([`Lever::message`]): what
//! the call at work waits on goes to the background by itself, and the calls after it in the same reply are not run
//! ([`Background::message_first`]), so that the answer to the message is the next thing the person sees, not the
//! end of a long command. The main agent has one, and so has each background agent, for what it is told.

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

/// The calls of one agent that wait, as the person's keys see them.
#[derive(Clone)]
pub struct Background {
    agents: Agents,
    /// The agent whose calls they are: 0 for the main agent, else a background agent's number.
    owner: u32,
    lever: Lever,
}

/// What tells the call of an agent at work to wait no more: the person's key, a message. It holds nothing else, so
/// that what keeps it (the list of agents, an agent's frontend) is kept by nothing of it.
#[derive(Clone, Default)]
pub struct Lever(Arc<Mutex<Call>>);

/// Where the call at work is.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    /// No call waits on anything that can go on without it.
    #[default]
    Free,
    /// A call waits on such a thing.
    Waits,
    /// It waits, and was told to wait no more.
    Sent,
}

#[derive(Default)]
struct Call {
    state: State,
    /// What the person wrote is to be read before anything else is done.
    message_first: bool,
    /// The call at work was told to wait no more for a message, not because the person wanted it in the background.
    for_message: bool,
}

/// A call that waits, until it is dropped.
pub struct Waiting<'a>(&'a Background);

impl Waiting<'_> {
    /// The person sent what it waits on to the background.
    pub fn sent(&self) -> bool {
        self.0.lever.call().state == State::Sent
    }

    /// It went there for a message of the person's to be read, not because they wanted it there.
    pub fn for_message(&self) -> bool {
        self.0.lever.call().for_message
    }

    /// It went there for a message that the person then took back: there is none to answer.
    pub fn taken_back(&self) -> bool {
        let call = self.0.lever.call();
        call.for_message && !call.message_first
    }

    /// What the model is told when `what` (a command, a call) went to the background as number `id`, where it runs
    /// on `limit` (with no time limit, until its server's).
    pub fn told(&self, what: &str, limit: &str, id: u32) -> String {
        if self.taken_back() {
            format!(
                "The person wrote while this {what} ran, then took their message back: the {what} runs on in the \
                 background, {limit}, as number {id} (`stop_agent` stops it). {GO_ON}"
            )
        } else if self.for_message() {
            format!(
                "The person wrote while this {what} ran, and their message comes first: the {what} runs on in the \
                 background, {limit}, as number {id} (`stop_agent` stops it). Answer the message; `agent_result` with \
                 the number and `wait` true gives the {what}'s end when you need it."
            )
        } else {
            format!(
                "The person sent this {what} to the background: it runs on, {limit}, as number {id} (`stop_agent` \
                 stops it). {GO_ON}"
            )
        }
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.lever.call().state = State::Free;
    }
}

impl std::fmt::Debug for Background {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Background").field("owner", &self.owner).finish_non_exhaustive()
    }
}

impl Lever {
    /// The call it moves, locked; a lock poisoned by a panic is taken all the same.
    fn call(&self) -> std::sync::MutexGuard<'_, Call> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends what the call at work waits on to the background, if it can go there: whether it did. With
    /// `message_first`, the turn then turns to what the person wrote.
    pub fn send(&self, message_first: bool) -> bool {
        let mut call = self.call();
        let waits = call.state != State::Free;
        if waits {
            call.state = State::Sent;
            call.message_first |= message_first;
            call.for_message |= message_first;
        }
        waits
    }

    /// The person wrote while the turn works: their message is read before anything else is done. What the call at
    /// work waits on goes to the background, and so would what a call begins to wait on before the message is read:
    /// whether a call waited.
    pub fn message(&self) -> bool {
        let mut call = self.call();
        call.message_first = true;
        let waits = call.state != State::Free;
        if waits {
            (call.state, call.for_message) = (State::Sent, true);
        }
        waits
    }

    /// The message was read, or taken back: nothing is to be read first, and a call that was to make way for it and
    /// has not yet waits on.
    pub fn no_message(&self) {
        let mut call = self.call();
        if std::mem::take(&mut call.message_first) && call.state == State::Sent {
            call.state = State::Waits;
        }
    }
}

impl Background {
    /// The calls of agent `owner` (0: the main agent) that wait.
    pub fn new(agents: Agents, owner: u32) -> Background {
        Background { agents, owner, lever: Lever::default() }
    }

    /// What tells its call at work to wait no more.
    pub fn lever(&self) -> Lever {
        self.lever.clone()
    }

    /// A call begins to wait. (With a message not read yet, it waits no longer than it takes to see that.)
    pub fn wait(&self) -> Waiting<'_> {
        let mut call = self.lever.call();
        call.state = if call.message_first { State::Sent } else { State::Waits };
        call.for_message = call.message_first;
        drop(call);
        Waiting(self)
    }

    /// See [`Lever::send`].
    pub fn send(&self, message_first: bool) -> bool {
        self.lever.send(message_first)
    }

    /// See [`Lever::message`].
    pub fn message(&self) -> bool {
        self.lever.message()
    }

    /// See [`Lever::no_message`].
    pub fn no_message(&self) {
        self.lever.no_message();
    }

    /// Whether the person's message comes before the calls left of this reply; asked once.
    pub fn message_first(&self) -> bool {
        std::mem::take(&mut self.lever.call().message_first)
    }

    /// Where work that may go to the background is shown: as its agent's work, until it is taken in under a number
    /// of its own ([`Background::take_in`]).
    pub fn shown(&self) -> Arc<Tagged> {
        Arc::new(Tagged::new(self.owner, self.agents.frontend()))
    }

    /// Takes in work at way, `title`, stopped by `stop` and shown by `shown`: its number. `quiet`: the person did not
    /// send it there themselves. [`Background::end_on_thread`] gives how it ends.
    pub fn take_in(&self, title: &str, stop: crate::Interrupt, shown: &Arc<Tagged>, quiet: bool) -> u32 {
        let id = self.agents.adopt_command(title, stop, Arc::clone(shown), self.owner);
        self.agents.frontend().emit(Event::SentToBackground { agent: id, title: title.to_string(), quiet });
        shown.emit(Event::TurnStarted { turn: turn_of(id) });
        shown.emit(Event::ToolStarted { title: title.to_string(), waits: false });
        id
    }

    /// Lets the command `title` run on in the background: its number there. `quiet`: the person did not send it
    /// there themselves.
    pub fn keep(&self, title: &str, mut running: Running, watch: Option<Watch>, quiet: bool) -> u32 {
        let stop = crate::Interrupt::default();
        let shown = self.shown();
        let id = self.take_in(title, stop.clone(), &shown, quiet);
        let seen = Arc::clone(&shown);
        self.end_on_thread(id, title, shown, move || {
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
            out
        });
        id
    }

    /// Waits for the end of work `id`, `title`, taken in, on a thread of its own: `work` waits for it and says how
    /// it ended.
    pub fn end_on_thread(
        &self,
        id: u32,
        title: &str,
        shown: Arc<Tagged>,
        work: impl FnOnce() -> Output + Send + 'static,
    ) {
        let (agents, title, started, turn) = (self.agents.clone(), title.to_string(), Instant::now(), turn_of(id));
        std::thread::spawn(move || {
            let (seen, named) = (Arc::clone(&shown), turn.clone());
            let wait = move || {
                let out = work();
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
    }
}

/// The name of the turn of work `id` taken in.
fn turn_of(id: u32) -> String {
    format!("command-{}-{id}", std::process::id())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_told_why_it_went_to_the_background_even_when_the_message_was_taken_back() {
        let agents =
            crate::agents::tests::agents_with(Arc::new(crate::agents::tests::Echo), Arc::new(crate::frontend::Nobody));
        let background = Background::new(agents, 0);
        let told = |act: &dyn Fn(&Background)| {
            let waiting = background.wait();
            act(&background);
            assert!(waiting.sent());
            waiting.told("command", "with no time limit", 7)
        };
        let sent = told(&|b| assert!(b.send(false)));
        assert!(sent.starts_with("The person sent this command to the background"), "{sent}");
        let written = told(&|b| assert!(b.message()));
        assert!(written.contains("their message comes first"), "{written}");
        background.no_message();
        // (Written, then taken back before it was read: the call went away all the same, and there is nothing to answer.)
        let waiting = background.wait();
        background.message();
        assert!(waiting.sent(), "the call sees it and goes");
        background.no_message();
        let taken = waiting.told("command", "with no time limit", 7);
        assert!(taken.contains("then took their message back") && taken.contains("as number 7"), "{taken}");
        assert!(!taken.contains("Answer the message"), "{taken}");
    }
}
