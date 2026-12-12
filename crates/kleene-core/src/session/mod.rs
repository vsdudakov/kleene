//! A session: one project, one model, the tools, the code index and memory,
//! and the chat conversation that continues from message to message.
//! [`spawn`] puts it on a thread driven by commands and answering with events.

mod channel;
pub(crate) mod intake;
mod isolated;
mod plain;
pub mod prompt;
mod routing;
mod stages;
mod task;

pub use channel::{Handle, spawn};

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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// The flow a plain message runs; its conversation lasts the session.
pub const CHAT: &str = "chat";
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
    routed_intent: Option<crate::config::TaskIntent>,
    shared: Shared,
    /// This session's name in the write leases.
    holder: u64,
    tools: ToolRegistry,
    library: Library,
    permissions: Permissions,
    /// The chat conversation, shared with the session that takes over the
    /// main conversation when a run of this one goes to the background.
    history: SharedHistory,
    /// What went wrong while starting (an MCP server that did not start), told at the first command.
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
        for server in crate::mcp::servers_in(&config.settings_files) {
            match crate::mcp::McpClient::start_with_timeout(&server, &config.root, config.limits.shell_timeout) {
                Ok(client) => providers.push(Box::new(client)),
                Err(e) => startup.push(e),
            }
        }
        providers.extend(extra);
        let library = Library::new(config.flow_dirs.clone());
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
            routed_intent: None,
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
        if flow_name == AUTO {
            return self.run_auto(task, io, interrupt);
        }
        let routed = self.routed_intent.is_some();
        let result = if flow_name == plain::PLAIN {
            self.run_plain(task, io, interrupt)
        } else if matches!(flow_name, "fix" | "implement") {
            let prior = self.routed_intent.replace(crate::config::TaskIntent::Change);
            let result = self.run_task(task, flow_name, io, interrupt);
            self.routed_intent = prior;
            result
        } else {
            self.run_with(flow_name, task, None, io, interrupt)
        };
        if !routed && flow_name != CHAT {
            self.remember_routed(task, &result);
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
        let remote_review =
            flow_name == "review" && unit.is_none() && crate::engine::harness::review::named_pull(task).is_some();
        let primitive = if flow_name == "git" || remote_review { "service" } else { flow_name };
        if primitive == "service" && !self.tools.names().iter().any(|name| name.contains("__")) {
            return ended(
                flow_name,
                Status::Stuck,
                "No MCP tools are connected. Configure a client with the capabilities needed for this request in settings.json.",
                io,
            );
        }
        let mut flow = match self.library.flow(primitive, &self.tools.names()) {
            Ok(flow) => flow,
            Err(e) => return failed(flow_name, &e.to_string(), io),
        };
        if flow_name == "git" {
            flow.name = "git".into();
        }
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
        let mut conversation = if flow.name == CHAT {
            lock(&self.history).chat.get_or_insert_with(|| Conversation::new(&system)).clone()
        } else {
            let mut conversation = Conversation::new(&system);
            if self.routed_intent.is_some() && unit.is_none() {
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
        let result = engine.run_with_intent(flow, conversation, &task, self.routed_intent.take());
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
            let mut h = lock(&self.history);
            let chat = h.chat.get_or_insert_with(|| Conversation::new(&system));
            let at = chat.messages().len();
            chat.extend(&conversation.messages()[start..], &conversation.shown);
            h.turns.push(Turn { title, conversation: at, before: result.before.clone() });
            drop(h);
            self.keep(&task, &result);
        }
        result
    }

    /// Writes the chat conversation down after a turn.
    fn keep(&mut self, task: &str, result: &RunResult) {
        let mut h = lock(&self.history);
        let History { chat, kept, turns, .. } = &mut *h;
        let (Some(dir), Some(chat)) = (&self.config.sessions_dir, chat.as_ref()) else { return };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let info = kept.get_or_insert_with(|| SessionInfo {
            id: format!("{now}-{}", self.holder),
            started: now,
            updated: now,
            title: sessions::title_of(task),
            model_calls: 0,
            messages: 0,
        });
        info.updated = now;
        info.model_calls += result.stats.model_calls;
        info.messages = chat.messages().len() - 1;
        let _ = sessions::save(dir, info, &chat.messages()[1..]);
        let turns = serde_json::to_string(&turns).unwrap_or_default();
        let _ = std::fs::write(dir.join(format!("{}.turns.json", info.id)), turns);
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
        let turns = std::fs::read_to_string(dir.join(format!("{}.turns.json", info.id))).ok();
        let mut h = lock(&self.history);
        h.turns = turns.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        h.chat = Some(Conversation::resumed(&system, messages));
        h.kept = Some(info);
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
        let mut restored = std::collections::BTreeSet::new();
        if code {
            for t in undone.iter().rev() {
                for (path, before) in &t.before {
                    let full = self.config.root.join(path);
                    let done = match before {
                        Some(text) => std::fs::write(&full, text).is_ok(),
                        None => std::fs::remove_file(&full).is_ok(),
                    };
                    if done {
                        restored.insert(path.clone());
                    }
                }
            }
        }
        if chat && let (Some(c), Some(first)) = (&mut h.chat, undone.first()) {
            c.truncate(first.conversation);
        }
        drop(h);
        let files = if restored.is_empty() {
            "no files".to_string()
        } else {
            restored.into_iter().collect::<Vec<_>>().join(", ")
        };
        let what = match (code, chat) {
            (true, true) => format!("restored {files} and the conversation"),
            (true, false) => format!("restored {files}"),
            _ => "restored the conversation".into(),
        };
        io.emit(Event::Note { tone: Tone::Info, text: format!("Back to before turn {n}: {what}.") });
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
