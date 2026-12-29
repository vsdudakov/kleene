//! Agents in parallel: the main agent starts one in the background with `start_agent`, goes on with its own work,
//! and takes its report with `agent_result`. It sees them with `list_agents`, tells one more while it works with
//! `tell_agent`, and stops one or all with `stop_agent`.
//!
//! Each background agent is an [`Agent`] of its own, on a thread of its own, with its own conversation and its
//! own connections to the MCP servers. It shares the session's permissions and the person's frontend: its events
//! are shown under its number, and its questions are put to the person. At most [`AT_ONCE`] work at once; the
//! others wait their turn, and one stopped while it waits ends there. A panic on an agent's thread is that agent's
//! failure: its place is free again, and nobody waits for it. An agent of the person's or the project's own ([`crate::subagents`]) is started by its
//! name, as Claude Code's subagents are: when the work is one it is for, or the person names it (`@<name>`), and for
//! a flow of theirs; it works with its instructions and tools.

use crate::agent::Agent;
use crate::background::{Background, Lever};
use crate::conversation::Conversation;
use crate::events::{Event, Stats, Status, Stop, TurnResult};
use crate::frontend::{Frontend, Tagged};
use crate::subagents::Subagent;
use crate::tools::Tool;
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

mod tools;
pub use tools::{AgentResult, ListAgents, StartAgent, StopAgent, TellAgent};
mod worktree;
pub(crate) use worktree::Worktree;
use worktree::{git, worktree};

/// The most background agents working at once.
pub const AT_ONCE: usize = 4;

/// Makes a background agent and its system prompt, on the agent's own thread: its own connections to the MCP
/// servers are opened there (so that two agents never wait for one server), and what fails is said to `frontend`;
/// as the agent of one's own given, if one is.
pub type Maker = dyn Fn(&dyn Frontend, Option<&Subagent>) -> (Agent, String) + Send + Sync;

/// The background agents of one session.
#[derive(Clone)]
pub struct Agents {
    shared: Arc<(Mutex<Registry>, Condvar)>,
    flow_tree: Option<Arc<Worktree>>,
    make: Arc<Maker>,
    frontend: Arc<dyn Frontend>,
    /// The agents of one's own there are.
    kinds: Arc<Vec<Subagent>>,
    /// As a background agent's tools see them: only the work that agent sent to the background ([`Agents::of`]).
    only: Option<u32>,
}

#[derive(Default)]
struct Registry {
    next: u32,
    working: usize,
    agents: BTreeMap<u32, Entry>,
    /// The session ended: what is taken in from now on is stopped at once.
    closed: bool,
    /// Told the number of each agent that ends without its report taken ([`Agents::on_end`]).
    on_end: Option<Arc<dyn Fn(u32) + Send + Sync>>,
}

struct Entry {
    task: String,
    result: Option<TurnResult>,
    /// How its turns so far ended, when it was told more as one ended and went on.
    earlier: Option<TurnResult>,
    interrupt: crate::Interrupt,
    frontend: Arc<Tagged>,
    /// A command the person sent to the background, not an agent: it is told nothing.
    command: bool,
    /// It waits its turn to work: [`AT_ONCE`] others work.
    queued: bool,
    /// Its result was given to the main agent.
    reported: bool,
    /// The agent whose call it was, for a command taken in: stopped with it. 0: the main agent's, or none.
    owner: u32,
    /// What sends the call it waits on to the background, for an agent at work.
    lever: Option<Lever>,
}

/// What an agent in a Git repository is told when no worktree could be made for it (the project is a folder inside
/// the repository, or Git refused).
const SHARED_FOLDER: &str = "\n\nYou work in the project's own folder, not in a worktree of your own: Git gave you \
    none. The main agent and other agents work in the same files at the same time. Change only the files your task is \
    about, do not commit, switch branches, stash or reset, and begin your report by saying that you worked in the \
    project's folder and that there is no branch of yours to merge.";

/// How an agent that waits its turn is doing, in words.
const QUEUED: &str = "waiting its turn";

impl Registry {
    /// Agent `id` has a place among those at work: a [`Slot`] gives it back.
    fn take(&mut self, id: u32) {
        self.working += 1;
        if let Some(entry) = self.agents.get_mut(&id) {
            entry.queued = false;
        }
    }
}

impl Entry {
    /// What it is, in a word.
    fn word(&self) -> &'static str {
        if self.command { "Command" } else { "Agent" }
    }

    /// Whether it has no result yet.
    fn works(&self) -> bool {
        self.result.is_none()
    }

    /// Its result in words, once: none when it still works or the main agent has it.
    fn take_report(&mut self, id: u32) -> Option<String> {
        let result = self.result.as_ref().filter(|_| !self.reported)?;
        self.reported = true;
        Some(if self.command {
            format!("Command {id} ended.\n{}", result.answer)
        } else {
            let word = if result.status == Status::Done { "finished" } else { "stopped" };
            format!("Agent {id} {word}.\n{}", result.report())
        })
    }

    /// How it is doing, in words.
    fn state(&self) -> &'static str {
        match &self.result {
            Some(result) => result.status.word(),
            None if self.interrupt.is_raised() => "stopping",
            None if self.queued => QUEUED,
            None => "working",
        }
    }
}

#[derive(Clone, Copy)]
enum Origin {
    Agent,
    Flow,
    User,
}

impl Agents {
    /// No agents yet: `make` builds each one, `frontend` shows them, `kinds` are the person's own.
    pub fn new(make: Arc<Maker>, frontend: Arc<dyn Frontend>, kinds: Vec<Subagent>) -> Agents {
        let shared = Arc::new((Mutex::new(Registry::default()), Condvar::new()));
        Agents { shared, flow_tree: None, make, frontend, kinds: Arc::new(kinds), only: None }
    }

    /// The frontend the agents' events go to.
    pub fn frontend(&self) -> Arc<dyn Frontend> {
        Arc::clone(&self.frontend)
    }

    /// The same, as agent `owner`'s tools see them: only what it sent to the background is there to take or stop.
    fn of(&self, owner: u32) -> Agents {
        Agents { only: Some(owner), ..self.clone() }
    }

    /// Whether `id` is there for these tools to take or stop.
    fn yours(&self, id: u32) -> bool {
        let registry = self.registry();
        self.only.is_none_or(|owner| registry.agents.get(&id).is_some_and(|e| e.command && e.owner == owner))
    }

    /// The agents of one's own there are.
    pub fn kinds(&self) -> &[Subagent] {
        &self.kinds
    }

    /// The list of agents, locked; a lock poisoned by a panic is taken all the same.
    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.shared.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The same, for a flow's step: its agents work in `tree`.
    pub(crate) fn in_tree(&self, tree: &Arc<Worktree>) -> Self {
        Self { flow_tree: Some(tree.clone()), ..self.clone() }
    }

    /// Starts an agent on `task`, as the agent of one's own `kind` if one is given: its number.
    pub fn start(&self, task: &str, kind: Option<&Subagent>) -> u32 {
        self.launch(task, kind, Origin::Agent)
    }

    /// Flows and explicit /bg tasks already have a reader. Never schedule a second model turn.
    pub(crate) fn standalone(&self, task: &str, kind: Option<&Subagent>) -> u32 {
        self.launch(task, kind, Origin::Flow)
    }

    /// Starts an agent on a task the person sent to the background themselves: it may be tried again.
    pub(crate) fn background_task(&self, task: &str) {
        self.launch(task, None, Origin::User);
    }

    /// Lists an agent and starts its thread; a panic in it ends it as failed, never left working for ever.
    fn launch(&self, task: &str, kind: Option<&Subagent>, origin: Origin) -> u32 {
        let stop = crate::Interrupt::default();
        let listed = kind.map_or_else(|| task.to_string(), |kind| format!("({}) {task}", kind.name));
        let frontend = Arc::new(Tagged::new(0, Arc::clone(&self.frontend)));
        let id = self.adopt(&listed, stop.clone(), Arc::clone(&frontend), None);
        if !matches!(origin, Origin::Agent)
            && let Some(entry) = self.registry().agents.get_mut(&id)
        {
            entry.reported = true;
        }
        self.frontend.emit(crate::events::Event::AgentStarted {
            agent: id,
            title: listed.clone(),
            retryable: matches!(origin, Origin::User),
        });
        // (A place there is, is its own from here on: it works, as the list says, before its thread has begun.)
        let placed = self.place(id);
        let (agents, task, kind) = (self.clone(), task.to_string(), kind.cloned());
        std::thread::spawn(move || {
            let slot = placed.then(|| Slot(&agents));
            let work = || agents.work(id, &task, kind.as_ref(), slot, &stop, frontend.as_ref());
            // (Left as it was, the agent would work for ever in the list, and whoever waits for it would wait on.)
            if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
                agents.end(id, broke(turn_of(id), panic.as_ref()), frontend.as_ref());
            }
        });
        id
    }

    /// The work of agent `id`, on its thread: its turn on `task`, and one more for what it was told as each ended.
    fn work(
        &self,
        id: u32,
        task: &str,
        kind: Option<&Subagent>,
        slot: Option<Slot<'_>>,
        stop: &crate::Interrupt,
        frontend: &Tagged,
    ) {
        let Some(_slot) = slot.or_else(|| self.slot(id, stop)) else {
            let result = TurnResult {
                turn: turn_of(id),
                status: Status::Stopped,
                stop: Some(Stop::Cancelled),
                reason: Some("it was stopped before its turn to work came".into()),
                answer: String::new(),
                files_changed: Vec::new(),
                stats: Stats::default(),
            };
            return self.end(id, result, frontend);
        };
        let (mut agent, mut system) = (self.make)(frontend, kind);
        agent.place.interrupt = stop.clone();
        // (What it is told comes first, as the person's message does to the main agent: a command or an agent it
        // waits on goes on in the background, and so does what the person sends there from its view.)
        let background = Background::new(self.clone(), id);
        frontend.listen(background.lever());
        if let Some(entry) = self.registry().agents.get_mut(&id) {
            entry.lever = Some(background.lever());
        }
        agent.place.background = Some(background);
        // (What it sends there is its to take and to stop: it is told so.)
        for tool in [Box::new(AgentResult(self.of(id))) as Box<dyn Tool>, Box::new(StopAgent(self.of(id)))] {
            let name = tool.spec().name;
            if !agent.tools.has(&name) && kind.is_none_or(|kind| kind.may_use(&name)) {
                agent.tools.add(tool);
            }
        }
        // (Each agent works in a worktree of its own, so that agents at work together never write the same files;
        // the main agent merges the branches when they have finished.)
        let root = agent.place.root.clone();
        let tree = if self.flow_tree.is_none() { worktree(&root, id) } else { None };
        if self.flow_tree.is_none() && tree.is_none() && git(&root, &["rev-parse", "--is-inside-work-tree"]).is_some() {
            // (The main agent was told each agent has a branch of its own to merge: this one has none, and says so.)
            frontend.emit(Event::Note {
                tone: crate::events::Tone::Warning,
                text: format!("Agent {id} works in the project's own folder: Git gave it no worktree of its own."),
            });
            system.push_str(SHARED_FOLDER);
        }
        if let Some(shared) = &self.flow_tree {
            system.push_str(&format!("\n\nYour working directory is {} on branch {}. Sequential steps of this flow share it. Inspect the current diff. Preserve existing changes. Do not commit or merge unless explicitly requested.",shared.path.display(),shared.branch));
            agent.place.root.clone_from(&shared.path);
        } else if let Some(tree) = &tree {
            system.push_str(&format!(
                "\n\nYou work in a Git worktree of your own, {}, on the branch `{}`: the project's other \
                 files are not yours to change. Commit your work there before you report, and name the branch in \
                 your report: the main agent merges it.",
                tree.path.display(),
                tree.branch
            ));
            agent.place.root.clone_from(&tree.path);
        }
        let mut conversation = Conversation::new(&system);
        let mut message = task.to_string();
        loop {
            let result = agent.turn(&mut conversation, &message, frontend);
            let Some(more) = self.finish(id, result) else { break };
            message = more;
        }
        // (A worktree with nothing in it is no work to merge: left, it would be there for ever. Not while a command
        // of the agent's runs on in it.)
        let at_work = self.registry().agents.values().any(|entry| entry.owner == id && entry.works());
        if let (Some(tree), false) = (tree, at_work) {
            tree.remove_if_unused(&root);
        }
    }

    /// The turn of agent `id` to work, once fewer than [`AT_ONCE`] do; none when it is stopped before that.
    fn slot(&self, id: u32, stop: &crate::Interrupt) -> Option<Slot<'_>> {
        let (lock, changed) = &*self.shared;
        let mut registry = lock.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if stop.is_raised() {
                return None;
            }
            if registry.working < AT_ONCE {
                break;
            }
            registry = changed.wait_timeout(registry, crate::interrupt::POLL).unwrap_or_else(PoisonError::into_inner).0;
        }
        registry.take(id);
        Some(Slot(self))
    }

    /// Takes a place for agent `id`, when fewer than [`AT_ONCE`] work: whether it did.
    fn place(&self, id: u32) -> bool {
        let mut registry = self.registry();
        let free = registry.working < AT_ONCE;
        if free {
            registry.take(id);
        }
        free
    }

    /// Agent `id` ended with no turn to end it (stopped before its first, or its thread panicked): as `result`, shown
    /// as a turn's end is. What it was told and had not read is not read.
    fn end(&self, id: u32, result: TurnResult, frontend: &Tagged) {
        frontend.emit(Event::TurnFinished { result: result.clone() });
        let mut registry = self.registry();
        if let Some(entry) = registry.agents.get_mut(&id) {
            entry.result = Some(match entry.earlier.take() {
                Some(earlier) => earlier.followed_by(result),
                None => result,
            });
        }
        drop(registry);
        self.shared.1.notify_all();
        self.announce(id);
    }

    /// Tells [`Agents::on_end`]'s listener that agent `id` ended, unless it was stopped or its result was taken.
    fn announce(&self, id: u32) {
        self.frontend.emit(Event::AgentFinished { agent: id });
        let registry = self.registry();
        let listener = registry.on_end.clone();
        let wanted = registry.agents.get(&id).is_some_and(|entry| {
            !entry.reported
                && !entry.interrupt.is_raised()
                && entry.result.as_ref().is_some_and(|result| result.stop != Some(Stop::Cancelled))
        });
        drop(registry);
        if let (true, Some(listener)) = (wanted, listener) {
            listener(id);
        }
    }

    /// What to tell `listener` of each agent that ends while nobody waits for its report: its number.
    pub fn on_end(&self, listener: Arc<dyn Fn(u32) + Send + Sync>) {
        self.registry().on_end = Some(listener);
    }

    /// No report of the agents there are is to be told: the conversation they were of is over.
    pub fn drop_reports(&self) {
        for entry in self.registry().agents.values_mut() {
            entry.reported = true;
        }
    }

    /// The report of agent `id`, once, when it ended and the main agent has not taken it.
    pub fn unreported(&self, id: u32) -> Option<String> {
        let mut registry = self.registry();
        registry.agents.get_mut(&id).and_then(|entry| entry.take_report(id))
    }

    /// Coalesce already finished dependencies without delaying the first one.
    pub(crate) fn ready_reports(&self, id: u32) -> Option<String> {
        let mut registry = self.registry();
        let mut reports = vec![registry.agents.get_mut(&id)?.take_report(id)?];
        for (&other, entry) in &mut registry.agents {
            if !entry.interrupt.is_raised()
                && entry.result.as_ref().is_some_and(|r| r.stop != Some(Stop::Cancelled))
                && let Some(report) = entry.take_report(other)
            {
                reports.push(report);
            }
        }
        Some(reports.join("\n\n"))
    }

    /// The report of the first agent that ended and whose report was not taken; waits while some still work, for
    /// up to `longest` or until `stop` says so. `None` when none works and none is left to report.
    pub fn next_report(&self, longest: Duration, stop: &dyn Fn() -> bool) -> Option<String> {
        let (lock, changed) = &*self.shared;
        let mut registry = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let deadline = std::time::Instant::now() + longest;
        loop {
            let ids: Vec<u32> = registry.agents.keys().copied().collect();
            for id in ids {
                let entry = registry.agents.get_mut(&id)?;
                if !entry.interrupt.is_raised()
                    && let Some(report) = entry.take_report(id)
                {
                    return Some(report);
                }
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if !registry.agents.values().any(Entry::works) || left.is_zero() || stop() {
                return None;
            }
            registry = changed
                .wait_timeout(registry, left.min(Duration::from_millis(100)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Takes in the command `title`, at work already ([`crate::background`]), a call of agent `owner`'s (0: the main
    /// agent's): its number.
    pub fn adopt_command(&self, title: &str, stop: crate::Interrupt, frontend: Arc<Tagged>, owner: u32) -> u32 {
        self.adopt(title, stop, frontend, Some(owner))
    }

    /// Takes in work that runs on a thread of its own, stopped by `stop` and shown by `frontend`, which takes its
    /// number: that number. A command has the number of the agent whose call it was. [`Agents::finish`] gives its
    /// result.
    fn adopt(&self, task: &str, stop: crate::Interrupt, frontend: Arc<Tagged>, command: Option<u32>) -> u32 {
        let mut registry = self.registry();
        // (A command may be on its way here as the session ends, or as the agent whose call it was is stopped.)
        let owner = command.unwrap_or(0);
        if registry.closed || registry.agents.get(&owner).is_some_and(|o| o.interrupt.is_raised()) {
            stop.raise();
        }
        registry.next += 1;
        let id = registry.next;
        frontend.set(id);
        let (task, queued) = (task.into(), command.is_none());
        let entry = Entry {
            task,
            result: None,
            earlier: None,
            interrupt: stop,
            frontend,
            command: command.is_some(),
            queued,
            reported: false,
            owner,
            lever: None,
        };
        registry.agents.insert(id, entry);
        id
    }

    /// Sends what agent `id` waits on to the background (Ctrl+B in its view): whether a call of its waited.
    pub fn send_to_background(&self, id: u32) -> bool {
        let lever = self.registry().agents.get(&id).and_then(|entry| entry.lever.clone());
        lever.is_some_and(|lever| lever.send(false))
    }

    /// A turn of agent `id` ended. What it was told and had not read by then comes back: its next message, which it
    /// goes on with. With nothing unread, or once it is stopped, this is how the agent ended.
    pub fn finish(&self, id: u32, result: TurnResult) -> Option<String> {
        let mut registry = self.registry();
        // (Under the lock `tell` takes: what it is told is either read here, or refused as told too late.)
        if let Some(entry) = registry.agents.get_mut(&id) {
            let result = match entry.earlier.take() {
                Some(earlier) => earlier.followed_by(result),
                None => result,
            };
            let unread = if entry.interrupt.is_raised() { Vec::new() } else { entry.frontend.take_told() };
            if !unread.is_empty() {
                entry.earlier = Some(result);
                // (Shown as read with the lock let go: a frontend slow to take an event, a pipe nobody reads,
                // would hold every agent's list with it.)
                let frontend = Arc::clone(&entry.frontend);
                drop(registry);
                return Some(frontend.heard(unread).join("\n\n"));
            }
            entry.result = Some(result);
        }
        drop(registry);
        self.shared.1.notify_all();
        self.announce(id);
        None
    }

    /// Tells agent `id` something more while it works: it reads it at its next step.
    pub fn tell(&self, id: u32, text: &str) -> Result<(), String> {
        self.submit(id, text, None)
    }

    /// Gives agent `id` a text to read at its next step, `message` when it is a message of the person's.
    ///
    /// # Errors
    ///
    /// When there is no such agent, it is a command, or it does not work any more.
    pub(crate) fn submit(&self, id: u32, text: &str, message: Option<u64>) -> Result<(), String> {
        let registry = self.registry();
        let entry = registry.agents.get(&id).ok_or_else(|| format!("There is no agent {id}."))?;
        match entry.state() {
            _ if entry.command => Err(format!("{id} is a command, not an agent: it reads no messages.")),
            "working" | QUEUED => {
                entry.frontend.submit(text, message);
                Ok(())
            }
            "stopping" => Err(format!("Agent {id} was stopped: start another for more work.")),
            _ => Err(format!(
                "Agent {id} does not work any more: `agent_result` gives its report; start another for more work."
            )),
        }
    }

    /// How agent `id` ended; with `wait`, waits for it up to `longest`, or until `stop` says so. `None` while it
    /// works.
    pub fn result(
        &self,
        id: u32,
        wait: bool,
        longest: Duration,
        stop: &dyn Fn() -> bool,
    ) -> Option<Result<TurnResult, String>> {
        let (lock, changed) = &*self.shared;
        let mut registry = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let deadline = std::time::Instant::now() + longest;
        loop {
            let Some(entry) = registry.agents.get_mut(&id) else {
                return Some(Err(format!("There is no agent {id}.")));
            };
            if let Some(result) = &entry.result {
                entry.reported = true;
                return Some(Ok(result.clone()));
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if !wait || left.is_zero() || stop() {
                return None;
            }
            registry = changed
                .wait_timeout(registry, left.min(Duration::from_millis(100)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Wait for every member to succeed or any one to fail, regardless of launch order.
    pub(crate) fn join_group(&self, ids: &[u32], limit: Duration, stop: &crate::Interrupt) -> Result<(), u32> {
        let deadline = std::time::Instant::now() + limit;
        let (lock, changed) = &*self.shared;
        let mut registry = lock.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let mut outstanding = None;
            for &id in ids {
                let Some(entry) = registry.agents.get(&id) else { return Err(id) };
                match &entry.result {
                    Some(result) if result.status == Status::Done => {}
                    Some(_) => return Err(id),
                    None => outstanding = Some(id),
                }
            }
            let Some(id) = outstanding else { return Ok(()) };
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if stop.is_raised() || left.is_zero() {
                return Err(id);
            }
            registry = changed
                .wait_timeout(registry, left.min(crate::interrupt::POLL))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Each agent: its number, its task, and whether it is done.
    pub fn list(&self) -> Vec<(u32, String, bool)> {
        self.registry().agents.iter().map(|(id, e)| (*id, e.task.clone(), !e.works())).collect()
    }

    /// Stops agent `id`, if it still works: whether it did.
    pub fn stop(&self, id: u32) -> bool {
        !self.stop_those(|agent| agent == id).is_empty()
    }

    /// Stops every agent that still works: their numbers.
    pub fn stop_all(&self) -> Vec<u32> {
        self.stop_those(|_| true)
    }

    /// Stops every agent, and whatever is taken in later: the session ends.
    pub fn close(&self) {
        self.registry().closed = true;
        self.stop_all();
    }

    /// Stops the working agents `which` names, and the commands they sent to the background: their numbers.
    fn stop_those(&self, which: impl Fn(u32) -> bool) -> Vec<u32> {
        let registry = self.registry();
        let mut stopped: Vec<u32> =
            registry.agents.iter().filter(|(id, e)| which(**id) && e.works()).map(|(id, _)| *id).collect();
        // (A command an agent sent to the background is stopped with it: nobody else knows of it.)
        let theirs: Vec<u32> = (registry.agents.iter())
            .filter(|(id, e)| e.owner != 0 && stopped.contains(&e.owner) && !stopped.contains(id) && e.works())
            .map(|(id, _)| *id)
            .collect();
        stopped.extend(theirs);
        for id in &stopped {
            registry.agents[id].interrupt.raise();
        }
        drop(registry);
        // (One that waits its turn ends there.)
        self.shared.1.notify_all();
        // (One that waits for the person's answer would wait on, stopped.)
        for id in &stopped {
            self.frontend.withdraw(*id);
        }
        stopped
    }

    /// The tools that start an agent, take its report, and manage those at work.
    pub fn tools(&self) -> Vec<Box<dyn Tool>> {
        vec![
            Box::new(StartAgent(self.clone())),
            Box::new(AgentResult(self.clone())),
            Box::new(ListAgents(self.clone())),
            Box::new(TellAgent(self.clone())),
            Box::new(StopAgent(self.clone())),
        ]
    }
}

/// A place among the agents at work, until it is dropped: however the work ends.
struct Slot<'a>(&'a Agents);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.registry().working -= 1;
        self.0.shared.1.notify_all();
    }
}

/// What a background agent is told of number `id`, which is not of the work it sent to the background.
fn not_yours(id: u32) -> String {
    format!("{id} is not of the work you sent to the background: only that is yours to take or stop.")
}

/// The name of the turn of agent `id` that no turn of its own names.
fn turn_of(id: u32) -> String {
    format!("agent-{}-{id}", std::process::id())
}

/// How work ended whose thread panicked, with what the panic said.
pub(crate) fn broke(turn: String, panic: &(dyn std::any::Any + Send)) -> TurnResult {
    let said =
        panic.downcast_ref::<&str>().map(ToString::to_string).or_else(|| panic.downcast_ref::<String>().cloned());
    let why = format!("kleene broke while it worked ({})", said.as_deref().unwrap_or("it did not say why"));
    TurnResult {
        turn,
        status: Status::Failed,
        stop: None,
        reason: Some(why),
        answer: String::new(),
        files_changed: Vec::new(),
        stats: Stats::default(),
    }
}

#[cfg(test)]
pub(crate) mod tests;
