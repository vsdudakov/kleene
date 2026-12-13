//! A chat on a thread of its own, driven by [`Command`]s, its [`Event`]s read from a channel: how a frontend that
//! must never wait (the terminal, the voice) uses the core.
//!
//! ```text
//!   frontend ── Command ──► dispatcher ──► worker (the Chat: one turn at a time)
//!       ▲                      │  answers, Cancel, the mode,         │
//!       │                      │  messages typed during a turn       │
//!       └────── Event ─────────┴─────────────────────────────────────┘
//! ```
//!
//! The dispatcher answers at once what needs no turn: an answer to a question, a stop, the mode, a message typed
//! while a turn works (the turn takes it at its next step). Everything else goes to the worker, in order.

use crate::chat::{Chat, Setup};
use crate::events::{Answer, Command, Event, Mode, Tone};
use crate::frontend::{Frontend, Question};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

/// The frontend's end of a session.
pub struct Handle {
    pub commands: Sender<Command>,
    pub events: Receiver<Event>,
}

/// Starts a chat on its own thread.
pub fn spawn(setup: Setup) -> Handle {
    let (commands, inbox) = mpsc::channel::<Command>();
    let (sink, events) = mpsc::channel::<Event>();
    let channel = Arc::new(Channel {
        events: sink,
        waiting: Mutex::new(BTreeMap::new()),
        next_id: AtomicU64::new(0),
        mode: Mutex::new(setup.mode),
        said: Mutex::new(Vec::new()),
        busy: AtomicBool::new(false),
    });
    let (work, queue) = mpsc::channel::<Command>();
    let frontend: Arc<dyn Frontend> = Arc::clone(&channel) as Arc<dyn Frontend>;
    let chat = Chat::new(setup, frontend);
    let interrupt = chat.interrupt();
    let agents = chat.agents().clone();
    let worker = Arc::clone(&channel);
    std::thread::spawn(move || run(chat, &worker, &queue));
    std::thread::spawn(move || {
        for command in inbox {
            match command {
                Command::Answer { id, answer } => channel.answered(id, answer),
                Command::Cancel => {
                    interrupt.raise();
                    channel.answer_agent(0, &Answer::No { say: None });
                }
                Command::Background { task } => {
                    agents.start(&task);
                }
                Command::StopAgent { agent } => {
                    agents.stop(agent);
                    channel.answer_agent(agent, &Answer::No { say: None });
                }
                Command::SetMode { mode } => {
                    *channel.mode.lock().unwrap_or_else(PoisonError::into_inner) = mode;
                    let _ = work.send(Command::SetMode { mode });
                }
                Command::Say { text } => {
                    // (Under the lock the worker drains it with: a message is either read by the turn at work, or
                    // starts the next turn, never left between the two.)
                    let mut said = channel.said.lock().unwrap_or_else(PoisonError::into_inner);
                    if channel.busy.load(Ordering::SeqCst) {
                        said.push(text);
                    } else {
                        channel.busy.store(true, Ordering::SeqCst);
                        let _ = work.send(Command::Say { text });
                    }
                }
                Command::Shutdown => {
                    interrupt.raise();
                    agents.stop_all();
                    channel.answer_all(&Answer::No { say: None });
                    let _ = work.send(Command::Shutdown);
                    break;
                }
                other => {
                    let _ = work.send(other);
                }
            }
        }
    });
    Handle { commands, events }
}

/// The worker: one command at a time, a turn for each message.
fn run(mut chat: Chat, channel: &Channel, queue: &Receiver<Command>) {
    channel.emit(chat.settings());
    let mut next: VecDeque<String> = VecDeque::new();
    loop {
        let command = match next.pop_front() {
            Some(text) => Command::Say { text },
            None => match queue.recv() {
                Ok(command) => command,
                Err(_) => return,
            },
        };
        match command {
            Command::Say { text } => {
                channel.busy.store(true, Ordering::SeqCst);
                chat.say(&text);
                // (What the person typed and no model read before the turn ended is a turn of its own, next.)
                let mut said = channel.said.lock().unwrap_or_else(PoisonError::into_inner);
                let unheard = std::mem::take(&mut *said);
                if !unheard.is_empty() {
                    next.push_back(unheard.join("\n\n"));
                }
                channel.busy.store(!next.is_empty(), Ordering::SeqCst);
            }
            Command::SetEffort { effort } => {
                chat.set_effort(effort);
                channel.emit(chat.settings());
            }
            Command::SetModel { model } => {
                chat.set_model(&model);
                channel.emit(chat.settings());
            }
            Command::SetMode { .. } => channel.emit(chat.settings()),
            Command::Clear => {
                chat.clear();
                channel.note("A new conversation.");
            }
            Command::Resume { id } => {
                if chat.resume(id.as_deref()) {
                    channel.note("The conversation goes on.");
                } else {
                    channel.note("There is no such kept conversation.");
                }
            }
            Command::ListSessions => {
                let list: Vec<String> =
                    chat.sessions().iter().take(20).map(|s| format!("{}  {}", s.id, s.title)).collect();
                channel.note(&if list.is_empty() { "No kept conversations.".into() } else { list.join("\n") });
            }
            Command::ShowPermissions => channel.note(&chat.describe_permissions()),
            Command::Shutdown => return,
            Command::Answer { .. } | Command::Cancel | Command::Background { .. } | Command::StopAgent { .. } => {}
        }
    }
}

/// The frontend the chat sees: events into the channel, questions waiting for their answer by number.
struct Channel {
    events: Sender<Event>,
    /// The questions waiting, by number: the agent that asked, and where its answer goes.
    waiting: Mutex<BTreeMap<u64, (u32, Sender<Answer>)>>,
    next_id: AtomicU64,
    mode: Mutex<Mode>,
    said: Mutex<Vec<String>>,
    /// A turn works, or is about to.
    busy: AtomicBool,
}

impl Channel {
    fn answered(&self, id: u64, answer: Answer) {
        if let Some((_, waiter)) = self.waiting.lock().unwrap_or_else(PoisonError::into_inner).remove(&id) {
            let _ = waiter.send(answer);
        }
    }

    fn answer_all(&self, answer: &Answer) {
        for (_, (_, waiter)) in std::mem::take(&mut *self.waiting.lock().unwrap_or_else(PoisonError::into_inner)) {
            let _ = waiter.send(answer.clone());
        }
    }

    /// Answers the questions agent `agent` waits on.
    fn answer_agent(&self, agent: u32, answer: &Answer) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let ids: Vec<u64> = waiting.iter().filter(|(_, (asker, _))| *asker == agent).map(|(id, _)| *id).collect();
        for id in ids {
            if let Some((_, waiter)) = waiting.remove(&id) {
                let _ = waiter.send(answer.clone());
            }
        }
    }

    fn note(&self, text: &str) {
        self.emit(Event::Note { tone: Tone::Info, text: text.into() });
    }
}

impl Frontend for Channel {
    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn ask(&self, question: Question) -> Answer {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let (answer, wait) = mpsc::channel();
        let Question { title, question, effect, preview, publication, agent } = question;
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).insert(id, (agent, answer));
        self.emit(Event::PermissionAsked { id, title, question, effect, preview, publication });
        wait.recv().unwrap_or(Answer::No { say: None })
    }

    fn mode(&self) -> Mode {
        *self.mode.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn said(&self) -> Vec<String> {
        std::mem::take(&mut *self.said.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Effect;

    fn channel() -> (Arc<Channel>, Receiver<Event>) {
        let (sink, events) = mpsc::channel();
        let channel = Channel {
            events: sink,
            waiting: Mutex::new(BTreeMap::new()),
            next_id: AtomicU64::new(0),
            mode: Mutex::new(Mode::Ask),
            said: Mutex::new(Vec::new()),
            busy: AtomicBool::new(false),
        };
        (Arc::new(channel), events)
    }

    fn ask(channel: &Arc<Channel>, agent: u32) -> std::thread::JoinHandle<Answer> {
        let channel = Arc::clone(channel);
        let question = Question {
            title: "Shell(ls)".into(),
            question: "Run it?".into(),
            effect: Effect::Execute,
            preview: None,
            publication: false,
            agent,
        };
        std::thread::spawn(move || channel.ask(question))
    }

    #[test]
    fn a_stopped_agents_question_is_answered_and_the_others_wait_on() {
        let (channel, events) = channel();
        let (main, background) = (ask(&channel, 0), ask(&channel, 2));
        for _ in 0..2 {
            assert!(matches!(events.recv().unwrap(), Event::PermissionAsked { .. }));
        }
        channel.answer_agent(2, &Answer::No { say: None });
        assert_eq!(background.join().unwrap(), Answer::No { say: None });
        assert!(!main.is_finished(), "the main agent's question still waits");
        let id = *channel.waiting.lock().unwrap().keys().next().unwrap();
        channel.answered(id, Answer::Yes);
        assert_eq!(main.join().unwrap(), Answer::Yes);
    }
}
