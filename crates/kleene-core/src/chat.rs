//! One chat: the person's conversation with the main agent.
//!
//! A [`Chat`] is made from a [`Setup`] (everything it needs from outside, passed in: the core reads no
//! environment of its own) and a [`Frontend`]. Each message of the person's is a turn ([`Chat::say`]). Between
//! turns the person may change the model, the effort or the mode, start a new conversation or resume a kept one.
//!
//! The chat keeps one model and one effort, for the main agent and for every agent it starts.
//!
//! A turn runs on a thread of its own ([`Chat::begin`], [`Chat::finish`]), so that the person may send it to the
//! background while it works ([`Detacher`]): it goes on there as a background agent, and the chat goes on with a
//! new main agent. Each turn's files, as they were before it changed them, are kept for [`Chat::rewind`].

use crate::agent::Agent;
use crate::agents::{Agents, Maker};
use crate::budget::Budget;
use crate::conversation::Conversation;
use crate::events::{Event, Mode, Status, Tone, TurnResult};
use crate::frontend::{Frontend, Tagged};
use crate::gate::{Permissions, rules::Rules};
use crate::hooks::Hooks;
use crate::interrupt::Interrupt;
use crate::mcp::McpTool;
use crate::mcp::servers::Server;
use crate::memory::{Memory, MemoryDirs};
use crate::model::{self, Effort, Model, profile::Profile};
use crate::sandbox::Sandbox;
use crate::sessions::{self, SessionInfo};
use crate::subagents::Subagent;
use crate::tools::{self, Place, Tool, Toolbox};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

/// The system prompt of every agent.
const PROMPT: &str = include_str!("../prompts/agent.md");
/// An agent with nobody there to read its answer before the run ends is told this too.
const ALONE: &str = "Nobody reads your answer before this run ends, so a question in it is never answered: do not stop to ask. Where the request can be read in more than one way, do what its words say, and say in your answer which reading you took.";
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
    /// The endpoint's API key; none for a server that asks for none, and for Claude Code and Codex.
    pub api_key: Option<model::Key>,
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
    /// MCP servers of the program's own (the browser, the artist's tools), beside the person's.
    pub servers: Vec<Server>,
    /// Where the memory blocks are; `None` keeps no memory.
    pub memory: Option<MemoryDirs>,
    /// Nobody reads an answer before the run ends (`kleene run`): a question in an answer is never answered.
    pub alone: bool,
    /// The folders of skills ([`crate::skills`]), the first's winning over a later one's of the same name.
    pub skill_dirs: Vec<PathBuf>,
    /// The folders of the agents of the person's or the project's own ([`crate::subagents`]), the first's winning.
    pub agent_dirs: Vec<PathBuf>,
    /// The folders of flows of one's own ([`crate::flows`]), the first's winning.
    pub flow_dirs: Vec<PathBuf>,
}

pub struct Chat {
    setup: Setup,
    /// The setup, shared with the maker of background agents.
    current: Arc<Mutex<Setup>>,
    frontend: Arc<dyn Frontend>,
    permissions: Arc<Mutex<Permissions>>,
    memory: Option<Memory>,
    /// The MCP tools of the chat's own connections: the main agent's.
    served: Vec<McpTool>,
    agent: Agent,
    agents: Agents,
    conversation: Conversation,
    kept: SessionInfo,
    /// The turns of this conversation, for `/rewind`.
    past: Vec<Past>,
    /// What stops the turn at work (the main agent's).
    stop: Arc<Mutex<Interrupt>>,
}

/// A turn of the conversation, as `/rewind` needs it.
struct Past {
    said: String,
    /// The conversation's length before it.
    messages: usize,
    /// The files it changed (each its full path), as they were before it (`None`: not there).
    touched: BTreeMap<String, Option<String>>,
}

/// A turn at work on its thread.
pub struct Turn {
    text: String,
    before: Conversation,
    frontend: Arc<Tagged>,
    interrupt: Interrupt,
    ended: Receiver<Ended>,
    detach: Sender<Ended>,
}

/// How a turn's thread ends: done (its agent and conversation back), or sent to the background.
enum Ended {
    Done(Box<(Agent, Conversation, TurnResult)>),
    Detached,
}

/// Sends the turn at work to the background.
#[derive(Clone)]
pub struct Detacher(Sender<Ended>);

impl Detacher {
    pub fn detach(&self) {
        let _ = self.0.send(Ended::Detached);
    }
}

impl Turn {
    pub fn detacher(&self) -> Detacher {
        Detacher(self.detach.clone())
    }
}

impl Chat {
    pub fn new(setup: Setup, frontend: Arc<dyn Frontend>) -> Chat {
        let rules = Rules::load(&setup.settings_files);
        let hooks = Hooks::load(&setup.settings_files);
        let permissions = Arc::new(Mutex::new(Permissions::new(rules, hooks)));
        let memory = setup.memory.clone().map(Memory::new);
        let served = connect(&setup, frontend.as_ref());
        // (The setup as it is now: a background agent works with the model and the effort chosen last. It opens
        // its own connections to the servers, on its own thread: two agents never wait for one server.)
        let current = Arc::new(Mutex::new(setup.clone()));
        let make: Arc<Maker> = {
            let (current, permissions, memory) = (Arc::clone(&current), Arc::clone(&permissions), memory.clone());
            Arc::new(move |frontend: &dyn Frontend, kind: Option<&Subagent>| {
                let mut setup = current.lock().unwrap_or_else(PoisonError::into_inner).clone();
                // (An agent of one's own works with its model and effort, its tools and its instructions.)
                if let Some(kind) = kind {
                    setup.model = kind.model.clone().unwrap_or(setup.model);
                    setup.effort = kind.effort.unwrap_or(setup.effort);
                }
                let mut tools = boxed(&connect(&setup, frontend));
                tools.extend(remember(memory.as_ref()));
                let mut agent = make_agent(&setup, &permissions, tools);
                let mut prompt = system_prompt(&setup, memory.as_ref());
                if let Some(kind) = kind {
                    agent.tools.retain(|name| kind.may_use(name));
                    prompt = format!("{prompt}\n\n{}", kind.role(&crate::skills::load(&setup.skill_dirs)));
                }
                (agent, format!("{prompt}\n\n{IN_THE_BACKGROUND}"))
            })
        };
        let agents = Agents::new(make, Arc::clone(&frontend), crate::subagents::load(&setup.agent_dirs));
        let conversation = Conversation::new(&system_prompt(&setup, memory.as_ref()));
        let mut chat = Chat {
            agent: make_agent(&setup, &permissions, Vec::new()),
            setup,
            current,
            frontend,
            permissions,
            memory,
            served,
            agents,
            conversation,
            kept: new_session(),
            past: Vec::new(),
            stop: Arc::new(Mutex::new(Interrupt::default())),
        };
        chat.agent = chat.main_agent();
        if let Some(why) = chat.setup.sandbox.as_ref().and_then(|_| crate::sandbox::missing()) {
            chat.frontend.emit(Event::Note { tone: Tone::Warning, text: why.into() });
        }
        for wrong in crate::flows::load(&chat.setup.flow_dirs).1 {
            chat.frontend.emit(Event::Note { tone: Tone::Warning, text: format!("Not a flow: {wrong}") });
        }
        chat
    }

    /// A main agent: the core's tools, the chat's MCP tools, the background agents' and memory's.
    fn main_agent(&self) -> Agent {
        let mut tools = boxed(&self.served);
        tools.extend(self.agents.tools());
        tools.extend(remember(self.memory.as_ref()));
        tools.push(Box::new(tools::plan::PresentPlan));
        let mut agent = make_agent(&self.setup, &self.permissions, tools);
        agent.ends_turns = true;
        agent
    }

    /// One turn of the main agent on the person's message.
    pub fn say(&mut self, text: &str) -> TurnResult {
        let turn = self.begin(text);
        self.finish(turn).expect("a turn nobody sent to the background ends here")
    }

    /// Starts a turn on the person's message, on a thread of its own.
    pub fn begin(&mut self, text: &str) -> Turn {
        // (The stop made ready when the last turn ended: the person may have raised it already, before this one began.)
        let interrupt = self.stop.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let frontend = Arc::new(Tagged::new(0, Arc::clone(&self.frontend)));
        let before = self.conversation.clone();
        // (The agent and the conversation go to the turn's thread; a stand-in holds their place until they are back.)
        let mut agent = std::mem::replace(&mut self.agent, make_agent(&self.setup, &self.permissions, Vec::new()));
        agent.place.interrupt = interrupt.clone();
        let mut conversation = std::mem::replace(&mut self.conversation, Conversation::new(""));
        let (detach, ended) = mpsc::channel();
        // (An agent of the person's own named with @ is to be given the work, as in Claude Code.)
        let words = crate::subagents::noted(self.agents.kinds(), text);
        let (done, tagged) = (detach.clone(), Arc::clone(&frontend));
        std::thread::spawn(move || {
            let result = agent.turn(&mut conversation, &words, tagged.as_ref());
            let _ = done.send(Ended::Done(Box::new((agent, conversation, result))));
        });
        Turn { text: text.into(), before, frontend, interrupt, ended, detach }
    }

    /// Waits for the turn: how it ended, or `None` when the person sent it to the background, where it goes on
    /// as an agent; the chat then goes on with a new main agent.
    pub fn finish(&mut self, turn: Turn) -> Option<TurnResult> {
        let Turn { text, before, frontend, interrupt, ended, detach: _ } = turn;
        match ended.recv() {
            Ok(Ended::Done(done)) => {
                let (mut agent, conversation, result) = *done;
                self.ready();
                let touched = std::mem::take(&mut agent.tools.touched);
                self.past.push(Past { said: text.clone(), messages: before.messages().len(), touched });
                (self.agent, self.conversation) = (agent, conversation);
                self.keep(&text, &result);
                Some(result)
            }
            Ok(Ended::Detached) | Err(_) => {
                let id = self.agents.adopt(&text, interrupt, Arc::clone(&frontend));
                // (Esc now stops the main agent's next turn, not this one: agent `id` is stopped as the others are.)
                self.ready();
                let agents = self.agents.clone();
                std::thread::spawn(move || {
                    while let Ok(ended) = ended.recv() {
                        if let Ended::Done(done) = ended {
                            let (mut agent, mut conversation, mut result) = *done;
                            while let Some(more) = agents.finish(id, result) {
                                result = agent.turn(&mut conversation, &more, frontend.as_ref());
                            }
                            return;
                        }
                    }
                });
                // (The main agent's own connections: the turn in the background keeps those it works with.)
                self.served = connect(&self.setup, self.frontend.as_ref());
                self.agent = self.main_agent();
                let messages = before.messages().len();
                self.conversation = before;
                self.conversation.push_user(&format!(
                    "{text}\n\n(The person sent this request to the background: it goes on as agent {id}, and \
                     `agent_result` with {id} gives its report.)"
                ));
                self.past.push(Past { said: text, messages, touched: BTreeMap::new() });
                self.frontend.emit(Event::TurnDetached { agent: id });
                None
            }
        }
    }

    /// A new stop for the next turn: a stop of the turn that ended is not one of the next.
    pub fn ready(&self) {
        *self.stop.lock().unwrap_or_else(PoisonError::into_inner) = Interrupt::default();
    }

    /// What stops the main agent's turn: the one at work, or the next.
    pub fn interrupt(&self) -> Stopper {
        Stopper(Arc::clone(&self.stop))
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
    /// Another model; with `endpoint`, of that endpoint (its URL and key), else of the one in use.
    pub fn set_model(&mut self, name: &str, endpoint: Option<(String, Option<model::Key>)>) {
        self.setup.model = name.trim().to_string();
        if let Some((base_url, key)) = endpoint {
            (self.setup.base_url, self.setup.api_key) = (base_url, key);
        }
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
        self.conversation = Conversation::new(&system_prompt(&self.setup, self.memory.as_ref()));
        self.kept = new_session();
        self.past.clear();
    }

    /// The person's messages of this conversation's turns, the first first: what `/rewind` goes back to.
    pub fn turns(&self) -> Vec<String> {
        self.past.iter().map(|p| crate::model::images::readable(&p.said)).collect()
    }

    /// Back to before turn `turn` (counted from 0): the files its turns and the later ones changed as they were
    /// (`code`), the conversation as it was (`chat`). What it did, said.
    pub fn rewind(&mut self, turn: usize, code: bool, chat: bool) -> Result<String, String> {
        if turn >= self.past.len() {
            return Err(format!("There is no turn {}: this conversation has {}.", turn + 1, self.past.len()));
        }
        let (mut failed, mut restored) = (Vec::new(), std::collections::BTreeSet::new());
        if code {
            // (Each file once, as it was before the first of these turns changed it; what could not be put back
            // stays in every turn, to be tried again.)
            let mut earliest: BTreeMap<&String, &Option<String>> = BTreeMap::new();
            for past in &self.past[turn..] {
                for (path, before) in &past.touched {
                    earliest.entry(path).or_insert(before);
                }
            }
            for (path, before) in earliest {
                match tools::files::put_back(std::path::Path::new(path), before.as_deref()) {
                    Ok(()) => drop(restored.insert(path.clone())),
                    Err(e) => failed.push(format!("{path}: {e}")),
                }
            }
            for past in &mut self.past[turn..] {
                past.touched.retain(|path, _| !restored.contains(path));
            }
        }
        if !failed.is_empty() {
            return Err(format!(
                "Not put back: {}. The conversation is as it was; /rewind {} again once that is fixed.",
                failed.join("; "),
                turn + 1
            ));
        }
        if chat {
            self.conversation.truncate(self.past[turn].messages);
            self.past.truncate(turn);
            self.save();
        }
        let mut said = format!("Back to before turn {}", turn + 1);
        if code {
            said.push_str(&format!(": {} file(s) as they were", restored.len()));
        }
        if chat {
            said.push_str(", and the conversation");
        }
        said.push('.');
        Ok(said)
    }

    /// The memory blocks, as they are on disk now.
    pub fn memory(&self) -> String {
        let Some(memory) = &self.memory else { return "Memory is off.".into() };
        let (notes, memory) = (memory.notes(), memory.read());
        let mut shown: Vec<String> =
            memory.blocks().iter().map(|b| format!("{} ({}):\n{}", b.name, b.path.display(), b.text.trim())).collect();
        shown.push(format!("notes ({}):\n{}", notes.dir.display(), notes.index().trim()));
        shown.join("\n\n")
    }

    /// Keeps `text` in memory: the project's block, or the person's own (`everywhere`).
    pub fn remember(&self, text: &str, everywhere: bool) -> Result<String, String> {
        let Some(memory) = &self.memory else { return Err("Memory is off.".into()) };
        let block = if everywhere { "human" } else { "project" };
        memory.change(|memory| memory.add(block, text)).map_err(|e| e.to_string())?;
        Ok(format!("Remembered in {block}: from the next conversation on."))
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
        self.conversation = Conversation::resumed(&system_prompt(&self.setup, self.memory.as_ref()), messages);
        self.kept = info;
        self.past.clear();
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

    /// `/flow` as the person typed it: with no name, the flows listed; with a name and an input, that flow run to
    /// its end, each step's agent in the background, one after another. Only the person runs a flow.
    pub fn flow(&mut self, args: &str) -> TurnResult {
        let (name, input) = args.trim().split_once(char::is_whitespace).unwrap_or((args.trim(), ""));
        let (flows, wrong) = crate::flows::load(&self.setup.flow_dirs);
        if name.is_empty() {
            return self.answer_alone(&crate::flows::listing(&flows, &wrong), true);
        }
        let Some(flow) = flows.into_iter().find(|f| f.name == name) else {
            let listed = crate::flows::listing(&crate::flows::load(&self.setup.flow_dirs).0, &wrong);
            return self.answer_alone(&format!("There is no flow `{name}`.\n\n{listed}"), false);
        };
        let (said, input) = (format!("/flow {name} {}", input.trim()), input.trim().to_string());
        let heading = format!("(I ran my flow `{name}`. What it did:)");
        self.run_for_person(&said, &format!("Flow({name})"), &heading, |agents, stop| {
            crate::flows::run(&flow, &input, agents, stop)
        })
    }

    /// Work the person asked for by name (a flow), shown as a turn of the main agent's place:
    /// `work` with the background agents and the turn's stop (Esc), its report the answer. The conversation keeps
    /// what it did under `heading`, for the next message, and `/rewind` can take it back.
    fn run_for_person(
        &mut self,
        said: &str,
        title: &str,
        heading: &str,
        work: impl FnOnce(&Agents, &Interrupt) -> Result<String, String>,
    ) -> TurnResult {
        let interrupt = self.stop.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let frontend = Tagged::new(0, Arc::clone(&self.frontend));
        let started = std::time::Instant::now();
        let turn = format!("run-{}", now());
        frontend.emit(Event::TurnStarted { turn: turn.clone() });
        frontend.emit(Event::ToolStarted { title: title.to_string() });
        let ran = work(&self.agents, &interrupt);
        self.ready();
        let view = tools::View::Summary(if ran.is_ok() { "Done".into() } else { "Stopped".into() });
        frontend.emit(Event::ToolFinished { title: title.to_string(), ok: ran.is_ok(), view });
        let (ok, report) = match ran {
            Ok(report) => (true, report),
            Err(report) => (false, report),
        };
        // (A turn of its own for /rewind: going back to before it takes its report out of the conversation. The
        // files its agents changed are theirs, as a background agent's are.)
        let messages = self.conversation.messages().len();
        self.past.push(Past { said: said.to_string(), messages, touched: BTreeMap::new() });
        self.conversation.push_user(&format!("{said}\n\n{heading}\n\n{report}"));
        if self.kept.title.is_empty() {
            self.kept.title = sessions::title_of(said);
        }
        self.save();
        if !interrupt.is_raised() {
            crate::agent::turn_ended(&self.permissions, &self.setup.root, &interrupt, &frontend);
        }
        Self::finish_alone(&frontend, turn, ok, report, started)
    }

    /// An answer kleene gives itself, with no model (a list, a usage), shown as a turn.
    fn answer_alone(&mut self, answer: &str, ok: bool) -> TurnResult {
        let frontend = Tagged::new(0, Arc::clone(&self.frontend));
        let turn = format!("run-{}", now());
        frontend.emit(Event::TurnStarted { turn: turn.clone() });
        Self::finish_alone(&frontend, turn, ok, answer.to_string(), std::time::Instant::now())
    }

    fn finish_alone(
        frontend: &Tagged,
        turn: String,
        ok: bool,
        answer: String,
        started: std::time::Instant,
    ) -> TurnResult {
        frontend.emit(Event::Answer { text: answer.clone() });
        let result = TurnResult {
            turn,
            status: if ok { Status::Done } else { Status::Failed },
            stop: None,
            reason: (!ok).then(|| answer.lines().next().unwrap_or_default().to_string()),
            answer,
            files_changed: Vec::new(),
            stats: crate::events::Stats { elapsed_ms: started.elapsed().as_millis() as u64, ..Default::default() },
        };
        frontend.emit(Event::TurnFinished { result: result.clone() });
        result
    }

    /// Writes the conversation down after a turn, to be resumed.
    fn keep(&mut self, text: &str, result: &TurnResult) {
        if self.setup.sessions_dir.is_none() {
            return;
        }
        if self.kept.title.is_empty() {
            self.kept.title = sessions::title_of(text);
        }
        self.kept.model_calls += result.stats.model_calls;
        self.save();
    }

    /// Writes the conversation down as it is now.
    fn save(&mut self) {
        let Some(dir) = &self.setup.sessions_dir else { return };
        self.kept.updated = now();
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
    (model::open(&setup.base_url, setup.api_key.as_ref(), &setup.model, profile), max_tokens, replay)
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
    let skills = crate::skills::load(&setup.skill_dirs);
    if skills.iter().any(|s| s.by_model) {
        all.push(Box::new(crate::skills::SkillTool(skills)));
    }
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
            request: String::new(),
        },
        permissions: Arc::clone(permissions),
        ends_turns: false,
    }
}

/// The prompt, then the project's place and instructions, then what memory keeps.
fn system_prompt(setup: &Setup, memory: Option<&Memory>) -> String {
    let mut prompt = format!("{PROMPT}\nThe project is at {}.", setup.root.display());
    if let Some(scratch) = crate::process::scratch() {
        prompt.push_str(&format!(
            " Scratch files (a script run once, a dump) go in {}, a folder of this session's own (`$TMPDIR`): never in \
             `/tmp`, which other programs share, nor in the project.",
            scratch.display()
        ));
    }
    if setup.alone {
        prompt.push_str("\n\n");
        prompt.push_str(ALONE);
    }
    let instructions = crate::instructions::section(&setup.instructions, &setup.root, setup.budget.instructions_chars);
    let remembered = memory.map(Memory::prompt_section);
    let skills = Some(crate::skills::prompt_section(&crate::skills::load(&setup.skill_dirs)));
    for section in [Some(instructions), skills, remembered].into_iter().flatten().filter(|s| !s.trim().is_empty()) {
        prompt.push_str("\n\n");
        prompt.push_str(&section);
    }
    prompt
}

/// The `remember` and `recall` tools, when there is memory.
fn remember(memory: Option<&Memory>) -> Vec<Box<dyn Tool>> {
    let Some(memory) = memory else { return Vec::new() };
    vec![Box::new(tools::memory::Remember(memory.clone())), Box::new(tools::memory::Recall(memory.notes()))]
}

/// The MCP tools of the setup's servers, on connections of their own; what fails is said.
fn connect(setup: &Setup, frontend: &dyn Frontend) -> Vec<McpTool> {
    let (served, errors) = crate::mcp::connect(&servers(setup), &setup.root);
    for error in errors {
        frontend.emit(Event::Note { tone: Tone::Warning, text: format!("MCP server not connected: {error}") });
    }
    served
}

fn boxed(served: &[McpTool]) -> Vec<Box<dyn Tool>> {
    served.iter().map(|t| Box::new(t.clone()) as Box<dyn Tool>).collect()
}

/// Stops the main agent's turn at work, whichever it is.
#[derive(Clone)]
pub struct Stopper(Arc<Mutex<Interrupt>>);

impl Stopper {
    pub fn raise(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).raise();
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn new_session() -> SessionInfo {
    let started = now();
    let id = format!("{started}-{}", std::process::id());
    SessionInfo { id, started, updated: started, title: String::new(), model_calls: 0, messages: 0 }
}

#[cfg(test)]
pub(crate) fn setup_for_tests(root: &std::path::Path, base_url: &str) -> Setup {
    Setup {
        root: root.into(),
        model: "test".into(),
        base_url: base_url.into(),
        api_key: None,
        effort: Effort::Medium,
        mode: Mode::Auto,
        budget: Budget::default(),
        settings_files: Vec::new(),
        instructions: Vec::new(),
        sessions_dir: None,
        sandbox: None,
        servers: Vec::new(),
        memory: None,
        alone: false,
        skill_dirs: Vec::new(),
        agent_dirs: Vec::new(),
        flow_dirs: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Answer, Status};
    use crate::frontend::Question;
    use crate::model::{Delta, ModelError, Reply, Request, ToolCall};
    use serde_json::json;
    use std::time::Duration;

    /// A model that gives these replies in order; with `gate`, each call first waits for the gate to open.
    struct Script {
        replies: Mutex<Vec<Reply>>,
        gate: Option<Arc<(Mutex<bool>, std::sync::Condvar)>>,
    }

    impl Model for Script {
        fn name(&self) -> &'static str {
            "script"
        }
        fn complete(&self, _: &Request<'_>, _: &Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
            if let Some(gate) = &self.gate {
                let (open, changed) = &**gate;
                let mut open = open.lock().unwrap();
                while !*open {
                    open = changed.wait(open).unwrap();
                }
            }
            let mut replies = self.replies.lock().unwrap();
            Ok(if replies.is_empty() {
                Reply { content: "done".into(), ..Reply::default() }
            } else {
                replies.remove(0)
            })
        }
    }

    struct Person;

    impl Frontend for Person {
        fn emit(&self, _: Event) {}
        fn ask(&self, _: Question) -> Answer {
            Answer::Yes
        }
        fn mode(&self) -> Mode {
            Mode::Auto
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
    }

    fn chat(root: &std::path::Path, script: Script) -> Chat {
        let setup = setup_for_tests(root, "http://127.0.0.1:9/v1");
        let mut chat = Chat::new(setup, Arc::new(Person));
        chat.agent.model = Arc::new(script);
        chat
    }

    fn write(path: &str, content: &str) -> Reply {
        let arguments = json!({"path": path, "content": content}).to_string();
        Reply { tool_calls: vec![ToolCall { id: "1".into(), name: "write".into(), arguments }], ..Reply::default() }
    }

    fn edit(path: &str, old: &str, new: &str) -> Reply {
        let arguments = json!({"path": path, "old": old, "new": new}).to_string();
        Reply { tool_calls: vec![ToolCall { id: "1".into(), name: "edit".into(), arguments }], ..Reply::default() }
    }

    #[test]
    fn rewind_puts_back_the_files_and_the_conversation_of_the_turns_from_that_one_on() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "old").unwrap();
        let replies =
            vec![edit("a.txt", "old", "one"), Reply::default(), edit("a.txt", "one", "two"), write("b.txt", "new")];
        let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
        chat.say("first");
        chat.say("second");
        let read = |name: &str| std::fs::read_to_string(tmp.path().join(name)).ok();
        assert_eq!((read("a.txt").as_deref(), read("b.txt").as_deref()), (Some("two"), Some("new")));
        assert_eq!(chat.turns(), ["first", "second"]);
        let after_first = chat.past[1].messages;
        chat.rewind(1, true, true).unwrap();
        assert_eq!((read("a.txt").as_deref(), read("b.txt")), (Some("one"), None), "b.txt was not there before");
        assert_eq!((chat.conversation.messages().len(), chat.turns().len()), (after_first, 1));
        chat.rewind(0, true, false).unwrap();
        assert_eq!(read("a.txt").as_deref(), Some("old"));
        assert_eq!(chat.turns().len(), 1, "only the code: the conversation stays");
        assert!(chat.rewind(5, true, true).is_err());
    }

    #[test]
    fn a_file_made_and_then_edited_is_gone_after_rewinding_both_turns() {
        let tmp = tempfile::tempdir().unwrap();
        let replies = vec![write("c.txt", "one"), Reply::default(), edit("c.txt", "one", "two")];
        let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
        chat.say("make it");
        chat.say("change it");
        assert_eq!(std::fs::read_to_string(tmp.path().join("c.txt")).unwrap(), "two");
        chat.rewind(0, true, true).unwrap();
        assert!(!tmp.path().join("c.txt").exists());
    }

    #[test]
    fn a_change_that_failed_is_not_undone_by_rewind() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "kept").unwrap();
        // (`write` refuses a file that is there, and `edit` finds no "nothing" in it.)
        let replies = vec![write("a.txt", "new"), edit("a.txt", "nothing", "x")];
        let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
        chat.say("try");
        assert!(chat.past[0].touched.is_empty());
        chat.rewind(0, true, true).unwrap();
        assert_eq!(std::fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "kept");
    }

    #[test]
    fn a_turn_sent_to_the_background_goes_on_as_an_agent_and_the_chat_is_free() {
        let tmp = tempfile::tempdir().unwrap();
        let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let script = Script { replies: Mutex::new(Vec::new()), gate: Some(Arc::clone(&gate)) };
        let mut chat = chat(tmp.path(), script);
        let turn = chat.begin("a long task");
        turn.detacher().detach();
        assert!(chat.finish(turn).is_none(), "the chat does not wait for it");
        let said = chat.conversation.messages().last().unwrap()["content"].as_str().unwrap().to_string();
        assert!(said.starts_with("a long task") && said.contains("agent 1"), "{said}");
        // (Esc now stops the main agent's next turn, not the one in the background.)
        chat.interrupt().raise();
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        let result = chat.agents().result(1, true, Duration::from_secs(10), &Interrupt::default()).unwrap().unwrap();
        assert_eq!((result.status, result.answer.as_str()), (Status::Done, "done"));
    }
}
