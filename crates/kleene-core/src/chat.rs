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
use crate::model::{self, Effort};
use crate::sandbox::Sandbox;
use crate::sessions::{self, SessionInfo};
use crate::subagents::Subagent;
use crate::tools;
use crate::touched;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

mod build;
use build::{boxed, connect, make_agent, open_model, remember, system_prompt, untold};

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
    /// The limits with a model of a large context (an agent's program), where they are others ([`Budget::roomy`]).
    pub roomy: Option<Budget>,
    /// The person's settings files, theirs first, then the project's: permission rules, hooks, MCP servers, model
    /// profiles. "Always" writes to the last.
    pub settings_files: Vec<PathBuf>,
    /// The project's instruction files (AGENTS.md, CLAUDE.md), in order.
    pub instructions: Vec<PathBuf>,
    /// Where conversations are kept for resuming; `None` keeps none.
    pub sessions: Option<sessions::Kept>,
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

impl Setup {
    /// The limits of a request to `model`: those of a large context for an agent's program, where there are such.
    pub fn budget_of(&self, model: &str) -> Budget {
        self.roomy.filter(|_| model::cli::parse(model).is_some()).unwrap_or(self.budget)
    }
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
    /// A conversation that begins: its rules, memory, MCP servers and main agent, from `setup`.
    pub fn new(setup: Setup, frontend: Arc<dyn Frontend>) -> Chat {
        let rules = Rules::load(&setup.settings_files);
        let hooks = Hooks::load(&setup.settings_files);
        let mut asked = Permissions::new(rules, hooks);
        asked.asks = setup.sessions.as_ref().map(sessions::Kept::asks);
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

    /// One turn on `text`, then a new stop made ready for the next.
    fn turn_on(&mut self, text: &str, note: Option<&str>) -> TurnResult {
        let result = self.run_turn(text, note);
        self.ready();
        result
    }

    // A chat reply during a flow leaves Esc connected to the running flow.
    /// One turn of the main agent on `text` with `note` after it, kept for `/rewind` and in the session.
    fn run_turn(&mut self, text: &str, note: Option<&str>) -> TurnResult {
        // (The stop made ready when the last turn ended: the person may have raised it already, before this one began.)
        self.agent.place.interrupt = self.stop.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let messages = self.conversation.messages().len();
        // (An agent of the person's own named with @ is to be given the work, as in Claude Code.)
        let mut words = crate::subagents::noted(self.agents.kinds(), text);
        if let Some(note) = note {
            words.push_str(&format!("\n\n{note}"));
        }
        let result = self.agent.turn(&mut self.conversation, &words, self.frontend.as_ref());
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

    /// The mode, effort and model now in use, as an event for the frontend.
    pub fn settings(&self) -> Event {
        Event::Settings { mode: self.frontend.mode(), effort: self.agent.effort, model: self.setup.model.clone() }
    }

    /// Changes the effort, for the main agent and the agents started from now on.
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
        self.agent.place.budget = self.setup.budget_of(&self.setup.model);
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

    /// Puts a kept conversation in place of this one, with `replay` shown again; false when there is none.
    fn restore(&mut self, id: Option<&str>, replay: bool) -> bool {
        let Some(sessions) = &self.setup.sessions else { return false };
        let id = match id {
            Some(id) => id.to_string(),
            None => match sessions.list().into_iter().next() {
                Some(info) => info.id,
                None => return false,
            },
        };
        let Some((info, messages)) = sessions.load(&id) else { return false };
        self.conversation = Conversation::resumed(&system_prompt(&self.setup, self.memory.as_ref()), messages);
        self.conversation.summary = info.summary.clone().filter(|summary| {
            let messages = self.conversation.messages();
            (2..=messages.len()).contains(&summary.end)
                && messages.get(summary.end).is_none_or(|message| message["role"] != "tool")
        });
        self.kept = info;
        self.past.clear();
        self.frontend.emit(Event::Kept { id: Some(self.kept.id.clone()), resumed: true });
        let flows = crate::flows::load(&self.setup.flow_dirs).0;
        let runs = crate::flows::waits(&flows, &sessions.runs(&self.kept.id).waiting());
        if !runs.is_empty() {
            self.frontend.emit(Event::FlowsWaiting { runs });
        }
        if replay {
            for (user, text) in earlier_words(self.conversation.messages()) {
                self.frontend.emit(Event::Earlier { user, text });
            }
        }
        true
    }

    /// The kept conversations, the latest first.
    pub fn sessions(&self) -> Vec<SessionInfo> {
        self.setup.sessions.as_ref().map(sessions::Kept::list).unwrap_or_default()
    }

    /// The allow and deny rules in force and the files they come from, for `/permissions`.
    pub fn describe_permissions(&self) -> String {
        self.permissions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).rules.describe()
    }

    /// The background agents of this conversation.
    pub fn agents(&self) -> &Agents {
        &self.agents
    }

    /// `/flow` as the person typed it: with no name, the flows listed; with a name and an input, that flow run to
    /// its end, each step's agent in the background, one after another. Only the person runs a flow.
    pub fn flow(&mut self, args: &str) -> TurnResult {
        self.flow_with(args, None)
    }

    /// `/flow`, with `messages` giving what the person types while it runs.
    pub(crate) fn flow_with(&mut self, args: &str, messages: Option<&dyn Fn() -> Vec<String>>) -> TurnResult {
        let (name, input) = args.trim().split_once(char::is_whitespace).unwrap_or((args.trim(), ""));
        let (flows, wrong) = crate::flows::load(&self.setup.flow_dirs);
        let runs = self.setup.sessions.as_ref().map(|sessions| sessions.runs(&self.kept.id));
        let waiting = runs.as_ref().map(crate::flows::Runs::waiting).unwrap_or_default();
        if name.is_empty() {
            return self.answer_alone(&crate::flows::listing(&flows, &wrong, &waiting), true);
        }
        self.new_message();
        let hooks = self.permissions.lock().unwrap_or_else(PoisonError::into_inner).hooks.clone();
        let (root, frontend) = (self.setup.root.clone(), Tagged::new(0, Arc::clone(&self.frontend)));
        let (frontend, hooks, root) = (&frontend, &hooks, &root);
        let runs = runs.as_ref();
        let said = format!("/flow {name} {}", input.trim());
        let target = input.split_whitespace().next().unwrap_or_default();
        let run_id = target.split('@').next().unwrap_or_default();
        let in_session = waiting.iter().any(|run| run.id == run_id);
        // Older runs have no session ID. Keep them reachable by their explicit run ID.
        let legacy = (name == "resume" && !in_session && !run_id.is_empty() && !run_id.contains(['/', '\\', '.']))
            .then(|| self.setup.sessions.as_ref().map(sessions::Kept::old_runs))
            .flatten()
            .filter(|old| old.has(run_id));
        if name == "resume"
            && (target.contains('@') || !flows.iter().any(|f| f.name == name) || in_session || legacy.is_some())
        {
            let runs = legacy.as_ref().or(runs);
            let heading = "(I went on with a run of my flow that waited. What it did:)";
            return self.run_for_person(&said, "Flow(resume)", heading, messages, |agents, stop| {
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
        self.run_for_person(&said, &format!("Flow({name})"), &heading, messages, |agents, stop| {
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
        messages: Option<&dyn Fn() -> Vec<String>>,
        work: impl FnOnce(&Agents, &Interrupt) -> Result<String, String> + Send,
    ) -> TurnResult {
        let interrupt = self.stop.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let frontend = Tagged::new(0, Arc::clone(&self.frontend));
        let started = std::time::Instant::now();
        let turn = format!("run-{}", now());
        frontend.emit(Event::TurnStarted { turn: turn.clone() });
        frontend.emit(Event::ToolStarted { title: title.to_string(), waits: false });
        let ran = if let Some(messages) = messages {
            let agents = self.agents.clone();
            std::thread::scope(|scope| {
                let (send, done) = std::sync::mpsc::channel();
                let stop = &interrupt;
                scope.spawn(move || {
                    let _ = send.send(work(&agents, stop));
                });
                loop {
                    match done.recv_timeout(crate::interrupt::POLL) {
                        Ok(report) => break report,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Err("Flow stopped".into()),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    if !interrupt.is_raised() {
                        let pending = messages();
                        if !pending.is_empty() {
                            self.run_turn(&pending.join("\n\n"), None);
                        }
                    }
                }
            })
        } else {
            work(&self.agents, &interrupt)
        };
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
        let Some(sessions) = self.setup.sessions.as_ref() else { return report.into() };
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let Ok(path) = sessions.keep_report(&format!("{turn}-{}-{stamp}", std::process::id()), report) else {
            return report.into();
        };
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
        if self.setup.sessions.is_none() {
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
        let Some(sessions) = &self.setup.sessions else { return };
        self.kept.updated = now();
        self.kept.messages = self.conversation.messages().len();
        self.kept.summary.clone_from(&self.conversation.summary);
        let said = match sessions.save(&self.kept, self.conversation.messages()) {
            Ok(()) => Event::Kept { id: Some(self.kept.id.clone()), resumed: false },
            Err(e) => Event::Note { tone: Tone::Warning, text: format!("The conversation was not kept: {e}") },
        };
        self.frontend.emit(said);
    }
}

/// Stops the main agent's turn at work, whichever it is.
#[derive(Clone)]
pub struct Stopper(Arc<Mutex<Interrupt>>);

impl Stopper {
    /// Stops the turn at work, or the next when none is.
    pub fn raise(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).raise();
    }

    /// Whether the stop was asked for.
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

/// The time now, in seconds since 1970; 0 when the clock is before it.
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A new conversation's record, under an id no other one or process has.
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
        roomy: None,
        settings_files: Vec::new(),
        instructions: Vec::new(),
        sessions: None,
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
mod tests;
