//! A session: one project, one model, the tools, the code index and memory,
//! and the chat conversation that continues from message to message.
//! [`spawn`] puts it on a thread driven by commands and answering with events.

mod channel;
pub mod prompt;
mod shape;

pub use channel::{Handle, spawn};

use crate::code_index::{AstIndex, CodeIndex};
use crate::config::{Config, Mode};
use crate::conversation::Conversation;
use crate::engine::{Engine, Io, Permissions};
use crate::events::{Command, Event, RunResult, Stats, Status, Tone};
use crate::flow::Library;
use crate::interrupt::Interrupt;
use crate::memory::MemoryStore;
use crate::model::Model;
use crate::model::http::HttpModel;
use crate::tools::builtin::Builtin;
use crate::tools::{ToolProvider, ToolRegistry};
use std::sync::{Arc, Mutex};

/// The flow a plain message runs; its conversation lasts the session.
pub const CHAT: &str = "chat";

pub struct Session {
    config: Config,
    model: Box<dyn Model>,
    tools: ToolRegistry,
    index: Arc<dyn CodeIndex>,
    memory: Arc<Mutex<MemoryStore>>,
    library: Library,
    permissions: Permissions,
    chat: Option<Conversation>,
    /// The repository map, read once per session.
    repo_map: Option<String>,
}

impl Session {
    /// A session on the configured endpoint, with `ast-index` brought up to
    /// date in the background and the built-in tools plus `extra` providers.
    pub fn new(config: Config, extra: Vec<Box<dyn ToolProvider>>) -> Session {
        let model = Box::new(HttpModel::new(&config.endpoint.base_url, &config.endpoint.model));
        let index: Arc<dyn CodeIndex> = Arc::new(AstIndex::prepare(&config.root));
        Session::with_parts(config, model, index, extra)
    }

    /// A session on a model and an index of the caller's.
    pub fn with_parts(
        config: Config,
        model: Box<dyn Model>,
        index: Arc<dyn CodeIndex>,
        extra: Vec<Box<dyn ToolProvider>>,
    ) -> Session {
        let memory = Arc::new(Mutex::new(MemoryStore::open(&config.memory)));
        let builtin = Builtin::new(
            config.root.clone(),
            config.protect.clone(),
            config.limits,
            config.budget,
            Arc::clone(&index),
            Arc::clone(&memory),
        );
        let mut providers: Vec<Box<dyn ToolProvider>> = vec![Box::new(builtin)];
        providers.extend(extra);
        let library = Library::new(config.flow_dirs.clone());
        Session {
            config,
            model,
            tools: ToolRegistry::new(providers),
            index,
            memory,
            library,
            permissions: Permissions::default(),
            chat: None,
            repo_map: None,
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn flows(&self) -> Vec<String> {
        self.library.flow_names()
    }

    pub fn settings(&self, mode: Mode) -> Event {
        Event::Settings { mode, effort: self.config.effort, model: self.model.name().to_string() }
    }

    /// Carries out one command; a run's events and questions go through `io`.
    pub fn handle(&mut self, command: Command, io: &mut dyn Io, interrupt: &Interrupt) {
        match command {
            Command::Start { flow, task } => {
                self.run(&flow, &task, io, interrupt);
            }
            Command::SetEffort { effort } => {
                self.config.effort = effort;
                let mode = io.mode();
                io.emit(self.settings(mode));
            }
            Command::SetModel { model } => {
                self.config.endpoint.model.clone_from(&model);
                self.model = Box::new(HttpModel::new(&self.config.endpoint.base_url, &model));
                let mode = io.mode();
                io.emit(self.settings(mode));
            }
            Command::Clear => {
                self.chat = None;
                io.emit(Event::Note { tone: Tone::Info, text: "Started a new conversation.".into() });
            }
            Command::ShowMemory => io.emit(Event::Note { tone: Tone::Info, text: self.memory_text() }),
            Command::ListModels => io.emit(self.models_note()),
            Command::SetMode { .. } | Command::Answer { .. } | Command::Cancel | Command::Shutdown => {}
        }
    }

    /// Runs a flow to its end. The chat flow continues the session's
    /// conversation; any other starts a conversation of its own.
    pub fn run(&mut self, flow_name: &str, task: &str, io: &mut dyn Io, interrupt: &Interrupt) -> RunResult {
        interrupt.reset();
        let flow = match self.library.flow(flow_name, &self.tools.names()) {
            Ok(flow) => flow,
            Err(e) => return failed(flow_name, &e.to_string(), io),
        };
        let task = if io.mode() == Mode::Plan {
            format!("{}\n\n{task}", self.library.fragment("plan.md").unwrap_or_default().trim())
        } else {
            task.to_string()
        };
        let memory = match self.memory.lock() {
            Ok(memory) => memory.clone(),
            Err(_) => return failed(flow_name, "memory is unavailable", io),
        };
        let root = &self.config.root;
        let repo_map = self.repo_map.get_or_insert_with(|| prompt::repo_map(root));
        let system = prompt::system_prompt(&flow, &self.library, &memory, repo_map);
        let mut own = None;
        let conversation = if flow.name == CHAT {
            self.chat.get_or_insert_with(|| Conversation::new(&system))
        } else {
            own.insert(Conversation::new(&system))
        };
        let mut engine = Engine {
            model: self.model.as_ref(),
            tools: &mut self.tools,
            index: self.index.as_ref(),
            memory: &memory,
            library: &self.library,
            config: &self.config,
            io,
            permissions: &mut self.permissions,
            interrupt,
        };
        engine.run(&flow, conversation, &task)
    }

    fn memory_text(&self) -> String {
        let Ok(memory) = self.memory.lock() else { return "Memory is unavailable.".into() };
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

    fn models_note(&self) -> Event {
        let endpoint = HttpModel::new(&self.config.endpoint.base_url, &self.config.endpoint.model);
        match endpoint.list() {
            Ok(models) => Event::Note {
                tone: Tone::Info,
                text: format!("Model: {}\nServed: {}", self.model.name(), models.join(", ")),
            },
            Err(e) => Event::Note { tone: Tone::Error, text: e.to_string() },
        }
    }
}

fn failed(flow: &str, why: &str, io: &mut dyn Io) -> RunResult {
    let result = RunResult {
        run: String::new(),
        flow: flow.to_string(),
        status: Status::Failed,
        reason: Some(why.to_string()),
        summary: String::new(),
        answer: String::new(),
        files_changed: Vec::new(),
        stats: Stats::default(),
    };
    io.emit(Event::RunFinished { result: result.clone() });
    result
}
