//! The UI's view of the core: the main agent and the agents working in the background, each a row of the tray
//! with its transcript and how it is doing.
//!
//! The core is one session ([`kleene_core::session`]). Its events are the main agent's; a background agent's come
//! wrapped in `Event::Agent` under its number, which is its id here. The main agent is [`MAIN_ID`].
//! The UI's [`Command`]s are the core's, and a few kleene answers here: a shell command typed with `!`, the models
//! the endpoint serves.

use kleene_core::chat::Setup;
use kleene_core::events::{self, Event, Status, Stop, Tone};
use kleene_core::session::{self, Handle};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc;

pub type AgentId = u32;
/// The main agent.
pub const MAIN_ID: AgentId = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentStatus {
    /// Waits for a message.
    Idle,
    Running,
    /// Waits for the person's answer.
    WaitingForYou,
    Done,
    /// Stopped before it answered (a refusal, a limit).
    Stuck,
    Failed,
    Cancelled,
}

impl AgentStatus {
    /// Whether the agent is at work or waits for the person: it can still be stopped.
    pub fn is_active(self) -> bool {
        matches!(self, AgentStatus::Running | AgentStatus::WaitingForYou)
    }
}

#[derive(Clone, Debug)]
pub struct AgentInfo {
    pub id: AgentId,
    pub name: String,
    pub status: AgentStatus,
    /// The agent that started it: the main agent, for every background agent.
    pub parent: Option<AgentId>,
    /// A command sent to the background, not an agent.
    pub command: bool,
    pub retryable: bool,
    pub attempt: usize,
    pub previous: Option<AgentId>,
    pub next: Option<AgentId>,
    /// A command that went there to make way for the person's message, not by their key.
    pub quiet: bool,
    /// When its turn began, while it works; how long it took, once it is done.
    pub started: Option<std::time::Instant>,
    pub elapsed: Option<std::time::Duration>,
    pub model_calls: u64,
    pub tokens_received: u64,
    /// What it does now: the tool it called last, or the last line a running command printed; empty when it does
    /// nothing.
    pub doing: String,
}

impl AgentInfo {
    /// Whether the task can be run again: an ended one, and only its latest attempt.
    pub fn can_retry(&self) -> bool {
        self.retryable
            && self.next.is_none()
            && matches!(
                self.status,
                AgentStatus::Failed | AgentStatus::Stuck | AgentStatus::Cancelled | AgentStatus::Done
            )
    }

    /// An agent just listed: idle, its first attempt, nothing counted yet.
    fn new(id: AgentId, name: String, parent: Option<AgentId>) -> AgentInfo {
        AgentInfo {
            id,
            name,
            status: AgentStatus::Idle,
            parent,
            command: false,
            retryable: false,
            attempt: 1,
            previous: None,
            next: None,
            quiet: false,
            started: None,
            elapsed: None,
            model_calls: 0,
            tokens_received: 0,
            doing: String::new(),
        }
    }
}

/// The person's answer to a question: the core's, or words, which are a no with what they said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    Always,
    AlwaysKind,
    No { say: Option<String> },
    Text { text: String },
}

impl Answer {
    /// The answer as the core takes it: the person's text is a refusal that says why.
    fn core(self) -> events::Answer {
        match self {
            Answer::Yes => events::Answer::Yes,
            Answer::Always => events::Answer::Always,
            Answer::AlwaysKind => events::Answer::AlwaysKind,
            Answer::No { say } => events::Answer::No { say },
            Answer::Text { text } => events::Answer::No { say: Some(text) },
        }
    }
}

/// What the UI asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// A message for the agent.
    Start {
        task: String,
    },
    /// A message typed while the agent works: it takes it at its next step.
    Submit {
        message: u64,
        agent: AgentId,
        text: String,
    },
    Answer {
        id: u64,
        answer: Answer,
    },
    /// Another model; with `endpoint`, of that endpoint (its URL and key).
    SetModel {
        model: String,
        endpoint: Option<(String, Option<kleene_core::model::Key>)>,
    },
    SetEffort {
        effort: kleene_core::model::Effort,
    },
    SetMode {
        mode: events::Mode,
    },
    Clear,
    Resume {
        id: Option<String>,
    },
    ListSessions,
    ShowPermissions,
    /// A command the person typed with `!`: run here, its output shown and given to the next message.
    Shell {
        command: String,
    },
    /// Sends the command, the MCP call or the agent that agent `agent` waits on to the background (Ctrl+B).
    SendToBackground {
        agent: AgentId,
    },
    /// What was typed while the main agent works is read now (Ctrl+X Ctrl+S).
    SendNow,
    /// A message not yet read comes back to the input.
    TakeBack,
    /// Back to before a turn (`None`: lists them).
    Rewind {
        turn: Option<usize>,
        code: bool,
        chat: bool,
    },
    ShowMemory,
    Remember {
        text: String,
        everywhere: bool,
    },
    /// `/flow`: the flows listed, or `<name> <input>` run.
    Flow {
        args: String,
    },
}

pub struct Agents {
    handle: Handle,
    infos: Vec<AgentInfo>,
    main_turns: usize,
    /// The dispatcher emits one retryable `AgentStarted` per `Background` command, in order.
    starts: VecDeque<Option<AgentId>>,
    transcripts: HashMap<AgentId, Vec<Event>>,
    root: std::path::PathBuf,
    /// The output of `!` commands, given to the next message.
    shell: Vec<String>,
    /// Notes kleene said itself, given at the next poll.
    pending: Vec<Event>,
    /// The `!` commands' outputs, from the threads they run on; and the stop of the one running.
    shell_done: (mpsc::Sender<String>, mpsc::Receiver<String>),
    shell_stop: kleene_core::Interrupt,
    /// How many `!` commands are running.
    shell_running: usize,
}

impl Agents {
    /// Starts the session and lists its main agent.
    pub fn new(setup: Setup) -> Agents {
        let root = setup.root.clone();
        let main = AgentInfo::new(MAIN_ID, "main".into(), None);
        Agents {
            handle: session::spawn(setup),
            infos: vec![main],
            main_turns: 0,
            starts: VecDeque::new(),
            transcripts: HashMap::new(),
            root,
            shell: Vec::new(),
            pending: Vec::new(),
            shell_done: mpsc::channel(),
            shell_stop: kleene_core::Interrupt::default(),
            shell_running: 0,
        }
    }

    /// Every agent of the session, the main one first.
    pub fn list(&self) -> &[AgentInfo] {
        &self.infos
    }

    /// What is known of one agent: none when it is not listed.
    pub fn info(&self, id: AgentId) -> Option<&AgentInfo> {
        self.infos.iter().find(|a| a.id == id)
    }

    /// What an agent has said and done so far, to show when the person opens it.
    pub fn transcript(&self, id: AgentId) -> &[Event] {
        self.transcripts.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Starts a background agent on `task`; it appears when it begins.
    pub fn start(&mut self, task: String, previous: Option<AgentId>) {
        if self.handle.commands.send(events::Command::Background { task }).is_ok() {
            self.starts.push_back(previous);
        }
    }

    /// A message for the main agent.
    pub fn run(&mut self, task: &str) {
        let text = if self.shell.is_empty() {
            task.to_string()
        } else {
            format!("{}\n\n{task}", std::mem::take(&mut self.shell).join("\n\n"))
        };
        self.set(MAIN_ID, AgentStatus::Running);
        let _ = self.handle.commands.send(events::Command::Say { text });
    }

    /// Whether a `!` command is running: Esc stops it, as it stops a turn.
    pub fn runs_shell(&self) -> bool {
        self.shell_running > 0
    }

    /// Stops an agent's turn; for the main one, its shell commands too.
    pub fn cancel(&mut self, id: AgentId) {
        if id == MAIN_ID {
            self.shell_stop.raise();
        }
        let command = if id == MAIN_ID { events::Command::Cancel } else { events::Command::StopAgent { agent: id } };
        let _ = self.handle.commands.send(command);
    }

    /// Tells the core to end the session.
    pub fn shutdown(&mut self) {
        let _ = self.handle.commands.send(events::Command::Shutdown);
    }

    /// A command; what kleene answers itself comes back as events of the main agent, at the next poll.
    pub fn send(&mut self, command: Command) {
        if matches!(command, Command::Clear | Command::Resume { .. }) {
            self.shell_stop.raise();
            self.shell.clear();
            self.shell_done = mpsc::channel();
            self.shell_running = 0;
        }
        let core = match command {
            Command::Start { task } => return self.run(&task),
            Command::Submit { agent, message, text } => events::Command::Submit { agent, message, text },
            Command::Answer { id, answer } => events::Command::Answer { id, answer: answer.core() },
            Command::SetModel { model, endpoint } => events::Command::SetModel { model, endpoint },
            Command::SetEffort { effort } => events::Command::SetEffort { effort },
            Command::SetMode { mode } => events::Command::SetMode { mode },
            Command::Clear => events::Command::Clear,
            Command::Resume { id } => events::Command::Resume { id },
            Command::ListSessions => events::Command::ListSessions,
            Command::ShowPermissions => events::Command::ShowPermissions,
            Command::SendToBackground { agent } => {
                events::Command::SendToBackground { agent: (agent != MAIN_ID).then_some(agent) }
            }
            Command::SendNow => events::Command::SendNow,
            Command::TakeBack => events::Command::TakeBack,
            // (The person counts turns from 1.)
            Command::Rewind { turn, code, chat } => {
                events::Command::Rewind { turn: turn.map(|n| n.saturating_sub(1)), code, chat }
            }
            Command::ShowMemory => events::Command::ShowMemory,
            Command::Flow { args } => {
                self.set(MAIN_ID, AgentStatus::Running);
                events::Command::Flow { args }
            }
            Command::Remember { text, everywhere } => events::Command::Remember { text, everywhere },
            Command::Shell { command } => return self.run_shell(&command),
        };
        let _ = self.handle.commands.send(core);
    }

    /// The events since the last look, each with the agent it is of.
    pub fn poll(&mut self) -> Vec<(AgentId, Event)> {
        while let Ok(text) = self.shell_done.1.try_recv() {
            self.shell_running = self.shell_running.saturating_sub(1);
            self.shell.push(format!("The person ran a command; its output:\n{text}"));
            self.note(&text);
        }
        let mut out: Vec<(AgentId, Event)> = self.pending.drain(..).map(|e| (MAIN_ID, e)).collect();
        while let Ok(event) = self.handle.events.try_recv() {
            let (id, event) = match event {
                Event::Agent { agent, event } => (agent, *event),
                event => (MAIN_ID, event),
            };
            if id == MAIN_ID && matches!(event, Event::Kept { id: None, .. }) {
                self.transcripts.clear();
                self.infos.retain(|a| a.id == MAIN_ID);
            }
            self.track(id, &event);
            // (The news of a running command is for now only: its whole output comes when it ends.)
            if !matches!(event, Event::ToolProgress { .. } | Event::ModelProgress { .. }) {
                self.transcripts.entry(id).or_default().push(event.clone());
            }
            out.push((id, event));
        }
        out
    }

    /// Keeps the list in step with an event: agents listed as they start, their status, time and counts.
    pub(super) fn track(&mut self, id: AgentId, event: &Event) {
        if id == MAIN_ID {
            match event {
                Event::TurnStarted { .. } => self.main_turns += 1,
                Event::TurnFinished { .. } => {
                    self.main_turns = self.main_turns.saturating_sub(1);
                    if self.main_turns > 0 {
                        self.set(id, AgentStatus::Running);
                        return;
                    }
                }
                _ => {}
            }
        }
        if self.info(id).is_none() {
            self.infos.push(AgentInfo::new(id, id.to_string(), Some(MAIN_ID)));
        }
        // (The command runs on under the number `agent`: listed at once, by what it runs, to be seen and stopped.)
        if let Event::AgentStarted { agent, title, retryable } = event
            && self.info(*agent).is_none()
        {
            let mut info = AgentInfo::new(*agent, title.clone(), Some(MAIN_ID));
            info.retryable = *retryable;
            if *retryable
                && let Some(previous) = self.starts.pop_front().flatten()
                && let Some(prior) = self.infos.iter_mut().find(|a| a.id == previous)
            {
                prior.next = Some(*agent);
                info.previous = Some(previous);
                info.attempt = prior.attempt + 1;
            }
            self.infos.push(info);
        }
        if let Event::SentToBackground { agent, title, quiet } = event
            && self.info(*agent).is_none()
        {
            let mut info = AgentInfo::new(*agent, title.clone(), Some(MAIN_ID));
            (info.command, info.quiet) = (true, *quiet);
            (info.status, info.started) = (AgentStatus::Running, Some(std::time::Instant::now()));
            self.infos.push(info);
        }
        if let Some(info) = self.infos.iter_mut().find(|a| a.id == id) {
            match event {
                Event::TurnStarted { .. } => (info.started, info.elapsed) = (Some(std::time::Instant::now()), None),
                Event::ModelUsage { completion, .. } => {
                    info.model_calls += 1;
                    info.tokens_received += completion;
                }
                Event::TurnFinished { .. } => {
                    info.elapsed = info.started.map(|s| s.elapsed());
                    info.doing.clear();
                }
                Event::ToolStarted { title, .. } => info.doing.clone_from(title),
                Event::ToolProgress { lines } => {
                    if let Some(line) = lines.iter().rev().find(|line| !line.trim().is_empty()) {
                        info.doing = line.trim().to_string();
                    }
                }
                _ => {}
            }
        }
        let status = match event {
            Event::TurnStarted { .. } | Event::ToolStarted { .. } | Event::ModelStarted { .. } => AgentStatus::Running,
            Event::PermissionAsked { .. } | Event::PlanAsked { .. } | Event::QuestionAsked { .. } => {
                AgentStatus::WaitingForYou
            }
            Event::TurnFinished { result } => match (result.status, result.stop) {
                (Status::Done, _) if id == MAIN_ID => AgentStatus::Idle,
                (Status::Done, _) => AgentStatus::Done,
                (Status::Stopped, Some(Stop::Cancelled)) => AgentStatus::Cancelled,
                (Status::Stopped, _) => AgentStatus::Stuck,
                (Status::Failed, _) => AgentStatus::Failed,
            },
            _ => return,
        };
        self.set(id, status);
    }

    /// Sets a listed agent's status.
    fn set(&mut self, id: AgentId, status: AgentStatus) {
        if let Some(info) = self.infos.iter_mut().find(|a| a.id == id) {
            info.status = status;
        }
    }

    /// A note of the main agent's, as if the core had said it.
    fn note(&mut self, text: &str) {
        let event = Event::Note { tone: Tone::Info, text: text.into() };
        self.transcripts.entry(MAIN_ID).or_default().push(event.clone());
        self.pending.push(event);
    }

    /// Runs a `!` command on a thread of its own (the screen goes on); its output comes at a later poll. Esc stops
    /// it.
    fn run_shell(&mut self, command: &str) {
        // (One stop for all that run together: Esc stops them all.)
        if self.shell_running == 0 {
            self.shell_stop = kleene_core::Interrupt::default();
        }
        self.shell_running += 1;
        let (stop, done) = (self.shell_stop.clone(), self.shell_done.0.clone());
        let (command, cmd) = (command.to_string(), kleene_core::process::shell(command, &self.root));
        std::thread::spawn(move || {
            let text = match kleene_core::process::run(cmd, std::time::Duration::from_secs(120), &stop) {
                Ok(out) => format!("$ {command}\n{}\n({})", out.text.trim_end(), out.status()),
                Err(e) => format!("$ {command}\ncould not run it: {e}"),
            };
            let _ = done.send(text);
        });
    }
}
