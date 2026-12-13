//! Model-based routing for ordinary requests. Explicit flows bypass this step.

use super::{Session, Turn, ended, failed, lock};
use crate::conversation::Conversation;
use crate::engine::Publish;
use crate::events::{Answer, Event, RunResult, Stats, Status, Tone};
use crate::flow::Step;
use crate::model::{Effort, Model, Reply, Request};
use crate::{Interrupt, Io, Mode};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Words every dictated message carries (the voice's note to the model): such a message goes to the chooser.
pub const DICTATED: &str = "written down by speech recognition";

/// What the one who chooses is told before the workflows there are.
const BEFORE: &str = "Classify the latest request in its original language into exactly one workflow.";
/// And after them.
const AFTER: &str = "Recent conversation resolves references but does not authorize repeating work. Questions about a previous result are chat; choose review again only when asked to perform a new review. A missing report is not permission to rerun. `remembered` is what the person asked to keep: where it says how a kind of request is to be read, read it so.\n\
`publish` is true only when the request also asks for the workflow's result to be posted where others read it (a comment on the pull request it names); a request for the result alone is false, and so is one that only mentions comments. A request to post a result already given (\"post it\", \"post the comment\") is publish true, with the workflow that gave it. A change asked to be opened as a pull request (\"in one PR\", \"create a PR\", \"open a pull request\") is publish true too. The intent stays the workflow's own.\n\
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

/// (Read leniently: an agent model answers its own way, `"workflow"` for `"flow"` or a field of its own
/// beside them, and a choice it made is not thrown away for the wording.)
#[derive(Debug, Deserialize)]
struct Choice {
    #[serde(alias = "workflow")]
    flow: String,
    #[serde(default = "current_project")]
    project: String,
    #[serde(default)]
    intent: Option<crate::config::TaskIntent>,
    /// The request also asks for the result to be posted (a review's report as a comment on its pull request).
    #[serde(default)]
    publish: bool,
}

fn current_project() -> String {
    "current".into()
}

impl Session {
    pub(super) fn run_auto(&mut self, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        interrupt.reset();
        let projects = projects(&self.config.root);
        let recent = self.recent_conversation();
        // What the person said to remember also says how to read a request.
        let remembered = self.shared.memory.lock().map(|m| m.remembered()).unwrap_or_default();
        let mut stats = Stats::default();
        let base = crate::artifacts::snapshot::Snapshot::capture(&self.config.root).ok();
        if let Some(base) = base.as_ref().filter(|_| self.goes_straight_to_the_agent(task, &projects)) {
            let base = base.clone();
            let mut result = self.run_led(super::plain::PLAIN, task, &base, io, interrupt);
            self.remember_routed(task, &result);
            result.flow = super::plain::PLAIN.into();
            return result;
        }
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
        let mut routed = RoutedIo {
            inner: io,
            overhead: stats,
            hearing: Some(Hearing {
                flows: flows.clone(),
                model: self.shared.model(),
                root: self.config.root.clone(),
                task: task.to_string(),
                interrupt: interrupt.clone(),
            }),
        };
        // (The request's budget is one: what choosing spent is not given again to the work.)
        self.spent = usize::try_from(stats.model_calls).unwrap_or(usize::MAX);
        let mut result = match selection {
            // (No workflow chosen is no reason to leave the request: the general agent does it, ADR 0010.)
            Err(error) if !interrupt.is_raised() && base.is_some() => {
                self.permissions.refused = None;
                let mut held = super::pull::HoldEnd::new(&mut routed);
                let first = ended("auto", Status::Failed, &format!("no workflow was chosen: {error}"), &mut held);
                let result =
                    self.carry_on(task, base.as_ref().unwrap_or_else(|| unreachable!()), first, &mut held, interrupt);
                routed.emit(Event::RunFinished { result: result.clone() });
                result
            }
            Err(error) => ended(
                "auto",
                if interrupt.is_raised() { Status::Cancelled } else { Status::Failed },
                &error,
                &mut routed,
            ),
            Ok(choice) if choice.project != "current" => {
                let target = &projects[&choice.project];
                let mut other = ended(
                    "auto",
                    Status::Stuck,
                    &format!(
                        "The requested project is {}, but this session is in {}. Restart Kleene with --root {} to work there.",
                        target.display(),
                        self.config.root.display(),
                        target.display()
                    ),
                    &mut routed,
                );
                // (Another project is the world's answer, not kleene's failure: nothing is carried on.)
                other.stop = Some(crate::events::StopKind::External);
                other
            }
            Ok(choice) => {
                let named = flows.iter().find(|f| f.name == choice.flow).and_then(intent_of);
                self.routed_intent = Some(choice.intent.or(named).unwrap_or(crate::config::TaskIntent::Read));
                self.routed_publish = if choice.publish { Publish::Asked } else { Publish::No };
                routed.emit(Event::Note { tone: Tone::Info, text: format!("Workflow: {}", choice.flow) });
                // Do not reset an interrupt raised while the classifier was finishing.
                if interrupt.is_raised() {
                    ended("auto", Status::Cancelled, "Workflow selection interrupted", &mut routed)
                } else if choice.flow == "aside" {
                    // Heard, and no request: said so, and nothing is done or kept of it.
                    ended("aside", Status::Done, "Not a request (talk in the room): ignored.", &mut routed)
                } else if let Some((asked, report)) = self.kept_review.clone().filter(|_| {
                    // (A request to post, naming no pull request of its own: the review just given is posted,
                    // whichever workflow the chooser thought would post it.)
                    choice.publish && crate::engine::harness::review::named_pull(task).is_none()
                }) {
                    self.routed_publish = Publish::Kept(report);
                    self.run("review", &asked, &mut routed, interrupt)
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
        self.routed_publish = Publish::No;
        self.spent = 0;
        add_stats(&mut result.stats, &stats);
        if result.flow == "chat" {
            // The chat run already persisted its own usage; add only the classifier.
            let mut overhead = result.clone();
            overhead.stats = stats;
            self.keep(task, &overhead);
        } else if result.flow != "auto" && result.flow != "aside" {
            self.remember_routed(task, &result);
        }
        result
    }

    /// A request with nothing for the chooser to decide: the general agent takes it as it is (see
    /// `Config::choose_by_model`).
    fn goes_straight_to_the_agent(&self, task: &str, projects: &BTreeMap<String, PathBuf>) -> bool {
        let lower = task.to_lowercase();
        let names_another = projects.keys().filter(|name| name.as_str() != "current").any(|name| {
            let name = name.to_lowercase();
            lower.match_indices(&name).any(|(at, _)| {
                let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
                !word(lower[..at].chars().next_back()) && !word(lower[at + name.len()..].chars().next())
            })
        });
        !self.config.choose_by_model
            && self.config.general_agent
            && self.kept_review.is_none()
            && !names_another
            // (A dictated message may be talk in the room: the chooser hears it as an aside.)
            && !task.contains(DICTATED)
            && self.library.flow_names().iter().any(|n| n == "chat")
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
        // The turn is the `reply` workflow's (a file of the person's); with none there, `chat` itself, whole.
        let Ok(mut flow) = self.library.flow("reply", &self.tools.names()) else {
            return self.run("chat", task, io, interrupt);
        };
        // (It is the conversation's turn: kept and continued as chat's are.)
        flow.name = "chat".into();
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
            work.tools.retain(|tool| {
                !matches!(tool.as_str(), "edit" | "write" | "start_agent" | "agent_result" | "workflow")
            });
        }
        self.run_flow(&flow, task, None, io, interrupt, None)
    }

    pub(super) fn remember_routed(&mut self, task: &str, result: &RunResult) {
        // A review of a pull request named by its link is kept with its report, for a later "post it".
        if result.flow == "review"
            && !result.answer.trim().is_empty()
            && crate::engine::harness::review::named_pull(task).is_some()
        {
            self.kept_review = Some((task.to_string(), result.answer.clone()));
        }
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

pub(super) fn excerpt(text: &str, limit: usize) -> String {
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
                "publish": {"type": "boolean", "description": "The request also asks to post the result where others read it, or to open the change as a pull request."},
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
    let mut choice: Choice =
        serde_json::from_str(&call.arguments).map_err(|e| format!("Invalid selection schema: {e}"))?;
    let Some(flow) = flows.iter().find(|f| f.name == choice.flow) else {
        return Err("Unknown workflow".into());
    };
    // (A flow that names no intent takes work of any kind. One that does decides it: an intent that
    // disagrees with the workflow chosen is the chooser's slip, and the workflow is what it chose.)
    if let (Some(intent), Some(named)) = (choice.intent, intent_of(flow))
        && intent != named
    {
        choice.intent = Some(named);
    }
    // (A project it made up, from a word misheard or a name in the request: the one it is in. A request
    // is not failed for the chooser's guess at where.)
    if !projects.contains_key(&choice.project) {
        choice.project = "current".into();
    }
    Ok(choice)
}

pub(super) fn add_stats(stats: &mut Stats, extra: &Stats) {
    stats.elapsed_ms += extra.elapsed_ms;
    stats.model_calls += extra.model_calls;
    stats.tokens_sent += extra.tokens_sent;
    stats.tokens_received += extra.tokens_received;
}

struct RoutedIo<'a> {
    inner: &'a mut dyn Io,
    overhead: Stats,
    hearing: Option<Hearing>,
}

/// What reads a message typed while a routed run works: the chooser, asked whether it also asks for the
/// result to be posted ("and post a comment to the PR"). Nothing else of the choice is taken: the run in
/// progress is not replaced.
struct Hearing {
    flows: Vec<crate::flow::Entry>,
    model: std::sync::Arc<dyn Model>,
    root: PathBuf,
    task: String,
    interrupt: Interrupt,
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
    fn added(&mut self) -> Vec<crate::engine::Added> {
        let mut added = self.inner.added();
        let Some(hearing) = &self.hearing else { return added };
        let projects = BTreeMap::from([("current".to_string(), hearing.root.clone())]);
        let recent = [json!({"role": "user", "content": excerpt(&hearing.task, 1500)})];
        for message in &mut added {
            let choice = choose(
                &hearing.flows,
                hearing.model.as_ref(),
                &message.text,
                &hearing.root,
                &projects,
                &recent,
                "",
                &mut *self.inner,
                &hearing.interrupt,
                &mut self.overhead,
            );
            message.publish = choice.is_ok_and(|c| c.publish);
        }
        added
    }
    fn unheard(&mut self, texts: Vec<String>) {
        self.inner.unheard(texts);
    }
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
