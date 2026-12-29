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
use crate::frontend::{Frontend, Pending, Question};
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
    spawn_resuming(setup, None).expect("starting a new chat cannot fail")
}

/// Starts a chat, optionally continuing the given kept conversation before taking commands.
pub fn spawn_resuming(setup: Setup, id: Option<&str>) -> std::io::Result<Handle> {
    let (commands, inbox) = mpsc::channel::<Command>();
    let (sink, events) = mpsc::channel::<Event>();
    let channel = Arc::new(Channel {
        events: sink,
        waiting: Mutex::new(BTreeMap::new()),
        next_id: AtomicU64::new(0),
        mode: Mutex::new(setup.mode),
        said: Mutex::new(Vec::new()),
        switching: Mutex::default(),
        pending: Arc::default(),
        sent_now: AtomicBool::new(false),
        shut: AtomicBool::new(false),
        kinds: crate::subagents::load(&setup.agent_dirs),
        busy: AtomicBool::new(false),
        background: Mutex::default(),
        stopper: Mutex::default(),
    });
    let (work, queue) = mpsc::channel::<Command>();
    let frontend: Arc<dyn Frontend> = Arc::clone(&channel) as Arc<dyn Frontend>;
    let mut chat = Chat::new(setup, frontend);
    if let Some(id) = id {
        chat.resume_for_run(id)?;
    }
    let interrupt = chat.interrupt();
    let (agents, background) = (chat.agents().clone(), chat.background());
    *channel.background.lock().unwrap_or_else(PoisonError::into_inner) = Some(chat.background());
    *channel.stopper.lock().unwrap_or_else(PoisonError::into_inner) = Some(interrupt.clone());
    // (An agent or a command that ends with no one waiting for it is a message to the worker: a turn when it is idle.)
    let wake = work.clone();
    agents.on_end(Arc::new(move |agent| {
        let _ = wake.send(Command::AgentEnded { agent });
    }));
    let worker = Arc::clone(&channel);
    std::thread::spawn(move || run(chat, &worker, &queue));
    std::thread::spawn(move || {
        for command in inbox {
            let (command, message) = match command {
                Command::Submit { agent: 0, message, text } => (Command::Say { text }, Some(message)),
                Command::Submit { agent, message, text } => (Command::TellAgent { agent, text }, Some(message)),
                other => (other, None),
            };
            match command {
                Command::Answer { id, answer } => channel.answered(id, answer),
                Command::Cancel | Command::Clear | Command::Resume { .. } => {
                    let switching = !matches!(command, Command::Cancel);
                    if switching {
                        let mut slot = channel.switching.lock().unwrap_or_else(PoisonError::into_inner);
                        if slot.is_some() {
                            channel.note("A conversation change is already in progress.");
                            continue;
                        }
                        *slot = Some(Vec::new());
                    } else if let Some(pending) =
                        channel.switching.lock().unwrap_or_else(PoisonError::into_inner).as_mut()
                    {
                        channel.return_pending(std::mem::take(pending));
                    }
                    // (Only a turn at work, or one on its way to the worker: an idle stop would stop the next one.)
                    let mut said = channel.said.lock().unwrap_or_else(PoisonError::into_inner);
                    if channel.busy.load(Ordering::SeqCst) {
                        interrupt.raise();
                        // Explicit stop also retires pending automatic summaries. Results remain inspectable.
                        agents.drop_reports();
                    }
                    // (Started as the next turn, what waited would look as if the stop stopped nothing.)
                    if !said.is_empty() {
                        channel.return_pending(channel.emptied(&mut said));
                    }
                    drop(said);
                    channel.answer_agent(0, &Answer::No { say: None });
                    if switching {
                        let _ = work.send(command);
                    }
                }
                Command::Flow { args } => {
                    let said = channel.said.lock().unwrap_or_else(PoisonError::into_inner);
                    channel.busy.store(true, Ordering::SeqCst);
                    drop(said);
                    let _ = work.send(Command::Flow { args });
                }
                Command::Background { task } => {
                    agents.background_task(&task);
                }
                Command::SendToBackground { agent: None } => {
                    background.send(false);
                }
                Command::SendToBackground { agent: Some(agent) } => {
                    agents.send_to_background(agent);
                }
                Command::TakeBack => {
                    // (Under the lock the turn reads it with: what it has read is not taken back.)
                    let mut said = channel.said.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some(item) = said.pop() {
                        if said.is_empty() {
                            channel.emptied(&mut said);
                        }
                        channel.emit(Event::Unsent { message: item.message, text: item.text });
                    }
                }
                Command::SendNow => channel.send_now(&background, &interrupt),
                Command::TellAgent { agent, text } => {
                    if let Err(why) = agents.submit(agent, &text, message) {
                        channel.emit(Event::Agent { agent, event: Box::new(Event::Unsent { message, text }) });
                        channel.emit(Event::Note { tone: Tone::Warning, text: why });
                    }
                }
                Command::StopAgent { agent } => {
                    agents.stop(agent);
                }
                Command::SetMode { mode } => {
                    *channel.mode.lock().unwrap_or_else(PoisonError::into_inner) = mode;
                    let _ = work.send(Command::SetMode { mode });
                }
                Command::Say { text } => {
                    if let Some(pending) = channel.switching.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
                        pending.push(Pending { message, text });
                        continue;
                    }
                    // (Under the lock the worker drains it with: a message is either read by the turn at work, or
                    // starts the next turn, never left between the two.)
                    let mut said = channel.said.lock().unwrap_or_else(PoisonError::into_inner);
                    if channel.busy.load(Ordering::SeqCst) {
                        said.push(Pending { message, text });
                        if message.is_some() {
                            channel.pending.store(true, Ordering::Release);
                        }
                        // (Read first, as in Claude Code: a command the turn waits on runs on in the background, and
                        // the person has their answer at once, not when the command ends. Then it is on its way to
                        // be read, as if sent now: Ctrl+X Ctrl+S after it finds no call, and would stop the turn.)
                        if background.message() {
                            channel.sent_now.store(true, Ordering::SeqCst);
                        }
                    } else {
                        channel.busy.store(true, Ordering::SeqCst);
                        // (Sent as the turn before it ended: the frontend may hold it for one that waits.)
                        channel.emit(Event::Heard { message, text: text.clone() });
                        let _ = work.send(Command::Say { text });
                    }
                }
                Command::Shutdown => {
                    interrupt.raise();
                    agents.close();
                    channel.shut.store(true, Ordering::SeqCst);
                    channel.answer_all(&Answer::No { say: None });
                    // (It keeps the agents, which keep this channel: let go, so that the chat's servers and
                    // threads end with it.)
                    channel.background.lock().unwrap_or_else(PoisonError::into_inner).take();
                    let _ = work.send(Command::Shutdown);
                    break;
                }
                other => {
                    let _ = work.send(other);
                }
            }
        }
    });
    Ok(Handle { commands, events })
}

/// The worker: one command at a time, a turn for each message.
fn run(mut chat: Chat, channel: &Channel, queue: &Receiver<Command>) {
    channel.emit(chat.settings());
    let mut next: VecDeque<String> = VecDeque::new();
    // (The background agents that ended while a message of the person's was on its way: told after it.)
    let mut later: VecDeque<u32> = VecDeque::new();
    loop {
        // (Shut while a turn worked: what was typed meanwhile is no turn to begin.)
        if channel.shut.load(Ordering::SeqCst) {
            return;
        }
        // (What was typed while the turn before worked, and not read by it: the next turn, answered first.)
        if let Some(text) = next.pop_front() {
            channel.busy.store(true, Ordering::SeqCst);
            chat.say_meanwhile(&text);
            channel.turn_over(&mut next, &chat);
            continue;
        }
        let command = if later.is_empty() {
            let Ok(command) = queue.recv() else { return };
            command
        } else {
            match queue.recv_timeout(crate::interrupt::POLL) {
                Ok(command) => command,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    Command::AgentEnded { agent: later.pop_front().unwrap_or_default() }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        };
        match command {
            Command::Say { text } => {
                channel.busy.store(true, Ordering::SeqCst);
                chat.say(&text);
                channel.turn_over(&mut next, &chat);
            }
            Command::Flow { args } => {
                channel.busy.store(true, Ordering::SeqCst);
                chat.flow_with(&args, Some(&|| channel.unread()));
                channel.turn_over(&mut next, &chat);
            }
            Command::AgentEnded { agent } => {
                // (Under the lock `Say` takes: a message of the person's on its way to be the next turn comes first,
                // and the report after it. Started now, it would keep the message waiting, shown as read.)
                let said = channel.said.lock().unwrap_or_else(PoisonError::into_inner);
                if channel.busy.load(Ordering::SeqCst) {
                    later.push_back(agent);
                    continue;
                }
                // (Taken by the turn that waited for it, meanwhile: nothing to tell.)
                let Some(report) = chat.agents().ready_reports(agent) else { continue };
                channel.busy.store(true, Ordering::SeqCst);
                drop(said);
                chat.say_ended(&report);
                channel.turn_over(&mut next, &chat);
            }
            Command::SetEffort { effort } => {
                chat.set_effort(effort);
                channel.emit(chat.settings());
            }
            Command::SetModel { model, endpoint } => {
                chat.set_model(&model, endpoint);
                channel.emit(chat.settings());
            }
            Command::SetMode { .. } => channel.emit(chat.settings()),
            Command::Clear => {
                let left = leave_behind(&chat, &mut later);
                chat.clear();
                channel.switched(true, &mut next);
                channel.note(&format!("A new conversation.{left}"));
            }
            Command::Resume { id } => {
                let resumed = chat.resume(id.as_deref());
                channel.switched(resumed, &mut next);
                if resumed {
                    let left = leave_behind(&chat, &mut later);
                    channel.note(&format!("The conversation goes on.{left}"));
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
            Command::ShowMemory => channel.note(&chat.memory()),
            Command::Remember { text, everywhere } => match chat.remember(&text, everywhere) {
                Ok(said) => channel.note(&said),
                Err(why) => channel.emit(Event::Note { tone: Tone::Warning, text: format!("Not remembered: {why}") }),
            },
            Command::Rewind { turn: None, .. } => {
                let turns: Vec<String> = chat
                    .turns()
                    .iter()
                    .enumerate()
                    .map(|(i, said)| format!("{}  {}", i + 1, first_line(said)))
                    .collect();
                channel.note(&if turns.is_empty() {
                    "No turn to go back to.".into()
                } else {
                    format!("{}\n/rewind <n> goes back to before turn n (code|chat: only that).", turns.join("\n"))
                });
            }
            Command::Rewind { turn: Some(turn), code, chat: words } => match chat.rewind(turn, code, words) {
                Ok(said) => channel.note(&said),
                Err(why) => channel.emit(Event::Note { tone: Tone::Warning, text: why }),
            },
            Command::Shutdown => return,
            Command::Answer { .. }
            | Command::Cancel
            | Command::Background { .. }
            | Command::SendToBackground { .. }
            | Command::SendNow
            | Command::TakeBack
            | Command::Submit { .. }
            | Command::TellAgent { .. }
            | Command::StopAgent { .. } => {}
        }
    }
}

/// Another conversation begins (`/clear`, `/resume`): the background agents and commands of the one before are
/// stopped, and none of their reports comes into this one, where nothing is known of them. What is said of it.
fn leave_behind(chat: &Chat, later: &mut VecDeque<u32>) -> String {
    later.clear();
    let stopped = chat.agents().stop_all();
    chat.agents().drop_reports();
    if stopped.is_empty() {
        return String::new();
    }
    let numbers: Vec<String> = stopped.iter().map(u32::to_string).collect();
    format!(" The background work of the one before is stopped: {}.", numbers.join(", "))
}

/// The frontend the chat sees: events into the channel, questions waiting for their answer by number.
struct Channel {
    events: Sender<Event>,
    /// The questions waiting, by number: the agent that asked, and where its answer goes.
    waiting: Mutex<BTreeMap<u64, (u32, Sender<Answer>)>>,
    next_id: AtomicU64,
    mode: Mutex<Mode>,
    said: Mutex<Vec<Pending>>,
    switching: Mutex<Option<Vec<Pending>>>,
    pending: Arc<AtomicBool>,
    /// What is in `said` was sent now (Ctrl+X Ctrl+S): it is on its way to be read. Changed under `said`'s lock, and
    /// cleared whenever `said` is emptied.
    sent_now: AtomicBool,
    /// The chat is shut: nobody is left to answer, so a question asked from now on is answered no at once.
    shut: AtomicBool,
    /// The person's own agents, whom a message may name.
    kinds: Vec<crate::subagents::Subagent>,
    /// A turn works, or is about to.
    busy: AtomicBool,
    /// Where a call of the turn's waits: told of a message typed meanwhile, and that none waits to be read any more.
    /// Both under `said`'s lock, as the message itself is kept and read.
    background: Mutex<Option<crate::background::Background>>,
    /// The main agent's turn is stopped: a question of its asked from then on has nobody waiting to hear it.
    stopper: Mutex<Option<crate::chat::Stopper>>,
}

impl Channel {
    /// Gives back to the person's input the messages that were not sent, the latest first.
    fn return_pending(&self, items: Vec<Pending>) {
        for item in items.into_iter().rev() {
            self.emit(Event::Unsent { message: item.message, text: item.text });
        }
    }

    /// The switch of conversation ended: what was typed meanwhile is heard and queued, or given back when it failed.
    fn switched(&self, ok: bool, next: &mut VecDeque<String>) {
        let mut slot = self.switching.lock().unwrap_or_else(PoisonError::into_inner);
        let pending = slot.take().unwrap_or_default();
        if !ok {
            self.return_pending(pending);
            return;
        }
        if !pending.is_empty() {
            self.busy.store(true, Ordering::SeqCst);
        }
        for item in pending {
            self.emit(Event::Heard { message: item.message, text: item.text.clone() });
            next.push_back(item.text);
        }
    }

    /// Gives the answer to whoever asked question `id`, if it still waits.
    fn answered(&self, id: u64, answer: Answer) {
        if let Some((_, waiter)) = self.waiting.lock().unwrap_or_else(PoisonError::into_inner).remove(&id) {
            let _ = waiter.send(answer);
        }
    }

    /// Gives one answer to every question that waits.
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

    /// Ctrl+X Ctrl+S: what waits in `said` is read next. What the turn's call waits on goes to the background, else the
    /// turn stops, and what waits is the next turn.
    fn send_now(&self, background: &crate::background::Background, interrupt: &crate::chat::Stopper) {
        // (Under the lock the turn reads it with: nothing waits once it was read.)
        let said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        // (Pressed again before what waits was read: the first press does it already. The call it sent to the
        // background has returned, so a second would find none and stop the whole turn.)
        if said.is_empty() || self.sent_now.swap(true, Ordering::SeqCst) {
            return;
        }
        if !background.send(true) {
            // (It stays in `said`: the next turn's, as soon as this one has stopped.)
            interrupt.raise();
            drop(said);
            self.answer_agent(0, &Answer::No { say: None });
        }
    }

    /// What `said` (held under its lock) had: nothing is sent now any more.
    fn emptied(&self, said: &mut Vec<Pending>) -> Vec<Pending> {
        self.pending.store(false, Ordering::Release);
        self.sent_now.store(false, Ordering::SeqCst);
        if let Some(background) = self.background.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            background.no_message();
        }
        std::mem::take(said)
    }

    /// The messages typed while a turn worked and not read yet, read now.
    fn unread(&self) -> Vec<String> {
        let said = self.emptied(&mut self.said.lock().unwrap_or_else(PoisonError::into_inner));
        for item in &said {
            self.emit(Event::Heard { message: item.message, text: item.text.clone() });
        }
        said.into_iter().map(|m| m.text).collect()
    }

    /// The turn at work ended: what was typed meanwhile and no model read is a turn of its own, the next.
    fn turn_over(&self, next: &mut VecDeque<String>, chat: &Chat) {
        // (Under the lock `Say` takes: a message is read here, or starts a turn itself.)
        let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        let unheard = self.emptied(&mut said);
        let has_unheard = !unheard.is_empty();
        if has_unheard {
            for item in &unheard {
                self.emit(Event::Heard { message: item.message, text: item.text.clone() });
            }
            next.push_back(unheard.into_iter().map(|m| m.text).collect::<Vec<_>>().join("\n\n"));
        }
        // (Nothing more to do: a stop that came as the turn ended is not the next message's. Nor is the stop that made
        // way for what was typed, which a person's own stop would have taken away.)
        if next.is_empty() || has_unheard {
            chat.ready();
        }
        self.busy.store(!next.is_empty(), Ordering::SeqCst);
    }

    /// Tells the person something, as a plain note.
    fn note(&self, text: &str) {
        self.emit(Event::Note { tone: Tone::Info, text: text.into() });
    }
}

impl Frontend for Channel {
    fn follow_up(&self) -> Option<Arc<AtomicBool>> {
        Some(self.pending.clone())
    }
    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn ask(&self, question: Question) -> Answer {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let (answer, wait) = mpsc::channel();
        let Question { title, question, effect, preview, publication, agent, open, plan, kind } = question;
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).insert(id, (agent, answer));
        // (Asked as the chat was shut, after those who waited were answered: this one would wait for ever.)
        if self.shut.load(Ordering::SeqCst) {
            self.waiting.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
            return Answer::No { say: None };
        }
        // (Stopped between the gate's look and here: the stop answered those who waited then, and this one came
        // after. Raised before they are answered, so one of the two sees the other.)
        let stopped = self
            .stopper
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(crate::chat::Stopper::is_raised);
        if agent == 0 && stopped && self.waiting.lock().unwrap_or_else(PoisonError::into_inner).remove(&id).is_some() {
            return Answer::No { say: None };
        }
        let asked = if let Some(plan) = plan {
            Event::PlanAsked { id, plan }
        } else if open {
            Event::QuestionAsked { id, title, question }
        } else {
            Event::PermissionAsked { id, title, question, effect, preview, publication, kind }
        };
        // (A background agent's question is shown under its number, as its other events are.)
        self.emit(if agent == 0 { asked } else { Event::Agent { agent, event: Box::new(asked) } });
        wait.recv().unwrap_or(Answer::No { say: None })
    }

    fn mode(&self) -> Mode {
        *self.mode.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn said(&self) -> Vec<String> {
        let said = self.unread();
        // (Read by the turn at work: an agent of the person's it names is to be given the work.)
        said.iter().map(|text| crate::subagents::noted(&self.kinds, text)).collect()
    }

    fn withdraw(&self, agent: u32) {
        self.answer_agent(agent, &Answer::No { say: None });
    }
}

/// The first line of a text, cut to 80 characters.
fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() > 80 { format!("{}…", line.chars().take(79).collect::<String>()) } else { line.into() }
}

#[cfg(test)]
mod tests;
