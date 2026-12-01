//! Agents end to end with a model that waits until the test lets it answer.

use kleene_core::agents::{AgentId, AgentStatus, Agents};
use kleene_core::budget::Budget;
use kleene_core::code_index::{CodeIndex, Hit};
use kleene_core::config::{Config, Endpoint, Limits, Mode};
use kleene_core::events::Event;
use kleene_core::memory::MemoryDirs;
use kleene_core::model::{Delta, Effort, Model, ModelError, Reply, Request, ToolCall};
use kleene_core::{Interrupt, Shared};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Answers only once the gate is open.
#[derive(Default)]
struct Gated {
    open: Mutex<bool>,
    opened: Condvar,
}

impl Gated {
    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }
}

impl Model for Gated {
    fn name(&self) -> &'static str {
        "gated"
    }

    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        _: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        let has_tools = request.tools.as_array().is_some_and(|t| t.iter().any(|t| t["function"]["name"] == "edit"));
        let edited = request.messages.iter().any(|m| m["role"] == "tool");
        if has_tools && !edited {
            let call = ToolCall {
                id: "e".into(),
                name: "edit".into(),
                arguments: r#"{"path": "a.txt", "old": "old", "new": "new"}"#.into(),
            };
            return Ok(Reply { tool_calls: vec![call], ..Reply::default() });
        }
        let mut open = self.open.lock().unwrap();
        while !*open && !interrupt.is_raised() {
            open = self.opened.wait_timeout(open, Duration::from_millis(20)).unwrap().0;
        }
        Ok(Reply { content: "Done.".into(), interrupted: interrupt.is_raised(), ..Reply::default() })
    }
}

struct NoIndex;

impl CodeIndex for NoIndex {
    fn symbol(&self, _: &str) -> Vec<Hit> {
        Vec::new()
    }
    fn usages(&self, _: &str) -> Vec<Hit> {
        Vec::new()
    }
    fn implementations(&self, _: &str) -> Vec<Hit> {
        Vec::new()
    }
    fn outline(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn search(&self, _: &str) -> Vec<Hit> {
        Vec::new()
    }
}

fn agents(root: &Path, cap: usize) -> (Agents, Arc<Gated>) {
    let config = Config {
        root: root.to_path_buf(),
        endpoint: Endpoint { base_url: "http://127.0.0.1:9".into(), model: "gated".into() },
        effort: Effort::Low,
        budget: Budget::default(),
        limits: Limits::default(),
        memory: MemoryDirs::for_project(&root.join(".home"), root),
        flow_dirs: Vec::new(),
        runs_dir: None,
        check: Some("false".into()),
        protect: Vec::new(),
        mode: Mode::Auto,
        split: kleene_core::config::SplitConfig::default(),
        instructions: Vec::new(),
        sessions_dir: None,
        settings_files: Vec::new(),
        command_dirs: Vec::new(),
        replay_reasoning: false,
        web: false,
        samples: Some(1),
        sandbox: None,
        max_agents: cap,
        scratch_dir: None,
    };
    let model = Arc::new(Gated::default());
    let shared = Shared::from_parts(&config, model.clone(), Arc::new(NoIndex));
    (Agents::new(config, shared), model)
}

/// Polls until `done` holds of the statuses, collecting events.
fn until(agents: &mut Agents, events: &mut Vec<(AgentId, Event)>, done: impl Fn(&Agents) -> bool) {
    let start = Instant::now();
    while !done(agents) {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out: {:?}", agents.list());
        events.extend(agents.poll());
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn status(agents: &Agents, id: AgentId) -> AgentStatus {
    agents.info(id).unwrap().status
}

#[test]
fn the_cap_queues_runs_and_events_carry_their_agent() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut agents, model) = agents(tmp.path(), 1);
    let a = agents.start("chat", "first question", None);
    let b = agents.start("chat", "second question", None);
    let mut events = Vec::new();
    until(&mut agents, &mut events, |ag| status(ag, a) == AgentStatus::Running);
    assert_eq!(status(&agents, b), AgentStatus::Queued, "one place, taken by a");
    model.open();
    until(&mut agents, &mut events, |ag| status(ag, a) == AgentStatus::Done && status(ag, b) == AgentStatus::Done);
    let finished: Vec<AgentId> =
        events.iter().filter(|(_, e)| matches!(e, Event::RunFinished { .. })).map(|(id, _)| *id).collect();
    assert_eq!(finished, [a, b]);
    assert!(agents.transcript(b).iter().any(|e| matches!(e, Event::Answer { text } if text == "Done.")));
}

#[test]
fn a_second_writing_run_waits_for_the_write_lease() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), "old\n").unwrap();
    let (mut agents, model) = agents(tmp.path(), 2);
    let a = agents.start("fix", "fix one", None);
    let mut events = Vec::new();
    let edited = |ag: &Agents| ag.transcript(a).iter().any(|e| matches!(e, Event::ToolFinished { ok: true, .. }));
    until(&mut agents, &mut events, edited);
    let b = agents.start("fix", "fix two", None);
    until(&mut agents, &mut events, |ag| status(ag, b) == AgentStatus::WaitingForLease);
    let r = agents.start("review", "Review the changes.", None);
    until(&mut agents, &mut events, |ag| status(ag, r) == AgentStatus::Done);
    model.open();
    until(&mut agents, &mut events, |ag| !status(ag, a).is_active() && !status(ag, b).is_active());
    assert!(agents.transcript(b).iter().any(|e| matches!(e, Event::Waiting { .. })));
}

#[test]
fn cancelling_a_queued_run_takes_it_out_of_the_queue() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut agents, model) = agents(tmp.path(), 1);
    let a = agents.start("chat", "busy", None);
    let b = agents.start("chat", "waiting", None);
    agents.cancel(b);
    assert_eq!(status(&agents, b), AgentStatus::Cancelled);
    model.open();
    let mut events = Vec::new();
    until(&mut agents, &mut events, |ag| status(ag, a) == AgentStatus::Done);
    assert!(agents.transcript(b).is_empty());
}
