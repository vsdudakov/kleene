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
        kinds: crate::subagents::load(&setup.agent_dirs),
        busy: AtomicBool::new(false),
        background: std::sync::OnceLock::new(),
    });
    let (work, queue) = mpsc::channel::<Command>();
    let frontend: Arc<dyn Frontend> = Arc::clone(&channel) as Arc<dyn Frontend>;
    let mut chat = Chat::new(setup, frontend);
    if let Some(id) = id {
        chat.resume_for_run(id)?;
    }
    let interrupt = chat.interrupt();
    let (agents, background) = (chat.agents().clone(), chat.background());
    let _ = channel.background.set(chat.background());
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
    Ok(Handle { commands, events })
}

/// The worker: one command at a time, a turn for each message.
fn run(mut chat: Chat, channel: &Channel, queue: &Receiver<Command>) {
    channel.emit(chat.settings());
    let mut next: VecDeque<String> = VecDeque::new();
    // (The background agents that ended while a message of the person's was on its way: told after it.)
    let mut later: VecDeque<u32> = VecDeque::new();
    loop {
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
                chat.flow(&args);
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
    /// The person's own agents, whom a message may name.
    kinds: Vec<crate::subagents::Subagent>,
    /// A turn works, or is about to.
    busy: AtomicBool,
    /// Where a call of the turn's waits: told of a message typed meanwhile, and that none waits to be read any more.
    /// Both under `said`'s lock, as the message itself is kept and read.
    background: std::sync::OnceLock<crate::background::Background>,
}

impl Channel {
    fn return_pending(&self, items: Vec<Pending>) {
        for item in items.into_iter().rev() {
            self.emit(Event::Unsent { message: item.message, text: item.text });
        }
    }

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
        if let Some(background) = self.background.get() {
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

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() > 80 { format!("{}…", line.chars().take(79).collect::<String>()) } else { line.into() }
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
            mode: Mutex::new(Mode::Manual),
            said: Mutex::new(Vec::new()),
            switching: Mutex::default(),
            pending: Arc::default(),
            sent_now: AtomicBool::new(false),
            kinds: Vec::new(),
            busy: AtomicBool::new(false),
            background: std::sync::OnceLock::new(),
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
            open: false,
            plan: None,
            kind: None,
        };
        std::thread::spawn(move || channel.ask(question))
    }

    #[test]
    fn a_stopped_agents_question_is_answered_and_the_others_wait_on() {
        let (channel, events) = channel();
        let (main, background) = (ask(&channel, 0), ask(&channel, 2));
        // (In either order: the main agent's as it is, agent 2's under its number.)
        let (mut mains, mut agent_2) = (0, 0);
        for _ in 0..2 {
            match events.recv().unwrap() {
                Event::PermissionAsked { .. } => mains += 1,
                Event::Agent { agent: 2, event } if matches!(*event, Event::PermissionAsked { .. }) => agent_2 += 1,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!((mains, agent_2), (1, 1));
        channel.answer_agent(2, &Answer::No { say: None });
        assert_eq!(background.join().unwrap(), Answer::No { say: None });
        assert!(!main.is_finished(), "the main agent's question still waits");
        let id = *channel.waiting.lock().unwrap().keys().next().unwrap();
        channel.answered(id, Answer::Yes);
        assert_eq!(main.join().unwrap(), Answer::Yes);
    }

    #[test]
    fn a_message_typed_during_a_turn_is_heard_only_once_it_is_read() {
        let (channel, events) = channel();
        channel.said.lock().unwrap().push("and the tests".into());
        assert!(events.try_recv().is_err(), "it waits, and the person sees that it does");
        assert_eq!(channel.said(), ["and the tests"]);
        assert_eq!(events.try_recv().unwrap(), Event::Heard { message: None, text: "and the tests".into() });
        assert!(channel.said().is_empty() && events.try_recv().is_err());
    }

    #[test]
    fn sent_now_twice_while_a_call_waits_sends_it_to_the_background_and_stops_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let (channel, _events) = channel();
        let chat = Chat::new(crate::chat::setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1"), channel.clone());
        let (background, interrupt) = (chat.background(), chat.interrupt());
        channel.said.lock().unwrap().push("and this".into());
        let waiting = background.wait();
        channel.send_now(&background, &interrupt);
        assert!(waiting.sent() && !interrupt.is_raised());
        // (The call returned, its message not read yet: pressed again, the turn goes on all the same.)
        drop(waiting);
        channel.send_now(&background, &interrupt);
        assert!(!interrupt.is_raised(), "a second press stopped the turn");
        assert!(background.message_first());
        // (Read, and another message sent now with no call waiting: that one stops the turn.)
        assert_eq!(channel.said(), ["and this"]);
        channel.said.lock().unwrap().push("and that".into());
        channel.send_now(&background, &interrupt);
        assert!(interrupt.is_raised());
    }

    /// Waits until the message is stopped: its turn cancelled, or, sent as the turn before was still ending, unsent.
    fn stopped(session: &Handle) {
        loop {
            match session.events.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
                Event::TurnFinished { result } => {
                    return assert_eq!(result.stop, Some(crate::events::Stop::Cancelled));
                }
                Event::Unsent { .. } => return,
                _ => {}
            }
        }
    }

    #[test]
    fn queued_clarifications_cross_a_successful_switch_only() {
        let (channel, events) = channel();
        let mut next = VecDeque::new();
        for ok in [false, true] {
            *channel.switching.lock().unwrap() =
                Some(vec![Pending { message: Some(41), text: "new conversation".into() }]);
            channel.switched(ok, &mut next);
            if ok {
                assert_eq!(next.pop_front().unwrap(), "new conversation");
                assert!(matches!(events.try_recv().unwrap(), Event::Heard { message: Some(41), .. }));
            } else {
                assert!(next.is_empty());
                assert!(matches!(events.try_recv().unwrap(), Event::Unsent { message: Some(41), .. }));
            }
        }
    }

    #[test]
    fn interactive_input_preempts_a_silent_model_in_the_same_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let session =
            spawn(crate::chat::setup_for_tests(tmp.path(), &format!("http://{}/v1", silent.local_addr().unwrap())));
        session.commands.send(Command::Say { text: "start".into() }).unwrap();
        let mut receipts = 0;
        let mut started: Option<std::time::Instant> = None;
        loop {
            let e = session.events.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            match e {
                Event::ModelStarted { .. } => {
                    if let Some(at) = started {
                        eprintln!("follow-up latency {:?}", at.elapsed());
                        break;
                    }
                    started = Some(std::time::Instant::now());
                    session
                        .commands
                        .send(Command::Submit { agent: 0, message: 42, text: "clarification".into() })
                        .unwrap();
                }
                Event::Heard { message: Some(42), .. } => receipts += 1,
                Event::Unsent { .. } | Event::TurnFinished { .. } => panic!("unexpected {e:?}"),
                _ => {}
            }
        }
        assert_eq!(receipts, 1);
        session.commands.send(Command::Shutdown).unwrap();
    }

    #[test]
    fn ready_reports_are_joined_once() {
        let tmp = tempfile::tempdir().unwrap();
        let (channel, _events) = channel();
        let (chat, _listener) = silent_chat(tmp.path(), &channel);
        let a = ended_command(&chat);
        let b = ended_command(&chat);
        let joined = chat.agents().ready_reports(a).unwrap();
        assert!(joined.contains(&format!("Command {a}")) && joined.contains(&format!("Command {b}")));
        assert_eq!(chat.agents().ready_reports(b), None);
    }

    #[test]
    fn a_waiting_message_sent_at_once_interrupts_the_reply_and_is_the_next_turn() {
        let tmp = tempfile::tempdir().unwrap();
        // (A server that takes the connection and never answers: a reply being written, which cannot move.)
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let session =
            spawn(crate::chat::setup_for_tests(tmp.path(), &format!("http://{}/v1", silent.local_addr().unwrap())));
        let send = |command| session.commands.send(command).unwrap();
        let until = |wanted: &dyn Fn(&Event) -> bool| {
            let mut seen = Vec::new();
            loop {
                let event = session.events.recv_timeout(std::time::Duration::from_secs(20)).expect("the event");
                let found = wanted(&event);
                seen.push(event);
                if found {
                    return seen;
                }
            }
        };
        let asked = |e: &Event| matches!(e, Event::ModelStarted { .. });
        send(Command::Say { text: "work".into() });
        until(&asked);
        // (With nothing waiting it is nothing: the turn works on.)
        send(Command::SendNow);
        send(Command::Say { text: "and this".into() });
        send(Command::SendNow);
        let seen = until(&asked);
        let stops = seen.iter().filter_map(|e| match e {
            Event::TurnFinished { result } => Some(result.stop),
            _ => None,
        });
        assert_eq!(stops.collect::<Vec<_>>(), [Some(crate::events::Stop::Cancelled)]);
        assert!(seen.contains(&Event::Heard { message: None, text: "and this".into() }), "{seen:?}");
        assert!(!seen.iter().any(|e| matches!(e, Event::Unsent { .. })), "{seen:?}");
        // (The model is told it waited: its reply begins with a word to the person, not with the work alone. It is
        // told as it is asked, just after it started.)
        std::thread::sleep(std::time::Duration::from_secs(1));
        silent.set_nonblocking(true).unwrap();
        let mut asked = String::new();
        while let Ok((mut connection, _)) = silent.accept() {
            connection.set_nonblocking(false).unwrap();
            connection.set_read_timeout(Some(std::time::Duration::from_millis(500))).unwrap();
            let mut buf = [0u8; 8192];
            while let Ok(n @ 1..) = std::io::Read::read(&mut connection, &mut buf) {
                asked.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        }
        let meanwhile = asked.matches("came while you worked on the turn before").count();
        assert_eq!(meanwhile, 1, "{asked}");
        send(Command::Shutdown);
    }

    /// A chat for `channel`, its model a server that takes the connection and never answers; and that server.
    fn silent_chat(root: &std::path::Path, channel: &Arc<Channel>) -> (Chat, std::net::TcpListener) {
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let setup = crate::chat::setup_for_tests(root, &format!("http://{}/v1", silent.local_addr().unwrap()));
        (Chat::new(setup, Arc::clone(channel) as Arc<dyn Frontend>), silent)
    }

    /// A command of the main agent's that ended, its report not taken: its number.
    fn ended_command(chat: &Chat) -> u32 {
        let agents = chat.agents();
        let shown = Arc::new(crate::frontend::Tagged::new(0, agents.frontend()));
        let id = agents.adopt_command("make", crate::Interrupt::default(), shown, 0);
        assert!(agents.finish(id, crate::agents::broke("make".into(), &"it broke")).is_none());
        id
    }

    #[test]
    fn a_report_that_comes_as_the_person_s_message_is_on_its_way_is_told_after_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (channel, _events) = channel();
        let (chat, silent) = silent_chat(tmp.path(), &channel);
        let id = ended_command(&chat);
        // (The command ended just as the person wrote: its report, then their message, on their way to the worker.)
        let (work, queue) = mpsc::channel();
        work.send(Command::AgentEnded { agent: id }).unwrap();
        channel.busy.store(true, Ordering::SeqCst);
        work.send(Command::Say { text: "hello there".into() }).unwrap();
        let worker = Arc::clone(&channel);
        std::thread::spawn(move || run(chat, &worker, &queue));
        // (The first turn never ends: what it was on is the one asked.)
        std::thread::sleep(std::time::Duration::from_secs(1));
        silent.set_nonblocking(true).unwrap();
        let mut asked = String::new();
        while let Ok((mut connection, _)) = silent.accept() {
            connection.set_nonblocking(false).unwrap();
            connection.set_read_timeout(Some(std::time::Duration::from_millis(500))).unwrap();
            let mut buf = [0u8; 8192];
            while let Ok(n @ 1..) = std::io::Read::read(&mut connection, &mut buf) {
                asked.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        }
        assert!(asked.contains("hello there"), "{asked}");
        assert!(!asked.contains("ended while no turn of yours waited"), "{asked}");
    }

    #[test]
    fn a_new_conversation_stops_the_background_work_of_the_one_before_and_takes_none_of_its_reports() {
        let tmp = tempfile::tempdir().unwrap();
        let (channel, _events) = channel();
        let (chat, _silent) = silent_chat(tmp.path(), &channel);
        let ended = ended_command(&chat);
        let stop = crate::Interrupt::default();
        let shown = Arc::new(crate::frontend::Tagged::new(0, chat.agents().frontend()));
        let working = chat.agents().adopt_command("serve", stop.clone(), shown, 0);
        let mut later = VecDeque::from([ended]);
        let said = leave_behind(&chat, &mut later);
        assert_eq!(said, format!(" The background work of the one before is stopped: {working}."));
        assert!(stop.is_raised() && later.is_empty());
        assert_eq!(chat.agents().unreported(ended), None, "its report is not told in the new conversation");
        // (Stopped, it ends, as its thread would end it.)
        chat.agents().finish(working, crate::agents::broke("serve".into(), &"stopped"));
        assert_eq!(leave_behind(&chat, &mut later), "", "nothing at work: nothing said");
    }

    #[test]
    fn a_message_not_read_yet_is_taken_back_and_the_turn_works_on() {
        let tmp = tempfile::tempdir().unwrap();
        // (A server that takes the connection and never answers: the turn works, and reads nothing.)
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let session =
            spawn(crate::chat::setup_for_tests(tmp.path(), &format!("http://{}/v1", silent.local_addr().unwrap())));
        let send = |command| session.commands.send(command).unwrap();
        send(Command::Say { text: "work".into() });
        send(Command::Say { text: "and this".into() });
        send(Command::TakeBack);
        loop {
            let event = session.events.recv_timeout(std::time::Duration::from_secs(20)).expect("the event");
            assert!(!matches!(event, Event::TurnFinished { .. }), "{event:?}");
            if event == (Event::Unsent { message: None, text: "and this".into() }) {
                break;
            }
        }
        send(Command::Shutdown);
    }

    #[test]
    fn a_stop_right_after_the_message_stops_its_turn_and_no_other() {
        let tmp = tempfile::tempdir().unwrap();
        // (A server that takes the connection and never answers.)
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let session =
            spawn(crate::chat::setup_for_tests(tmp.path(), &format!("http://{}/v1", silent.local_addr().unwrap())));
        let send = |command| session.commands.send(command).unwrap();
        // (With nothing at work, a stop is nobody's.)
        send(Command::Cancel);
        for _ in 0..20 {
            send(Command::Say { text: "work".into() });
            send(Command::Cancel);
            stopped(&session);
        }
        send(Command::Cancel);
        std::thread::sleep(std::time::Duration::from_millis(300));
        send(Command::Say { text: "work".into() });
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(
            !session.events.try_iter().any(|e| matches!(e, Event::TurnFinished { .. })),
            "the stop before it is not its own"
        );
        // (What was typed while it worked comes back, and starts nothing.)
        send(Command::Say { text: "and this".into() });
        send(Command::Cancel);
        let mut seen = Vec::new();
        while let Ok(event) = session.events.recv_timeout(std::time::Duration::from_millis(700)) {
            seen.push(event);
        }
        assert!(seen.contains(&Event::Unsent { message: None, text: "and this".into() }), "{seen:?}");
        assert_eq!(seen.iter().filter(|e| matches!(e, Event::TurnFinished { .. })).count(), 1);
        assert!(!seen.iter().any(|e| matches!(e, Event::TurnStarted { .. })), "{seen:?}");
        send(Command::Shutdown);
    }
}
