//! Agents: several runs at once, each a session on a thread of its own,
//! sharing one model client, code index, memory and write leases. At most
//! `cap` run at a time; the rest wait in a queue. Agents are started by the
//! person or the harness; the model may only ask for one (`start_agent`),
//! and the harness decides and starts it here.

use crate::config::{Config, Mode};
use crate::events::{Answer, Command, Event, RunResult, Status};
use crate::session::{Handle, Session, Shared, spawn};
use crate::split::Unit;
use crate::tools::Effect;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub type AgentId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentStatus {
    /// No run yet, or between runs (the main conversation).
    Idle,
    Queued,
    Running,
    /// A question to the person is open.
    WaitingForYou,
    /// Another run holds the files it would change.
    WaitingForLease,
    /// Its units run as child agents.
    WaitingForUnits,
    Done,
    Stuck,
    Failed,
    Cancelled,
}

impl AgentStatus {
    /// Started and not ended.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::WaitingForYou | Self::WaitingForLease | Self::WaitingForUnits)
    }

    /// Holds one of the `cap` places; a run waiting for a lease gives its place up.
    pub fn holds_place(self) -> bool {
        matches!(self, Self::Running | Self::WaitingForYou)
    }
}

#[derive(Clone, Debug)]
pub struct AgentInfo {
    pub id: AgentId,
    /// The flow and the first words of the task.
    pub name: String,
    pub status: AgentStatus,
    /// The agent that started it, for agents a split started.
    pub parent: Option<AgentId>,
    pub started: Option<Instant>,
    /// Run time, without time waiting for the person, once it ended.
    pub elapsed: Option<Duration>,
    pub model_calls: u32,
    pub tokens_received: u64,
}

struct Agent {
    isolated_writer: bool,
    info: AgentInfo,
    handle: Handle,
    transcript: Vec<Event>,
    /// The run it starts when a place frees up.
    start: Option<Command>,
}

pub struct Agents {
    config: Config,
    shared: Shared,
    cap: usize,
    members: Vec<Agent>,
    queue: VecDeque<AgentId>,
    next_id: AgentId,
    delegations: Vec<Delegation>,
    pending: Vec<(AgentId, Event)>,
}

/// Units a run handed out, and the run waiting for them.
struct Delegation {
    parent: AgentId,
    question: u64,
    children: Vec<AgentId>,
}

const NAME_WORDS: usize = 5;

/// `fix: make the check pass`, cut to a few words.
pub fn name_of(flow: &str, task: &str) -> String {
    let words: Vec<&str> = task.split_whitespace().take(NAME_WORDS).collect();
    let more = if task.split_whitespace().count() > NAME_WORDS { "…" } else { "" };
    format!("{flow}: {}{more}", words.join(" "))
}

impl Agents {
    pub fn new(config: Config, shared: Shared) -> Agents {
        let cap = config.max_agents.max(1);
        Agents {
            config,
            shared,
            cap,
            members: Vec::new(),
            queue: VecDeque::new(),
            next_id: 1,
            delegations: Vec::new(),
            pending: Vec::new(),
        }
    }

    /// A new agent with a session of its own, idle until it is given a run.
    pub fn add(&mut self, name: &str, parent: Option<AgentId>) -> AgentId {
        let id = self.next_id;
        self.next_id += 1;
        let session = Session::with_shared(self.config.clone(), &self.shared, Vec::new());
        let info = AgentInfo {
            id,
            name: name.to_string(),
            status: AgentStatus::Idle,
            parent,
            started: None,
            elapsed: None,
            model_calls: 0,
            tokens_received: 0,
        };
        self.members.push(Agent {
            isolated_writer: false,
            info,
            handle: spawn(session),
            transcript: Vec::new(),
            start: None,
        });
        id
    }

    /// Starts `flow` on `task` in a new agent, or queues it when `cap` run already.
    pub fn start(&mut self, flow: &str, task: &str, parent: Option<AgentId>) -> AgentId {
        let id = self.add(&name_of(flow, task), parent);
        self.run(id, flow, task);
        id
    }

    /// Starts one isolated unit under the independent changing-branch limit.
    pub fn start_unit(&mut self, unit: &Unit, parent: Option<AgentId>) -> AgentId {
        let id = self.add(&unit.name, parent);
        self.enqueue(id, Command::StartUnit { unit: unit.clone() });
        id
    }

    /// Gives an agent a run (a turn of the main conversation, say).
    pub fn run(&mut self, id: AgentId, flow: &str, task: &str) {
        self.enqueue(id, Command::Start { flow: flow.into(), task: task.into() });
    }

    fn enqueue(&mut self, id: AgentId, command: Command) {
        let Some(agent) = self.find_mut(id) else { return };
        agent.isolated_writer =
            matches!(&command, Command::StartUnit { unit } if unit.access == crate::split::Access::Write);
        agent.start = Some(command);
        agent.info.status = AgentStatus::Queued;
        self.queue.push_back(id);
        self.start_queued();
    }

    /// Anything but a start goes straight to the agent's session.
    pub fn send(&self, id: AgentId, command: Command) {
        if let Some(a) = self.find(id) {
            a.handle.send(command);
        }
    }

    /// Cancels a run, or takes a queued one out of the queue.
    pub fn cancel(&mut self, id: AgentId) {
        let children: Vec<_> = self.members.iter().filter(|a| a.info.parent == Some(id)).map(|a| a.info.id).collect();
        for child in children {
            self.cancel(child);
        }
        self.queue.retain(|q| *q != id);
        if let Some(a) = self.find_mut(id) {
            if a.info.status == AgentStatus::Queued {
                a.start = None;
                a.info.status = AgentStatus::Cancelled;
                let mut result = crashed(&a.info.name);
                result.status = Status::Cancelled;
                result.reason = Some("Cancelled while queued".into());
                let event = Event::RunFinished { result };
                a.transcript.push(event.clone());
                self.pending.push((id, event));
            } else {
                a.handle.cancel();
            }
        }
    }

    /// Takes in what every agent said since the last call, tagged with its
    /// id, and starts queued runs where places freed up.
    pub fn poll(&mut self) -> Vec<(AgentId, Event)> {
        let mut out = std::mem::take(&mut self.pending);
        for agent in &mut self.members {
            loop {
                let event = match agent.handle.events.try_recv() {
                    Ok(event) => event,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    // The session's thread is gone (it panicked): its run ends as failed.
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        if !agent.info.status.is_active() {
                            break;
                        }
                        Event::RunFinished { result: crashed(&agent.info.name) }
                    }
                };
                track(&mut agent.info, &event);
                agent.transcript.push(event.clone());
                out.push((agent.info.id, event));
            }
        }
        for (id, event) in &out {
            match event {
                Event::Delegated { id: question, units } => self.delegate(*id, *question, units),
                Event::AgentRequested { id: question, flow, task } => {
                    let child = self.start(flow, task, Some(*id));
                    self.send(*id, Command::Answer { id: *question, answer: Answer::Text { text: child.to_string() } });
                }
                Event::AgentResultAsked { id: question, agent } => {
                    let text = self.result_for(*id, *agent);
                    self.send(*id, Command::Answer { id: *question, answer: Answer::Text { text } });
                }
                _ => {}
            }
        }
        self.answer_delegations();
        self.start_queued();
        out
    }

    /// Starts a child agent per unit; the parent hears back when all ended.
    fn delegate(&mut self, parent: AgentId, question: u64, units: &[Unit]) {
        let mut children = Vec::new();
        for unit in units {
            let child = self.start_unit(unit, Some(parent));
            children.push(child);
        }
        self.delegations.push(Delegation { parent, question, children });
    }

    fn answer_delegations(&mut self) {
        let mut answered = Vec::new();
        for (i, d) in self.delegations.iter().enumerate() {
            let results: Option<Vec<RunResult>> = d.children.iter().map(|c| self.last_result(*c)).collect();
            if let Some(results) = results {
                self.send(d.parent, Command::Answer { id: d.question, answer: Answer::Results { results } });
                answered.push(i);
            }
        }
        for i in answered.into_iter().rev() {
            self.delegations.remove(i);
        }
    }

    /// What `asker` is told about an agent it started: its report once it
    /// ended, else that it still runs. An agent it did not start is not told.
    fn result_for(&self, asker: AgentId, agent: AgentId) -> String {
        match self.find(agent) {
            Some(a) if a.info.parent == Some(asker) => match self.last_result(agent) {
                Some(result) => result.report(),
                None => format!("Agent {agent} has not finished yet ({:?}); ask again later.", a.info.status),
            },
            _ => format!("There is no agent {agent} that this conversation started."),
        }
    }

    /// The result of an agent's last run, once it ended.
    pub fn last_result(&self, id: AgentId) -> Option<RunResult> {
        let agent = self.find(id)?;
        if agent.info.status.is_active() || agent.info.status == AgentStatus::Queued {
            return None;
        }
        agent.transcript.iter().rev().find_map(|e| match e {
            Event::RunFinished { result } => Some(result.clone()),
            _ => None,
        })
    }

    /// Runs `id`'s queued run to its end, answering its questions and those
    /// of the units it hands out: for headless callers (`kleene fix`, the bench).
    pub fn wait(
        &mut self,
        id: AgentId,
        on_event: &mut dyn FnMut(AgentId, &Event),
        answer: &mut dyn FnMut(&Event) -> Answer,
    ) -> Option<RunResult> {
        loop {
            let events = self.poll();
            for (from, event) in &events {
                on_event(*from, event);
                match event {
                    Event::PermissionAsked { id: q, .. } | Event::PersonAsked { id: q, .. } => {
                        self.send(*from, Command::Answer { id: *q, answer: answer(event) });
                    }
                    _ => {}
                }
            }
            if let Some(result) = self.last_result(id) {
                return Some(result);
            }
            if events.is_empty() {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    pub fn list(&self) -> Vec<AgentInfo> {
        self.members.iter().map(|a| a.info.clone()).collect()
    }

    pub fn info(&self, id: AgentId) -> Option<&AgentInfo> {
        self.find(id).map(|a| &a.info)
    }

    /// Everything an agent said, for showing its view.
    pub fn transcript(&self, id: AgentId) -> &[Event] {
        self.find(id).map_or(&[], |a| a.transcript.as_slice())
    }

    pub fn rename(&mut self, id: AgentId, name: &str) {
        if let Some(a) = self.find_mut(id) {
            a.info.name = name.to_string();
        }
    }

    fn active(&self) -> usize {
        self.members.iter().filter(|a| a.info.status.holds_place()).count()
    }

    fn start_queued(&mut self) {
        while self.active() < self.cap {
            let writing = self.members.iter().filter(|a| a.isolated_writer && a.info.status.is_active()).count();
            let Some(position) = self.queue.iter().position(|id| {
                self.find(*id).is_some_and(|a| !a.isolated_writer || writing < self.config.split.write_branches.max(1))
            }) else {
                return;
            };
            let Some(id) = self.queue.remove(position) else { return };
            let Some(agent) = self.find_mut(id) else { continue };
            if let Some(command) = agent.start.take() {
                agent.info.status = AgentStatus::Running;
                agent.info.started = Some(Instant::now());
                agent.info.elapsed = None;
                agent.handle.send(command);
            }
        }
    }

    fn find(&self, id: AgentId) -> Option<&Agent> {
        self.members.iter().find(|a| a.info.id == id)
    }

    fn find_mut(&mut self, id: AgentId) -> Option<&mut Agent> {
        self.members.iter_mut().find(|a| a.info.id == id)
    }
}

fn crashed(name: &str) -> RunResult {
    RunResult {
        run: String::new(),
        flow: name.to_string(),
        status: Status::Failed,
        reason: Some("the run's thread stopped unexpectedly".into()),
        summary: String::new(),
        answer: String::new(),
        findings: None,
        checks: Vec::new(),
        patch: None,
        files_changed: Vec::new(),
        stats: crate::events::Stats::default(),
        before: std::collections::BTreeMap::new(),
    }
}

/// How a run without a person answers its questions: by the mode alone.
/// Auto allows everything; accept-edits allows edits; anything else is refused.
pub fn headless_answer(mode: Mode, event: &Event) -> Answer {
    let allowed = match (mode, event) {
        (Mode::Auto, Event::PermissionAsked { .. }) => true,
        (Mode::AcceptEdits, Event::PermissionAsked { effect, .. }) => *effect == Effect::Change,
        _ => false,
    };
    if allowed { Answer::Yes } else { Answer::No { say: Some("Not allowed in this mode.".into()) } }
}

/// An agent's status and numbers, as its events tell them.
fn track(info: &mut AgentInfo, event: &Event) {
    match event {
        Event::PermissionAsked { .. } | Event::PersonAsked { .. } => info.status = AgentStatus::WaitingForYou,
        Event::Waiting { .. } => info.status = AgentStatus::WaitingForLease,
        Event::Delegated { .. } | Event::UnitsWaiting { .. } => info.status = AgentStatus::WaitingForUnits,
        Event::RunFinished { result } => {
            info.status = match result.status {
                Status::Done => AgentStatus::Done,
                Status::Stuck => AgentStatus::Stuck,
                Status::Failed => AgentStatus::Failed,
                Status::Cancelled => AgentStatus::Cancelled,
            };
            info.model_calls += result.stats.model_calls;
            info.tokens_received += result.stats.tokens_received;
            info.elapsed = Some(Duration::from_millis(result.stats.elapsed_ms));
        }
        _ if info.status.is_active() => info.status = AgentStatus::Running,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_short() {
        assert_eq!(name_of("review", "Review the changes."), "review: Review the changes.");
        assert_eq!(name_of("chat", "one two three four five six"), "chat: one two three four five…");
    }

    #[test]
    fn statuses_follow_the_events() {
        let mut info = AgentInfo {
            id: 1,
            name: String::new(),
            status: AgentStatus::Running,
            parent: None,
            started: None,
            elapsed: None,
            model_calls: 0,
            tokens_received: 0,
        };
        track(&mut info, &Event::Waiting { reason: String::new() });
        assert_eq!(info.status, AgentStatus::WaitingForLease);
        track(&mut info, &Event::StateEntered { state: "edit".into() });
        assert_eq!(info.status, AgentStatus::Running);
        track(&mut info, &Event::PersonAsked { id: 1, question: String::new() });
        assert_eq!(info.status, AgentStatus::WaitingForYou);
        assert!(info.status.is_active() && !AgentStatus::Done.is_active());
    }
}
