//! Agents end to end with a model that waits until the test lets it answer.

use kleene_flows::agents::{AgentId, AgentStatus, Agents};
use kleene_flows::budget::Budget;
use kleene_flows::code_index::{CodeIndex, Hit};
use kleene_flows::config::{Config, Endpoint, Limits, Mode};
use kleene_flows::events::Event;
use kleene_flows::memory::MemoryDirs;
use kleene_flows::model::{Delta, Effort, Model, ModelError, Reply, Request, ToolCall};
use kleene_flows::{Interrupt, Shared};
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
    let mut config = agents_config(root);
    config.max_agents = cap;
    let model = Arc::new(Gated::default());
    let shared = Shared::from_parts(&config, model.clone(), Arc::new(NoIndex));
    (Agents::new(config, shared), model)
}

fn agents_config(root: &Path) -> Config {
    Config {
        general_agent: true,
        without: Vec::new(),
        root: root.to_path_buf(),
        languages: std::sync::Arc::new(kleene_flows::languages::Registry::default()),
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
        split: kleene_flows::config::SplitConfig::default(),
        instructions: Vec::new(),
        sessions_dir: None,
        settings_files: Vec::new(),
        command_dirs: Vec::new(),
        replay_reasoning: false,
        web: false,
        samples: Some(1),
        sandbox: None,
        max_agents: 4,
        reviewer: None,
        scratch_dir: None,
    }
}

/// Polls until `done` holds of the statuses, collecting events.
fn until(agents: &mut Agents, events: &mut Vec<(AgentId, Event)>, done: impl Fn(&Agents) -> bool) {
    let start = Instant::now();
    while !done(agents) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out: {:?} results: {:?}",
            agents.list(),
            agents.list().iter().map(|a| agents.last_result(a.id)).collect::<Vec<_>>()
        );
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
    let edited = |ag: &Agents| {
        ag.transcript(a)
            .iter()
            .any(|e| matches!(e, Event::ToolFinished { title, ok: true, .. } if title == "Update(a.txt)"))
    };
    until(&mut agents, &mut events, edited);
    let b = agents.start("fix", "fix two", None);
    until(&mut agents, &mut events, |ag| status(ag, b) == AgentStatus::WaitingForLease);
    // A review only reads: it goes on past the write lease (with nothing
    // changed, to the model that finds what to review).
    let r = agents.start("review", "Review the changes.", None);
    let reviewing =
        |ag: &Agents| ag.transcript(r).iter().any(|e| matches!(e, Event::StateEntered { state } if state == "scope"));
    until(&mut agents, &mut events, reviewing);
    model.open();
    until(&mut agents, &mut events, |ag| {
        !status(ag, a).is_active() && !status(ag, b).is_active() && !status(ag, r).is_active()
    });
    // (The gated model's generic reply establishes no review scope: the review stops, and the general agent
    // carries the request on — ADR 0010.)
    assert!(
        agents
            .transcript(r)
            .iter()
            .any(|e| matches!(e, Event::Note { text, .. } if text.contains("carries the request on"))),
        "{:?}",
        agents.last_result(r)
    );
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
    assert_eq!(agents.last_result(b).unwrap().status, kleene_flows::Status::Cancelled);
    assert!(!agents.transcript(b).iter().any(|e| matches!(e, Event::RunStarted { .. })));
    assert!(events.iter().any(|(id, e)| *id == b && matches!(e, Event::RunFinished { .. })));
}

#[test]
fn cancelling_a_parent_reaches_queued_children_and_returns_terminal_results() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut agents, _model) = agents(tmp.path(), 1);
    let root = agents.start("chat", "parent", None);
    let child = agents.start("chat", "child", Some(root));
    assert_eq!(status(&agents, child), AgentStatus::Queued);
    agents.cancel(root);
    let mut events = Vec::new();
    until(&mut agents, &mut events, |ag| ag.last_result(root).is_some());
    assert_eq!(agents.last_result(root).unwrap().status, kleene_flows::Status::Cancelled);
    assert_eq!(agents.last_result(child).unwrap().status, kleene_flows::Status::Cancelled);
}

/// Asks for an agent, then for its result, then answers.
struct Starter {
    calls: Mutex<u32>,
}

impl Model for Starter {
    fn name(&self) -> &'static str {
        "starter"
    }

    fn complete(&self, request: &Request<'_>, _: &Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        let offers = |n: &str| request.tools.as_array().is_some_and(|t| t.iter().any(|t| t["function"]["name"] == n));
        if !offers("start_agent") {
            return Ok(Reply { content: "The README reads fine.".into(), ..Reply::default() });
        }
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        let call =
            |name: &str, args: &str| ToolCall { id: format!("c{calls}"), name: name.into(), arguments: args.into() };
        Ok(match *calls {
            1 => Reply {
                tool_calls: vec![call(
                    "start_agent",
                    r#"{"task": "check the README", "flow": "chat", "read_only": true}"#,
                )],
                ..Reply::default()
            },
            2 => Reply { tool_calls: vec![call("agent_result", r#"{"id": 2}"#)], ..Reply::default() },
            _ => Reply { content: "Started it.".into(), ..Reply::default() },
        })
    }
}

#[test]
fn the_model_asks_for_an_agent_and_the_harness_starts_it() {
    let tmp = tempfile::tempdir().unwrap();
    let shared =
        Shared::from_parts(&agents_config(tmp.path()), Arc::new(Starter { calls: Mutex::new(0) }), Arc::new(NoIndex));
    let mut agents = Agents::new(agents_config(tmp.path()), shared);
    let root = agents.start("chat", "run an agent to check README", None);
    let mut events = Vec::new();
    until(&mut agents, &mut events, |ag| {
        ag.list().len() == 2 && ag.list().iter().all(|a| !a.status.is_active() && a.status != AgentStatus::Queued)
    });
    let child = agents.list().into_iter().find(|a| a.id != root).expect("an agent was started");
    assert_eq!(child.parent, Some(root));
    assert!(child.name.contains("check the README"), "{}", child.name);
    let told: Vec<String> = agents
        .transcript(root)
        .iter()
        .filter_map(|e| match e {
            Event::ToolFinished { view, .. } => Some(format!("{view:?}")),
            _ => None,
        })
        .collect();
    assert!(told.iter().any(|t| t.contains("agent 2")), "{told:?}");
}

/// Holds a turn whose message says "slow" until the gate opens; answers
/// anything else at once. Records what each call was shown.
struct Slow {
    gate: Gated,
    seen: Mutex<Vec<String>>,
}

impl Model for Slow {
    fn name(&self) -> &'static str {
        "slow"
    }

    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        _: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        let text = serde_json::Value::Array(request.messages.to_vec()).to_string();
        self.seen.lock().unwrap().push(text);
        let last = request
            .messages
            .iter()
            .rev()
            .find(|m| {
                m["role"] == "user" && !m["content"].as_str().is_some_and(|s| s.starts_with("Current workflow step:"))
            })
            .map(|m| m["content"].to_string());
        if last.unwrap_or_default().contains("slow") {
            let mut open = self.gate.open.lock().unwrap();
            while !*open && !interrupt.is_raised() {
                open = self.gate.opened.wait_timeout(open, Duration::from_millis(20)).unwrap().0;
            }
            return Ok(Reply { content: "Slow work finished.".into(), ..Reply::default() });
        }
        Ok(Reply { content: "Quick answer.".into(), ..Reply::default() })
    }
}

fn finished(agents: &Agents, id: AgentId) -> usize {
    agents.transcript(id).iter().filter(|e| matches!(e, Event::RunFinished { .. })).count()
}

#[test]
fn an_agent_that_continues_a_conversation_shares_it_and_is_not_held_up_by_a_turn_in_the_background() {
    let tmp = tempfile::tempdir().unwrap();
    let model = Arc::new(Slow { gate: Gated::default(), seen: Mutex::new(Vec::new()) });
    let shared = Shared::from_parts(&agents_config(tmp.path()), model.clone(), Arc::new(NoIndex));
    let mut agents = Agents::new(agents_config(tmp.path()), shared);
    let mut events = Vec::new();
    let first = agents.add("main", None);
    agents.run(first, "chat", "remember the word heron");
    until(&mut agents, &mut events, |ag| finished(ag, first) == 1);
    agents.run(first, "chat", "a slow task");
    until(&mut agents, &mut events, |ag| model.seen.lock().unwrap().len() == 2 && status(ag, first).is_active());
    // The slow turn goes on in the background; a new main agent continues the conversation.
    let main = agents.add_continuing("main", first);
    agents.run(main, "chat", "what word did I ask you to remember?");
    until(&mut agents, &mut events, |ag| finished(ag, main) == 1);
    assert!(status(&agents, first).is_active(), "the background turn is still working");
    assert!(model.seen.lock().unwrap().last().unwrap().contains("heron"), "the new main sees the conversation");
    model.gate.open();
    until(&mut agents, &mut events, |ag| finished(ag, first) == 2);
    agents.run(main, "chat", "and now?");
    until(&mut agents, &mut events, |ag| finished(ag, main) == 2);
    let last = model.seen.lock().unwrap().last().unwrap().clone();
    assert!(
        last.contains("Slow work finished.") && last.contains("what word did I ask"),
        "both turns are in it: {last}"
    );
}
