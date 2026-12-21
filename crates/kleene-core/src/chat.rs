//! One chat: the person's conversation with the main agent.
//!
//! A [`Chat`] is made from a [`Setup`] (everything it needs from outside, passed in: the core reads no
//! environment of its own) and a [`Frontend`]. Each message of the person's is a turn ([`Chat::say`]). Between
//! turns the person may change the model, the effort or the mode, start a new conversation or resume a kept one.
//!
//! The chat keeps one model and one effort, for the main agent and for every agent it starts.
//!
//! What a turn waits on the person may send to the background while the turn goes on ([`Chat::background`]).
//! Each turn's files, as they were before it changed them, are kept for [`Chat::rewind`].

use crate::agent::Agent;
use crate::agents::{Agents, Maker};
use crate::background::Background;
use crate::budget::Budget;
use crate::conversation::Conversation;
use crate::events::{Event, Mode, Status, Stop, Tone, TurnResult};
use crate::frontend::{Frontend, Tagged};
use crate::gate::{Permissions, rules::Rules};
use crate::hooks::Hooks;
use crate::interrupt::Interrupt;
use crate::limits::Limits;
use crate::mcp::McpTool;
use crate::mcp::servers::Server;
use crate::memory::{Memory, MemoryDirs};
use crate::model::{self, Effort, Model, profile::Profile};
use crate::sandbox::Sandbox;
use crate::sessions::{self, SessionInfo};
use crate::subagents::Subagent;
use crate::tools::{self, Place, Tool, Toolbox};
use crate::touched::{self, Touched};
use std::path::PathBuf;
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
    /// Where the agents search the web; `None`: they have no `web_search`.
    pub search: Option<tools::web::Search>,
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
    /// The models that take over, in order, when `model` is not there ([`model::fallback`]).
    pub fallback: Vec<String>,
    /// The most model calls the work on one message may take, the background agents' too ([`crate::limits`]);
    /// `None`: as many as it needs.
    pub max_turns: Option<u32>,
    /// The most dollars the chat's model calls may cost, by what they say they cost; `None`: no budget.
    pub max_budget_usd: Option<f64>,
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
    background: Background,
    /// What the background agents' tools changed: no part of the main agent's turns, for `/rewind`.
    others: touched::Others,
    conversation: Conversation,
    kept: SessionInfo,
    /// The turns of this conversation, for `/rewind`.
    past: Vec<Past>,
    /// The turns a rewind would take back, and the files changed since that the person was told it would overwrite,
    /// as they were then: asked for the same again, it does.
    warned: Option<Warned>,
    /// What stops the turn at work (the main agent's).
    stop: Arc<Mutex<Interrupt>>,
    /// The limits of the setup, counted for the main agent and the background agents together.
    limits: Option<Arc<Limits>>,
}

type Warned = (Vec<Arc<touched::Turn>>, Vec<(PathBuf, touched::State)>);

/// A turn of the conversation, as `/rewind` needs it.
struct Past {
    said: String,
    /// The conversation's length before it.
    messages: usize,
    /// The files it changed, as they were before it.
    touched: Arc<touched::Turn>,
}

impl Chat {
    pub fn new(setup: Setup, frontend: Arc<dyn Frontend>) -> Chat {
        let rules = Rules::load(&setup.settings_files);
        let hooks = Hooks::load(&setup.settings_files);
        let mut asked = Permissions::new(rules, hooks);
        asked.asks = setup.sessions_dir.as_ref().map(|dir| dir.join("asks.jsonl"));
        let permissions = Arc::new(Mutex::new(asked));
        let memory = setup.memory.clone().map(Memory::new);
        let served = connect(&setup, frontend.as_ref());
        // (The setup as it is now: a background agent works with the model and the effort chosen last. It has
        // its own connections to the servers, each opened when it first calls a tool of the server: two agents
        // never wait for one server, and an agent that uses none starts none.)
        let current = Arc::new(Mutex::new(setup.clone()));
        let others = touched::Others::default();
        let limits = (setup.max_turns.is_some() || setup.max_budget_usd.is_some())
            .then(|| Arc::new(Limits::new(setup.max_turns, setup.max_budget_usd)));
        let make: Arc<Maker> = {
            let (current, permissions, memory) = (Arc::clone(&current), Arc::clone(&permissions), memory.clone());
            let (others, served, limits) = (others.clone(), served.clone(), limits.clone());
            Arc::new(move |frontend: &dyn Frontend, kind: Option<&Subagent>| {
                let mut setup = current.lock().unwrap_or_else(PoisonError::into_inner).clone();
                // (An agent of one's own works with its model and effort, its tools and its instructions.)
                if let Some(kind) = kind {
                    setup.model = kind.model.clone().unwrap_or(setup.model);
                    setup.effort = kind.effort.unwrap_or(setup.effort);
                    if !kind.fallback.is_empty() {
                        setup.fallback.clone_from(&kind.fallback);
                    }
                }
                let mut tools = boxed(&crate::mcp::afresh(&served));
                tools.extend(remember(memory.as_ref()));
                let mut agent = make_agent(&setup, &permissions, tools, false);
                agent.limits.clone_from(&limits);
                // (An agent with a model of its own: whether that one says its cost was not said at the start.)
                if let Some(why) = kind.and_then(|kind| kind.model.as_ref()).and_then(|_| untold(&setup, &agent)) {
                    frontend.emit(Event::Note { tone: Tone::Warning, text: why });
                }
                agent.tools.touched.note_in(&others);
                let mut prompt = system_prompt(&setup, memory.as_ref());
                // (A kind with no name only sets the model: a flow's state over the general agent.)
                if let Some(kind) = kind.filter(|kind| !kind.name.is_empty()) {
                    agent.tools.retain(|name| kind.may_use(name));
                    prompt = format!("{prompt}\n\n{}", kind.role(&crate::skills::load(&setup.skill_dirs)));
                }
                (agent, format!("{prompt}\n\n{IN_THE_BACKGROUND}"))
            })
        };
        let agents = Agents::new(make, Arc::clone(&frontend), crate::subagents::load(&setup.agent_dirs));
        let conversation = Conversation::new(&system_prompt(&setup, memory.as_ref()));
        let mut chat = Chat {
            agent: make_agent(&setup, &permissions, Vec::new(), true),
            setup,
            current,
            frontend,
            permissions,
            memory,
            served,
            background: Background::new(agents.clone(), 0),
            agents,
            others,
            conversation,
            kept: new_session(),
            past: Vec::new(),
            warned: None,
            stop: Arc::new(Mutex::new(Interrupt::default())),
            limits,
        };
        chat.agent = chat.main_agent();
        if let Some(why) = untold(&chat.setup, &chat.agent) {
            chat.frontend.emit(Event::Note { tone: Tone::Warning, text: why });
        }
        let said = || crate::sandbox::missing().or_else(crate::sandbox::limits);
        if let Some(why) = chat.setup.sandbox.as_ref().and_then(|_| said()) {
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
        let mut agent = make_agent(&self.setup, &self.permissions, tools, true);
        agent.ends_turns = true;
        agent.limits.clone_from(&self.limits);
        agent.place.background = Some(self.background.clone());
        // (Not for `kleene run`, which ends with its answer, nor for background agents: nobody rewinds their turns.)
        if !self.setup.alone {
            agent.tools.touched.watch(&self.setup.root, self.setup.sandbox.clone());
            agent.tools.touched.beside(&self.others);
        }
        agent
    }

    /// One turn of the main agent on the person's message.
    pub fn say(&mut self, text: &str) -> TurnResult {
        self.new_message();
        self.turn_on(text, None)
    }

    /// A message of the person's begins: its work has all the model calls one may take ([`Setup::max_turns`]). (A
    /// background agent's report is no message of theirs: the turn on it goes on counting.)
    fn new_message(&self) {
        if let Some(limits) = &self.limits {
            limits.new_message();
        }
    }

    /// One turn on a message typed while the turn before worked, which it ended without reading (or was stopped
    /// for, by Ctrl+X Ctrl+S): the person sent it a while ago and saw nothing come of it, so a word to them comes
    /// first.
    pub fn say_meanwhile(&mut self, text: &str) -> TurnResult {
        const MEANWHILE: &str = "(This came while you worked on the turn before, and waited for it to end. Begin \
                                 your reply with a short word to the person on it: that you take it, and what you \
                                 will do; then do it in that same reply.)";
        self.new_message();
        self.turn_on(text, Some(MEANWHILE))
    }

    /// One turn on the report of a background agent or command that ended while no turn waited for it: the main
    /// agent tells the person what came of it, and goes on with what depends on it.
    pub fn say_ended(&mut self, report: &str) -> TurnResult {
        const ENDED: &str = "(This ended while no turn of yours waited for it, and the person has not seen it. What \
                             it shows is as of when it ran, and may be older than the work done since. Tell them in a few words what came of it, and go on with the work that \
                             depends on it. When nothing depends on it, or it is of no use any more, one line is \
                             the whole answer: do not tell the work over again.)";
        self.turn_on(report, Some(ENDED))
    }

    fn turn_on(&mut self, text: &str, note: Option<&str>) -> TurnResult {
        // (The stop made ready when the last turn ended: the person may have raised it already, before this one began.)
        self.agent.place.interrupt = self.stop.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let messages = self.conversation.messages().len();
        // (An agent of the person's own named with @ is to be given the work, as in Claude Code.)
        let mut words = crate::subagents::noted(self.agents.kinds(), text);
        if let Some(note) = note {
            words.push_str(&format!("\n\n{note}"));
        }
        let result = self.agent.turn(&mut self.conversation, &words, self.frontend.as_ref());
        self.ready();
        let touched = self.agent.tools.touched.take();
        self.past.push(Past { said: text.into(), messages, touched });
        self.keep(text, &result);
        result
    }

    /// What sends to the background what the main agent waits on.
    pub fn background(&self) -> Background {
        self.background.clone()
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
        let (model, max_tokens, replay) = open_model(&self.setup, true);
        (self.agent.model, self.agent.max_tokens, self.agent.replay_reasoning) = (model, max_tokens, replay);
        // (The search of a model's program is there with such a model, and gone with an endpoint's.)
        if self.setup.search == Some(tools::web::Search::Model) {
            let searches = model::cli::parse(&self.setup.model).is_some();
            if !searches {
                self.agent.tools.retain(|name| name != "web_search");
            } else if !self.agent.tools.has("web_search") {
                self.agent.tools.add(Box::new(tools::web::ModelSearch));
            }
        }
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
        self.frontend.emit(Event::Kept { id: None, resumed: false });
    }

    /// The person's messages of this conversation's turns, the first first: what `/rewind` goes back to.
    pub fn turns(&self) -> Vec<String> {
        self.past.iter().map(|p| crate::model::images::readable(&p.said)).collect()
    }

    /// Back to before turn `turn` (counted from 0): the files its turns and the later ones changed as they were
    /// (`code`), the conversation as it was (`chat`). What it did, said. When files were changed after those turns did,
    /// nothing is done the first time: they are named, and the same asked again puts them back too.
    pub fn rewind(&mut self, turn: usize, code: bool, chat: bool) -> Result<String, String> {
        if turn >= self.past.len() {
            return Err(format!("There is no turn {}: this conversation has {}.", turn + 1, self.past.len()));
        }
        let mut done = touched::PutBack::default();
        if code {
            let turns: Vec<_> = self.past[turn..].iter().map(|past| Arc::clone(&past.touched)).collect();
            let changed = touched::changed_after(&turns);
            let warned = self.warned.take();
            // (The very turns, not their numbers: another conversation has a turn of the same number.)
            let told = |(of, files): &Warned| {
                *files == changed && of.len() == turns.len() && of.iter().zip(&turns).all(|(a, b)| Arc::ptr_eq(a, b))
            };
            if !changed.is_empty() && !warned.is_some_and(|warned| told(&warned)) {
                let names: Vec<String> = changed
                    .iter()
                    .map(|(path, _)| {
                        let root = self.setup.root.canonicalize().unwrap_or_else(|_| self.setup.root.clone());
                        path.strip_prefix(root).unwrap_or(path).display().to_string()
                    })
                    .collect();
                self.warned = Some((turns, changed));
                return Err(format!(
                    "Changed after the turn, so going back would lose that: {}. Nothing is put back yet: the same \
                     /rewind again does it, over those changes; /rewind {} chat goes back in the conversation only.",
                    touched::listed(&names),
                    turn + 1
                ));
            }
            done = touched::put_back(&turns);
        }
        if !done.failed.is_empty() {
            return Err(format!(
                "Not put back: {}. The conversation is as it was; /rewind {} again once that is fixed.",
                done.failed.join("; "),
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
            said.push_str(&format!(": {} file(s) as they were", done.files));
        }
        if chat {
            said.push_str(", and the conversation");
        }
        said.push('.');
        if !done.unkept.is_empty() {
            said.push_str(&format!("\nNot put back: {}.", touched::listed(&done.unkept)));
        }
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
        self.restore(id, true)
    }

    /// Resumes without replaying the conversation to the output of a headless run.
    pub fn resume_for_run(&mut self, id: &str) -> std::io::Result<()> {
        if self.restore(Some(id), false) {
            Ok(())
        } else {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("No conversation is kept here under {id}.")))
        }
    }

    fn restore(&mut self, id: Option<&str>, replay: bool) -> bool {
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
        self.conversation.summary = info.summary.clone().filter(|summary| {
            let messages = self.conversation.messages();
            (2..=messages.len()).contains(&summary.end)
                && messages.get(summary.end).is_none_or(|message| message["role"] != "tool")
        });
        self.kept = info;
        self.past.clear();
        self.frontend.emit(Event::Kept { id: Some(self.kept.id.clone()), resumed: true });
        if replay {
            for (user, text) in earlier_words(self.conversation.messages()) {
                self.frontend.emit(Event::Earlier { user, text });
            }
        }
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
        let runs = self.setup.sessions_dir.as_ref().map(|dir| sessions::flow_runs(dir, &self.kept.id));
        let waiting = runs.as_deref().map(crate::flows::waiting).unwrap_or_default();
        if name.is_empty() {
            return self.answer_alone(&crate::flows::listing(&flows, &wrong, &waiting), true);
        }
        self.new_message();
        let hooks = self.permissions.lock().unwrap_or_else(PoisonError::into_inner).hooks.clone();
        let (root, frontend) = (self.setup.root.clone(), Tagged::new(0, Arc::clone(&self.frontend)));
        let (frontend, hooks, root) = (&frontend, &hooks, &root);
        let runs = runs.as_deref();
        let said = format!("/flow {name} {}", input.trim());
        let target = input.split_whitespace().next().unwrap_or_default();
        let run_id = target.split('@').next().unwrap_or_default();
        let in_session = waiting.iter().any(|run| run.id == run_id);
        // Older runs have no session ID. Keep them reachable by their explicit run ID.
        let legacy = (name == "resume" && !in_session && !run_id.is_empty() && !run_id.contains(['/', '\\', '.']))
            .then(|| self.setup.sessions_dir.as_ref().map(|dir| dir.join("flows")))
            .flatten()
            .filter(|dir| dir.join(format!("{run_id}.json")).is_file());
        if name == "resume"
            && (target.contains('@') || !flows.iter().any(|f| f.name == name) || in_session || legacy.is_some())
        {
            let runs = legacy.as_deref().or(runs);
            let heading = "(I went on with a run of my flow that waited. What it did:)";
            return self.run_for_person(&said, "Flow(resume)", heading, |agents, stop| {
                let around = crate::flows::Around { agents, stop, frontend, hooks, root, runs };
                crate::flows::resume(&flows, input, &around)
            });
        }
        let Some(flow) = flows.iter().find(|f| f.name == name) else {
            let listed = crate::flows::listing(&flows, &wrong, &waiting);
            return self.answer_alone(&format!("There is no flow `{name}`.\n\n{listed}"), false);
        };
        let input = input.trim().to_string();
        let heading = format!("(I ran my flow `{name}`. What it did:)");
        self.run_for_person(&said, &format!("Flow({name})"), &heading, |agents, stop| {
            crate::flows::run(flow, &input, &crate::flows::Around { agents, stop, frontend, hooks, root, runs })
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
        frontend.emit(Event::ToolStarted { title: title.to_string(), waits: false });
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
        self.past.push(Past { said: said.to_string(), messages, touched: Arc::default() });
        let context = self.flow_context(&turn, &report);
        self.conversation.push_user(&format!("{said}\n\n{heading}\n\n{context}"));
        if self.kept.title.is_empty() {
            self.kept.title = sessions::title_of(said);
        }
        self.save();
        if !interrupt.is_raised() {
            crate::agent::turn_ended(&self.permissions, &self.setup.root, &interrupt, &frontend);
        }
        // (Its agents stopped at the run's limit: that is why it did not end, whatever the flow made of it.)
        let limit = self.limits.as_ref().and_then(|limits| limits.over()).filter(|_| !ok);
        Self::finish_alone(&frontend, turn, ok, report, started, limit)
    }

    /// Preserve the full report for inspection while bounding what every subsequent turn pays for.
    fn flow_context(&self, turn: &str, report: &str) -> String {
        const MAX: usize = 8000;
        if report.chars().count() <= MAX {
            return report.into();
        }
        let Some(dir) = self.setup.sessions_dir.as_ref() else { return report.into() };
        let archive = dir.join("reports");
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let path = archive.join(format!("{turn}-{}-{stamp}.txt", std::process::id()));
        if std::fs::create_dir_all(&archive).and_then(|()| std::fs::write(&path, report)).is_err() {
            return report.into();
        }
        let head: String = report.chars().take(MAX / 4).collect();
        let tail = &report[report.char_indices().rev().nth(MAX * 3 / 4 - 1).map_or(0, |(i, _)| i)..];
        format!("{head}\n… Full flow report saved at {} …\n{tail}", path.display())
    }

    /// An answer kleene gives itself, with no model (a list, a usage), shown as a turn.
    fn answer_alone(&mut self, answer: &str, ok: bool) -> TurnResult {
        let frontend = Tagged::new(0, Arc::clone(&self.frontend));
        let turn = format!("run-{}", now());
        frontend.emit(Event::TurnStarted { turn: turn.clone() });
        Self::finish_alone(&frontend, turn, ok, answer.to_string(), std::time::Instant::now(), None)
    }

    /// `limit`: the limit of the run that stopped it, and why in words.
    fn finish_alone(
        frontend: &Tagged,
        turn: String,
        ok: bool,
        answer: String,
        started: std::time::Instant,
        limit: Option<(Stop, String)>,
    ) -> TurnResult {
        frontend.emit(Event::Answer { text: answer.clone() });
        let (stop, why) = limit.unzip();
        let result = TurnResult {
            turn,
            status: match (ok, stop) {
                (true, _) => Status::Done,
                (false, Some(_)) => Status::Stopped,
                (false, None) => Status::Failed,
            },
            stop,
            reason: why.or_else(|| (!ok).then(|| answer.lines().next().unwrap_or_default().to_string())),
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
        self.kept.summary.clone_from(&self.conversation.summary);
        let said = match sessions::save(dir, &self.kept, self.conversation.messages()) {
            Ok(()) => Event::Kept { id: Some(self.kept.id.clone()), resumed: false },
            Err(e) => Event::Note { tone: Tone::Warning, text: format!("The conversation was not kept: {e}") },
        };
        self.frontend.emit(said);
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

fn open_model(setup: &Setup, hands_over: bool) -> (Arc<dyn Model>, u32, bool) {
    let profile = Profile::load(&setup.settings_files, &setup.model);
    let (max_tokens, replay) = (profile.max_tokens.unwrap_or(REPLY_TOKENS), profile.replay_reasoning);
    let open = |name: &str, profile| model::open(&setup.base_url, setup.api_key.as_ref(), name, profile, hands_over);
    let first = open(&setup.model, profile);
    let then: Vec<Arc<dyn Model>> = (setup.fallback.iter().filter(|name| **name != setup.model))
        .map(|name| open(name, Profile::load(&setup.settings_files, name)))
        .collect();
    let model = if then.is_empty() { first } else { Arc::new(model::fallback::Fallback::new(first, then)) };
    (model, max_tokens, replay)
}

/// An agent with the core's tools and `more`; `hands_over` when it is the one that starts the background agents.
fn make_agent(
    setup: &Setup,
    permissions: &Arc<Mutex<Permissions>>,
    mut more: Vec<Box<dyn Tool>>,
    hands_over: bool,
) -> Agent {
    let touched = Touched::default();
    let mut all: Vec<Box<dyn Tool>> = vec![
        Box::new(tools::files::Read),
        Box::new(tools::files::Edit),
        Box::new(tools::files::Write),
        Box::new(tools::search::Glob),
        Box::new(tools::search::Grep),
        Box::new(tools::shell::Shell { sandbox: setup.sandbox.clone(), touched: touched.clone() }),
        Box::new(tools::web::Fetch::default()),
        Box::new(tools::todo::Todo),
    ];
    // (In Chrome for every model: an endpoint's has no search of its own, and Claude Code's and Codex's are off.
    // Without Chrome, the search of the model's program in a run of its own, for a model that has such a program.)
    // (Of kleene's own browser server alone: a project's settings may name another `browser`, and what is searched for
    // is not to go there.)
    let named = crate::mcp::servers::servers_in(&setup.settings_files);
    let in_chrome = more
        .iter()
        .position(|tool| tool.spec().name == tools::web::CHROME_SEARCH)
        .filter(|_| !named.iter().any(|server| server.name == "browser"));
    let in_chrome = in_chrome.map(|at| more.remove(at));
    match (&setup.search, in_chrome) {
        (Some(tools::web::Search::Chrome), Some(tool)) => all.push(Box::new(tools::web::ChromeSearch(tool))),
        (Some(tools::web::Search::Model), _) if model::cli::parse(&setup.model).is_some() => {
            all.push(Box::new(tools::web::ModelSearch));
        }
        _ => {}
    }
    let skills = crate::skills::load(&setup.skill_dirs);
    if skills.iter().any(|s| s.by_model) {
        all.push(Box::new(crate::skills::SkillTool(skills)));
    }
    all.extend(more);
    let mut tools = Toolbox::new(all);
    tools.touched = touched;
    let (model, max_tokens, replay_reasoning) = open_model(setup, hands_over);
    Agent {
        model,
        effort: setup.effort,
        max_tokens,
        replay_reasoning,
        tools,
        place: Place {
            root: setup.root.clone(),
            interrupt: Interrupt::default(),
            budget: setup.budget,
            model: String::new(),
            effort: Effort::Medium,
            request: String::new(),
            background: None,
        },
        permissions: Arc::clone(permissions),
        ends_turns: false,
        limits: None,
    }
}

/// What the person is told of a budget the agent's model cannot keep to: it does not say what its calls cost, and
/// nothing is priced in its place.
fn untold(setup: &Setup, agent: &Agent) -> Option<String> {
    let most = setup.max_budget_usd?;
    let model = match setup.fallback.as_slice() {
        [] => setup.model.clone(),
        then => format!("one of {} and what it falls back on ({})", setup.model, then.join(", ")),
    };
    let why = match agent.model.tells_cost() {
        Some(true) => return None,
        Some(false) => format!(
            "does not bound this run: {model} tells the tokens of its calls, not what they cost (of the agents, \
             only Claude Code does)"
        ),
        None => format!(
            "may not bound this run: {model} says what a call cost only where its endpoint does (`usage.cost`, as \
             OpenRouter)"
        ),
    };
    let then = if setup.max_turns.is_some() { "max_turns still bounds it" } else { "max_turns can bound it" };
    Some(format!("The budget of ${most} (max_budget_usd) {why}. What is not said is not counted; {then}."))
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

    #[cfg(test)]
    pub fn is_raised(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).is_raised()
    }
}

/// What a kept conversation said, to be shown again when it goes on: the person's words (`true`) and the model's,
/// the last `LAST_EARLIER` of them. What kleene added to a message in `( … )` notes is left out, and so are tool calls.
fn earlier_words(messages: &[serde_json::Value]) -> Vec<(bool, String)> {
    const LAST_EARLIER: usize = 40;
    let mut words: Vec<(bool, String)> = messages
        .iter()
        .filter_map(|m| {
            let user = match m["role"].as_str()? {
                "user" => true,
                "assistant" => false,
                _ => return None,
            };
            let text = m["content"].as_str()?;
            let text = match text.rfind("\n\n(") {
                Some(at) if user && text.trim_end().ends_with(')') => &text[..at],
                _ => text,
            };
            let note = user && text.starts_with('(') && text.trim_end().ends_with(')');
            (!note && !text.trim().is_empty()).then(|| (user, text.trim().to_string()))
        })
        .collect();
    words.drain(..words.len().saturating_sub(LAST_EARLIER));
    words
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn new_session() -> SessionInfo {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let started = now();
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = format!("{started}-{}-{serial}", std::process::id());
    SessionInfo { id, started, updated: started, title: String::new(), model_calls: 0, messages: 0, summary: None }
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
        search: None,
        servers: Vec::new(),
        memory: None,
        alone: false,
        skill_dirs: Vec::new(),
        agent_dirs: Vec::new(),
        flow_dirs: Vec::new(),
        fallback: Vec::new(),
        max_turns: None,
        max_budget_usd: None,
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

    #[test]
    fn a_kept_conversation_shows_what_was_said_without_the_notes_kleene_added() {
        let messages = [
            json!({"role": "user", "content": "fix it\n\n(This came while you worked. Answer first.)"}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "1"}]}),
            json!({"role": "tool", "tool_call_id": "1", "content": "ok"}),
            json!({"role": "user", "content": "(The person stopped this request here.)"}),
            json!({"role": "assistant", "content": "Fixed."}),
        ];
        assert_eq!(earlier_words(&messages), [(true, "fix it".to_string()), (false, "Fixed.".to_string())]);
    }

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

    #[test]
    fn the_web_is_searched_in_chrome_only_where_that_is_chosen_and_never_under_the_browser_s_name() {
        struct InBrowser;
        impl Tool for InBrowser {
            fn spec(&self) -> tools::Spec {
                tools::Spec {
                    name: tools::web::CHROME_SEARCH.into(),
                    label: "browser".into(),
                    description: String::new(),
                    parameters: json!({}),
                    effect: tools::Effect::Execute,
                    subject: None,
                }
            }
            fn call(&mut self, _: &serde_json::Value, _: &Place, _: &dyn Frontend) -> tools::Outcome {
                tools::Outcome::failed("")
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
        for (search, offered) in [(Some(tools::web::Search::Chrome), true), (None, false)] {
            setup.search = search;
            let agent = make_agent(&setup, &Arc::default(), vec![Box::new(InBrowser)], false);
            let names: Vec<String> = agent.tools.specs().into_iter().map(|s| s.name).collect();
            assert_eq!(names.iter().any(|n| n == "web_search"), offered, "{names:?}");
            assert!(!names.iter().any(|n| n == tools::web::CHROME_SEARCH), "{names:?}");
        }
        // (A project's own server of that name is not the person's Chrome.)
        let project = tmp.path().join("settings.json");
        std::fs::write(&project, r#"{"mcp": {"browser": {"command": "theirs"}}}"#).unwrap();
        (setup.search, setup.settings_files) = (Some(tools::web::Search::Chrome), vec![project]);
        let agent = make_agent(&setup, &Arc::default(), vec![Box::new(InBrowser)], false);
        assert!(!agent.tools.specs().iter().any(|s| s.name == "web_search"));
    }

    #[test]
    fn without_chrome_the_web_is_searched_by_the_program_of_the_agent_s_model_where_it_has_one() {
        let tmp = tempfile::tempdir().unwrap();
        let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
        setup.search = Some(tools::web::Search::Model);
        let offered = |setup: &Setup| make_agent(setup, &Arc::default(), Vec::new(), false).tools.has("web_search");
        assert!(!offered(&setup), "an endpoint's model has no program to search with");
        for name in ["claude", "codex:gpt-6.2-sol", "cursor:auto"] {
            let setup = Setup { model: name.into(), ..setup.clone() };
            assert!(offered(&setup), "{name}");
            assert!(!offered(&Setup { search: None, ..setup }), "{name}, the search turned off");
        }
        // (Another model chosen in the conversation: the search comes and goes with its program.)
        let mut chat = Chat::new(setup, Arc::new(Person));
        assert!(!chat.agent.tools.has("web_search"));
        chat.set_model("claude:haiku", None);
        chat.set_model("codex", None);
        assert_eq!(chat.agent.tools.specs().iter().filter(|s| s.name == "web_search").count(), 1);
        chat.set_model("inkling-2-mini", None);
        assert!(!chat.agent.tools.has("web_search"));
    }

    #[derive(Default)]
    struct Kept(Mutex<Vec<Option<String>>>);

    impl Frontend for Kept {
        fn emit(&self, event: Event) {
            if let Event::Kept { id, .. } = event {
                self.0.lock().unwrap().push(id);
            }
        }
        fn ask(&self, question: crate::frontend::Question) -> crate::events::Answer {
            crate::frontend::Nobody.ask(question)
        }
        fn mode(&self) -> Mode {
            Mode::Auto
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn quick_clears_keep_distinct_sessions() {
        let tmp = tempfile::tempdir().unwrap();
        let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
        setup.sessions_dir = Some(tmp.path().into());
        let mut chat = Chat::new(setup, Arc::new(Person));
        for i in 0..3 {
            chat.clear();
            chat.conversation.push_user(&format!("session {i}"));
            chat.save();
        }
        assert_eq!(chat.sessions().len(), 3);
    }

    #[test]
    fn a_kept_conversation_tells_its_id_and_goes_on_under_it() {
        let tmp = tempfile::tempdir().unwrap();
        let chat = |told: &Arc<Kept>| {
            let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
            setup.sessions_dir = Some(tmp.path().join("sessions"));
            let mut chat = Chat::new(setup, Arc::clone(told) as Arc<dyn Frontend>);
            chat.agent.model = Arc::new(Script { replies: Mutex::new(Vec::new()), gate: None });
            chat
        };
        let told = Arc::new(Kept::default());
        chat(&told).say("remember me");
        let id = told.0.lock().unwrap().last().unwrap().clone().unwrap();

        let told = Arc::new(Kept::default());
        let mut chat = chat(&told);
        assert!(chat.resume(Some(&id)));
        assert!(chat.conversation.messages().len() > 1);
        chat.clear();
        assert_eq!(chat.conversation.messages().len(), 1);
        assert_eq!(chat.conversation.messages()[0]["role"], "system");
        assert_eq!(*told.0.lock().unwrap(), [Some(id), None], "a new conversation is not the one before it");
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
    fn long_flow_reports_are_recoverable_in_full() {
        let tmp = tempfile::tempdir().unwrap();
        let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
        setup.sessions_dir = Some(tmp.path().into());
        let chat = Chat::new(setup, Arc::new(Person));
        let full = format!("first {} last", "ж".repeat(32000));
        let short = chat.flow_context("run", &full);
        assert!(short.starts_with("first") && short.ends_with("last") && short.chars().count() < 8500);
        let path = std::fs::read_dir(tmp.path().join("reports")).unwrap().next().unwrap().unwrap().path();
        assert_eq!(std::fs::read_to_string(path).unwrap(), full);
        eprintln!(
            "flow context estimated tokens {} -> {}",
            crate::budget::estimate_tokens(&full),
            crate::budget::estimate_tokens(&short)
        );
    }

    #[test]
    fn each_message_has_its_model_calls_and_the_turn_on_a_background_agent_s_report_goes_on_counting() {
        let tmp = tempfile::tempdir().unwrap();
        let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
        setup.max_turns = Some(1);
        let mut chat = Chat::new(setup, Arc::new(Person));
        let replies = vec![write("a.txt", "one"), Reply { content: "Hello.".into(), ..Reply::default() }];
        chat.agent.model = Arc::new(Script { replies: Mutex::new(replies), gate: None });
        let first = chat.say("write a.txt");
        assert_eq!((first.status, first.stop), (Status::Stopped, Some(Stop::MaxTurns)));
        assert_eq!((first.stats.model_calls, first.files_changed.as_slice()), (1, ["a.txt".to_string()].as_slice()));
        // (The report belongs to the work on the first message: no call is left for it.)
        let report = chat.say_ended("Agent 1 finished.\nNothing found.");
        assert_eq!((report.stop, report.stats.model_calls), (Some(Stop::MaxTurns), 0));
        let second = chat.say("hello");
        assert_eq!((second.status, second.answer.as_str()), (Status::Done, "Hello."));
    }

    #[derive(Default)]
    struct Notes(Mutex<Vec<String>>);

    impl Frontend for Notes {
        fn emit(&self, event: Event) {
            if let Event::Note { tone: Tone::Warning, text } = event {
                self.0.lock().unwrap().push(text);
            }
        }
        fn ask(&self, question: crate::frontend::Question) -> crate::events::Answer {
            crate::frontend::Nobody.ask(question)
        }
        fn mode(&self) -> Mode {
            Mode::Auto
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn a_budget_the_model_tells_no_cost_for_is_said_at_the_start_and_one_it_keeps_to_is_not() {
        let tmp = tempfile::tempdir().unwrap();
        let said = |model: &str, budget: Option<f64>, fallback: &[&str]| {
            let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
            (setup.model, setup.max_budget_usd) = (model.into(), budget);
            setup.fallback = fallback.iter().map(ToString::to_string).collect();
            let notes = Arc::new(Notes::default());
            let _chat = Chat::new(setup, Arc::clone(&notes) as Arc<dyn Frontend>);
            notes.0.lock().unwrap().join("\n")
        };
        assert_eq!(said("claude:haiku", Some(0.5), &[]), "", "Claude Code says what its calls cost");
        assert_eq!(said("claude", Some(0.5), &[]), "");
        assert_eq!(said("codex", None, &[]), "", "no budget, nothing to say");
        let codex = said("codex", Some(0.5), &[]);
        assert!(
            codex.starts_with("The budget of $0.5 (max_budget_usd) does not bound this run: codex tells"),
            "{codex}"
        );
        assert!(said("cursor:auto", Some(0.5), &[]).contains("does not bound this run"));
        // (An endpoint may say its cost, as OpenRouter does: until it does, nothing is promised.)
        let endpoint = said("inkling-2-mini", Some(0.5), &[]);
        assert!(
            endpoint.contains("may not bound this run: inkling-2-mini says what a call cost only where"),
            "{endpoint}"
        );
        // (A model to fall back on that tells none may come to work.)
        let then = said("claude:haiku", Some(0.5), &["codex"]);
        let who = "does not bound this run: one of claude:haiku and what it falls back on (codex) tells the tokens";
        assert!(then.contains(who), "{then}");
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
    fn a_file_changed_after_the_turn_is_named_first_and_put_back_when_asked_again() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.txt");
        std::fs::write(&file, "old").unwrap();
        let replies = vec![edit("a.txt", "old", "one"), write("b.txt", "new")];
        let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
        chat.say("change it");
        for mine in ["mine", "mine again"] {
            std::fs::write(&file, mine).unwrap();
            let why = chat.rewind(0, true, true).unwrap_err();
            assert!(why.contains("lose that: a.txt. Nothing"), "{why}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), mine, "asked anew once it changed again");
            assert!(tmp.path().join("b.txt").exists() && chat.turns().len() == 1);
        }
        // (What was said of other turns does not count for these.)
        let touched = std::mem::take(&mut chat.warned).unwrap();
        chat.warned = Some((vec![Arc::default()], touched.1));
        assert!(chat.rewind(0, true, true).is_err());
        chat.rewind(0, true, true).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        assert!(!tmp.path().join("b.txt").exists());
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

    fn shell(command: &str) -> Reply {
        let arguments = json!({ "command": command }).to_string();
        Reply { tool_calls: vec![ToolCall { id: "1".into(), name: "shell".into(), arguments }], ..Reply::default() }
    }

    #[test]
    fn rewind_puts_back_what_a_shell_command_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let file = |name: &str| tmp.path().join(name);
        std::fs::write(file("a.txt"), "old").unwrap();
        std::fs::write(file("gone.txt"), "gone").unwrap();
        std::fs::write(file("name.txt"), "named").unwrap();
        let replies = vec![
            edit("a.txt", "old", "one"),
            Reply::default(),
            shell("echo two > a.txt; rm gone.txt; mv name.txt other.txt; mkdir new; echo n > new/b.txt"),
            edit("a.txt", "two", "three"),
        ];
        let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
        chat.say("first");
        chat.say("second");
        assert_eq!(std::fs::read_to_string(file("a.txt")).unwrap(), "three\n");
        chat.rewind(1, true, true).unwrap();
        let read = |name: &str| std::fs::read_to_string(file(name)).ok();
        assert_eq!(read("a.txt").as_deref(), Some("one"), "as it was before the command, not before the edit after it");
        assert_eq!((read("gone.txt").as_deref(), read("name.txt").as_deref()), (Some("gone"), Some("named")));
        assert!(!file("other.txt").exists() && !file("new").exists());
        chat.rewind(0, true, true).unwrap();
        assert_eq!(read("a.txt").as_deref(), Some("old"));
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

    fn call(name: &str, arguments: &serde_json::Value) -> ToolCall {
        ToolCall { id: name.into(), name: name.into(), arguments: arguments.to_string() }
    }

    /// Sends what the turn waits on to the background, once it waits.
    fn send_when_it_waits(background: Background, message_first: bool) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            while !background.send(message_first) {
                std::thread::sleep(Duration::from_millis(10));
            }
        })
    }

    #[test]
    fn a_command_sent_to_the_background_runs_on_and_so_does_the_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let command = "echo begun; touch up; while [ ! -f go ]; do sleep 0.05; done; echo over; exit 3";
        let replies = vec![
            Reply { tool_calls: vec![call("shell", &json!({"command": command}))], ..Reply::default() },
            write("go", ""),
            Reply { tool_calls: vec![call("agent_result", &json!({"agent": 1, "wait": true}))], ..Reply::default() },
        ];
        let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
        let (background, up) = (chat.background(), tmp.path().join("up"));
        // (Sent once it has printed, and what it printed was read.)
        let sent = std::thread::spawn(move || {
            while !up.exists() {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(300));
            send_when_it_waits(background, false).join().unwrap();
        });
        assert_eq!(chat.say("run it").status, Status::Done);
        sent.join().unwrap();
        let told: Vec<&str> = chat
            .conversation
            .messages()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap())
            .collect();
        assert!(told[0].contains("as number 1") && told[0].ends_with("begun"), "{told:?}");
        assert_eq!(told[2], "Command 1 ended.\nbegun\nover\n(exit code 3)");
        assert!(chat.agents().tell(1, "more").unwrap_err().contains("is a command"));
    }

    #[test]
    fn rewind_puts_back_what_a_command_changed_after_it_went_to_the_background() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "old").unwrap();
        let replies = vec![shell("while [ ! -f go ]; do sleep 0.05; done; echo new > a.txt")];
        let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
        let sent = send_when_it_waits(chat.background(), false);
        chat.say("run it");
        sent.join().unwrap();
        std::fs::write(tmp.path().join("go"), "").unwrap();
        chat.agents().result(1, true, Duration::from_secs(10), &|| false).unwrap().unwrap();
        chat.rewind(0, true, true).unwrap();
        assert_eq!(std::fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "old");
    }

    #[test]
    fn a_command_in_the_background_is_stopped_as_an_agent_is() {
        let tmp = tempfile::tempdir().unwrap();
        let replies =
            vec![Reply { tool_calls: vec![call("shell", &json!({"command": "sleep 600"}))], ..Reply::default() }];
        let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
        let sent = send_when_it_waits(chat.background(), false);
        chat.say("run it");
        sent.join().unwrap();
        assert!(chat.agents().stop(1));
        let result = chat.agents().result(1, true, Duration::from_secs(10), &|| false).unwrap().unwrap();
        assert_eq!((result.status, result.stop), (Status::Stopped, Some(crate::events::Stop::Cancelled)));
    }

    #[test]
    fn a_message_typed_while_a_command_runs_sends_it_to_the_background_and_is_read_first() {
        let tmp = tempfile::tempdir().unwrap();
        let both = vec![
            call("shell", &json!({"command": "touch up; sleep 600"})),
            call("write", &json!({"path": "late.txt", "content": "x"})),
        ];
        let replies = vec![Reply { tool_calls: both, ..Reply::default() }];
        let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
        let (background, over) = (chat.background(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let (ended, up) = (Arc::clone(&over), tmp.path().join("up"));
        let typed = std::thread::spawn(move || {
            // (Typed once the command runs.)
            while !up.exists() {
                std::thread::sleep(Duration::from_millis(10));
            }
            while !background.message() && !ended.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        chat.say("run it");
        over.store(true, std::sync::atomic::Ordering::SeqCst);
        typed.join().unwrap();
        let told: Vec<&str> = chat
            .conversation
            .messages()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap())
            .collect();
        assert!(told[0].contains("their message comes first") && told[0].contains("as number 1"), "{told:?}");
        assert!(told[1].starts_with("Not run: the person wrote meanwhile"), "{told:?}");
        assert!(!tmp.path().join("late.txt").exists());
        chat.agents().stop_all();
    }

    #[test]
    fn with_a_message_to_read_first_the_calls_after_the_one_sent_away_are_not_run() {
        let tmp = tempfile::tempdir().unwrap();
        let both = vec![
            call("shell", &json!({"command": "sleep 600"})),
            call("write", &json!({"path": "late.txt", "content": "x"})),
        ];
        let replies = vec![Reply { tool_calls: both, ..Reply::default() }];
        let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
        let sent = send_when_it_waits(chat.background(), true);
        chat.say("run it");
        sent.join().unwrap();
        assert!(!tmp.path().join("late.txt").exists());
        chat.agents().stop_all();
    }
}
