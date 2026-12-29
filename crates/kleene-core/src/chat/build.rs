//! What a chat is put together from: the model, the agent, its prompt, its tools and its servers.

use super::{ALONE, PROMPT, REPLY_TOKENS, Setup};
use crate::agent::Agent;
use crate::events::{Event, Tone};
use crate::frontend::Frontend;
use crate::gate::Permissions;
use crate::interrupt::Interrupt;
use crate::mcp::McpTool;
use crate::mcp::servers::Server;
use crate::memory::Memory;
use crate::model::{self, Effort, Model, profile::Profile};
use crate::tools::{self, Place, Tool, Toolbox};
use crate::touched::Touched;
use std::sync::{Arc, Mutex};

/// The servers of the person's settings and of the program, the program's own first.
pub(super) fn servers(setup: &Setup) -> Vec<Server> {
    let mut all = setup.servers.clone();
    for server in crate::mcp::servers::servers_in(&setup.settings_files) {
        all.retain(|s| s.name != server.name);
        all.push(server);
    }
    all
}

/// The model of `setup` with its fallbacks behind it, the most tokens of a reply, and whether reasoning is replayed.
pub(super) fn open_model(setup: &Setup, hands_over: bool) -> (Arc<dyn Model>, u32, bool) {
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
pub(super) fn make_agent(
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
            budget: setup.budget_of(&setup.model),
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
pub(super) fn untold(setup: &Setup, agent: &Agent) -> Option<String> {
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
pub(super) fn system_prompt(setup: &Setup, memory: Option<&Memory>) -> String {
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
pub(super) fn remember(memory: Option<&Memory>) -> Vec<Box<dyn Tool>> {
    let Some(memory) = memory else { return Vec::new() };
    vec![Box::new(tools::memory::Remember(memory.clone())), Box::new(tools::memory::Recall(memory.notes()))]
}

/// The MCP tools of the setup's servers, on connections of their own; what fails is said.
pub(super) fn connect(setup: &Setup, frontend: &dyn Frontend) -> Vec<McpTool> {
    let (served, errors) = crate::mcp::connect(&servers(setup), &setup.root);
    for error in errors {
        frontend.emit(Event::Note { tone: Tone::Warning, text: format!("MCP server not connected: {error}") });
    }
    served
}

/// The MCP tools as tools of a toolbox, each a copy on the same connection.
pub(super) fn boxed(served: &[McpTool]) -> Vec<Box<dyn Tool>> {
    served.iter().map(|t| Box::new(t.clone()) as Box<dyn Tool>).collect()
}
