//! Model-based routing for ordinary requests. Explicit flows bypass this step.

use super::{Session, Turn, ended, failed, lock};
use crate::conversation::Conversation;
use crate::events::{Answer, Event, RunResult, Stats, Status, Tone};
use crate::flow::{Harness, ModelRole, ModelStep, Rule, Step, Target, expr::Expr};
use crate::model::{Effort, Model, Reply, Request};
use crate::{Interrupt, Io, Mode};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What the one who chooses is told before the workflows there are.
const BEFORE: &str = "Classify the latest request in its original language into exactly one workflow.";
/// And after them.
const AFTER: &str = "Recent conversation resolves references but does not authorize repeating work. Questions about a previous result are chat; choose review again only when asked to perform a new review. A missing report is not permission to rerun. `remembered` is what the person asked to keep: where it says how a kind of request is to be read, read it so.\n\
Return exactly one choose_flow call, with the intent the workflow names; where it names none, the one the work is (change, operation or read). Do not execute the task.";

/// The instructions for choosing among `flows` (those that say when they are chosen), by their categories.
fn system(flows: &[crate::flow::Entry]) -> String {
    let mut text = String::from(BEFORE);
    let mut category = None;
    for flow in flows {
        if category != Some(&flow.category) && !flow.category.is_empty() {
            text.push_str(&format!("\n[{}]", flow.category));
        }
        category = Some(&flow.category);
        let intent = flow.intent.as_deref().map(|i| format!(" (intent={i})")).unwrap_or_default();
        text.push_str(&format!("\n{}{intent}: {}", flow.name, flow.description.as_deref().unwrap_or_default()));
    }
    let has = |name: &str| flows.iter().any(|f| f.name == name);
    text.push('\n');
    text.push_str(match (has("chat"), has("plain")) {
        (true, true) => "If it is talk or a question about what was said, choose chat; if it is work and no workflow is for it, choose plain.\n",
        (true, false) => "If unclear, choose chat.\n",
        (false, true) => "If no workflow is for it, choose plain.\n",
        (false, false) => "If unclear, choose the nearest.\n",
    });
    text.push_str(AFTER);
    text
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    flow: String,
    project: String,
    #[serde(default)]
    intent: Option<crate::config::TaskIntent>,
}

impl Session {
    pub(super) fn run_auto(&mut self, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        interrupt.reset();
        let projects = projects(&self.config.root);
        let recent = self.recent_conversation();
        // What the person said to remember also says how to read a request.
        let remembered = self.shared.memory.lock().map(|m| m.remembered()).unwrap_or_default();
        let mut stats = Stats::default();
        io.emit(Event::ToolStarted { title: "Choose workflow".into() });
        let flows = choosable(&self.library);
        let selection = choose(
            &flows,
            self.shared.model().as_ref(),
            task,
            &self.config.root,
            &projects,
            &recent,
            &remembered,
            io,
            interrupt,
            &mut stats,
        );
        io.emit(Event::ToolFinished {
            title: "Choose workflow".into(),
            ok: selection.is_ok(),
            view: crate::tools::ToolView::Summary(match &selection {
                Ok(choice) => format!("{} · project {}", choice.flow, choice.project),
                Err(error) => error.clone(),
            }),
        });
        let mut routed = RoutedIo { inner: io, overhead: stats };
        let mut result = match selection {
            Err(error) => ended(
                "auto",
                if interrupt.is_raised() { Status::Cancelled } else { Status::Failed },
                &error,
                &mut routed,
            ),
            Ok(choice) if choice.project != "current" => {
                let target = &projects[&choice.project];
                ended(
                    "auto",
                    Status::Stuck,
                    &format!(
                        "The requested project is {}, but this session is in {}. Restart Kleene with --root {} to work there.",
                        target.display(),
                        self.config.root.display(),
                        target.display()
                    ),
                    &mut routed,
                )
            }
            Ok(choice) => {
                let named = flows.iter().find(|f| f.name == choice.flow).and_then(intent_of);
                self.routed_intent = Some(choice.intent.or(named).unwrap_or(crate::config::TaskIntent::Read));
                routed.emit(Event::Note { tone: Tone::Info, text: format!("Workflow: {}", choice.flow) });
                // Do not reset an interrupt raised while the classifier was finishing.
                if interrupt.is_raised() {
                    ended("auto", Status::Cancelled, "Workflow selection interrupted", &mut routed)
                } else if choice.flow == "plain" && !self.has_own_agent() {
                    // (A model that is no agent has no way of its own: the nearest workflow, as before.)
                    self.run("implement", task, &mut routed, interrupt)
                } else if choice.flow == "chat" {
                    self.run_reply(task, &mut routed, interrupt)
                } else if choice.flow == "explore" {
                    self.run_exploration(task, &mut routed, interrupt)
                } else {
                    self.run(&choice.flow, task, &mut routed, interrupt)
                }
            }
        };
        self.routed_intent = None;
        add_stats(&mut result.stats, &stats);
        if result.flow == "chat" {
            // The chat run already persisted its own usage; add only the classifier.
            let mut overhead = result.clone();
            overhead.stats = stats;
            self.keep(task, &overhead);
        } else if result.flow != "auto" {
            self.remember_routed(task, &result);
        }
        result
    }

    /// Reference context shared by routing and the selected workflow. Never
    /// carry tool calls, private drafts, or file visibility into a fresh run.
    pub(super) fn recent_conversation(&self) -> Vec<serde_json::Value> {
        lock(&self.history)
            .chat
            .as_ref()
            .into_iter()
            .flat_map(|c| c.messages().iter().rev())
            .filter(|m| matches!(m["role"].as_str(), Some("user" | "assistant")))
            .filter(|m| m["tool_calls"].as_array().is_none_or(Vec::is_empty))
            .filter(|m| m["content"].as_str().is_some_and(|s| !s.trim().is_empty()))
            .take(8)
            .map(|m| json!({"role": m["role"], "content": excerpt(m["content"].as_str().unwrap_or_default(), 1500)}))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }

    /// A conversational reply cannot restart repository work, even if the
    /// model tries to carry on the preceding task. Explicit chat stays capable
    /// of using tools; the classifier's chat choice is answer-only.
    fn run_reply(&mut self, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        let mut flow = match self.library.flow("chat", &self.tools.names()) {
            Ok(flow) => flow,
            Err(e) => return failed("chat", &e.to_string(), io),
        };
        flow.pipeline = None;
        flow.start = "message".into();
        flow.states = BTreeMap::from([(
            "reply".into(),
            Step::Model(ModelStep {
                contract: Some(crate::flow::StageContract {
                    inputs: "The latest question and recorded conversation results.".into(),
                    action: "Answer from the conversation; do not restart completed or unfinished workflows.".into(),
                    outputs: "A concise answer in the user's language, with limitations if the record is incomplete."
                        .into(),
                }),
                role: ModelRole::Act,
                tools: Vec::new(),
                prompt: Some("reply.md".into()),
                effort: Some(Effort::None),
                max_tokens: Some(4096),
                samples: 1,
                budget: None,
                read_only: true,
                diagnostics: false,
                output: None,
            }),
        )]);
        flow.states.insert("message".into(), Step::Harness(Harness::Message));
        flow.rules = vec![
            Rule {
                from: "message".into(),
                when: Expr::Fact("true".into()),
                to: Target::State("reply".into()),
                effort: None,
                note: None,
                require_tool: false,
            },
            Rule {
                from: "reply".into(),
                when: Expr::Fact("model.answered".into()),
                to: Target::Done,
                effort: None,
                note: None,
                require_tool: false,
            },
        ];
        self.run_flow(&flow, task, None, io, interrupt, None)
    }

    /// A question the repository answers runs as one conversation turn: the
    /// model looks with every reading tool until it answers, with no plan to
    /// file evidence under. It changes no file: a question asks for none.
    fn run_exploration(&mut self, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        let mut flow = match self.library.flow("chat", &self.tools.names()) {
            Ok(flow) => flow,
            Err(e) => return failed("chat", &e.to_string(), io),
        };
        if let Some(Step::Model(work)) = flow.states.get_mut("work") {
            // Nor does it hand the question to other agents: a small model
            // asked to find strings started twenty-nine file reviews.
            work.tools.retain(|tool| !matches!(tool.as_str(), "edit" | "write" | "start_agent" | "agent_result"));
        }
        self.run_flow(&flow, task, None, io, interrupt, None)
    }

    pub(super) fn remember_routed(&mut self, task: &str, result: &RunResult) {
        let Some(system) = self.chat_system() else { return };
        let mut h = lock(&self.history);
        let chat = h.chat.get_or_insert_with(|| Conversation::new(&system));
        let start = chat.messages().len();
        chat.push_user(task);
        let record = json!({
            "flow": result.flow, "status": result.status,
            "report_present": !result.answer.trim().is_empty(), "reason": result.reason,
        });
        let mut content = format!("Recorded workflow result: {record}\n\n{}", result.report());
        if !result.summary.is_empty() && !result.answer.is_empty() {
            content.push_str(&format!("\n\nReport:\n{}", result.answer));
        }
        chat.push_reply(&Reply { content, ..Reply::default() });
        h.turns.push(Turn {
            title: crate::sessions::title_of(task),
            conversation: start,
            before: result.before.clone(),
        });
        drop(h);
        self.keep(task, result);
    }
}

fn projects(root: &Path) -> BTreeMap<String, PathBuf> {
    let mut projects = BTreeMap::from([("current".into(), root.to_path_buf())]);
    if let Some(entries) = root.parent().and_then(|p| std::fs::read_dir(p).ok()) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path != root && name != "current" && !name.starts_with('.') && path.join(".git").exists() {
                projects.insert(name, path);
            }
        }
    }
    projects
}

fn excerpt(text: &str, limit: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        return text.into();
    }
    format!(
        "{}\n[excerpt omitted]\n{}",
        chars[..limit / 2].iter().collect::<String>(),
        chars[chars.len() - limit / 2..].iter().collect::<String>()
    )
}

#[allow(clippy::too_many_arguments)]
/// The flows a request is chosen among: those that say when they are chosen.
pub(super) fn choosable(library: &crate::flow::Library) -> Vec<crate::flow::Entry> {
    library.catalog().into_iter().filter(|f| f.description.is_some()).collect()
}

/// The intent a flow's file names, where it names one.
fn intent_of(flow: &crate::flow::Entry) -> Option<crate::config::TaskIntent> {
    flow.intent.as_deref().and_then(|i| serde_json::from_value(json!(i)).ok())
}

#[allow(clippy::too_many_arguments)]
fn choose(
    flows: &[crate::flow::Entry],
    model: &dyn Model,
    task: &str,
    root: &Path,
    projects: &BTreeMap<String, PathBuf>,
    recent: &[serde_json::Value],
    remembered: &str,
    io: &mut dyn Io,
    interrupt: &Interrupt,
    stats: &mut Stats,
) -> Result<Choice, String> {
    // Names are candidate scope evidence, never language-dependent flow rules.
    // An unrelated neighboring checkout must not become an eligible target.
    let projects: BTreeMap<_, _> = projects
        .iter()
        .filter(|(name, _)| name.as_str() == "current" || mentioned_project(task, name))
        .map(|(name, path)| (name.clone(), path.clone()))
        .collect();
    let tools = json!([{"type": "function", "function": {
        "name": "choose_flow", "description": "Select one existing workflow and the requested project.",
        "parameters": {"type": "object", "additionalProperties": false, "required": ["flow", "project", "intent"],
            "properties": {
                "flow": {"type": "string", "enum": flows.iter().map(|f| f.name.as_str()).collect::<Vec<_>>()},
                "intent": {"type": "string", "enum": ["change", "operation", "read"]},
                "project": {"type": "string", "enum": projects.keys().collect::<Vec<_>>()}
            }}
    }}]);
    let mut messages = vec![
        json!({"role": "system", "content": system(flows)}),
        json!({"role": "user", "content": json!({
        "current_project": root.display().to_string(), "projects": projects,
        "recent_conversation": recent, "remembered": excerpt(remembered, 3000), "request": excerpt(task, 8000),
    }).to_string()}),
    ];
    let deadline = interrupt.with_timeout(Duration::from_secs(30));
    for attempt in 0..2 {
        if deadline.is_raised() {
            return Err("Workflow selection interrupted or timed out".into());
        }
        io.emit(Event::ModelStarted { effort: Effort::None });
        let started = Instant::now();
        let mut first = None;
        stats.model_calls += 1;
        let response = model.complete(
            &Request {
                messages: &messages,
                tools: &tools,
                effort: Effort::None,
                max_tokens: 256,
                require_tool: true,
                schema: None,
            },
            &deadline,
            &mut |_| {
                first.get_or_insert_with(Instant::now);
            },
        );
        let elapsed = started.elapsed().as_millis() as u64;
        stats.elapsed_ms += elapsed;
        let reply = response.map_err(|e| e.to_string())?;
        let sent = reply
            .usage
            .map_or_else(|| crate::budget::estimate_tokens(&json!([messages, tools]).to_string()) as u64, |u| u.prompt);
        let received = reply.usage.map_or(0, |u| u.completion);
        stats.tokens_sent += sent;
        stats.tokens_received += received;
        io.emit(Event::ModelUsage {
            ttft_ms: first.map_or(elapsed, |at| at.duration_since(started).as_millis() as u64),
            ms: elapsed,
            prompt: sent,
            completion: received,
            cached: reply.usage.and_then(|u| u.cached),
        });
        if reply.interrupted || deadline.is_raised() {
            return Err("Workflow selection interrupted or timed out".into());
        }
        match parse_choice(flows, &reply, &projects) {
            Ok(choice) => return Ok(choice),
            Err(error) if attempt == 0 => messages.push(json!({"role": "user", "content": format!(
                "Invalid selection: {error}. Return exactly one choose_flow call using the allowed enum values. Do not execute the task."
            )})),
            Err(error) => return Err(format!("Workflow classifier failed: {error}")),
        }
    }
    unreachable!("bounded routing returns")
}

fn mentioned_project(task: &str, name: &str) -> bool {
    let task = task.to_lowercase();
    let name = name.to_lowercase();
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    task.match_indices(&name).any(|(at, _)| {
        task[..at].chars().next_back().is_none_or(|c| !part(c))
            && task[at + name.len()..].chars().next().is_none_or(|c| !part(c))
    })
}

fn parse_choice(
    flows: &[crate::flow::Entry],
    reply: &Reply,
    projects: &BTreeMap<String, PathBuf>,
) -> Result<Choice, String> {
    let [call] = reply.tool_calls.as_slice() else {
        return Err("Expected exactly one choose_flow call".into());
    };
    if call.name != "choose_flow" {
        return Err("Unexpected tool; only choose_flow is allowed".into());
    }
    let choice: Choice = serde_json::from_str(&call.arguments).map_err(|e| format!("Invalid selection schema: {e}"))?;
    let Some(flow) = flows.iter().find(|f| f.name == choice.flow) else {
        return Err("Unknown workflow".into());
    };
    // (A flow that names no intent takes work of any kind.)
    if let (Some(intent), Some(named)) = (choice.intent, intent_of(flow))
        && intent != named
    {
        return Err("Intent is inconsistent with the selected workflow".into());
    }
    if !projects.contains_key(&choice.project) {
        return Err("Unknown project".into());
    }
    Ok(choice)
}

fn add_stats(stats: &mut Stats, extra: &Stats) {
    stats.elapsed_ms += extra.elapsed_ms;
    stats.model_calls += extra.model_calls;
    stats.tokens_sent += extra.tokens_sent;
    stats.tokens_received += extra.tokens_received;
}

struct RoutedIo<'a> {
    inner: &'a mut dyn Io,
    overhead: Stats,
}

impl Io for RoutedIo<'_> {
    fn emit(&mut self, mut event: Event) {
        if let Event::RunFinished { result } = &mut event {
            add_stats(&mut result.stats, &self.overhead);
        }
        self.inner.emit(event);
    }
    fn answer(&mut self, id: u64) -> Answer {
        self.inner.answer(id)
    }
    fn mode(&mut self) -> Mode {
        self.inner.mode()
    }
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
