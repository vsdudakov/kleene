//! A session: one project, one model, the tools, the code index and memory,
//! and the chat conversation that continues from message to message.
//! [`spawn`] puts it on a thread driven by commands and answering with events.

mod carry;
mod channel;
pub(crate) mod intake;
mod isolated;
mod plain;
pub mod prompt;
mod pull;
mod request;
mod routing;
mod stages;
mod task;
mod worktree;

pub use channel::{Handle, spawn};
pub use routing::DICTATED;

use crate::code_index::{AstIndex, CodeIndex};
use crate::config::{Config, Mode};
use crate::conversation::Conversation;
use crate::engine::{Engine, Io, Permissions, WriteAccess};
use crate::events::{Command, Event, RunResult, Stats, Status, Tone};
use crate::flow::Library;
use crate::interrupt::Interrupt;
use crate::leases::{Lease, Leases, Scope};
use crate::memory::MemoryStore;
use crate::model::Model;
use crate::sessions::{self, SessionInfo};
use crate::split::Unit;
use crate::tools::builtin::Builtin;
use crate::tools::{ToolProvider, ToolRegistry};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// The flow a plain message runs; its conversation lasts the session.
pub const CHAT: &str = "chat";
/// What a Git action is told: one that moves what others share is finished on the remote too.
const GIT_ON_THE_REMOTE: &str = "\n\n(A Git action that moves what others share — a cherry-pick to release branches, a moved tag, main merged into a pull request's branch — is finished on the remote too, when the repository has one: push what you changed, a moved tag with --force. Find the branches and tags by what the request calls them. Run the push yourself: kleene asks the person first when their rules want it, so do not stop to ask. A commit alone is not such an action: \"commit it\" is never pushed.)";
/// Ordinary requests first ask the model to choose a supported workflow.
pub const AUTO: &str = "auto";

/// What the sessions of one project share: the model client, the code index
/// (one updater, readers at once), memory (writes one at a time), the repo
/// map (read once) and the write leases.
#[derive(Clone)]
pub struct Shared {
    model: Arc<RwLock<Arc<dyn Model>>>,
    adapters: Arc<RwLock<crate::subprocess::adapters::Adapters>>,
    index: Arc<dyn CodeIndex>,
    memory: Arc<Mutex<MemoryStore>>,
    repo_map: Arc<OnceLock<String>>,
    instructions: Arc<OnceLock<String>>,
    leases: Arc<Leases>,
    next_holder: Arc<AtomicU64>,
}

impl Shared {
    /// The configured endpoint, with `ast-index` brought up to date in the background.
    pub fn new(config: &Config) -> Shared {
        let profile = crate::model::profile::Profile::load(&config.settings_files, &config.endpoint.model);
        let model = crate::model::open(&config.endpoint.base_url, &config.endpoint.model, profile);
        Shared::from_parts(config, model, Arc::new(AstIndex::prepare(&config.root)))
    }

    /// A model and an index of the caller's.
    pub fn from_parts(config: &Config, model: Arc<dyn Model>, index: Arc<dyn CodeIndex>) -> Shared {
        Shared {
            model: Arc::new(RwLock::new(model)),
            adapters: Arc::new(RwLock::new(crate::subprocess::adapters::Adapters::default())),
            index,
            memory: Arc::new(Mutex::new(MemoryStore::open(&config.memory))),
            repo_map: Arc::new(OnceLock::new()),
            instructions: Arc::new(OnceLock::new()),
            leases: Arc::new(Leases::default()),
            next_holder: Arc::new(AtomicU64::new(1)),
        }
    }

    fn model(&self) -> Arc<dyn Model> {
        self.model.read().map_or_else(|e| Arc::clone(&e.into_inner()), |m| Arc::clone(&m))
    }
}

pub struct Session {
    /// The model that reviews a finished change, when another than the one that made it.
    reviewer: Option<Arc<dyn Model>>,
    /// The models the settings name for single workflows (`flows`), opened once each.
    flow_models: BTreeMap<String, Arc<dyn Model>>,
    config: Config,
    /// The state of the request in progress, made new when it begins and dropped when it ends
    /// (`request.rs`); the default between requests.
    request: request::Request,
    /// A request is in progress: a `run` within it is part of it, not a request of its own.
    requesting: bool,
    shared: Shared,
    /// This session's name in the write leases.
    holder: u64,
    tools: ToolRegistry,
    library: Library,
    permissions: Permissions,
    /// The chat conversation, shared with the session that takes over the
    /// main conversation when a run of this one goes to the background.
    history: SharedHistory,
    /// What went wrong while starting (an MCP server that did not start) or
    /// while writing the conversation down, told at the next command.
    startup: Vec<String>,
}

/// The chat conversation and what goes with it. Sessions that continue one
/// conversation share it; a turn works on its own copy and adds its messages
/// at its end, so a turn in the background never holds up the conversation.
#[derive(Default)]
pub struct History {
    chat: Option<Conversation>,
    /// What the person ran (`!cmd`) since the last chat message, for the next one.
    told: Vec<String>,
    /// The kept chat conversation's description, once it has a first message.
    kept: Option<SessionInfo>,
    /// One per chat turn, to go back to.
    turns: Vec<Turn>,
    /// Counts the conversations this history has held: another one since a
    /// turn began (a clear, a resume) means the turn's messages are not its.
    generation: u64,
}

pub type SharedHistory = Arc<Mutex<History>>;

fn lock(history: &SharedHistory) -> std::sync::MutexGuard<'_, History> {
    history.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Where a chat turn started: the conversation's length, and the files the
/// turn changed as they were before it.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Turn {
    title: String,
    conversation: usize,
    before: std::collections::BTreeMap<String, Option<String>>,
    /// The review of a pull request this turn gave, kept for a later "post it" (`request::KeptReview`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review: Option<request::KeptReview>,
}

impl Session {
    /// A session on the configured endpoint, with `ast-index` brought up to
    /// date in the background and the built-in tools plus `extra` providers.
    pub fn new(config: Config, extra: Vec<Box<dyn ToolProvider>>) -> Session {
        let shared = Shared::new(&config);
        Session::with_shared(config, &shared, extra)
    }

    /// A session on a model and an index of the caller's.
    pub fn with_parts(
        config: Config,
        model: Box<dyn Model>,
        index: Arc<dyn CodeIndex>,
        extra: Vec<Box<dyn ToolProvider>>,
    ) -> Session {
        let shared = Shared::from_parts(&config, Arc::from(model), index);
        Session::with_shared(config, &shared, extra)
    }

    /// A session that shares its model, index, memory and leases with others.
    pub fn with_shared(mut config: Config, shared: &Shared, extra: Vec<Box<dyn ToolProvider>>) -> Session {
        // The model's profile may ask for its reasoning back in the history.
        config.replay_reasoning |=
            crate::model::profile::Profile::load(&config.settings_files, &config.endpoint.model).replay_reasoning;
        let builtin = Builtin::new(
            config.root.clone(),
            config.protect.clone(),
            config.limits,
            config.budget,
            Arc::clone(&shared.index),
            Arc::clone(&shared.memory),
        );
        let mut startup = Vec::new();
        let mut providers: Vec<Box<dyn ToolProvider>> = vec![
            Box::new(builtin.with_languages(Arc::clone(&config.languages)).sandboxed(config.sandbox.clone())),
            Box::new(crate::tools::processes::Processes::new(config.root.clone())),
            Box::new(crate::tools::web::Web::new(config.web)),
            // (Blender builds and renders in minutes where a command answers in seconds.)
            Box::new(crate::tools::art::Art::new(
                config.root.clone(),
                config.protect.clone(),
                config.limits.shell_timeout.max(std::time::Duration::from_secs(600)),
            )),
        ];
        // (The browser is kleene's own; an `mcp.browser` an older `kleene browser install` wrote is that same
        // browser, and is not started twice.)
        let (deferred, servers): (Vec<_>, Vec<_>) = crate::mcp::servers_in(&config.settings_files)
            .into_iter()
            .filter(|s| s.name != "browser")
            .partition(|s| s.defer);
        let mut connectors: Vec<Box<dyn crate::mcp::Connector>> = vec![Box::new(crate::tools::browser::Connector)];
        for server in deferred {
            connectors.push(Box::new(crate::mcp::DeferredServer {
                config: server,
                root: config.root.clone(),
                timeout: config.limits.shell_timeout,
            }));
        }
        if let Some(deferred) = crate::mcp::Deferred::new(connectors) {
            providers.push(Box::new(deferred));
        }
        for server in servers {
            match crate::mcp::McpClient::start_with_timeout(&server, &config.root, config.limits.shell_timeout) {
                Ok(client) => providers.push(Box::new(client)),
                Err(e) => startup.push(e),
            }
        }
        providers.extend(extra);
        let library = Library::new(config.flow_dirs.clone()).without(&config.without);
        let rules = crate::rules::Rules::load(&config.settings_files);
        let hooks = crate::hooks::Hooks::load(&config.settings_files);
        let reviewer = config.reviewer.as_deref().map(|name| {
            let profile = crate::model::profile::Profile::load(&config.settings_files, name);
            crate::model::open(&config.endpoint.base_url, name, profile)
        });
        let tools = crate::config::setting(&config.settings_files, "tools").unwrap_or_default();
        let tool = |name: &str| tools[name].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        crate::art::blender::configure(tool("blender").map(std::path::PathBuf::from));
        crate::art::generate::configure(tool("imagegen"));
        crate::art::unity::configure(tool("unity").map(std::path::PathBuf::from));
        Session {
            reviewer,
            flow_models: BTreeMap::new(),
            config,
            request: request::Request::default(),
            requesting: false,
            shared: shared.clone(),
            holder: shared.next_holder.fetch_add(1, Ordering::Relaxed),
            tools: ToolRegistry::new(providers),
            library,
            permissions: Permissions { rules, hooks, ..Permissions::default() },
            history: SharedHistory::default(),
            startup,
        }
    }

    /// The chat conversation, for a session that continues it.
    /// The last review of a pull request this conversation kept, from its turns.
    fn kept_review(&self) -> Option<request::KeptReview> {
        lock(&self.history).turns.iter().rev().find_map(|turn| turn.review.clone())
    }

    pub fn history(&self) -> SharedHistory {
        Arc::clone(&self.history)
    }

    /// Continues the conversation `history` holds instead of a new one.
    pub fn continue_history(&mut self, history: SharedHistory) {
        self.history = history;
    }

    /// Register a host-approved adapter; external CLIs are never enabled by default.
    pub fn register_subprocess_adapter(
        &mut self,
        name: &str,
        adapter: Arc<dyn crate::subprocess::adapters::Adapter>,
    ) -> Result<(), crate::subprocess::Error> {
        self.shared
            .adapters
            .write()
            .map_err(|_| crate::subprocess::Error("adapter registry unavailable".into()))?
            .register(name, adapter)
    }

    /// The caller has obtained explicit publication authorization for this session.
    pub fn grant_publication(&mut self) {
        self.permissions.authority.grant_publication();
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn flows(&self) -> Vec<String> {
        vec![
            "auto",
            "chat",
            "review",
            "spike",
            "fix",
            "implement",
            "git",
            "service",
            "model3d",
            "texture",
            "picture",
            "optimize",
            "bake",
            "render",
            "unity",
        ]
        .into_iter()
        .map(String::from)
        .collect()
    }

    pub fn settings(&self, mode: Mode) -> Event {
        Event::Settings { mode, effort: self.config.effort, model: self.shared.model().name().to_string() }
    }

    /// Carries out one command; a run's events and questions go through `io`.
    pub fn handle(&mut self, command: Command, io: &mut dyn Io, interrupt: &Interrupt) {
        for text in std::mem::take(&mut self.startup) {
            io.emit(Event::Note { tone: Tone::Warning, text });
        }
        match command {
            Command::Start { flow, task } => {
                self.run(&flow, &task, io, interrupt);
            }
            Command::Add { text } => {
                self.run(AUTO, &text, io, interrupt);
            }
            Command::StartUnit { unit } => {
                self.run_unit(&unit, io, interrupt);
            }
            Command::SetEffort { effort } => {
                self.config.effort = effort;
                let mode = io.mode();
                io.emit(self.settings(mode));
            }
            Command::SetModel { model } => {
                self.config.endpoint.model.clone_from(&model);
                if let Ok(mut shared) = self.shared.model.write() {
                    let profile = crate::model::profile::Profile::load(&self.config.settings_files, &model);
                    *shared = crate::model::open(&self.config.endpoint.base_url, &model, profile);
                }
                let mode = io.mode();
                io.emit(self.settings(mode));
            }
            Command::Shell { command } => self.shell(&command, io, interrupt),
            Command::Resume { id } => self.resume(id.as_deref(), io),
            Command::ListSessions => io.emit(self.sessions_note()),
            Command::Rewind { turn, code, chat } => self.rewind(turn, code, chat, io),
            Command::ShowPermissions => {
                io.emit(Event::Note { tone: Tone::Info, text: self.permissions.rules.describe() });
            }
            Command::Clear => {
                let mut h = lock(&self.history);
                h.chat = None;
                h.kept = None;
                h.turns.clear();
                h.generation += 1;
                drop(h);
                io.emit(Event::Note { tone: Tone::Info, text: "Started a new conversation.".into() });
            }
            Command::ShowMemory => io.emit(Event::Note { tone: Tone::Info, text: self.memory_text() }),
            Command::Remember { text, everywhere } => {
                let block = if everywhere { "human" } else { "project" };
                let kept = match self.shared.memory.lock() {
                    Ok(mut memory) => memory.add(block, &text).map_err(|e| e.to_string()),
                    Err(_) => Err("memory is unavailable".into()),
                };
                io.emit(match kept {
                    Ok(()) => {
                        Event::Note { tone: Tone::Info, text: format!("Remembered in `{block}`: {}", text.trim()) }
                    }
                    Err(why) => Event::Note { tone: Tone::Warning, text: format!("Not remembered: {why}") },
                });
            }
            Command::ListModels => io.emit(self.models_note()),
            Command::SetMode { .. } | Command::Answer { .. } | Command::Cancel | Command::Shutdown => {}
        }
    }

    /// Runs a flow to its end. The chat flow continues the session's
    /// conversation; any other starts a conversation of its own.
    pub fn run(&mut self, flow_name: &str, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        if self.requesting {
            return self.run_request(flow_name, task, io, interrupt);
        }
        // (A request of its own: whatever an earlier one refused or set is not this one's, and nothing of this
        // one is left for the next.)
        self.permissions.refused = None;
        self.permissions.refusals.clear();
        self.request = request::Request::default();
        let (result, _) = self.run_within(request::Request::default(), flow_name, task, io, interrupt);
        self.request = request::Request::default();
        self.permissions.refused = None;
        self.permissions.refusals.clear();
        result
    }

    /// Runs `flow_name` as part of the request whose state is `request`, and gives the state back as the run
    /// left it: a session working for another one's request (in a worktree, as its helper) is handed its state
    /// here, never field by field.
    fn run_within(
        &mut self,
        request: request::Request,
        flow_name: &str,
        task: &str,
        io: &mut dyn Io,
        interrupt: &Interrupt,
    ) -> (RunResult, request::Request) {
        let outer = std::mem::replace(&mut self.request, request);
        let was = std::mem::replace(&mut self.requesting, true);
        let result = self.run_request(flow_name, task, io, interrupt);
        self.requesting = was;
        (result, std::mem::replace(&mut self.request, outer))
    }

    fn run_request(&mut self, flow_name: &str, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        if flow_name == AUTO {
            return self.run_auto(task, io, interrupt);
        }
        // (A change for a pull request, and the review of one, is worked in a worktree beside the repository: the
        // person's checkout was switched to `kleene/pr`, and a review by link read only the diff.)
        if !self.request.in_worktree && !self.request.carrying {
            let review = flow_name == "review" && !matches!(self.request.publish, crate::engine::Publish::Kept(_));
            let pull = self.goes_to_a_pull_request(flow_name, task);
            if let Some(place) = worktree::place(&self.config.root, review, pull, task)
                && let Some(result) = self.run_in_worktree(&place, flow_name, task, io, interrupt)
            {
                return result;
            }
        }
        let routed = self.request.led || self.request.intent.is_some();
        // (Every request no workflow was named for is the general agent's, with kleene's tools and gate: ADR 0012.)
        let led = self.request.led && self.config.general_agent;
        // (A question, with no general agent to answer it, is a conversation turn.)
        let flow_name = if !led && flow_name == "explore" { CHAT } else { flow_name };
        let result = if !led && (flow_name == plain::PLAIN || flow_name == CHAT || self.request.carrying) {
            if flow_name == plain::PLAIN {
                self.run_plain(task, io, interrupt)
            } else {
                self.run_with(flow_name, task, None, io, interrupt)
            }
        } else {
            self.run_helped(flow_name, task, io, interrupt)
        };
        if !routed && flow_name != CHAT {
            self.remember_routed(task, &result);
        }
        result
    }

    /// A workflow as a helper of the general agent (ADR 0010): a snapshot before it, the general agent after
    /// it when it stops for kleene's own reason, the pull request when one was asked for, and the run's end
    /// said once, after all of that (one who waits for it, as a headless run does to exit, would else be gone
    /// before the rest was done).
    fn run_helped(&mut self, flow_name: &str, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        interrupt.reset();
        self.permissions.refused = None;
        let base = crate::artifacts::snapshot::Snapshot::capture(&self.config.root).ok();
        // (Open work the chooser routed — a change, a fix, an inquiry, a service — is done by the general agent
        // from the start, as Claude Code and Codex do it; a workflow named by the person, or one for a defined
        // job (a review, an artist's operation), still leads, with the general agent behind it.)
        if let Some(base) = base.as_ref().filter(|_| self.agent_leads(flow_name)) {
            let base = base.clone();
            return self.run_led(flow_name, task, &base, io, interrupt);
        }
        let change = matches!(flow_name, "fix" | "implement");
        let prior = if change { self.request.intent.replace(crate::config::TaskIntent::Change) } else { None };
        // (A change to a pull request the request names goes on its branch, pushed: "fix the copilot
        // comments <PR>" is fixed there. A comment saying what was done is posted when it was asked for.)
        let asked = matches!(self.request.publish, crate::engine::Publish::Asked);
        let named = crate::engine::harness::review::named_pull(task).is_some();
        let pull = change && (asked || named);
        let mut held = pull::HoldEnd::new(io);
        let first = if change {
            self.run_task(task, flow_name, &mut held, interrupt)
        } else {
            self.run_primitive(flow_name, task, None, &mut held, interrupt, None)
        };
        if change {
            self.request.intent = prior;
        }
        let mut result = first;
        self.classify(&mut result, interrupt);
        // (One path from here: a workflow that stopped for kleene's own reason is the general agent's to go on
        // with, and its result is the one the agent's work makes.)
        if let Some(base) = base.as_ref().filter(|_| self.carries_on(&result, interrupt)) {
            result = self.lead(flow_name, task, base, Some(result), pull, &mut held, interrupt);
        }
        let result = if pull { self.open_pull_request(task, result, asked, &mut held) } else { result };
        if held.held.is_some() {
            io.emit(Event::RunFinished { result: result.clone() });
        }
        result
    }

    /// Runs one unit of a split: its flow on its task, with its own check,
    /// a lease on its files only, and edits refused outside them.
    pub fn run_unit(&mut self, unit: &Unit, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        interrupt.reset();
        self.isolated_unit(unit, io, interrupt)
    }

    fn run_with(
        &mut self,
        flow_name: &str,
        task: &str,
        unit: Option<&Unit>,
        io: &mut dyn Io,
        interrupt: &Interrupt,
    ) -> RunResult {
        interrupt.reset();
        self.run_primitive(flow_name, task, unit, io, interrupt, None)
    }

    /// The model the settings name for `flow` (`"flows": {"texture": "claude:sonnet"}`), if any.
    pub(super) fn flow_model(&mut self, flow: &str) -> Option<Arc<dyn Model>> {
        if let Some(model) = self.flow_models.get(flow) {
            return Some(Arc::clone(model));
        }
        let flows = crate::config::setting(&self.config.settings_files, "flows")?;
        let name = flows[flow].as_str().map(str::trim).filter(|s| !s.is_empty())?;
        let profile = crate::model::profile::Profile::load(&self.config.settings_files, name);
        let model = crate::model::open(&self.config.endpoint.base_url, name, profile);
        self.flow_models.insert(flow.to_string(), Arc::clone(&model));
        Some(model)
    }

    fn run_primitive(
        &mut self,
        flow_name: &str,
        task: &str,
        unit: Option<&Unit>,
        io: &mut dyn Io,
        interrupt: &Interrupt,
        model_override: Option<&dyn Model>,
    ) -> RunResult {
        // A workflow the settings give a model of its own runs on it, unless
        // a stage of a larger task already chose (its coordinator's, the reviewer).
        let named = if model_override.is_none() { self.flow_model(flow_name) } else { None };
        let model_override = model_override.or(named.as_deref());
        // (A pull request's review is a connector's when one for GitHub is there; without one the review itself
        // fetches the diff with `gh`. A browser is no such connector: with only a browser connected the review
        // of a pull request went to it, its pages did not open, and nothing was reviewed.)
        let connected = self.tools.names().iter().any(|name| name.contains("__"));
        let github =
            self.tools.names().iter().any(|name| name.contains("__") && name.to_lowercase().contains("github"));
        let remote_review = github
            && flow_name == "review"
            && unit.is_none()
            && crate::engine::harness::review::named_pull(task).is_some();
        // (Git is a program on this computer, and a request for it is done with it, as any work in
        // the project is: a connector has nothing to do with it. It went through MCP clients, so
        // "remove all worktrees" was "No MCP tools are connected", and with a connector of anything
        // else there it would have gone to tools with no git among them.)
        // (A service with no connector for it is reached as a person reaches one: its CLI, the project's
        // script, an API with the token the project keeps. "Move the Rollbar items to resolved" ended
        // "No MCP tools are connected" while `scripts/rollbar.sh` was there.)
        let primitive = match flow_name {
            "git" | carry::CARRY => "chat",
            _ if remote_review => "service",
            "service" if !connected => "chat",
            other => other,
        };
        let mut flow = match self.library.flow(primitive, &self.tools.names()) {
            Ok(flow) => flow,
            Err(e) => return failed(flow_name, &e.to_string(), io),
        };
        if flow_name == "git" || flow_name == carry::CARRY || (flow_name == "service" && primitive == "chat") {
            flow.name = flow_name.into();
        }
        // (As a person means it: a cherry-pick to release branches and tags moved are for the others who use
        // them. "cherry pick to 44 and 46 and move tags" was done on this computer alone.)
        let with_remote;
        let task = if flow_name == "git" {
            with_remote = format!("{task}{GIT_ON_THE_REMOTE}");
            with_remote.as_str()
        } else {
            task
        };
        if remote_review {
            flow.name = "review".into();
            flow.system = "review-remote.md".into();
            for step in flow.states.values_mut() {
                if let crate::flow::Step::Model(step) = step {
                    step.read_only = true;
                }
            }
        } else if flow_name == "review" && unit.is_some() {
            // The parent's accepted plan already resolved this scope.
            flow.start = "diff".into();
        } else if flow_name == "review" && matches!(self.request.publish, crate::engine::Publish::Kept(_)) {
            // A report already given is posted: nothing is reviewed again.
            if !flow.states.contains_key("publish") {
                self.request.publish = crate::engine::Publish::No;
                return ended(
                    "review",
                    Status::Stuck,
                    "The review workflow has no `publish` state to post a report with (`kleene flows reset` puts the template back).",
                    io,
                );
            }
            flow.start = "publish".into();
        }
        // A model that plans as it works is not asked for a plan first: the
        // stage costs it several calls, and its work looks again anyway.
        let model_name =
            model_override.map_or_else(|| self.shared.model().name().to_string(), |m| m.name().to_string());
        let plans = crate::model::profile::Profile::load(&self.config.settings_files, &model_name)
            .plans
            .unwrap_or_else(|| crate::model::cli::parse(&model_name).is_none());
        if flow_name == "implement" && unit.is_none() && !plans {
            for rule in &mut flow.rules {
                if rule.from == "context" && rule.to == crate::flow::Target::State("plan".into()) {
                    rule.to = crate::flow::Target::State("work".into());
                }
            }
        }
        if let Some(unit) = unit {
            // A child already has an accepted plan; do not ask it to plan again.
            if flow_name == "implement" {
                for rule in &mut flow.rules {
                    if rule.from == "context" && rule.to == crate::flow::Target::State("plan".into()) {
                        rule.to = crate::flow::Target::State("work".into());
                    }
                }
            }
            for step in flow.states.values_mut() {
                if let crate::flow::Step::Model(step) = step {
                    if unit.access == crate::split::Access::Read {
                        step.read_only = true;
                    } else if flow_name == "chat" {
                        step.effort = Some(crate::model::Effort::None);
                    }
                }
            }
        }
        if flow_name == "review" && unit.is_some() {
            focus_file_review(&mut flow);
        }
        self.run_flow(&flow, task, unit, io, interrupt, model_override)
    }

    fn run_flow(
        &mut self,
        flow: &crate::flow::Flow,
        task: &str,
        unit: Option<&Unit>,
        io: &mut dyn Io,
        interrupt: &Interrupt,
        model_override: Option<&dyn Model>,
    ) -> RunResult {
        let mut task = task.to_string();
        let told = if flow.name == CHAT { std::mem::take(&mut lock(&self.history).told) } else { Vec::new() };
        if !told.is_empty() {
            task = format!("{}\n\n{task}", told.join("\n\n"));
        }
        if io.mode() == Mode::Plan {
            task = format!(
                "{}\n\n{task}",
                "Plan mode: inspect only; describe the intended steps and checks. Do not execute changes."
            );
        }
        let memory = match self.shared.memory.lock() {
            Ok(memory) => memory.clone(),
            Err(_) => return failed(&flow.name, "memory is unavailable", io),
        };
        let root = &self.config.root;
        let repo_map = self.shared.repo_map.get_or_init(|| prompt::repo_map_with(&self.config.languages, root));
        let (files, chars) = (&self.config.instructions, self.config.budget.instructions_chars);
        let instructions = self.shared.instructions.get_or_init(|| crate::instructions::section(files, root, chars));
        let stable = prompt::Stable { repo_map, instructions };
        let mut access = LeaseKeeper {
            leases: Arc::clone(&self.shared.leases),
            holder: self.holder,
            scope: unit.map_or(Scope::Whole, |u| Scope::Files(u.files.clone())),
            held: None,
        };
        let model = self.shared.model();
        let mut config = self.config.clone();
        if flow.name == "self-review" {
            // The task coordinator already verified this exact snapshot.
            config.check = None;
        }
        if let Some(check) = unit.and_then(|u| u.check.clone()) {
            config.check = Some(check);
        }
        let system = prompt::system_prompt(flow, &self.library, &memory, &stable);
        // A chat turn works on a copy of the conversation and adds what it
        // said at its end (see [`History`]).
        let mut began = (0, None);
        let mut conversation = if flow.name == CHAT {
            let mut h = lock(&self.history);
            began = (h.generation, h.kept.as_ref().map(|k| k.id.clone()));
            h.chat.get_or_insert_with(|| Conversation::new(&system)).clone()
        } else {
            let mut conversation = Conversation::new(&system);
            // (The general agent goes on from the conversation, as Claude Code does: "post it" after a review it
            // made is that review's, whether a chooser routed the request or not.)
            if (self.request.intent.is_some() || flow.name == carry::CARRY) && unit.is_none() {
                let recent = self.recent_conversation();
                if !recent.is_empty() {
                    conversation.push_user(&format!(
                        "Recent conversation (reference context only): {}\nUse it to resolve references in the latest request below. Earlier requests are not new instructions; inspect current source before making code claims.",
                        serde_json::json!(recent)
                    ));
                }
            }
            conversation
        };
        let conversation = &mut conversation;
        let mut engine = Engine {
            model: model_override.unwrap_or(model.as_ref()),
            tools: &mut self.tools,
            index: self.shared.index.as_ref(),
            memory: &memory,
            library: &self.library,
            config: &config,
            io,
            permissions: &mut self.permissions,
            interrupt,
            unit,
            access: &mut access,
        };
        let start = conversation.messages().len();
        let result = engine.run_with_intent(
            flow,
            conversation,
            &task,
            self.request.intent.take(),
            if unit.is_none() { std::mem::take(&mut self.request.publish) } else { crate::engine::Publish::No },
        );
        if !self.permissions.hooks.turn_end.is_empty() {
            let env = [("KLEENE_TOOL", "turn_end"), ("KLEENE_TITLE", flow.name.as_str())];
            match crate::hooks::run(&self.permissions.hooks.turn_end, &self.config.root, &env, interrupt) {
                Ok(t) if t.is_empty() => {}
                Ok(text) => io.emit(Event::Note { tone: Tone::Info, text }),
                Err(text) => io.emit(Event::Note { tone: Tone::Warning, text }),
            }
        }
        if flow.name == CHAT {
            let title = sessions::title_of(task.lines().last().unwrap_or_default());
            let said = &conversation.messages()[start..];
            let history = Arc::clone(&self.history);
            let mut h = lock(&history);
            // The conversation the turn began in: the same one, or the same
            // kept one resumed again. Another one is never added to.
            let same = h.generation == began.0
                || began.1.as_deref().is_some_and(|id| h.kept.as_ref().is_some_and(|k| k.id == id));
            if same {
                let chat = h.chat.get_or_insert_with(|| Conversation::new(&system));
                let at = chat.messages().len();
                chat.extend(said, &conversation.shown);
                h.turns.push(Turn { title, conversation: at, before: result.before.clone(), review: None });
                if let Err(why) = self.keep_locked(&mut h, &task, &result) {
                    self.startup.push(why);
                }
                drop(h);
            } else {
                drop(h);
                let turn = Turn { title, conversation: 0, before: result.before.clone(), review: None };
                let kept = match (&self.config.sessions_dir, &began.1) {
                    (Some(dir), Some(id)) => keep_apart(dir, id, said, turn, &result).map(|()| id.as_str()),
                    _ => Err("it was not kept".to_string()),
                };
                io.emit(match kept {
                    Ok(id) => Event::Note {
                        tone: Tone::Info,
                        text: format!(
                            "The conversation changed while this turn worked: its messages were added to the kept conversation it began in (/resume {id})."
                        ),
                    },
                    Err(why) => Event::Note {
                        tone: Tone::Warning,
                        text: format!(
                            "The conversation changed while this turn worked: its messages were not added to the new one, and the one it began in was not written ({why})."
                        ),
                    },
                });
            }
            for text in std::mem::take(&mut self.startup) {
                io.emit(Event::Note { tone: Tone::Warning, text });
            }
        }
        result
    }

    /// Writes the chat conversation down after a turn. What could not be
    /// written is told at the next command.
    fn keep(&mut self, task: &str, result: &RunResult) {
        let history = Arc::clone(&self.history);
        let mut h = lock(&history);
        if let Err(why) = self.keep_locked(&mut h, task, result) {
            self.startup.push(why);
        }
    }

    fn keep_locked(&self, h: &mut History, task: &str, result: &RunResult) -> Result<(), String> {
        let History { chat, kept, turns, .. } = h;
        let (Some(dir), Some(chat)) = (&self.config.sessions_dir, chat.as_ref()) else { return Ok(()) };
        let now = now();
        if kept.is_none() {
            let id = reserve_id(dir, now, self.holder)
                .map_err(|e| format!("The conversation was not saved in {}: {e}", dir.display()))?;
            *kept = Some(SessionInfo {
                id,
                started: now,
                updated: now,
                title: sessions::title_of(task),
                model_calls: 0,
                messages: 0,
            });
        }
        let Some(info) = kept.as_mut() else { return Ok(()) };
        info.model_calls += result.stats.model_calls;
        write_kept(dir, info, chat, turns)
    }

    /// The chat system prompt, built as for a new conversation.
    fn chat_system(&self) -> Option<String> {
        let flow = self.library.flow(CHAT, &self.tools.names()).ok()?;
        let memory = self.shared.memory.lock().ok()?.clone();
        let root = &self.config.root;
        let repo_map = self.shared.repo_map.get_or_init(|| prompt::repo_map_with(&self.config.languages, root));
        let (files, chars) = (&self.config.instructions, self.config.budget.instructions_chars);
        let instructions = self.shared.instructions.get_or_init(|| crate::instructions::section(files, root, chars));
        Some(prompt::system_prompt(&flow, &self.library, &memory, &prompt::Stable { repo_map, instructions }))
    }

    fn resume(&mut self, id: Option<&str>, io: &mut dyn Io) {
        let Some(dir) = self.config.sessions_dir.clone() else { return };
        let id = id.map(String::from).or_else(|| sessions::list(&dir).first().map(|s| s.id.clone()));
        let loaded = id.and_then(|id| sessions::load(&dir, &id));
        let (Some((info, messages)), Some(system)) = (loaded, self.chat_system()) else {
            io.emit(Event::Note { tone: Tone::Warning, text: "No kept conversation to resume.".into() });
            return;
        };
        let text =
            format!("Resumed \"{}\" ({} messages, {} model calls).", info.title, info.messages, info.model_calls);
        let last = messages
            .iter()
            .rev()
            .find(|m| m["role"] == "assistant")
            .and_then(|m| m["content"].as_str())
            .map(String::from);
        let turns = std::fs::read_to_string(turns_file(&dir, &info.id)).ok();
        let mut h = lock(&self.history);
        h.turns = turns.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        h.chat = Some(Conversation::resumed(&system, messages));
        h.kept = Some(info);
        h.generation += 1;
        drop(h);
        io.emit(Event::Note { tone: Tone::Info, text });
        if let Some(last) = last.filter(|t| !t.trim().is_empty()) {
            io.emit(Event::Answer { text: last });
        }
    }

    /// Lists the chat turns, or goes back to before one: the files its turn
    /// and the later ones changed, the conversation, or both. Files kleene did
    /// not change are never touched.
    fn rewind(&mut self, turn: Option<usize>, code: bool, chat: bool, io: &mut dyn Io) {
        let history = Arc::clone(&self.history);
        let mut h = lock(&history);
        let Some(n) = turn.filter(|n| (1..=h.turns.len()).contains(n)) else {
            let text = if h.turns.is_empty() {
                "No turns to go back to.".to_string()
            } else {
                let lines: Vec<String> = h
                    .turns
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        let files =
                            if t.before.is_empty() { String::new() } else { format!(" — {} files", t.before.len()) };
                        format!("{}. {}{files}", i + 1, t.title)
                    })
                    .collect();
                format!("{}\n/rewind <n> [code|chat] goes back to before turn n (both by default).", lines.join("\n"))
            };
            io.emit(Event::Note { tone: Tone::Info, text });
            return;
        };
        let undone: Vec<Turn> = h.turns.drain(n - 1..).collect();
        // Each file once, as it was before the earliest turn that changed it.
        let mut before = BTreeMap::new();
        for t in &undone {
            for (path, text) in &t.before {
                before.entry(path.clone()).or_insert_with(|| text.clone());
            }
        }
        let mut restored = Vec::new();
        let mut failed = Vec::new();
        let mut left = BTreeMap::new();
        if code {
            for (path, text) in before {
                let full = self.config.root.join(&path);
                let done = match &text {
                    Some(text) => std::fs::write(&full, text),
                    None => std::fs::remove_file(&full),
                };
                match done {
                    Ok(()) => restored.push(path),
                    // Already not there, as before the turn.
                    Err(e) if text.is_none() && e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        failed.push(format!("{path}: {e}"));
                        left.insert(path, text);
                    }
                }
            }
        }
        let first = undone.first().map(|t| (t.title.clone(), t.conversation));
        if chat && let (Some(c), Some((_, at))) = (&mut h.chat, &first) {
            c.truncate(*at);
        }
        // What could not be restored stays a turn, to try again.
        if let (false, Some((title, conversation))) = (left.is_empty(), first) {
            h.turns.push(Turn { title, conversation, before: left, review: None });
        }
        let History { chat: kept_chat, kept, turns, .. } = &mut *h;
        let written = match (&self.config.sessions_dir, kept.as_mut(), kept_chat.as_ref()) {
            (Some(dir), Some(info), Some(c)) => write_kept(dir, info, c, turns),
            _ => Ok(()),
        };
        drop(h);
        let files = if restored.is_empty() { "no files".to_string() } else { restored.join(", ") };
        let what = match (code, chat) {
            (true, true) => format!("restored {files} and the conversation"),
            (true, false) => format!("restored {files}"),
            _ => "restored the conversation".into(),
        };
        let mut text = format!("Back to before turn {n}: {what}.");
        if !failed.is_empty() {
            text.push_str(&format!("\nNot restored: {}.\n/rewind {n} code tries these again.", failed.join("; ")));
        }
        if let Err(why) = &written {
            text.push_str(&format!("\n{why}"));
        }
        let tone = if failed.is_empty() && written.is_ok() { Tone::Info } else { Tone::Warning };
        io.emit(Event::Note { tone, text });
    }

    fn sessions_note(&self) -> Event {
        let list = self.config.sessions_dir.as_deref().map(sessions::list).unwrap_or_default();
        if list.is_empty() {
            return Event::Note { tone: Tone::Info, text: "No kept conversations.".into() };
        }
        let lines: Vec<String> = list
            .iter()
            .take(15)
            .enumerate()
            .map(|(i, s)| {
                format!("{}. {} — {} ({} calls) · /resume {}", i + 1, s.title, ago(s.updated), s.model_calls, s.id)
            })
            .collect();
        Event::Note { tone: Tone::Info, text: lines.join("\n") }
    }

    fn memory_text(&self) -> String {
        let Ok(memory) = self.shared.memory.lock() else { return "Memory is unavailable.".into() };
        memory
            .blocks()
            .iter()
            .map(|b| {
                let text = if b.text.trim().is_empty() { "(empty)" } else { b.text.trim() };
                format!(
                    "{} — {} ({}/{} chars, {})\n{text}",
                    b.name,
                    b.about,
                    b.text.chars().count(),
                    b.limit,
                    b.path.display()
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// The model chosen, said first and always; then who reviews, the models
    /// named for single workflows, and what `/model <name>` can switch to.
    fn models_note(&self) -> Event {
        let chosen = self.shared.model().name().to_string();
        let mut lines = Vec::new();
        let mut names: Vec<String> = Vec::new();
        match crate::model::served(&self.config.endpoint.base_url, &self.config.endpoint.model) {
            Ok((place, models)) => {
                lines.push(format!("Model: {chosen} (in use) · {place}"));
                names = models;
            }
            Err(e) => lines.push(format!("Model: {chosen} (in use) · its models could not be listed: {e}")),
        }
        if let Some(reviewer) = &self.config.reviewer {
            lines.push(format!("Reviewer: {reviewer}"));
        }
        let by_flow = crate::config::setting(&self.config.settings_files, "flows").unwrap_or_default();
        let by_flow: Vec<String> = by_flow
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(flow, model)| Some(format!("{flow}: {}", model.as_str()?)))
            .collect();
        if !by_flow.is_empty() {
            lines.push(format!("By workflow (settings.json): {}", by_flow.join(", ")));
        }
        // (The agents are always there to switch to, whatever is in use now.)
        for agent in ["claude", "claude:opus", "claude:sonnet", "claude:haiku", "codex"] {
            if !names.iter().any(|n| n == agent) {
                names.push(agent.to_string());
            }
        }
        let listed: Vec<String> =
            names.iter().map(|n| if *n == chosen { format!("{n} ✓") } else { n.clone() }).collect();
        lines.push(format!("Switch with /model <name>: {}", listed.join(", ")));
        Event::Note { tone: Tone::Info, text: lines.join("\n") }
    }
}

/// A run's write lease: taken at its first change, held to its end — the
/// whole repository, or a unit's files.
struct LeaseKeeper {
    leases: Arc<Leases>,
    holder: u64,
    scope: Scope,
    held: Option<Lease>,
}

const TOLD_LINES: usize = 60;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// An id no other run has: its record is created here and only if it is not
/// there yet, so two runs that start in one second never share one.
fn reserve_id(dir: &Path, now: u64, holder: u64) -> std::io::Result<String> {
    std::fs::create_dir_all(dir)?;
    let mut id = format!("{now}-{holder}");
    for n in 2..10_000 {
        let record = dir.join(format!("{id}.jsonl"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(record) {
            Ok(_) => return Ok(id),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => id = format!("{now}-{holder}-{n}"),
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free conversation id"))
}

fn turns_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.turns.json"))
}

/// Writes a kept conversation and its turns as they now are.
fn write_kept(dir: &Path, info: &mut SessionInfo, chat: &Conversation, turns: &[Turn]) -> Result<(), String> {
    info.updated = now();
    info.messages = chat.messages().len() - 1;
    sessions::save(dir, info, &chat.messages()[1..])
        .map_err(|e| format!("The conversation was not saved in {}: {e}", dir.display()))?;
    write_turns(dir, &info.id, turns)
}

fn write_turns(dir: &Path, id: &str, turns: &[Turn]) -> Result<(), String> {
    let file = turns_file(dir, id);
    serde_json::to_string(turns).map_err(std::io::Error::other).and_then(|text| std::fs::write(&file, text)).map_err(
        |e| {
            format!(
                "The turns of the conversation were not saved in {}: {e}. Resumed, it may have no turn to go back to.",
                file.display()
            )
        },
    )
}

/// Adds a turn to the kept conversation `id` where it is written, for a turn
/// that ended after the history went on to another conversation.
fn keep_apart(
    dir: &Path,
    id: &str,
    said: &[serde_json::Value],
    mut turn: Turn,
    result: &RunResult,
) -> Result<(), String> {
    let (mut info, mut messages) =
        sessions::load(dir, id).ok_or_else(|| format!("{id} could not be read in {}", dir.display()))?;
    let mut turns: Vec<Turn> = std::fs::read_to_string(turns_file(dir, id))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    // (A turn counts the system prompt, which is not written.)
    turn.conversation = messages.len() + 1;
    messages.extend_from_slice(said);
    turns.push(turn);
    info.updated = now();
    info.model_calls += result.stats.model_calls;
    info.messages = messages.len();
    sessions::save(dir, &info, &messages).map_err(|e| e.to_string())?;
    write_turns(dir, id, &turns)
}

/// `5 min ago`, `3 h ago`, `2 d ago`.
fn ago(secs: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let d = now.saturating_sub(secs);
    match d {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", d / 60),
        3600..86_400 => format!("{} h ago", d / 3600),
        _ => format!("{} d ago", d / 86_400),
    }
}

impl Session {
    /// `!cmd`: runs it in the project, shows it like a tool call, and keeps
    /// the command and the end of its output for the next chat message.
    fn shell(&mut self, command: &str, io: &mut dyn Io, interrupt: &Interrupt) {
        interrupt.reset();
        let title = format!("Shell({command})");
        io.emit(Event::ToolStarted { title: title.clone() });
        let cmd = crate::process::shell(command, &self.config.root);
        let (ok, text) = match crate::process::run(cmd, self.config.limits.shell_timeout, interrupt) {
            Ok(out) => (out.success(), format!("{}\n({})", out.text.trim_end(), out.status())),
            Err(e) => (false, format!("could not run it: {e}")),
        };
        let lines: Vec<&str> = text.lines().collect();
        let tail = lines[lines.len().saturating_sub(TOLD_LINES)..].join("\n");
        lock(&self.history).told.push(format!("I ran `{command}`:\n```\n{tail}\n```"));
        let view = crate::tools::ToolView::Lines(lines.iter().map(|l| (*l).to_string()).collect());
        io.emit(Event::ToolFinished { title, ok, view });
    }
}

impl WriteAccess for LeaseKeeper {
    fn ensure(&mut self, io: &mut dyn Io, interrupt: &Interrupt) -> bool {
        if self.held.is_some() {
            return true;
        }
        self.held = self.leases.try_take(self.holder, self.scope.clone()).or_else(|| {
            io.emit(Event::Waiting {
                reason: "another run is changing these files: waiting for the write lease".into(),
            });
            self.leases.take(self.holder, self.scope.clone(), interrupt)
        });
        self.held.is_some()
    }
}

fn failed(flow: &str, why: &str, io: &mut dyn Io) -> RunResult {
    ended(flow, Status::Failed, why, io)
}

/// A run that ended before its flow started.
fn ended(flow: &str, status: Status, why: &str, io: &mut dyn Io) -> RunResult {
    let result = RunResult {
        stop: None,
        run: String::new(),
        flow: flow.to_string(),
        status,
        reason: Some(why.to_string()),
        summary: String::new(),
        answer: String::new(),
        findings: None,
        checks: Vec::new(),
        patch: None,
        files_changed: Vec::new(),
        before: std::collections::BTreeMap::new(),
        stats: Stats::default(),
    };
    io.emit(Event::RunFinished { result: result.clone() });
    result
}

/// Model calls after which a file's review stops reading and writes.
const FILE_REVIEW_TURNS: u32 = 10;

/// One file's review, an agent among many: it thinks at medium effort (the
/// server shares its speed among all agents), and stops reading after a few
/// calls to write what it found.
fn focus_file_review(flow: &mut crate::flow::Flow) {
    for step in flow.states.values_mut() {
        if let crate::flow::Step::Model(step) = step {
            step.effort = Some(crate::model::Effort::Medium);
        }
    }
    let when = crate::flow::expr::parse(&format!("model.called_tools & turns >= {FILE_REVIEW_TURNS}"))
        .expect("a valid condition");
    flow.rules.insert(
        0,
        crate::flow::Rule {
            from: "read".into(),
            when,
            to: crate::flow::Target::State("write".into()),
            effort: None,
            note: Some("Stop reading now. Write the review of this file from the code you have seen.".into()),
            require_tool: false,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code_index::Hit;
    use crate::events::Answer;
    use crate::model::{Delta, ModelError, Reply, Request};

    type Hook = Box<dyn FnOnce() + Send>;

    /// Answers every request with a line of text; `during` runs once, while
    /// the first request after it was set is answered.
    #[derive(Default)]
    struct Scripted {
        during: Arc<Mutex<Option<Hook>>>,
    }

    impl Model for Scripted {
        fn name(&self) -> &'static str {
            "scripted"
        }
        fn complete(&self, _: &Request<'_>, _: &Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
            if let Some(hook) = self.during.lock().unwrap().take() {
                hook();
            }
            Ok(Reply { content: "Done.".into(), ..Reply::default() })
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
    }

    impl Io for Recorder {
        fn emit(&mut self, event: Event) {
            self.events.push(event);
        }
        fn answer(&mut self, _: u64) -> Answer {
            Answer::Yes
        }
        fn mode(&mut self) -> Mode {
            Mode::Ask
        }
    }

    impl Recorder {
        fn warnings(&self) -> Vec<&str> {
            self.events
                .iter()
                .filter_map(|e| match e {
                    Event::Note { tone: Tone::Warning, text } => Some(text.as_str()),
                    _ => None,
                })
                .collect()
        }
    }

    /// A session in `root` that keeps its conversations in `sessions`, and
    /// what runs while its model answers.
    fn session(root: &Path, sessions: Option<PathBuf>) -> (Session, Arc<Mutex<Option<Hook>>>) {
        let config = Config {
            root: root.to_path_buf(),
            general_agent: true,
            without: Vec::new(),
            languages: Arc::new(crate::languages::Registry::default()),
            endpoint: crate::config::Endpoint { base_url: "http://127.0.0.1:9".into(), model: "scripted".into() },
            effort: crate::model::Effort::Medium,
            budget: crate::budget::Budget::default(),
            limits: crate::config::Limits::default(),
            memory: crate::memory::MemoryDirs::for_project(&root.join(".home"), root),
            flow_dirs: Vec::new(),
            runs_dir: None,
            check: None,
            protect: Vec::new(),
            mode: Mode::Ask,
            split: crate::config::SplitConfig::default(),
            instructions: Vec::new(),
            sessions_dir: sessions,
            settings_files: Vec::new(),
            command_dirs: Vec::new(),
            replay_reasoning: false,
            web: false,
            samples: Some(1),
            sandbox: None,
            max_agents: 4,
            reviewer: None,
            scratch_dir: None,
        };
        let model = Scripted::default();
        let during = Arc::clone(&model.during);
        (Session::with_parts(config, Box::new(model), Arc::new(NoIndex), Vec::new()), during)
    }

    fn turn(title: &str, conversation: usize, before: &[(&str, Option<&str>)]) -> Turn {
        Turn {
            title: title.into(),
            conversation,
            before: before.iter().map(|(path, text)| ((*path).to_string(), text.map(String::from))).collect(),
            review: None,
        }
    }

    fn kept_id(session: &Session) -> String {
        lock(&session.history).kept.as_ref().expect("a kept conversation").id.clone()
    }

    fn turns_kept(dir: &Path, id: &str) -> Vec<Turn> {
        serde_json::from_str(&std::fs::read_to_string(turns_file(dir, id)).unwrap()).unwrap()
    }

    #[test]
    fn a_rewind_that_cannot_restore_one_file_says_which_and_keeps_it_to_try_again() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        std::fs::create_dir(root.join("b.txt")).unwrap();
        let (mut session, _) = session(root, None);
        lock(&session.history).turns =
            vec![turn("Change both", 1, &[("a.txt", Some("one\n")), ("b.txt", Some("old\n")), ("gone.txt", None)])];
        let mut io = Recorder::default();
        let rewind = || Command::Rewind { turn: Some(1), code: true, chat: true };
        session.handle(rewind(), &mut io, &Interrupt::default());
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "one\n");
        let said = io.warnings().join("\n");
        assert!(said.starts_with("Back to before turn 1: restored a.txt and the conversation."), "{said}");
        assert!(said.contains("Not restored: b.txt: "), "{said}");
        let left = lock(&session.history).turns.clone();
        assert_eq!(left.len(), 1, "the turn stays for what was not restored");
        assert_eq!(left[0].before.keys().collect::<Vec<_>>(), ["b.txt"]);

        std::fs::remove_dir(root.join("b.txt")).unwrap();
        let mut io = Recorder::default();
        session.handle(rewind(), &mut io, &Interrupt::default());
        assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "old\n");
        assert!(io.warnings().is_empty());
        assert!(lock(&session.history).turns.is_empty());
    }

    #[test]
    fn a_rewind_of_a_kept_conversation_is_written_down_so_a_resume_does_not_bring_the_turn_back() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sessions");
        let (mut session, _) = session(tmp.path(), Some(dir.clone()));
        let mut io = Recorder::default();
        let interrupt = Interrupt::default();
        session.run(CHAT, "First question", &mut io, &interrupt);
        session.run(CHAT, "Second question", &mut io, &interrupt);
        let id = kept_id(&session);
        let before = sessions::load(&dir, &id).unwrap().1.len();
        assert_eq!(turns_kept(&dir, &id).len(), 2);
        session.handle(Command::Rewind { turn: Some(2), code: true, chat: true }, &mut io, &interrupt);
        let (info, messages) = sessions::load(&dir, &id).unwrap();
        assert!(messages.len() < before, "the second turn's messages are gone from the file");
        assert_eq!(info.messages, messages.len());
        assert!(!messages.iter().any(|m| m["content"].as_str().is_some_and(|c| c.contains("Second question"))));
        assert_eq!(turns_kept(&dir, &id).len(), 1);
        assert!(io.warnings().is_empty(), "{:?}", io.warnings());
    }

    #[test]
    fn a_conversation_that_cannot_be_written_down_is_said_and_not_hidden() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("file"), "not a directory").unwrap();
        let (mut session, _) = session(tmp.path(), Some(tmp.path().join("file/sessions")));
        let mut io = Recorder::default();
        session.run(CHAT, "A question", &mut io, &Interrupt::default());
        let said = io.warnings().join("\n");
        assert!(said.contains("The conversation was not saved in "), "{said}");
    }

    #[test]
    fn turns_that_cannot_be_written_down_are_an_error_that_names_their_file() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(turns_file(tmp.path(), "c")).unwrap();
        let mut info = SessionInfo {
            id: "c".into(),
            started: 1,
            updated: 1,
            title: "A question".into(),
            model_calls: 0,
            messages: 0,
        };
        let why = write_kept(tmp.path(), &mut info, &Conversation::new("system"), &[]).unwrap_err();
        assert!(why.contains("The turns of the conversation were not saved in "), "{why}");
        assert!(why.contains("c.turns.json"), "{why}");
        assert!(sessions::load(tmp.path(), "c").is_some(), "the conversation itself is written");
    }

    #[test]
    fn clearing_the_conversation_leaves_no_turn_of_the_old_one_to_go_back_to() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "new\n").unwrap();
        let (mut session, _) = session(tmp.path(), None);
        lock(&session.history).turns = vec![turn("Old turn", 1, &[("a.txt", Some("old\n"))])];
        let mut io = Recorder::default();
        let interrupt = Interrupt::default();
        session.handle(Command::Clear, &mut io, &interrupt);
        assert!(lock(&session.history).turns.is_empty());
        session.handle(Command::Rewind { turn: Some(1), code: true, chat: true }, &mut io, &interrupt);
        assert_eq!(std::fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "new\n");
        assert!(io.events.iter().any(|e| matches!(e, Event::Note { text, .. } if text == "No turns to go back to.")));
    }

    #[test]
    fn a_turn_that_ends_after_another_conversation_was_resumed_is_added_to_its_own_kept_one() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sessions");
        let (mut session, during) = session(tmp.path(), Some(dir.clone()));
        let mut io = Recorder::default();
        let interrupt = Interrupt::default();
        session.run(CHAT, "First question", &mut io, &interrupt);
        let id = kept_id(&session);
        let first = sessions::load(&dir, &id).unwrap().1.len();
        // Another agent that shares the history resumes another conversation.
        let other = SessionInfo {
            id: "other".into(),
            started: 1,
            updated: 1,
            title: "Another".into(),
            model_calls: 0,
            messages: 0,
        };
        sessions::save(&dir, &other, &[]).unwrap();
        let history = session.history();
        *during.lock().unwrap() = Some(Box::new(move || {
            let mut h = lock(&history);
            h.chat = Some(Conversation::new("another system prompt"));
            h.kept = Some(other);
            h.turns.clear();
            h.generation += 1;
        }));
        session.run(CHAT, "Second question", &mut io, &interrupt);

        let h = lock(&session.history);
        assert_eq!(h.chat.as_ref().unwrap().messages().len(), 1, "the other conversation got no message");
        assert!(h.turns.is_empty(), "nor a turn");
        assert_eq!(h.kept.as_ref().unwrap().id, "other");
        drop(h);
        assert!(sessions::load(&dir, "other").unwrap().1.is_empty(), "nor was it written over");
        let (info, messages) = sessions::load(&dir, &id).unwrap();
        assert!(messages.len() > first, "the turn went to the conversation it began in");
        assert_eq!(info.messages, messages.len());
        assert!(messages.iter().any(|m| m["content"].as_str().is_some_and(|c| c.contains("Second question"))));
        let turns = turns_kept(&dir, &id);
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[1].conversation, first + 1, "the turn starts where the kept conversation ended");
        let told = format!("(/resume {id})");
        assert!(io.events.iter().any(|e| matches!(e, Event::Note { text, .. } if text.contains(&told))));
    }

    #[test]
    fn a_turn_that_ends_after_the_conversation_was_cleared_is_not_added_to_the_new_one() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut session, during) = session(tmp.path(), None);
        let history = session.history();
        *during.lock().unwrap() = Some(Box::new(move || {
            let mut h = lock(&history);
            h.chat = None;
            h.kept = None;
            h.turns.clear();
            h.generation += 1;
        }));
        let mut io = Recorder::default();
        session.run(CHAT, "A question", &mut io, &Interrupt::default());
        let h = lock(&session.history);
        assert!(h.chat.is_none() && h.turns.is_empty());
        drop(h);
        assert!(io.warnings().join("\n").contains("were not added to the new one"), "{:?}", io.warnings());
    }

    #[test]
    fn two_runs_that_first_save_in_one_second_with_one_number_get_two_conversation_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sessions");
        let one = reserve_id(&dir, 1_700_000_000, 1).unwrap();
        let two = reserve_id(&dir, 1_700_000_000, 1).unwrap();
        let three = reserve_id(&dir, 1_700_000_000, 1).unwrap();
        assert_eq!(one, "1700000000-1");
        assert!(one != two && two != three && one != three, "{one} {two} {three}");
        for id in [&one, &two, &three] {
            assert!(dir.join(format!("{id}.jsonl")).exists());
        }
        assert!(sessions::list(&dir).is_empty(), "a reserved id is not yet a conversation to list");
    }
    #[test]
    fn a_request_begins_with_a_state_of_its_own_and_leaves_none_for_the_next() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut session, _) = session(tmp.path(), None);
        // What one path of an earlier request left set (ADR 0012: it used to be reset in `run_auto` alone).
        let left = request::Request {
            intent: Some(crate::config::TaskIntent::Change),
            publish: crate::engine::Publish::Asked,
            spent: 7,
            carrying: true,
            in_worktree: true,
            led: true,
        };
        session.request = left.clone();
        session.permissions.refused = Some(crate::events::StopKind::Refused);
        let mut io = Recorder::default();
        session.run(CHAT, "hello", &mut io, &Interrupt::default());
        assert_eq!(session.request, request::Request::default());
        assert!(!session.requesting && session.permissions.refused.is_none());
        // A session working for another's request is handed its state and gives it back as the run left it.
        let (_, back) = session.run_within(left.clone(), CHAT, "hello again", &mut io, &Interrupt::default());
        // (The flow takes the intent and the publication it was given: they are its, once.)
        assert_eq!(back, request::Request { intent: None, publish: crate::engine::Publish::No, ..left });
        assert_eq!(session.request, request::Request::default());
        assert!(!session.requesting);
    }
}
