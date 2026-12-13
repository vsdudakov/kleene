//! Agents in parallel: the main agent starts one in the background with `start_agent`, goes on with its own work,
//! and takes its report with `agent_result`.
//!
//! Each background agent is an [`Agent`] of its own, on a thread of its own, with its own conversation and its
//! own connections to the MCP servers. It shares the session's permissions and the person's frontend: its events
//! are shown under its number, and its questions are put to the person. At most [`AT_ONCE`] work at once; the
//! others wait their turn.

use crate::agent::Agent;
use crate::conversation::Conversation;
use crate::events::{Status, TurnResult};
use crate::frontend::{Frontend, Tagged};
use crate::tools::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// The most background agents working at once.
pub const AT_ONCE: usize = 4;

/// Makes a background agent and its system prompt, on the agent's own thread: its own connections to the MCP
/// servers are opened there (so that two agents never wait for one server), and what fails is said to `frontend`.
pub type Maker = dyn Fn(&dyn Frontend) -> (Agent, String) + Send + Sync;

/// The background agents of one session.
#[derive(Clone)]
pub struct Agents {
    shared: Arc<(Mutex<Registry>, Condvar)>,
    make: Arc<Maker>,
    frontend: Arc<dyn Frontend>,
}

#[derive(Default)]
struct Registry {
    next: u32,
    working: usize,
    agents: BTreeMap<u32, Entry>,
}

struct Entry {
    task: String,
    result: Option<TurnResult>,
    interrupt: crate::Interrupt,
}

impl Agents {
    pub fn new(make: Arc<Maker>, frontend: Arc<dyn Frontend>) -> Agents {
        Agents { shared: Arc::new((Mutex::new(Registry::default()), Condvar::new())), make, frontend }
    }

    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.shared.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts an agent on `task`: its number.
    pub fn start(&self, task: &str) -> u32 {
        let stop = crate::Interrupt::default();
        let id = self.adopt(task, stop.clone());
        let (shared, task, make) = (Arc::clone(&self.shared), task.to_string(), Arc::clone(&self.make));
        let frontend = Tagged::new(id, Arc::clone(&self.frontend));
        std::thread::spawn(move || {
            let (lock, changed) = &*shared;
            // (Its turn to work: at most AT_ONCE at once.)
            {
                let mut registry = lock.lock().unwrap_or_else(PoisonError::into_inner);
                while registry.working >= AT_ONCE {
                    registry = changed.wait(registry).unwrap_or_else(PoisonError::into_inner);
                }
                registry.working += 1;
            }
            let (mut agent, system) = make(&frontend);
            agent.place.interrupt = stop;
            let result = agent.turn(&mut Conversation::new(&system), &task, &frontend);
            let mut registry = lock.lock().unwrap_or_else(PoisonError::into_inner);
            registry.working -= 1;
            if let Some(entry) = registry.agents.get_mut(&id) {
                entry.result = Some(result);
            }
            changed.notify_all();
        });
        id
    }

    /// Takes in as agent `task` work that runs on a thread of its own already (the main agent's turn sent to the
    /// background), stopped by `stop`: its number. [`Agents::finish`] gives its result.
    pub fn adopt(&self, task: &str, stop: crate::Interrupt) -> u32 {
        let mut registry = self.registry();
        registry.next += 1;
        let id = registry.next;
        registry.agents.insert(id, Entry { task: task.into(), result: None, interrupt: stop });
        id
    }

    /// How agent `id`, taken in with [`Agents::adopt`], ended.
    pub fn finish(&self, id: u32, result: TurnResult) {
        let (lock, changed) = &*self.shared;
        if let Some(entry) = lock.lock().unwrap_or_else(PoisonError::into_inner).agents.get_mut(&id) {
            entry.result = Some(result);
        }
        changed.notify_all();
    }

    /// How agent `id` ended; with `wait`, waits for it up to `longest`, or until `stop` is raised. `None` while it
    /// works.
    pub fn result(
        &self,
        id: u32,
        wait: bool,
        longest: Duration,
        stop: &crate::Interrupt,
    ) -> Option<Result<TurnResult, String>> {
        let (lock, changed) = &*self.shared;
        let mut registry = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let deadline = std::time::Instant::now() + longest;
        loop {
            let Some(entry) = registry.agents.get(&id) else { return Some(Err(format!("There is no agent {id}."))) };
            if let Some(result) = &entry.result {
                return Some(Ok(result.clone()));
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if !wait || left.is_zero() || stop.is_raised() {
                return None;
            }
            registry = changed
                .wait_timeout(registry, left.min(Duration::from_millis(500)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Each agent: its number, its task, and whether it is done.
    pub fn list(&self) -> Vec<(u32, String, bool)> {
        self.registry().agents.iter().map(|(id, e)| (*id, e.task.clone(), e.result.is_some())).collect()
    }

    /// Stops agent `id`, if it still works.
    pub fn stop(&self, id: u32) {
        if let Some(entry) = self.registry().agents.get(&id).filter(|e| e.result.is_none()) {
            entry.interrupt.raise();
        }
    }

    /// Stops every agent that still works.
    pub fn stop_all(&self) {
        for entry in self.registry().agents.values().filter(|e| e.result.is_none()) {
            entry.interrupt.raise();
        }
    }

    /// The tools that start an agent and take its report.
    pub fn tools(&self) -> Vec<Box<dyn Tool>> {
        vec![Box::new(StartAgent(self.clone())), Box::new(AgentResult(self.clone()))]
    }
}

pub struct StartAgent(Agents);
pub struct AgentResult(Agents);

impl Tool for StartAgent {
    fn spec(&self) -> Spec {
        Spec {
            name: "start_agent".into(),
            label: "Agent".into(),
            description: "Start an agent in the background on a task of its own, with the same tools. It works in \
                parallel with you; take its report with `agent_result`. Give it everything it needs to know: it \
                sees nothing of this conversation."
                .into(),
            parameters: object(json!({"task": {"type": "string"}}), &["task"]),
            effect: Effect::Observe,
            subject: Some("task".into()),
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let task = text(args, "task").trim();
        if task.is_empty() {
            return Outcome::failed("Give `task`.");
        }
        let id = self.0.start(task);
        Outcome::done(format!("Agent {id} started."), View::Summary(format!("Agent {id} started")))
    }
}

impl Tool for AgentResult {
    fn spec(&self) -> Spec {
        Spec {
            name: "agent_result".into(),
            label: "Agent result".into(),
            description: "The report of an agent you started: with `wait` true, waits for it to finish (up to 30 \
                minutes)."
                .into(),
            parameters: object(json!({"agent": {"type": "integer"}, "wait": {"type": "boolean"}}), &["agent"]),
            effect: Effect::Observe,
            subject: None,
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let id = args["agent"].as_u64().unwrap_or_default() as u32;
        let wait = args["wait"].as_bool().unwrap_or(false);
        // (Waiting stops when the main agent is stopped.)
        let longest = place.interrupt.remaining().unwrap_or(Duration::from_mins(30)).min(Duration::from_mins(30));
        match self.0.result(id, wait, longest, &place.interrupt) {
            None => Outcome::done(format!("Agent {id} is still working."), View::Summary(format!("Agent {id} works"))),
            Some(Err(why)) => Outcome::failed(why),
            Some(Ok(result)) => {
                let word = if result.status == Status::Done { "finished" } else { "stopped" };
                Outcome::done(
                    format!("Agent {id} {word}.\n{}", result.report()),
                    View::Summary(format!("Agent {id} {word}")),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::Budget;
    use crate::frontend::Nobody;
    use crate::gate::Permissions;
    use crate::model::{Delta, Effort, Model, ModelError, Reply, Request};
    use crate::tools::Toolbox;

    /// A model that answers each task with its own words after a moment.
    struct Echo;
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
    fn agents_work_in_parallel_and_each_report_is_taken_once_done() {
        let make: Arc<Maker> = Arc::new(|_: &dyn Frontend| {
            let agent = Agent {
                model: Arc::new(Echo),
                effort: Effort::Medium,
                max_tokens: 100,
                replay_reasoning: false,
                tools: Toolbox::new(Vec::new()),
                place: Place {
                    root: ".".into(),
                    interrupt: crate::Interrupt::default(),
                    budget: Budget::default(),
                    model: String::new(),
                    effort: crate::model::Effort::Medium,
                    request: String::new(),
                },
                permissions: Arc::new(Mutex::new(Permissions::default())),
            };
            (agent, "system".into())
        });
        let agents = Agents::new(make, Arc::new(Nobody));
        let ids: Vec<u32> = (0..6).map(|i| agents.start(&format!("task {i}"))).collect();
        for (i, id) in ids.iter().enumerate() {
            let result =
                agents.result(*id, true, Duration::from_secs(10), &crate::Interrupt::default()).unwrap().unwrap();
            assert_eq!(result.answer, format!("did task {i}"));
        }
        assert!(agents.list().iter().all(|(_, _, done)| *done));
        assert!(matches!(agents.result(99, false, Duration::ZERO, &crate::Interrupt::default()), Some(Err(_))));
        // (A wait the turn's stop ends at once: the main agent is free again.)
        let slow = agents.start("a long task");
        let stopped = crate::Interrupt::default();
        stopped.raise();
        let started = std::time::Instant::now();
        assert!(agents.result(slow, true, Duration::from_secs(10), &stopped).is_none());
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
