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
use crate::background::{Background, GO_ON, Waiting};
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
    make: Arc<Maker>,
    frontend: Arc<dyn Frontend>,
    /// The agents of one's own there are.
    kinds: Arc<Vec<Subagent>>,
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
}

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
        let result = self.result.clone().filter(|_| !self.reported)?;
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

impl Agents {
    pub fn new(make: Arc<Maker>, frontend: Arc<dyn Frontend>, kinds: Vec<Subagent>) -> Agents {
        let shared = Arc::new((Mutex::new(Registry::default()), Condvar::new()));
        Agents { shared, make, frontend, kinds: Arc::new(kinds) }
    }

    pub fn frontend(&self) -> Arc<dyn Frontend> {
        Arc::clone(&self.frontend)
    }

    /// The agents of one's own there are.
    pub fn kinds(&self) -> &[Subagent] {
        &self.kinds
    }

    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.shared.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts an agent on `task`, as the agent of one's own `kind` if one is given: its number.
    pub fn start(&self, task: &str, kind: Option<&Subagent>) -> u32 {
        let stop = crate::Interrupt::default();
        let listed = kind.map_or_else(|| task.to_string(), |kind| format!("({}) {task}", kind.name));
        let frontend = Arc::new(Tagged::new(0, Arc::clone(&self.frontend)));
        let id = self.adopt(&listed, stop.clone(), Arc::clone(&frontend), false);
        self.frontend.emit(crate::events::Event::AgentStarted { agent: id, title: listed.clone() });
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
        // (Each agent works in a worktree of its own, so that agents at work together never write the same files;
        // the main agent merges the branches when they have finished.)
        if let Some((path, branch)) = worktree(&agent.place.root, id) {
            system.push_str(&format!(
                "\n\nYou work in a Git worktree of your own, {}, on the branch `{branch}`: the project's other \
                 files are not yours to change. Commit your work there before you report, and name the branch in \
                 your report: the main agent merges it.",
                path.display()
            ));
            agent.place.root = path;
        }
        let mut conversation = Conversation::new(&system);
        let mut message = task.to_string();
        loop {
            let result = agent.turn(&mut conversation, &message, frontend);
            let Some(more) = self.finish(id, result) else { break };
            message = more;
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

    /// The report of agent `id`, once, when it ended and the main agent has not taken it.
    pub fn unreported(&self, id: u32) -> Option<String> {
        let mut registry = self.registry();
        registry.agents.get_mut(&id).and_then(|entry| entry.take_report(id))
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

    /// Takes in the command `title`, at work already ([`crate::background`]): its number.
    pub fn adopt_command(&self, title: &str, stop: crate::Interrupt, frontend: Arc<Tagged>) -> u32 {
        self.adopt(title, stop, frontend, true)
    }

    /// Takes in work that runs on a thread of its own, stopped by `stop` and shown by `frontend`, which takes its
    /// number: that number. [`Agents::finish`] gives its result.
    fn adopt(&self, task: &str, stop: crate::Interrupt, frontend: Arc<Tagged>, command: bool) -> u32 {
        let mut registry = self.registry();
        // (A command may be on its way here as the session ends.)
        if registry.closed {
            stop.raise();
        }
        registry.next += 1;
        let id = registry.next;
        frontend.set(id);
        let (task, queued) = (task.into(), !command);
        let entry =
            Entry { task, result: None, earlier: None, interrupt: stop, frontend, command, queued, reported: false };
        registry.agents.insert(id, entry);
        id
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
            let unread = if entry.interrupt.is_raised() { Vec::new() } else { entry.frontend.said() };
            if !unread.is_empty() {
                entry.earlier = Some(result);
                return Some(unread.join("\n\n"));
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
        let registry = self.registry();
        let entry = registry.agents.get(&id).ok_or_else(|| format!("There is no agent {id}."))?;
        match entry.state() {
            _ if entry.command => Err(format!("{id} is a command, not an agent: it reads no messages.")),
            "working" | QUEUED => {
                entry.frontend.tell(text);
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
        let stopped: Vec<u32> =
            registry.agents.iter().filter(|(id, e)| which(**id) && e.works()).map(|(id, _)| *id).collect();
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

/// The name of the turn of agent `id` that no turn of its own names.
fn turn_of(id: u32) -> String {
    format!("agent-{}-{id}", std::process::id())
}

/// A Git worktree of its own for agent `id`, on a new branch, under `root/.kleene/worktrees`: its folder and the
/// branch. None when `root` is not the top of a Git repository with a commit, or Git refuses.
fn worktree(root: &std::path::Path, id: u32) -> Option<(std::path::PathBuf, String)> {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())
    };
    git(&["rev-parse", "--verify", "HEAD"])?;
    let top = git(&["rev-parse", "--show-toplevel"])?;
    let top = std::path::PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    if top.canonicalize().ok()? != root.canonicalize().ok()? {
        return None;
    }
    let name = turn_of(id);
    let path = root.join(".kleene").join("worktrees").join(&name);
    let branch = format!("worktree-{name}");
    git(&["worktree", "add", path.to_str()?, "-b", &branch])?;
    Some((path, branch))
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
        let wait = args["wait"].as_bool().unwrap_or(false);
        // (Waiting stops when the main agent is stopped.)
        let longest = place.interrupt.remaining().unwrap_or(Duration::from_mins(30)).min(Duration::from_mins(30));
        let waiting = place.background.as_ref().filter(|_| wait).map(Background::wait);
        let sent = || waiting.as_ref().is_some_and(Waiting::sent);
        let word = self.0.registry().agents.get(&id).map_or("Agent", Entry::word);
        match self.0.result(id, wait, longest, &|| place.interrupt.is_raised() || sent()) {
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
        let (one, branch) = worktree(root, 1).unwrap();
        let (two, _) = worktree(root, 2).unwrap();
        assert!(one.is_dir() && two.is_dir() && one != two);
        assert_eq!(branch, format!("worktree-{}", turn_of(1)));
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
    fn a_command_sent_to_the_background_as_the_session_ends_is_stopped() {
        let agents = agents_with(Arc::new(Echo), Arc::new(Nobody));
        agents.close();
        let stop = crate::Interrupt::default();
        agents.adopt_command("make", stop.clone(), Arc::new(Tagged::new(0, agents.frontend())));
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
