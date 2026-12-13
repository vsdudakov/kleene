//! The general agent as the base and a workflow as its helper (ADR 0010): a workflow that stops for kleene's
//! own reason is carried on, once, by the general loop with the same gate; the person's, their rules' and
//! the world's stops are not; done is taken on evidence, not on the agent's word.

use kleene_flows::budget::Budget;
use kleene_flows::code_index::{CodeIndex, Hit};
use kleene_flows::config::{Config, Endpoint, Limits, Mode};
use kleene_flows::events::{Answer, Event, Status};
use kleene_flows::memory::MemoryDirs;
use kleene_flows::model::{Delta, Effort, Model, ModelError, Reply, Request, ToolCall};
use kleene_flows::{Interrupt, Io, Session, StopKind};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// What the model does in each part of a request: in the workflow, in the general agent, and as the judge.
#[derive(Clone)]
struct Plan {
    /// The workflow's calls: an edit it tries first (refused or not), then nothing useful.
    workflow_edit: Option<(&'static str, &'static str)>,
    /// The general agent's edit (`old`, `new`) before it answers, or none.
    agent_edit: Option<(&'static str, &'static str)>,
    /// The judge's reply.
    verdict: &'static str,
    /// Raise the interrupt when the general agent is first called.
    stop_in_agent: bool,
    /// Raise the interrupt in the helper workflow the agent runs.
    stop_in_helper: bool,
    /// The workflow the chooser picks, for a request routed by it (`auto`); the work is then the agent's.
    choose: Option<&'static str>,
    /// How the reading of a request goes wrong: `"fail"`, no choice made; `"stop"`, the person stops it.
    reading: Option<&'static str>,
}

struct Acting {
    plan: Plan,
    interrupt: Interrupt,
    calls: Mutex<Vec<&'static str>>,
}

impl Model for Acting {
    fn name(&self) -> &'static str {
        "scripted"
    }
    fn complete(&self, request: &Request<'_>, _: &Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        let text = serde_json::to_string(request.messages).unwrap();
        let acted = text.contains("\"role\":\"tool\"");
        let edit = |id: &str, (old, new): (&str, &str)| Reply {
            tool_calls: vec![ToolCall {
                id: id.into(),
                name: "edit".into(),
                arguments: json!({"path":"value.txt","old":old,"new":new}).to_string(),
            }],
            ..Reply::default()
        };
        let mut calls = self.calls.lock().unwrap();
        if request.tools.to_string().contains("choose_flow") && self.plan.reading.is_some() {
            calls.push("choose");
            if self.plan.reading == Some("stop") {
                self.interrupt.raise();
                return Ok(Reply { interrupted: true, ..Reply::default() });
            }
            return Ok(Reply { content: "I cannot tell.".into(), ..Reply::default() });
        }
        if text.contains("kleene read this request first") {
            calls.push("advised");
        }
        if let Some(flow) = self.plan.choose
            && request.tools.to_string().contains("choose_flow")
        {
            calls.push("choose");
            return Ok(Reply {
                tool_calls: vec![ToolCall {
                    id: "choose".into(),
                    name: "choose_flow".into(),
                    arguments: json!({"flow": flow, "project": "current", "intent": if flow == "picture" { "operation" } else { "change" }}).to_string(),
                }],
                ..Reply::default()
            });
        }
        if request.schema.is_some_and(|(name, _)| name == "verdict") {
            calls.push("judge");
            return Ok(Reply { content: self.plan.verdict.into(), ..Reply::default() });
        }
        // (A second request: whether the agent is told the first.)
        if text.contains("SECOND-REQUEST") {
            calls.push(if text.contains("value.txt must be 1") { "agent remembers" } else { "agent forgot" });
            return Ok(Reply { content: "Posted.".into(), ..Reply::default() });
        }
        // (The helper's run: the picture workflow's own step.)
        if text.contains("Current workflow step: picture/draw") {
            calls.push("helper");
            if self.plan.stop_in_helper {
                self.interrupt.raise();
                return Ok(Reply { content: "Stopped.".into(), interrupted: true, ..Reply::default() });
            }
            return Ok(Reply { content: "Drew a red square.".into(), ..Reply::default() });
        }
        if self.plan.choose == Some("picture") {
            calls.push("agent");
            return Ok(if acted {
                Reply { content: "The picture workflow drew a red square.".into(), ..Reply::default() }
            } else {
                Reply {
                    tool_calls: vec![ToolCall {
                        id: "w".into(),
                        name: "workflow".into(),
                        arguments: json!({"flow": "picture", "task": "PICTURE-TASK: a red square"}).to_string(),
                    }],
                    ..Reply::default()
                }
            });
        }
        if self.plan.choose.is_some()
            || self.plan.reading.is_some()
            || text.contains("workflow started on this request and stopped")
        {
            calls.push("agent");
            if self.plan.stop_in_agent {
                self.interrupt.raise();
                return Ok(Reply { content: "Stopped.".into(), interrupted: true, ..Reply::default() });
            }
            return Ok(match self.plan.agent_edit {
                Some(change) if !acted => edit("agent", change),
                _ => Reply { content: "Set value.txt to 1; the check passes.".into(), ..Reply::default() },
            });
        }
        calls.push("workflow");
        Ok(match self.plan.workflow_edit {
            Some(change) if !acted && calls.iter().filter(|c| **c == "workflow").nth(1).is_none() => {
                edit("workflow", change)
            }
            _ => Reply { content: "Nothing more.".into(), ..Reply::default() },
        })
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

#[derive(Default)]
struct Recorder {
    events: Vec<Event>,
    reply: Option<Answer>,
    mode: Mode,
}

impl Io for Recorder {
    fn emit(&mut self, event: Event) {
        self.events.push(event);
    }
    fn answer(&mut self, _: u64) -> Answer {
        self.reply.clone().unwrap_or(Answer::Yes)
    }
    fn mode(&mut self) -> Mode {
        self.mode
    }
}

fn config(root: &Path, check: &str) -> Config {
    let flows = root.join(".kleene/test-flows");
    fs::create_dir_all(&flows).unwrap();
    fs::write(
        flows.join("repair.toml"),
        include_str!("../flows/developer/fix.toml").replace("name = \"fix\"", "name = \"repair\""),
    )
    .unwrap();
    fs::write(flows.join("implement-stage.toml"), include_str!("../flows/developer/implement.toml")).unwrap();
    // (A helper the general agent may run with its `workflow` tool: one answer, no tool.)
    fs::write(
        flows.join("picture.toml"),
        r#"name = "picture"
description = "a picture"
system = "chat.md"
start = "draw"

[states.draw]
step = "model"
contract = { inputs = "The task.", action = "Draw it.", outputs = "What was drawn." }
tools = []

[[rules]]
from = "draw"
when = "model.answered"
to = "done"

[[rules]]
from = "draw"
to = "stuck"
"#,
    )
    .unwrap();
    Config {
        general_agent: true,
        without: Vec::new(),
        root: root.to_path_buf(),
        languages: std::sync::Arc::new(kleene_flows::languages::Registry::default()),
        endpoint: Endpoint { base_url: "http://127.0.0.1:9".into(), model: "scripted".into() },
        effort: Effort::Medium,
        budget: Budget::default(),
        limits: Limits::default(),
        memory: MemoryDirs::for_project(&root.join(".home"), root),
        flow_dirs: vec![flows],
        runs_dir: Some(root.join(".kleene/runs")),
        check: Some(check.into()),
        protect: Vec::new(),
        mode: Mode::Ask,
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
        scratch_dir: Some(root.join("..").join(format!("{}-samples", root.file_name().unwrap().to_string_lossy()))),
    }
}

struct Shared(Arc<Acting>);
impl Model for Shared {
    fn name(&self) -> &'static str {
        "scripted"
    }
    fn complete(&self, r: &Request<'_>, i: &Interrupt, on: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        self.0.complete(r, i, on)
    }
}

fn run(
    plan: Plan,
    mode: Mode,
    answer: Answer,
    limits: Limits,
) -> (kleene_flows::RunResult, Recorder, Vec<&'static str>, tempfile::TempDir) {
    run_as("fix", plan, mode, answer, limits)
}

fn run_as(
    flow: &str,
    plan: Plan,
    mode: Mode,
    answer: Answer,
    limits: Limits,
) -> (kleene_flows::RunResult, Recorder, Vec<&'static str>, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "0").unwrap();
    let interrupt = Interrupt::default();
    let model = Arc::new(Acting { plan, interrupt: interrupt.clone(), calls: Mutex::new(Vec::new()) });
    let mut cfg = config(tmp.path(), "grep -qx 1 value.txt || (echo 'FAIL value.txt'; exit 1)");
    cfg.limits = limits;
    let mut session = Session::with_parts(cfg, Box::new(Shared(Arc::clone(&model))), Arc::new(NoIndex), Vec::new());
    let mut io = Recorder { mode, reply: Some(answer), ..Recorder::default() };
    let result = session.run(flow, "value.txt must be 1", &mut io, &interrupt);
    let calls = model.calls.lock().unwrap().clone();
    (result, io, calls, tmp)
}

fn carried(io: &Recorder) -> usize {
    io.events
        .iter()
        .filter(|e| matches!(e, Event::Note { text, .. } if text.contains("carries the request on")))
        .count()
}

const DONE: &str = r#"{"done":true,"unfinished":[]}"#;

fn plan() -> Plan {
    Plan {
        workflow_edit: None,
        agent_edit: Some(("0", "1")),
        verdict: DONE,
        stop_in_agent: false,
        stop_in_helper: false,
        choose: None,
        reading: None,
    }
}

#[test]
fn a_workflow_that_stops_for_its_own_reason_is_carried_on_once_and_accepted_on_evidence() {
    let (result, io, calls, tmp) = run(plan(), Mode::Auto, Answer::Yes, Limits::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "1");
    assert_eq!(result.files_changed, ["value.txt"], "the change is counted from before the workflow");
    assert_eq!(result.flow, "fix");
    assert_eq!(carried(&io), 1);
    assert!(!calls.contains(&"judge"), "done on facts, not on a model's word");
    assert!(result.summary.contains("the general agent carried the request on"), "{}", result.summary);
    // (One end of the request, after the hand-off and acceptance: a headless run waits for it to exit.)
    let ends: Vec<_> = io
        .events
        .iter()
        .filter_map(|e| match e {
            Event::RunFinished { result } if result.flow == "fix" => Some(result),
            _ => None,
        })
        .collect();
    assert_eq!(ends.len(), 1, "{ends:?}");
    assert_eq!(ends[0].status, Status::Done);
}

#[test]
fn a_request_carried_on_is_one_result_with_both_stages_in_it() {
    // (What stage 4 must keep when `combine` goes: the change from before the workflow, the files as they were,
    // the checks, and the calls of both stages.)
    let (result, _, calls, _) = run(plan(), Mode::Auto, Answer::Yes, Limits::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let patch = result.patch.as_ref().expect("the change from before the workflow");
    assert_eq!(patch.changes.keys().collect::<Vec<_>>(), ["value.txt"]);
    assert_eq!(result.before.get("value.txt"), Some(&Some("0".to_string())), "{:?}", result.before);
    assert!(!result.checks.is_empty(), "the request's check is kept");
    assert!(calls.contains(&"workflow") && calls.contains(&"agent"), "{calls:?}");
    assert_eq!(usize::try_from(result.stats.model_calls).unwrap(), calls.len(), "{calls:?} {:?}", result.stats);
}

#[test]
fn the_persons_no_is_not_carried_on() {
    let plan = Plan { workflow_edit: Some(("0", "1")), ..plan() };
    let (result, io, calls, tmp) = run(plan, Mode::Ask, Answer::No { say: None }, Limits::default());
    assert_ne!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stop, Some(StopKind::Refused), "{result:?}");
    assert_eq!(carried(&io), 0);
    assert!(!calls.contains(&"agent"));
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "0");
}

#[test]
fn an_agent_that_says_done_having_done_nothing_is_held_to_the_checks() {
    // (The judge is told done: the check on the final files says otherwise, and that stands.)
    let plan = Plan { agent_edit: None, ..plan() };
    let (result, _, _, tmp) = run(plan, Mode::Auto, Answer::Yes, Limits::default());
    assert_ne!(result.status, Status::Done, "{result:?}");
    assert!(result.reason.as_deref().unwrap().contains("fails"), "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "0");
}

#[test]
fn a_stop_during_the_hand_off_is_the_persons_stop() {
    let plan = Plan { stop_in_agent: true, ..plan() };
    let (result, _, calls, _) = run(plan, Mode::Auto, Answer::Yes, Limits::default());
    assert_eq!(result.status, Status::Cancelled, "{result:?}");
    assert_eq!(result.stop, Some(StopKind::Cancelled));
    assert!(!calls.contains(&"judge"));
}

#[test]
fn a_spent_budget_is_a_stop_of_its_own_and_not_a_new_run() {
    let limits = Limits { model_calls: 6, ..Limits::default() };
    let (result, io, calls, _) = run(plan(), Mode::Auto, Answer::Yes, limits);
    assert_ne!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stop, Some(StopKind::Budget), "{result:?}");
    assert_eq!(carried(&io), 0);
    assert!(!calls.contains(&"agent"));
}

#[test]
fn an_agent_that_fails_too_ends_with_both_reasons_and_is_not_carried_again() {
    let plan = Plan { agent_edit: Some(("9", "1")), ..plan() };
    let (result, io, calls, _) = run(plan, Mode::Auto, Answer::Yes, Limits::default());
    assert_ne!(result.status, Status::Done, "{result:?}");
    assert_eq!(carried(&io), 1, "once");
    let reason = result.reason.as_deref().unwrap();
    assert!(reason.contains("then the general agent"), "{reason}");
    assert!(calls.iter().filter(|c| **c == "agent").count() >= 1);
}

#[test]
fn open_work_the_chooser_routes_is_done_by_the_general_agent_from_the_start() {
    // (As Claude Code and Codex do it: no workflow stands between the request and the agent.)
    let plan = Plan { choose: Some("implement"), ..plan() };
    let (result, io, calls, tmp) = run_as("auto", plan, Mode::Auto, Answer::Yes, Limits::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "1");
    assert_eq!(result.files_changed, ["value.txt"]);
    assert!(!calls.contains(&"workflow"), "{calls:?}");
    assert_eq!(calls.first(), Some(&"choose"));
    assert!(!calls.contains(&"judge"), "done on facts, not on a model's word: {calls:?}");
    assert_eq!(carried(&io), 0, "nothing stopped, nothing was carried on");
    let ends = io.events.iter().filter(|e| matches!(e, Event::RunFinished { .. })).count();
    assert_eq!(ends, 1);
}

#[test]
fn the_general_agent_goes_on_from_the_conversation() {
    // ("post it" after a review the agent made is that review's: the agent is told what came before.)
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "0").unwrap();
    let interrupt = Interrupt::default();
    let plan = Plan { choose: Some("implement"), ..plan() };
    let model = Arc::new(Acting { plan, interrupt: interrupt.clone(), calls: Mutex::new(Vec::new()) });
    let cfg = config(tmp.path(), "true");
    let mut session = Session::with_parts(cfg, Box::new(Shared(Arc::clone(&model))), Arc::new(NoIndex), Vec::new());
    let mut io = Recorder { mode: Mode::Auto, ..Recorder::default() };
    assert_eq!(session.run("auto", "value.txt must be 1", &mut io, &interrupt).status, Status::Done);
    session.run("auto", "SECOND-REQUEST: post it", &mut io, &interrupt);
    let calls = model.calls.lock().unwrap().clone();
    assert!(calls.contains(&"agent remembers"), "{calls:?}");
}

#[test]
fn open_work_the_agent_says_done_without_doing_is_not_done() {
    let plan = Plan { choose: Some("implement"), agent_edit: None, ..plan() };
    let (result, io, calls, tmp) = run_as("auto", plan, Mode::Auto, Answer::Yes, Limits::default());
    assert_eq!(
        result.status,
        Status::Stuck,
        "{result:?} {calls:?} {:?}",
        io.events.iter().filter(|e| matches!(e, Event::Note { .. })).collect::<Vec<_>>()
    );
    assert_eq!(result.stop, Some(StopKind::Internal));
    assert!(result.reason.as_deref().unwrap().contains("not accepted"), "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "0");
}

#[test]
fn a_workflow_the_person_names_still_leads() {
    // (`--flow implement` is the person's choice: the workflow runs, the agent only behind it.)
    let (_, _, calls, _) = run_as("implement", plan(), Mode::Auto, Answer::Yes, Limits::default());
    assert_eq!(calls.first(), Some(&"workflow"), "{calls:?}");
}

#[test]
fn a_workflow_is_a_tool_the_general_agent_runs_and_reads_back() {
    // (The chooser saw a picture; the agent does the work, handing the picture to the workflow made for it.)
    let plan = Plan { choose: Some("picture"), agent_edit: None, ..plan() };
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "0").unwrap();
    let interrupt = Interrupt::default();
    let model = Arc::new(Acting { plan, interrupt: interrupt.clone(), calls: Mutex::new(Vec::new()) });
    let cfg = config(tmp.path(), "true");
    let mut session = Session::with_parts(cfg, Box::new(Shared(Arc::clone(&model))), Arc::new(NoIndex), Vec::new());
    let mut io = Recorder { mode: Mode::Auto, ..Recorder::default() };
    let result = session.run("auto", "draw a red square", &mut io, &interrupt);
    let calls: Vec<_> = model.calls.lock().unwrap().iter().copied().filter(|c| *c != "advised").collect();
    assert_eq!(result.status, Status::Done, "{result:?} {calls:?}");
    let finished: Vec<_> = io.events.iter().filter(|e| matches!(e, Event::ToolFinished { .. })).collect();
    assert_eq!(
        calls[..4],
        ["choose", "agent", "helper", "agent"],
        "the agent, its helper, the agent again: {finished:?}"
    );
    assert_eq!(calls.iter().filter(|c| **c == "helper").count(), 1);
    let told = io
        .events
        .iter()
        .any(|e| matches!(e, Event::ToolFinished { title, ok: true, .. } if title.starts_with("Workflow")));
    assert!(told, "the workflow ran as the agent's tool");
    assert!(result.answer.contains("red square"), "{}", result.answer);
    let ends = io.events.iter().filter(|e| matches!(e, Event::RunFinished { .. })).count();
    assert_eq!(ends, 1, "the helper's run does not end the request");
}

/// A request the agent does with the picture workflow as its helper, with `plan` and `limits`.
fn with_a_helper(plan: Plan, limits: Limits) -> (kleene_flows::RunResult, Recorder, Vec<&'static str>) {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "0").unwrap();
    let interrupt = Interrupt::default();
    let model = Arc::new(Acting { plan, interrupt: interrupt.clone(), calls: Mutex::new(Vec::new()) });
    let mut cfg = config(tmp.path(), "true");
    cfg.limits = limits;
    let mut session = Session::with_parts(cfg, Box::new(Shared(Arc::clone(&model))), Arc::new(NoIndex), Vec::new());
    let mut io = Recorder { mode: Mode::Auto, ..Recorder::default() };
    let result = session.run("auto", "draw a red square", &mut io, &interrupt);
    let calls = model.calls.lock().unwrap().iter().copied().filter(|c| *c != "advised").collect();
    (result, io, calls)
}

#[test]
fn a_stop_inside_a_helper_is_the_persons_stop_of_the_request() {
    let plan = Plan { choose: Some("picture"), agent_edit: None, stop_in_helper: true, ..plan() };
    let (result, io, calls) = with_a_helper(plan, Limits::default());
    assert_eq!(result.status, Status::Cancelled, "{result:?} {calls:?}");
    assert_eq!(result.stop, Some(StopKind::Cancelled));
    assert_eq!(calls, ["choose", "agent", "helper"], "the agent is not asked again after the stop");
    let ends = io.events.iter().filter(|e| matches!(e, Event::RunFinished { .. })).count();
    assert_eq!(ends, 1);
}

#[test]
fn a_helper_spends_the_requests_one_budget() {
    // (Reading, the agent, its helper: what is left after them is the acceptance's reserve, not a new budget.)
    let plan = Plan { choose: Some("picture"), agent_edit: None, ..plan() };
    let limits = Limits { model_calls: 7, ..Limits::default() };
    let (result, _, calls) = with_a_helper(plan, limits);
    assert_eq!(calls, ["choose", "agent", "helper"], "{result:?}");
    assert_eq!(result.stop, Some(StopKind::Budget), "{result:?}");
    assert_eq!(result.stats.model_calls, 3, "the helper's call is the request's: {:?}", result.stats);
}

#[test]
fn the_reading_of_a_request_is_advice_the_general_agent_is_given() {
    let plan = Plan { choose: Some("implement"), ..plan() };
    let (result, _, calls, _) = run_as("auto", plan, Mode::Auto, Answer::Yes, Limits::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(calls[..3], ["choose", "advised", "agent"], "{calls:?}");
}

#[test]
fn a_request_read_as_no_workflows_work_is_done_by_the_general_agent_without_advice() {
    let plan = Plan { choose: Some("agent"), ..plan() };
    let (result, _, calls, tmp) = run_as("auto", plan, Mode::Auto, Answer::Yes, Limits::default());
    assert_eq!(result.status, Status::Done, "{result:?} {calls:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "1");
    assert!(calls.contains(&"agent") && !calls.contains(&"advised"), "{calls:?}");
}

#[test]
fn a_request_that_could_not_be_read_is_done_by_the_general_agent_without_advice() {
    let plan = Plan { reading: Some("fail"), ..plan() };
    let (result, io, calls, tmp) = run_as("auto", plan, Mode::Auto, Answer::Yes, Limits::default());
    assert_eq!(result.status, Status::Done, "{result:?} {calls:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "1");
    assert!(calls.contains(&"agent") && !calls.contains(&"advised"), "{calls:?}");
    assert_eq!(carried(&io), 0, "one path: nothing failed to be carried on");
    let ends = io.events.iter().filter(|e| matches!(e, Event::RunFinished { .. })).count();
    assert_eq!(ends, 1);
}

#[test]
fn a_stop_while_the_request_is_read_ends_it() {
    let plan = Plan { reading: Some("stop"), ..plan() };
    let (result, _, calls, tmp) = run_as("auto", plan, Mode::Auto, Answer::Yes, Limits::default());
    assert_eq!(result.status, Status::Cancelled, "{result:?}");
    assert_eq!(result.stop, Some(StopKind::Cancelled));
    assert_eq!(calls, ["choose"]);
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "0");
}

#[test]
fn a_budget_spent_on_reading_the_request_ends_it() {
    let plan = Plan { choose: Some("implement"), ..plan() };
    let limits = Limits { model_calls: 1, ..Limits::default() };
    let (result, _, calls, tmp) = run_as("auto", plan, Mode::Auto, Answer::Yes, limits);
    assert_eq!(result.stop, Some(StopKind::Budget), "{result:?}");
    assert_eq!(calls, ["choose"]);
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "0");
}
