//! One chat: the person's conversation with the main agent.
//!
//! A [`Chat`] is made from a [`Setup`] (everything it needs from outside, passed in: the core reads no
//! environment of its own) and a [`Frontend`]. Each message of the person's is a turn ([`Chat::say`]). Between
//! turns the person may change the model, the effort or the mode, start a new conversation or resume a kept one.
//!
//! The chat keeps one model and one effort, for the main agent and for every agent it starts.

use crate::agent::Agent;
use crate::agents::{Agents, Maker};
use crate::budget::Budget;
use crate::conversation::Conversation;
use crate::events::{Event, Mode, Tone, TurnResult};
use crate::frontend::Frontend;
use crate::gate::{Permissions, rules::Rules};
use crate::hooks::Hooks;
use crate::interrupt::Interrupt;
use crate::mcp::McpTool;
use crate::mcp::servers::Server;
use crate::model::{self, Effort, Model, profile::Profile};
use crate::sandbox::Sandbox;
use crate::sessions::{self, SessionInfo};
use crate::tools::{self, Place, Tool, Toolbox};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// The system prompt of every agent.
const PROMPT: &str = include_str!("../prompts/agent.md");
/// A background agent is told this too.
const IN_THE_BACKGROUND: &str = "You work in the background for another agent, on the task you are given. Your last answer is your report to it: what you did, what you found, with file paths, and what is left.";
/// The most tokens a reply may take when the model's profile names no limit.
const REPLY_TOKENS: u32 = 16_384;

/// Everything a chat needs from outside.
#[derive(Clone, Debug)]
pub struct Setup {
    /// The project's folder.
    pub root: PathBuf,
    /// The model: `claude[:model]`, `codex[:model]`, or a model of the endpoint at `base_url`.
    pub model: String,
    pub base_url: String,
    pub effort: Effort,
    pub mode: Mode,
    pub budget: Budget,
    /// The person's settings files, theirs first, then the project's: permission rules, hooks, MCP servers, model
    /// profiles. "Always" writes to the last.
    pub settings_files: Vec<PathBuf>,
    /// The project's instruction files (AGENTS.md, CLAUDE.md), in order.
    pub instructions: Vec<PathBuf>,
    /// Where conversations are kept for resuming; `None` keeps none.
    pub sessions_dir: Option<PathBuf>,
    /// Where commands run sandboxed; `None`: as they are.
    pub sandbox: Option<Sandbox>,
    /// MCP servers of the program's own (the browser, the workflows), beside the person's.
    pub servers: Vec<Server>,
}

pub struct Chat {
    setup: Setup,
    /// The setup, shared with the maker of background agents.
    current: Arc<Mutex<Setup>>,
    frontend: Arc<dyn Frontend>,
    permissions: Arc<Mutex<Permissions>>,
    agent: Agent,
    agents: Agents,
    conversation: Conversation,
    kept: SessionInfo,
}

impl Chat {
    pub fn new(setup: Setup, frontend: Arc<dyn Frontend>) -> Chat {
        let rules = Rules::load(&setup.settings_files);
        let hooks = Hooks::load(&setup.settings_files);
        let permissions = Arc::new(Mutex::new(Permissions::new(rules, hooks)));
        let (served, errors) = crate::mcp::connect(&servers(&setup), &setup.root);
        for error in errors {
            frontend.emit(Event::Note { tone: Tone::Warning, text: format!("MCP server not connected: {error}") });
        }
        let boxed =
            |served: &[McpTool]| served.iter().map(|t| Box::new(t.clone()) as Box<dyn Tool>).collect::<Vec<_>>();
        // (The setup as it is now: a background agent works with the model and the effort chosen last.)
        let current = Arc::new(Mutex::new(setup.clone()));
        let make: Arc<Maker> = {
            let (current, permissions, served) = (Arc::clone(&current), Arc::clone(&permissions), served.clone());
            Arc::new(move || {
                let setup = current.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                let agent = make_agent(&setup, &permissions, boxed(&served));
                (agent, format!("{}\n\n{IN_THE_BACKGROUND}", system_prompt(&setup)))
            })
        };
        let agents = Agents::new(make, Arc::clone(&frontend));
        let mut tools = boxed(&served);
        tools.extend(agents.tools());
        let agent = make_agent(&setup, &permissions, tools);
        let conversation = Conversation::new(&system_prompt(&setup));
        Chat { setup, current, frontend, permissions, agent, agents, conversation, kept: new_session() }
    }

    /// One turn of the main agent on the person's message.
    pub fn say(&mut self, text: &str) -> TurnResult {
        self.agent.place.interrupt.reset();
        let frontend = Arc::clone(&self.frontend);
        let result = self.agent.turn(&mut self.conversation, text, frontend.as_ref());
        self.keep(text, &result);
        result
    }

    /// Raised to stop the turn in progress.
    pub fn interrupt(&self) -> Interrupt {
        self.agent.place.interrupt.clone()
    }

    pub fn settings(&self) -> Event {
        Event::Settings { mode: self.frontend.mode(), effort: self.agent.effort, model: self.setup.model.clone() }
    }

    pub fn set_effort(&mut self, effort: Effort) {
        self.setup.effort = effort;
        self.agent.effort = effort;
        self.share();
    }

    /// Another model, for this agent's next turns and the agents it starts.
    pub fn set_model(&mut self, name: &str) {
        self.setup.model = name.trim().to_string();
        let (model, max_tokens, replay) = open_model(&self.setup);
        (self.agent.model, self.agent.max_tokens, self.agent.replay_reasoning) = (model, max_tokens, replay);
        self.share();
    }

    /// The setup the background agents start from: this one.
    fn share(&self) {
        *self.current.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = self.setup.clone();
    }

    /// A new conversation.
    pub fn clear(&mut self) {
        self.conversation = Conversation::new(&system_prompt(&self.setup));
        self.kept = new_session();
    }

    /// Continues a kept conversation (`None`: the most recent); false when there is none.
    pub fn resume(&mut self, id: Option<&str>) -> bool {
        let Some(dir) = &self.setup.sessions_dir else { return false };
        let id = match id {
            Some(id) => id.to_string(),
            None => match sessions::list(dir).into_iter().next() {
                Some(info) => info.id,
                None => return false,
            },
        };
        let Some((info, messages)) = sessions::load(dir, &id) else { return false };
        self.conversation = Conversation::resumed(&system_prompt(&self.setup), messages);
        self.kept = info;
        true
    }

    /// The kept conversations, the latest first.
    pub fn sessions(&self) -> Vec<SessionInfo> {
        self.setup.sessions_dir.as_deref().map(sessions::list).unwrap_or_default()
    }

    pub fn describe_permissions(&self) -> String {
        self.permissions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).rules.describe()
    }

    pub fn agents(&self) -> &Agents {
        &self.agents
    }

    /// Writes the conversation down after a turn, to be resumed.
    fn keep(&mut self, text: &str, result: &TurnResult) {
        let Some(dir) = &self.setup.sessions_dir else { return };
        if self.kept.title.is_empty() {
            self.kept.title = sessions::title_of(text);
        }
        self.kept.updated = now();
        self.kept.model_calls += result.stats.model_calls;
        self.kept.messages = self.conversation.messages().len();
        if let Err(e) = sessions::save(dir, &self.kept, self.conversation.messages()) {
            self.frontend
                .emit(Event::Note { tone: Tone::Warning, text: format!("The conversation was not kept: {e}") });
        }
    }
}

/// The servers of the person's settings and of the program, the program's own first.
fn servers(setup: &Setup) -> Vec<Server> {
    let mut all = setup.servers.clone();
    for server in crate::mcp::servers::servers_in(&setup.settings_files) {
        all.retain(|s| s.name != server.name);
        all.push(server);
    }
    all
}

fn open_model(setup: &Setup) -> (Arc<dyn Model>, u32, bool) {
    let profile = Profile::load(&setup.settings_files, &setup.model);
    let (max_tokens, replay) = (profile.max_tokens.unwrap_or(REPLY_TOKENS), profile.replay_reasoning);
    (model::open(&setup.base_url, &setup.model, profile), max_tokens, replay)
}

/// An agent with the core's tools and `more`.
fn make_agent(setup: &Setup, permissions: &Arc<Mutex<Permissions>>, more: Vec<Box<dyn Tool>>) -> Agent {
    let mut all: Vec<Box<dyn Tool>> = vec![
        Box::new(tools::files::Read),
        Box::new(tools::files::Edit),
        Box::new(tools::files::Write),
        Box::new(tools::search::Glob),
        Box::new(tools::search::Grep),
        Box::new(tools::shell::Shell { sandbox: setup.sandbox.clone() }),
        Box::new(tools::web::Fetch::default()),
        Box::new(tools::todo::Todo),
    ];
    all.extend(more);
    let (model, max_tokens, replay_reasoning) = open_model(setup);
    Agent {
        model,
        effort: setup.effort,
        max_tokens,
        replay_reasoning,
        tools: Toolbox::new(all),
        place: Place {
            root: setup.root.clone(),
            interrupt: Interrupt::default(),
            budget: setup.budget,
            model: String::new(),
            effort: Effort::Medium,
        },
        permissions: Arc::clone(permissions),
    }
}

/// The prompt, then the project's place and instructions.
fn system_prompt(setup: &Setup) -> String {
    let mut prompt = format!("{PROMPT}\nThe project is at {}.", setup.root.display());
    let instructions = crate::instructions::section(&setup.instructions, &setup.root, setup.budget.instructions_chars);
    if !instructions.is_empty() {
        prompt.push_str("\n\n");
        prompt.push_str(&instructions);
    }
    prompt
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn new_session() -> SessionInfo {
    let started = now();
    let id = format!("{started}-{}", std::process::id());
    SessionInfo { id, started, updated: started, title: String::new(), model_calls: 0, messages: 0 }
}
