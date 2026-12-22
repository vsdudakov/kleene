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
use crate::background::{Background, GO_ON, Lever, Waiting};
use crate::conversation::Conversation;
use crate::events::{Event, Stats, Status, Stop, TurnResult};
use crate::frontend::{Frontend, Tagged};
use crate::subagents::Subagent;
use crate::tools::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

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
    pub fn new(make: Arc<Maker>, frontend: Arc<dyn Frontend>, kinds: Vec<Subagent>) -> Agents {
        let shared = Arc::new((Mutex::new(Registry::default()), Condvar::new()));
        Agents { shared, flow_tree: None, make, frontend, kinds: Arc::new(kinds), only: None }
    }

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

    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.shared.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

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

    pub(crate) fn background_task(&self, task: &str) {
        self.launch(task, None, Origin::User);
    }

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

/// An agent's Git worktree: its folder, its branch, and the commit it began at.
pub(crate) struct Worktree {
    pub(crate) path: std::path::PathBuf,
    pub(crate) branch: String,
    pub(crate) base: String,
}

/// `git -C <at> <args>`, when it succeeds.
fn git(at: &std::path::Path, args: &[&str]) -> Option<std::process::Output> {
    std::process::Command::new("git")
        .arg("-C")
        .arg(at)
        .args(args)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())
}

/// A Git worktree of its own for agent `id`, on a new branch, under `root/.kleene/worktrees`. None when `root` is
/// not the top of a Git repository with a commit, or Git refuses.
fn worktree(root: &std::path::Path, id: u32) -> Option<Worktree> {
    let base = git(root, &["rev-parse", "--verify", "HEAD"])?;
    let base = String::from_utf8_lossy(&base.stdout).trim().to_string();
    let top = git(root, &["rev-parse", "--show-toplevel"])?;
    let top = std::path::PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    if top.canonicalize().ok()? != root.canonicalize().ok()? {
        return None;
    }
    let name = turn_of(id);
    let path = root.join(".kleene").join("worktrees").join(&name);
    let branch = format!("worktree-{name}");
    git(root, &["worktree", "add", path.to_str()?, "-b", &branch])?;
    Some(Worktree { path, branch, base })
}

impl Worktree {
    /// One isolated checkout per sequential flow, retained across waits. A missing checkout on resume
    /// must never silently turn a review into a review of the original HEAD.
    pub(crate) fn flow(root: &std::path::Path, run: &str, base: Option<&str>) -> Result<Option<Self>, String> {
        if !run.chars().all(|c| c.is_alphanumeric() || c == '-') {
            return Err("Invalid run name".into());
        }
        let name = format!("flow-{run}");
        let path = root.join(".kleene/worktrees").join(&name);
        let branch = format!("worktree-{name}");
        if let Some(base) = base {
            let current = git(&path, &["symbolic-ref", "--short", "HEAD"]);
            if current.is_none_or(|out| String::from_utf8_lossy(&out.stdout).trim() != branch) {
                return Err(format!("Restore the flow checkout {} on {branch} before resuming.", path.display()));
            }
            return Ok(Some(Self { path, branch, base: base.into() }));
        }
        let Some(head) = git(root, &["rev-parse", "--verify", "HEAD"]) else { return Ok(None) };
        if !git(root, &["rev-parse", "--show-toplevel"]).is_some_and(|out| {
            std::path::Path::new(String::from_utf8_lossy(&out.stdout).trim()).canonicalize().ok()
                == root.canonicalize().ok()
        }) {
            return Ok(None);
        }
        let base = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        let tree = Self { path, branch, base };
        let at = tree.path.to_str().ok_or("Invalid flow checkout path")?;
        git(root, &["worktree", "add", "-b", &tree.branch, at, &tree.base])
            .ok_or_else(|| format!("Cannot create flow checkout {at}"))?;
        // Stream the patch through a file so large binary changes stay out of the model and process heap.
        let snapshot = || -> Option<()> {
            let patch = tempfile::NamedTempFile::new().ok()?;
            let file = patch.path().to_str()?;
            git(
                root,
                &["diff", "--no-ext-diff", "--no-textconv", "--binary", "--output", file, &tree.base, "--", "."],
            )?;
            if patch.as_file().metadata().ok()?.len() > 0 {
                git(&tree.path, &["apply", "--whitespace=nowarn", file])?;
            }
            Some(())
        };
        if snapshot().is_none() {
            tree.remove_if_unused(root);
            return Err("Could not copy tracked changes into the flow checkout".into());
        }
        Ok(Some(tree))
    }

    /// Removes it and its branch, of the repository at `root`, when the agent left nothing there: no commit over
    /// the one it began at, no file changed or new.
    pub(crate) fn remove_if_unused(&self, root: &std::path::Path) {
        // (Both where it is and its branch: an agent may have committed there, then gone back to look at the base.)
        let at = |rev: &str| git(&self.path, &["rev-parse", rev]);
        let unchanged = [at("HEAD"), at(&format!("refs/heads/{}", self.branch))]
            .iter()
            .all(|rev| rev.as_ref().is_some_and(|rev| String::from_utf8_lossy(&rev.stdout).trim() == self.base));
        let clean = git(&self.path, &["status", "--porcelain"]).is_some_and(|status| status.stdout.is_empty());
        if unchanged && clean && git(root, &["worktree", "remove", &self.path.to_string_lossy()]).is_some() {
            git(root, &["branch", "-D", &self.branch]);
        }
    }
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

pub struct StartAgent(Agents);
pub struct AgentResult(Agents);
pub struct ListAgents(Agents);
pub struct TellAgent(Agents);
pub struct StopAgent(Agents);

/// The agent a call names. (A model may write the number as a string, `"1"`: read as 0, the report of agent 1 was
/// never taken.)
fn number(args: &Value) -> Option<u32> {
    let agent = &args["agent"];
    agent.as_u64().or_else(|| agent.as_str()?.trim().parse().ok())?.try_into().ok()
}

impl Tool for StartAgent {
    fn spec(&self) -> Spec {
        let mut description = "Start an agent in the background on a task of its own, with the same tools. It works \
            in parallel with you; take its report with `agent_result`. Give it everything it needs to know: it sees \
            nothing of this conversation. In a Git repository it works in a worktree of its own, on its own branch, so \
            that agents never disturb each other or you; when the agents have finished, merge their branches into \
            yours (`git merge <branch>`), settle the conflicts, then remove the worktrees and branches."
            .to_string();
        let mut parameters = json!({"task": {"type": "string"}});
        let kinds = self.0.kinds();
        if !kinds.is_empty() {
            // (As Claude Code's: the person's agents are named here, each with what it is for; one the person names
            // with @ is the one to give the work to.)
            let listed: Vec<String> = kinds.iter().map(|k| format!("`{}`: {}", k.name, k.description)).collect();
            description.push_str(&format!(
                " With `agent`, it is one of the person's own agents, with its own instructions and tools: start one \
                 when the work is one it is for, and always the one the person names with @. Theirs: {}.",
                listed.join("; ")
            ));
            let names: Vec<&str> = kinds.iter().map(|k| k.name.as_str()).collect();
            parameters["agent"] = json!({"type": "string", "enum": names});
        }
        Spec {
            name: "start_agent".into(),
            label: "Agent".into(),
            description,
            parameters: object(parameters, &["task"]),
            effect: Effect::Observe,
            subject: Some("task".into()),
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let task = text(args, "task").trim();
        if task.is_empty() {
            return Outcome::failed("Give `task`.");
        }
        let name = text(args, "agent").trim();
        let kind = self.0.kinds().iter().find(|k| k.name == name);
        if !name.is_empty() && kind.is_none() {
            let names: Vec<&str> = self.0.kinds().iter().map(|k| k.name.as_str()).collect();
            return Outcome::failed(format!("There is no agent `{name}`: there are {}.", names.join(", ")));
        }
        let id = self.0.start(task, kind);
        let who = kind.map_or_else(String::new, |k| format!(" ({})", k.name));
        Outcome::done(format!("Agent {id}{who} started."), View::Summary(format!("Agent {id}{who} started")))
    }
}

impl Tool for AgentResult {
    fn spec(&self) -> Spec {
        Spec {
            name: "agent_result".into(),
            label: "Agent result".into(),
            description: "The report of an agent you started, or the output of a command the person sent to the \
                background: with `wait` true, waits for it to finish (up to 30 minutes)."
                .into(),
            parameters: object(json!({"agent": {"type": "integer"}, "wait": {"type": "boolean"}}), &["agent"]),
            effect: Effect::Observe,
            subject: None,
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let Some(id) = number(args) else { return Outcome::failed("Give `agent`, its number.") };
        if !self.0.yours(id) {
            return Outcome::failed(not_yours(id));
        }
        let wait = args["wait"].as_bool().unwrap_or(false);
        // (Waiting stops when the main agent is stopped.)
        let longest = place.interrupt.remaining().unwrap_or(Duration::from_mins(30)).min(Duration::from_mins(30));
        let waiting = place.background.as_ref().filter(|_| wait).map(Background::wait);
        let sent = || waiting.as_ref().is_some_and(Waiting::sent);
        let word = self.0.registry().agents.get(&id).map_or("Agent", Entry::word);
        match self.0.result(id, wait, longest, &|| place.interrupt.is_raised() || sent()) {
            None if sent() && waiting.as_ref().is_some_and(Waiting::taken_back) => Outcome::done(
                format!(
                    "{word} {id} is still working. The person wrote meanwhile, then took their message back: wait \
                     for {id} again when you need its result. {GO_ON}"
                ),
                View::Summary(format!("{word} {id} works on in the background")),
            ),
            None if sent() && waiting.as_ref().is_some_and(Waiting::for_message) => Outcome::done(
                format!(
                    "{word} {id} is still working. The person wrote meanwhile, and their message comes first: answer \
                     it, then wait for {id} again when you need its result."
                ),
                View::Summary(format!("{word} {id} works on in the background")),
            ),
            None if sent() => Outcome::done(
                format!("{word} {id} is still working: the person wants you not to wait for it. {GO_ON}"),
                View::Summary(format!("{word} {id} works on in the background")),
            ),
            None => {
                Outcome::done(format!("{word} {id} is still working."), View::Summary(format!("{word} {id} works")))
            }
            Some(Err(why)) => Outcome::failed(why),
            Some(Ok(result)) if word == "Command" => Outcome::done(
                format!("Command {id} ended.\n{}", result.answer),
                View::Summary(format!("Command {id}: {}", result.reason.as_deref().unwrap_or("done"))),
            ),
            Some(Ok(result)) => {
                let word = if result.status == Status::Done { "finished" } else { "stopped" };
                Outcome::done(
                    format!("Agent {id} {word}.\n{}", result.report()),
                    View::Summary(format!("Agent {id} {word}")),
                )
            }
        }
    }

    fn waits(&self, args: &Value) -> bool {
        args["wait"].as_bool().unwrap_or(false)
    }
}

/// The most characters of a task shown in the list.
const LISTED_TASK: usize = 160;

impl Tool for ListAgents {
    fn spec(&self) -> Spec {
        Spec {
            name: "list_agents".into(),
            label: "Agents".into(),
            description: "The background agents of this conversation, and the commands the person sent to the \
                background: each one's number, whether it works (or waits its turn: a few work at once), and its \
                task."
                .into(),
            parameters: object(json!({}), &[]),
            effect: Effect::Observe,
            subject: None,
        }
    }

    fn call(&mut self, _: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let registry = self.0.registry();
        let listed: Vec<String> = registry
            .agents
            .iter()
            .map(|(id, entry)| {
                let mut task = entry.task.split_whitespace().collect::<Vec<_>>().join(" ");
                if task.chars().count() > LISTED_TASK {
                    task = task.chars().take(LISTED_TASK).chain(['…']).collect();
                }
                format!("{} {id}, {}: {task}", entry.word(), entry.state())
            })
            .collect();
        if listed.is_empty() {
            return Outcome::done("There are no background agents.", View::Summary("No agents".into()));
        }
        Outcome::done(listed.join("\n"), View::Lines(listed))
    }
}

impl Tool for TellAgent {
    fn spec(&self) -> Spec {
        Spec {
            name: "tell_agent".into(),
            label: "Tell agent".into(),
            description: "Tell a background agent something more while it works (a correction, a new fact, a further \
                task): it reads it at its next step."
                .into(),
            parameters: object(
                json!({"agent": {"type": "integer"}, "message": {"type": "string"}}),
                &["agent", "message"],
            ),
            effect: Effect::Observe,
            subject: Some("message".into()),
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let message = text(args, "message").trim();
        let (Some(id), false) = (number(args), message.is_empty()) else {
            return Outcome::failed("Give `agent`, its number, and `message`.");
        };
        match self.0.tell(id, message) {
            Ok(()) => Outcome::done(
                format!("Agent {id} reads it at its next step."),
                View::Summary(format!("Agent {id} was told")),
            ),
            Err(why) => Outcome::failed(why),
        }
    }
}

impl Tool for StopAgent {
    fn spec(&self) -> Spec {
        Spec {
            name: "stop_agent".into(),
            label: "Stop agent".into(),
            description: "Stop a background agent or command: the one with the number `agent`, or with `all` true \
                every one that still works. What it changed stays."
                .into(),
            parameters: object(json!({"agent": {"type": "integer"}, "all": {"type": "boolean"}}), &[]),
            effect: Effect::Observe,
            subject: None,
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let stopped = match (number(args), args["all"].as_bool().unwrap_or(false)) {
            (Some(id), false) if !self.0.yours(id) => return Outcome::failed(not_yours(id)),
            (None, true) if self.0.only.is_some() => {
                let ids: Vec<u32> = self.0.registry().agents.keys().copied().collect();
                let mine: Vec<u32> = ids.into_iter().filter(|id| self.0.yours(*id)).collect();
                self.0.stop_those(|id| mine.contains(&id))
            }
            (Some(id), false) if self.0.registry().agents.contains_key(&id) => {
                if !self.0.stop(id) {
                    return Outcome::done(
                        format!("Agent {id} had ended already."),
                        View::Summary(format!("Agent {id} had ended")),
                    );
                }
                vec![id]
            }
            (Some(id), false) => return Outcome::failed(format!("There is no agent {id}.")),
            (None, true) => self.0.stop_all(),
            _ => return Outcome::failed("Give `agent`, its number, or `all` true: one of the two."),
        };
        if stopped.is_empty() {
            return Outcome::done("No agent was working.", View::Summary("No agent was working".into()));
        }
        let names: Vec<String> = stopped.iter().map(ToString::to_string).collect();
        let said = format!("Stopped: agent {}.", names.join(", "));
        Outcome::done(said.clone(), View::Summary(said))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::budget::Budget;
    use crate::frontend::Nobody;
    use crate::gate::Permissions;
    use crate::model::{Delta, Effort, Model, ModelError, Reply, Request};
    use crate::tools::Toolbox;

    #[test]
    fn each_agent_gets_a_worktree_of_its_own() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        // (No commit yet: no worktree.)
        git(&["init", "-q"]);
        assert!(worktree(root, 1).is_none());
        git(&["commit", "-q", "--allow-empty", "-m", "first"]);
        std::fs::write(root.join("tracked.txt"), "base").unwrap();
        git(&["add", "tracked.txt"]);
        git(&["commit", "-qm", "base"]);
        std::fs::write(root.join("tracked.txt"), "local edit").unwrap();
        let flow = Worktree::flow(root, "test-run", None).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(flow.path.join("tracked.txt")).unwrap(), "local edit");
        std::fs::write(flow.path.join("tracked.txt"), "agent fix").unwrap();
        let resumed = Worktree::flow(root, "test-run", Some(&flow.base)).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(resumed.path.join("tracked.txt")).unwrap(), "agent fix");
        assert_eq!(std::fs::read_to_string(root.join("tracked.txt")).unwrap(), "local edit");
        assert!(Worktree::flow(root, "missing", Some(&flow.base)).is_err());
        let one = worktree(root, 1).unwrap();
        let two = worktree(root, 2).unwrap();
        let three = worktree(root, 3).unwrap();
        assert!(one.path.is_dir() && two.path.is_dir() && one.path != two.path);
        assert_eq!(one.branch, format!("worktree-{}", turn_of(1)));
        // (An agent that left nothing leaves no worktree and no branch; one that committed, or wrote a file, does.)
        let branches = || {
            let out = std::process::Command::new("git").arg("-C").arg(root).args(["branch"]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        git(&["-C", &two.path.to_string_lossy(), "commit", "-q", "--allow-empty", "-m", "work"]);
        // (Committed, then gone back to look at the base: its branch has the work.)
        git(&["-C", &two.path.to_string_lossy(), "checkout", "-q", "--detach", &two.base]);
        std::fs::write(three.path.join("new.txt"), "x").unwrap();
        for tree in [&one, &two, &three] {
            tree.remove_if_unused(root);
        }
        assert!(!one.path.exists() && !branches().contains(&one.branch), "{}", branches());
        assert!(two.path.is_dir() && branches().contains(&two.branch));
        assert!(three.path.join("new.txt").is_file() && branches().contains(&three.branch));
    }

    /// A model that answers each task with its own words after a moment.
    pub(crate) struct Echo;
    impl Model for Echo {
        fn name(&self) -> &'static str {
            "echo"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            _: &crate::Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            std::thread::sleep(Duration::from_millis(50));
            let task = request.messages.last().and_then(|m| m["content"].as_str()).unwrap_or_default();
            Ok(Reply { content: format!("did {task}"), ..Reply::default() })
        }
    }

    #[test]
    fn group_reports_the_failed_sibling_even_if_the_first_is_still_running() {
        let agents = agents_with(Arc::new(Echo), Arc::new(Nobody));
        let adopt =
            || agents.adopt_command("job", crate::Interrupt::default(), Arc::new(Tagged::new(0, agents.frontend())), 0);
        let (first, second) = (adopt(), adopt());
        agents.finish(second, broke("2".into(), &"failure"));
        assert_eq!(agents.join_group(&[first, second], Duration::ZERO, &crate::Interrupt::default()), Err(second));
        assert!(agents.stop(first));
    }

    #[test]
    fn a_command_sent_to_the_background_as_the_session_ends_is_stopped() {
        let agents = agents_with(Arc::new(Echo), Arc::new(Nobody));
        agents.close();
        let stop = crate::Interrupt::default();
        agents.adopt_command("make", stop.clone(), Arc::new(Tagged::new(0, agents.frontend())), 0);
        assert!(stop.is_raised());
    }

    #[test]
    fn an_agent_that_ends_unwaited_is_announced_once_with_its_report_and_a_stopped_one_is_not() {
        let (go, held) = std::sync::mpsc::channel();
        let agents = agents_with(Arc::new(Held(Mutex::new(held))), Arc::new(Nobody));
        let (told, ended) = std::sync::mpsc::channel();
        agents.on_end(Arc::new(move |id| {
            let _ = told.send(id);
        }));
        let (stopped, done) = (agents.start("stopped", None), agents.start("done", None));
        assert!(agents.stop(stopped));
        go.send(()).unwrap();
        assert_eq!(ended.recv_timeout(Duration::from_secs(10)).unwrap(), done);
        let report = agents.unreported(done).unwrap();
        assert!(report.starts_with(&format!("Agent {done} finished.")) && report.contains("did done"), "{report}");
        assert_eq!(agents.unreported(done), None, "a report is given once");
        assert!(ended.recv_timeout(Duration::from_millis(300)).is_err(), "the stopped one is not announced");
    }

    /// Agents that answer with `model`, shown to `frontend`.
    pub(crate) fn agents_with(model: Arc<dyn Model>, frontend: Arc<dyn Frontend>) -> Agents {
        let make: Arc<Maker> = Arc::new(move |_: &dyn Frontend, _: Option<&Subagent>| {
            let agent = Agent {
                model: Arc::clone(&model),
                effort: Effort::Medium,
                max_tokens: 100,
                replay_reasoning: false,
                tools: Toolbox::new(Vec::new()),
                place: place(),
                permissions: Arc::new(Mutex::new(Permissions::default())),
                ends_turns: false,
                limits: None,
            };
            (agent, "system".into())
        });
        Agents::new(make, frontend, Vec::new())
    }

    fn place() -> Place {
        Place {
            root: ".".into(),
            interrupt: crate::Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: Effort::Medium,
            request: String::new(),
            background: None,
        }
    }

    /// A model that answers with the last message once the test lets it, or stops.
    struct Held(Mutex<std::sync::mpsc::Receiver<()>>);
    impl Model for Held {
        fn name(&self) -> &'static str {
            "held"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            stop: &crate::Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            let task = request.messages.last().and_then(|m| m["content"].as_str()).unwrap_or_default().to_string();
            while !stop.is_raised() {
                // (It waits with the lock let go: agents that held it as they waited could keep another from it, which
                // then never saw that it was stopped.)
                let let_go = self.0.lock().unwrap().try_recv().is_ok();
                if let_go {
                    return Ok(Reply { content: format!("did {task}"), ..Reply::default() });
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(Reply { interrupted: true, ..Reply::default() })
        }
    }

    /// A model that runs its command first, then answers with all it was told and given since its task.
    struct Runs(String, std::sync::atomic::AtomicBool);
    impl Model for Runs {
        fn name(&self) -> &'static str {
            "runs"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            _: &crate::Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            if !self.1.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let arguments = json!({"command": self.0}).to_string();
                let call = crate::model::ToolCall { id: "1".into(), name: "shell".into(), arguments };
                return Ok(Reply { tool_calls: vec![call], ..Reply::default() });
            }
            let said: Vec<&str> = request.messages.iter().skip(2).filter_map(|m| m["content"].as_str()).collect();
            Ok(Reply { content: said.join("\n"), ..Reply::default() })
        }
    }

    /// A person who allows everything.
    struct Allows;
    impl Frontend for Allows {
        fn emit(&self, _: crate::events::Event) {}
        fn ask(&self, _: crate::frontend::Question) -> crate::events::Answer {
            crate::events::Answer::Yes
        }
        fn mode(&self) -> crate::events::Mode {
            crate::events::Mode::Auto
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn what_an_agent_is_told_or_ctrl_b_in_its_view_sends_the_command_it_waits_on_to_the_background() {
        for told in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let up = tmp.path().join("up");
            let command = format!("touch '{}'; sleep 600", up.display());
            let root = tmp.path().to_path_buf();
            let make: Arc<Maker> = Arc::new(move |_: &dyn Frontend, _: Option<&Subagent>| {
                let agent = Agent {
                    model: Arc::new(Runs(command.clone(), std::sync::atomic::AtomicBool::new(false))),
                    effort: Effort::Medium,
                    max_tokens: 100,
                    replay_reasoning: false,
                    tools: Toolbox::new(vec![Box::new(crate::tools::shell::Shell::default())]),
                    place: Place { root: root.clone(), ..place() },
                    permissions: Arc::new(Mutex::new(Permissions::default())),
                    ends_turns: false,
                    limits: None,
                };
                (agent, "system".into())
            });
            let agents = Agents::new(make, Arc::new(Allows), Vec::new());
            let id = agents.start("build it", None);
            while !up.exists() {
                std::thread::sleep(Duration::from_millis(10));
            }
            if told {
                agents.tell(id, "the tests first").unwrap();
            } else {
                while !agents.send_to_background(id) {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            let result = agents.result(id, true, Duration::from_secs(20), &|| false).unwrap().unwrap();
            let why = if told { "their message comes first" } else { "The person sent this command" };
            assert!(result.answer.contains(why) && result.answer.contains("as number 2"), "{}", result.answer);
            assert_eq!(told, result.answer.contains("the tests first"), "{}", result.answer);
            // (The command runs on, its own, under the agent's number.)
            assert_eq!(agents.list().iter().filter(|(_, _, done)| !done).count(), 1);
            assert_eq!(agents.registry().agents[&2].owner, id);
            // (Its tools take and stop what it sent there, and nothing else.)
            let mine = agents.of(id);
            let other = AgentResult(mine.clone()).call(&json!({"agent": id}), &place(), &Nobody);
            assert!(!other.ok && other.for_model.contains("not of the work you sent"), "{}", other.for_model);
            assert!(AgentResult(mine.clone()).call(&json!({"agent": 2}), &place(), &Nobody).ok);
            let stopped = StopAgent(mine).call(&json!({"all": true}), &place(), &Nobody);
            assert_eq!(stopped.for_model, "Stopped: agent 2.");
            agents.stop_all();
        }
    }

    #[test]
    fn a_command_an_agent_sent_to_the_background_is_stopped_with_the_agent() {
        let (_go, held) = std::sync::mpsc::channel();
        let held = agents_with(Arc::new(Held(Mutex::new(held))), Arc::new(Nobody));
        let id = held.start("work", None);
        let stop = crate::Interrupt::default();
        let command = held.adopt_command("make", stop.clone(), Arc::new(Tagged::new(id, held.frontend())), id);
        let main =
            held.adopt_command("serve", crate::Interrupt::default(), Arc::new(Tagged::new(0, held.frontend())), 0);
        assert!(held.stop(id));
        assert!(stop.is_raised(), "the agent's command is stopped with it");
        assert!(!held.registry().agents[&main].interrupt.is_raised(), "the main agent's is not");
        // (One taken in once its agent was stopped is stopped at once.)
        let late = crate::Interrupt::default();
        held.adopt_command("late", late.clone(), Arc::new(Tagged::new(id, held.frontend())), id);
        assert!(late.is_raised() && command != main);
        held.stop_all();
    }

    /// Keeps the numbers of the agents whose questions were withdrawn.
    #[derive(Default)]
    struct Withdrawn(Mutex<Vec<u32>>);
    impl Frontend for Withdrawn {
        fn emit(&self, _: crate::events::Event) {}
        fn ask(&self, _: crate::frontend::Question) -> crate::events::Answer {
            crate::events::Answer::Nobody
        }
        fn mode(&self) -> crate::events::Mode {
            crate::events::Mode::Auto
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
        fn withdraw(&self, agent: u32) {
            self.0.lock().unwrap().push(agent);
        }
    }

    #[test]
    fn an_agent_told_more_as_its_turn_ends_goes_on_with_it_and_reports_both() {
        let (go, held) = std::sync::mpsc::channel();
        let agents = agents_with(Arc::new(Held(Mutex::new(held))), Arc::new(Nobody));
        let id = agents.start("the first thing", None);
        let told =
            TellAgent(agents.clone()).call(&json!({"agent": id, "message": "and the second"}), &place(), &Nobody);
        assert!(told.ok, "{}", told.for_model);
        // (Whether it read it at its first step or after it, nothing of it is lost.)
        go.send(()).unwrap();
        go.send(()).unwrap();
        let result = agents.result(id, true, Duration::from_secs(10), &|| false).unwrap().unwrap();
        assert!(result.answer.contains("and the second"), "{}", result.answer);
        let late = TellAgent(agents.clone()).call(&json!({"agent": id, "message": "a third"}), &place(), &Nobody);
        assert!(!late.ok && late.for_model.contains("agent_result"), "{}", late.for_model);
    }

    #[test]
    fn the_agents_are_listed_and_stopped_one_or_all_and_their_questions_withdrawn() {
        let (_go, held) = std::sync::mpsc::channel();
        let person = Arc::new(Withdrawn::default());
        let agents = agents_with(Arc::new(Held(Mutex::new(held))), Arc::clone(&person) as Arc<dyn Frontend>);
        let none = StopAgent(agents.clone()).call(&json!({"all": true}), &place(), &Nobody);
        assert!(none.ok && none.for_model.contains("No agent"), "{}", none.for_model);
        for i in 1..=3 {
            agents.start(&format!("task {i}"), None);
        }
        let listed = ListAgents(agents.clone()).call(&json!({}), &place(), &Nobody).for_model;
        assert!(listed.contains("Agent 2, working: task 2"), "{listed}");
        let mut stop = StopAgent(agents.clone());
        assert_eq!(stop.call(&json!({"agent": "2"}), &place(), &Nobody).for_model, "Stopped: agent 2.");
        let ended = |id| {
            let result = agents.result(id, true, Duration::from_secs(10), &|| false);
            result.unwrap().unwrap().stop
        };
        assert_eq!(ended(2), Some(crate::events::Stop::Cancelled));
        assert_eq!(stop.call(&json!({"all": true}), &place(), &Nobody).for_model, "Stopped: agent 1, 3.");
        assert_eq!((ended(1), ended(3)), (Some(crate::events::Stop::Cancelled), Some(crate::events::Stop::Cancelled)));
        assert_eq!(*person.0.lock().unwrap(), [2, 1, 3]);
        assert!(!stop.call(&json!({"agent": 9}), &place(), &Nobody).ok);
        assert!(!stop.call(&json!({}), &place(), &Nobody).ok, "neither one nor all: nothing is stopped unasked");
    }

    /// A model that panics.
    struct Broken;
    impl Model for Broken {
        fn name(&self) -> &'static str {
            "broken"
        }
        fn complete(
            &self,
            _: &Request<'_>,
            _: &crate::Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            panic!("the model fell over");
        }
    }

    #[test]
    fn an_agent_whose_thread_panics_has_failed_and_its_place_is_free_again() {
        let agents = agents_with(Arc::new(Broken), Arc::new(Nobody));
        // (More than work at once: the last ones work only in a place a panic gave back.)
        let ids: Vec<u32> = (0..AT_ONCE + 2).map(|i| agents.start(&format!("task {i}"), None)).collect();
        for id in ids {
            let result = agents.result(id, true, Duration::from_secs(10), &|| false).unwrap().unwrap();
            assert_eq!(result.status, Status::Failed);
            assert!(result.reason.unwrap().contains("the model fell over"));
        }
        assert_eq!(agents.registry().working, 0);
    }

    #[test]
    fn an_agent_stopped_while_it_waits_its_turn_ends_there() {
        let (_go, held) = std::sync::mpsc::channel();
        let agents = agents_with(Arc::new(Held(Mutex::new(held))), Arc::new(Nobody));
        for i in 0..=AT_ONCE {
            agents.start(&format!("task {i}"), None);
        }
        // (Whichever came last to the places there are.)
        let waiting = || {
            let registry = agents.registry();
            let waiting: Vec<u32> = registry.agents.iter().filter(|(_, e)| e.queued).map(|(id, _)| *id).collect();
            (registry.working == AT_ONCE && waiting.len() == 1).then(|| waiting[0])
        };
        let started = std::time::Instant::now();
        let last = loop {
            if let Some(id) = waiting() {
                break id;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "the agents did not take their places");
            std::thread::sleep(Duration::from_millis(10));
        };
        let listed = ListAgents(agents.clone()).call(&json!({}), &place(), &Nobody).for_model;
        assert!(listed.contains(&format!("Agent {last}, waiting its turn")), "{listed}");
        assert!(agents.tell(last, "one thing more").is_ok());
        assert!(agents.stop(last));
        // (With every place still taken.)
        let result = agents.result(last, true, Duration::from_secs(2), &|| false).unwrap().unwrap();
        assert_eq!((result.status, result.stop), (Status::Stopped, Some(Stop::Cancelled)));
        assert_eq!(agents.registry().working, AT_ONCE);
        agents.stop_all();
    }

    #[test]
    fn agents_work_in_parallel_and_each_report_is_taken_once_done() {
        let agents = agents_with(Arc::new(Echo), Arc::new(Nobody));
        let ids: Vec<u32> = (0..6).map(|i| agents.start(&format!("task {i}"), None)).collect();
        for (i, id) in ids.iter().enumerate() {
            let result = agents.result(*id, true, Duration::from_secs(10), &|| false).unwrap().unwrap();
            assert_eq!(result.answer, format!("did task {i}"));
        }
        assert!(agents.list().iter().all(|(_, _, done)| *done));
        assert!(matches!(agents.result(99, false, Duration::ZERO, &|| false), Some(Err(_))));
        let taken = AgentResult(agents.clone()).call(&json!({"agent": "1", "wait": true}), &place(), &Nobody);
        assert!(taken.ok && taken.for_model.contains("did task 0"), "{}", taken.for_model);
        // (A wait the turn's stop ends at once: the main agent is free again.)
        let slow = agents.start("a long task", None);
        let stopped = crate::Interrupt::default();
        stopped.raise();
        let started = std::time::Instant::now();
        assert!(agents.result(slow, true, Duration::from_secs(10), &|| stopped.is_raised()).is_none());
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
