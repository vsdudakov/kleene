//! Model-based routing for ordinary requests. Explicit flows bypass this step.

use super::{Session, Turn, ended, lock};
use crate::conversation::Conversation;
use crate::engine::Publish;
use crate::events::{Answer, Event, RunResult, Stats, Status, Tone};
use crate::model::{Effort, Model, Reply, Request};
use crate::{Interrupt, Io, Mode};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What a model is told about being talked to by voice, after the dictated message (the voice is a frontend: this
/// note is all that makes a request a dictated one; ADR 0012, stage 7).
pub const SPOKEN: &str = "The user talks to you by voice and does not see the screen: treat them as blind. Their message was dictated and written down by speech recognition, so expect words heard wrong, most of all English terms and file names (written in Cyrillic, or garbled): take what was meant, from the project; where it is truly unclear, ask a short question rather than guess. Do the work as you usually would. Begin your first reply with a block <say>...</say>: one short plain sentence of what you are about to do; nothing else you write while you work is said aloud, so a decision that is theirs mid-way is put to them with `ask`. End your final answer with a block <say>...</say>: what is said aloud to the user, in the language they spoke (Russian unless they spoke another). One to three short plain sentences: what came of it, and a question if a decision is theirs. In it no code, no paths (a file's name at most), no markdown, no lists, no symbols.";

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
    /// A request with no workflow named (ADR 0012, one path): a model reads it first, and its reading is advice
    /// to the general agent, which does the work. What the reading decides alone is only what is not work: talk
    /// in the room, another project, a review already given to be posted as it is. A reading that fails is no
    /// advice; a stop or a spent budget while it is read ends the request.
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
        self.request.spent = usize::try_from(stats.model_calls).unwrap_or(usize::MAX);
        let mut result = match selection {
            // (Do not reset an interrupt raised while the request was read: the person's stop ends it.)
            _ if interrupt.is_raised() => {
                let mut stopped = ended("auto", Status::Cancelled, "Workflow selection interrupted", &mut routed);
                stopped.stop = Some(crate::events::StopKind::Cancelled);
                stopped
            }
            _ if self.request.spent >= self.config.limits.model_calls => {
                let mut spent = ended(
                    "auto",
                    Status::Failed,
                    &format!("the request's model budget was spent reading it: {} calls", self.request.spent),
                    &mut routed,
                );
                spent.stop = Some(crate::events::StopKind::Budget);
                spent
            }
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
            // Heard, and no request: said so, and nothing is done or kept of it.
            Ok(choice) if choice.flow == "aside" => {
                ended("aside", Status::Done, "Not a request (talk in the room): ignored.", &mut routed)
            }
            Ok(choice)
                if let Some(super::request::KeptReview { asked, report }) = self.kept_review().filter(|_| {
                    // (A request to post, naming no pull request of its own: the review just given is posted as it
                    // was given, whichever workflow the reading thought would post it.)
                    choice.publish && crate::engine::harness::review::named_pull(task).is_none()
                }) =>
            {
                self.request.intent = Some(crate::config::TaskIntent::Read);
                self.request.publish = Publish::Kept(report);
                self.run("review", &asked, &mut routed, interrupt)
            }
            selection => {
                let flow = match selection {
                    Ok(choice) => {
                        let named =
                            flows.iter().find(|f| f.name == choice.flow).and_then(crate::flow::Entry::task_intent);
                        self.request.intent = Some(choice.intent.or(named).unwrap_or(crate::config::TaskIntent::Read));
                        self.request.publish = if choice.publish { Publish::Asked } else { Publish::No };
                        routed.emit(Event::Note { tone: Tone::Info, text: format!("Workflow: {}", choice.flow) });
                        choice.flow
                    }
                    // (No reading is no reason to leave the request: the general agent takes it as it was asked.)
                    Err(error) => {
                        routed.emit(Event::Note {
                            tone: Tone::Info,
                            text: format!("No workflow chosen ({error}): the general agent takes the request."),
                        });
                        super::plain::PLAIN.into()
                    }
                };
                self.request.led = true;
                self.run(&flow, task, &mut routed, interrupt)
            }
        };
        // (What reading the request and the messages typed during it cost: the same as its end said.)
        result.stats.add(&routed.overhead);
        if result.flow != "auto" && result.flow != "aside" {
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

    pub(super) fn remember_routed(&mut self, task: &str, result: &RunResult) {
        // A review of a pull request named by its link is kept with its report, for a later "post it".
        let review = (result.flow == "review"
            && !result.answer.trim().is_empty()
            && crate::engine::harness::review::named_pull(task).is_some())
        .then(|| super::request::KeptReview { asked: task.to_string(), report: result.answer.clone() });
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
            review,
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

/// The flows a request is chosen among: those that say when they are chosen.
pub(super) fn choosable(library: &crate::flow::Library) -> Vec<crate::flow::Entry> {
    library.catalog().into_iter().filter(|f| f.description.is_some()).collect()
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
    if let (Some(intent), Some(named)) = (choice.intent, flow.task_intent())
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
            result.stats.add(&self.overhead);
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
