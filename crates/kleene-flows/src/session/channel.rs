//! A session on a thread of its own: events out on one channel, commands in
//! on another. This is how a UI or an embedder drives the core.

use super::Session;
use crate::config::Mode;
use crate::engine::Io;
use crate::events::{Answer, Command, Event};
use crate::interrupt::Interrupt;
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

pub struct Handle {
    pub events: Receiver<Event>,
    commands: Sender<Command>,
    interrupt: Interrupt,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// Stops the run in progress, if any.
    pub fn cancel(&self) {
        self.interrupt.raise();
        self.send(Command::Cancel);
    }

    /// Shuts the session down and waits for its thread: a run in progress
    /// is cancelled first.
    pub fn join(mut self) {
        self.cancel();
        self.send(Command::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    /// A sender for another thread (a reader of answers, say).
    pub fn commands(&self) -> Sender<Command> {
        self.commands.clone()
    }

    pub fn interrupt(&self) -> Interrupt {
        self.interrupt.clone()
    }
}

/// Dropping a handle cancels what runs and lets the thread end on its own,
/// without waiting for a model that is slow to answer; [`Handle::join`] waits.
impl Drop for Handle {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.cancel();
            self.send(Command::Shutdown);
        }
    }
}

/// Starts `session` on its own thread.
pub fn spawn(mut session: Session) -> Handle {
    let (event_tx, events) = mpsc::channel();
    let (commands, command_rx) = mpsc::channel();
    let interrupt = Interrupt::default();
    let worker_interrupt = interrupt.clone();
    let thread = thread::spawn(move || {
        let mode = session.config().mode;
        let mut io = ChannelIo {
            events: event_tx,
            commands: command_rx,
            queued: VecDeque::new(),
            added: VecDeque::new(),
            mode,
            interrupt: worker_interrupt.clone(),
        };
        while let Some(command) = io.next_command() {
            match command {
                Command::Shutdown => break,
                Command::SetMode { mode } => {
                    io.mode = mode;
                    let settings = session.settings(mode);
                    io.emit(settings);
                }
                other => session.handle(other, &mut io, &worker_interrupt),
            }
        }
    });
    Handle { events, commands, interrupt, thread: Some(thread) }
}

struct ChannelIo {
    interrupt: Interrupt,
    events: Sender<Event>,
    commands: Receiver<Command>,
    queued: VecDeque<Command>,
    /// Messages typed while a run works, for that run; left when it ends, they are requests of their own.
    added: VecDeque<String>,
    mode: Mode,
}

impl ChannelIo {
    fn next_command(&mut self) -> Option<Command> {
        let task = |task: String| Command::Start { flow: super::AUTO.into(), task };
        self.queued.pop_front().or_else(|| self.added.pop_front().map(task)).or_else(|| match self.commands.recv() {
            Ok(Command::Add { text }) => Some(task(text)),
            other => other.ok(),
        })
    }

    /// Takes in what arrived meanwhile: a mode applies at once, the rest waits its turn.
    fn take(&mut self, command: Command) {
        match command {
            Command::SetMode { mode } => self.mode = mode,
            // A queued cancellation may arrive before Session resets the flag
            // for a new run. Reapply it when commands are drained by that run.
            Command::Cancel => self.interrupt.raise(),
            Command::Add { text } => self.added.push_back(text),
            other => self.queued.push_back(other),
        }
    }
}

impl Io for ChannelIo {
    fn emit(&mut self, event: Event) {
        let _ = self.events.send(event);
    }

    fn answer(&mut self, id: u64) -> Answer {
        loop {
            match self.commands.recv() {
                Ok(Command::Answer { id: got, answer }) if got == id => return answer,
                Ok(Command::Cancel) | Err(_) => return Answer::No { say: None },
                Ok(Command::Shutdown) => {
                    self.queued.push_back(Command::Shutdown);
                    return Answer::No { say: None };
                }
                Ok(other) => self.take(other),
            }
        }
    }

    fn mode(&mut self) -> Mode {
        while let Ok(command) = self.commands.try_recv() {
            self.take(command);
        }
        self.mode
    }

    fn added(&mut self) -> Vec<crate::engine::Added> {
        while let Ok(command) = self.commands.try_recv() {
            self.take(command);
        }
        self.added.drain(..).map(|text| crate::engine::Added { text, publish: false }).collect()
    }

    fn unheard(&mut self, texts: Vec<String>) {
        for text in texts.into_iter().rev() {
            self.added.push_front(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_typed_while_a_run_works_is_its_own_and_one_left_over_is_the_next_request() {
        let (events, _seen) = mpsc::channel();
        let (send, commands) = mpsc::channel();
        let mut io = ChannelIo {
            interrupt: Interrupt::default(),
            events,
            commands,
            queued: VecDeque::new(),
            added: VecDeque::new(),
            mode: Mode::Auto,
        };
        send.send(Command::Add { text: "and post it".into() }).unwrap();
        send.send(Command::ListModels).unwrap();
        let added = io.added();
        assert_eq!(added, [crate::engine::Added { text: "and post it".into(), publish: false }]);
        assert!(matches!(io.next_command(), Some(Command::ListModels)), "other commands wait their turn");
        io.unheard(vec!["one".into(), "two".into()]);
        for want in ["one", "two"] {
            assert!(matches!(io.next_command(), Some(Command::Start { flow, task }) if flow == "auto" && task == want));
        }
        send.send(Command::Add { text: "with nothing running".into() }).unwrap();
        assert!(matches!(io.next_command(), Some(Command::Start { task, .. }) if task == "with nothing running"));
    }
}
