//! Flows of one's own: a state machine, kept by the person or the project in `<name>.toml`, whose states each give
//! a task to an agent (an agent of one's own, [`crate::subagents`], or the general one), and whose transitions
//! follow from what that agent reports. Only the person runs one: `/flow` lists them, `/flow <name> <input>` runs
//! one (and `/<name> <input>`); the model is not offered them.
//!
//! ```toml
//! description = "Fix a bug: find its cause, fix it, have the fix reviewed"
//! start = "find"
//!
//! [states.find]
//! agent = "bug-hunter"                # an agent of one's own; left out: the general agent
//! task = "Find the cause of: {input}"
//! next = "fix"
//!
//! [states.fix]
//! task = "Fix this cause, with a test: {find}"
//! next = "review"
//!
//! [states.review]
//! agent = "reviewer"
//! task = "Review the uncommitted fix of: {input}"
//! on = { approved = "done", changes = "fix" }   # the agent ends its report with `NEXT: approved` or `NEXT: changes`
//! ```
//!
//! A task's `{input}` is what the flow was given, `{<state>}` the last report of that state and `{last}` the last
//! report of all. `done` ends the flow; a flow ends too after its `most_steps` steps of agents ([`MOST_STEPS`] where
//! it names none). An unrecognized transition pauses for a choice.
//!
//! A state with no `task` waits for a word from outside: a person's answer, something that happened elsewhere
//! (a pull request merged, a ticket closed). The run is kept in a file of its own and the flow returns; `/flow resume
//! <run> <word> [what to add]` goes on from there in the conversation that started the run. `on` at the flow's top
//! holds words every waiting state takes; a waiting state's word may lead `back`, to the state it came from.
//!
//! ```toml
//! on = { closed = "done" }
//!
//! [states.ask]
//! on = { approved = "fix", declined = "done" }   # waits; what is added after the word is this state's report
//! ```
//!
//! A state with `run` in place of a task is the person's own command, with no agent and no model: it is run in
//! the project with what the flow is at in its environment (as a hook is), what it prints is the state's report,
//! and the state after it is `next`, or the one the last `NEXT: <word>` line it printed names. A command that
//! fails, or names no word the state has, leaves the run waiting there: `again` runs it once more, and a word of
//! the state's, told from outside, goes on as from any waiting state. So a program that keeps the facts (is the
//! pull request green, is the ticket closed) decides the way without a model, and does what is to be done on the
//! way (move the ticket, post the draft).
//!
//! ```toml
//! most_steps = 60                     # the agents' steps of one run, all its legs together; 20 where none is named
//!
//! [states.checks]
//! run = "ci-state"                    # prints `NEXT: green`, `NEXT: red`, or nothing yet
//! on = { green = "review", red = "fix" }
//!
//! [states.fix]
//! task = "Fix what the checks say: {checks}"
//! next = "checks"
//! most = 3                            # the fourth time it would work, the run goes to `past` instead
//! past = "ask"
//! ```
//!
//! A flow tells the frontend each state it enters ([`Event::FlowStep`]), where it waits ([`Event::FlowWaits`]) and
//! how it ends ([`Event::FlowEnded`]), and runs the person's hooks there ([`crate::hooks`]).

use crate::agents::Agents;
use crate::events::{Event, Status};
use crate::frontend::Frontend;
use crate::hooks::{self, Hooks};
use crate::interrupt::Interrupt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The most steps of agents in one run of a flow that names no `most_steps`: a loop between two states ends there.
pub const MOST_STEPS: usize = 20;
/// The most states one leg of a run goes through, commands and states passed over included: a loop of states that
/// ask no model ends there.
const MOST_MOVES: usize = 200;
/// The word that runs a waiting command state's command once more.
const AGAIN: &str = "again";
/// The state that ends a flow.
const DONE: &str = "done";
/// Where a waiting state's word leads to go back to the state it came from.
const BACK: &str = "back";

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    #[serde(skip)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub start: String,
    /// The words every waiting state takes, and where each leads.
    #[serde(default)]
    pub on: BTreeMap<String, String>,
    /// The models that take over in every state whose model is not there, where the state names none.
    #[serde(default)]
    pub fallback: Vec<String>,
    /// The most steps of agents in one run, all its legs together; none: [`MOST_STEPS`].
    pub most_steps: Option<usize>,
    pub states: BTreeMap<String, State>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// The agent of one's own that works in it; `None`: the general agent.
    pub agent: Option<String>,
    /// What its agent is to do; none, and no `run`: the state waits for a word from outside.
    #[serde(default)]
    pub task: String,
    /// Independent named tasks, joined as a JSON object before going to next.
    #[serde(default)]
    pub parallel: BTreeMap<String, String>,
    /// The person's command that works in it in place of an agent: what it prints is the state's report.
    #[serde(default)]
    pub run: String,
    /// The most times it works in one run; the time after, the run goes to `past` instead.
    pub most: Option<usize>,
    /// The state a run goes to once this one worked `most` times.
    pub past: Option<String>,
    /// How many times in a row its agent may not finish; each time before the last leaves the run waiting there.
    pub tries: Option<usize>,
    /// The state a run goes to once its agent did not finish `tries` times in a row.
    pub failed: Option<String>,
    /// The state after it, whatever it reports.
    pub next: Option<String>,
    /// The state after it for each word its report ends with (`NEXT: <word>`), or, waiting, it is told.
    #[serde(default)]
    pub on: BTreeMap<String, String>,
    /// The model its agent works with, in place of the agent's and the session's.
    pub model: Option<String>,
    pub effort: Option<crate::model::Effort>,
    /// The models that take over when its model is not there.
    #[serde(default)]
    pub fallback: Vec<String>,
}

impl State {
    /// Whether a command works in it, in place of an agent.
    fn commands(&self) -> bool {
        !self.run.trim().is_empty()
    }

    fn waits(&self) -> bool {
        self.parallel.is_empty() && self.task.trim().is_empty() && !self.commands()
    }

    /// Whether `again` runs it once more: a command, or an agent that may be tried again.
    fn again(&self) -> bool {
        self.commands() || self.tries.is_some()
    }
}

impl Flow {
    /// What is wrong with it, if anything: a state it goes to that it does not have, an agent there is not.
    fn check(&self, agents: &[String]) -> Result<(), String> {
        let known = |s: &String| s == DONE || self.states.contains_key(s);
        if !known(&self.start) {
            return Err(format!("it starts at `{}`, a state it does not have", self.start));
        }
        if let Some(to) = self.on.values().find(|s| !known(s) && *s != BACK) {
            return Err(format!("its `on` goes to `{to}`, a state it does not have"));
        }
        for (name, state) in &self.states {
            // (`back` is where a word told from outside may lead: from a state that waits, or a command's.)
            let back = |s: &String| (state.waits() || state.commands()) && s == BACK;
            if let Some(to) = state.next.iter().chain(state.on.values()).find(|s| !known(s) && !back(s)) {
                return Err(format!("its state `{name}` goes to `{to}`, a state it does not have"));
            }
            if state.waits() && (state.agent.is_some() || state.next.is_some() || state.on.is_empty()) {
                return Err(format!(
                    "its state `{name}` has no task, so it waits for a word: it needs `on`, and no `agent` or `next`"
                ));
            }
            if state.next.is_some() != state.on.is_empty() {
                return Err(format!("its state `{name}` needs one of `next` and `on`"));
            }
            if !state.parallel.is_empty()
                && (state.commands()
                    || !state.task.trim().is_empty()
                    || state.next.is_none()
                    || state
                        .parallel
                        .iter()
                        .any(|(k, v)| k.is_empty() || k.contains(['.', '{', '}']) || v.trim().is_empty()))
            {
                return Err(format!("parallel state {name} needs named tasks and next, without task or run"));
            }
            let agents_own = state.agent.is_some()
                || state.model.is_some()
                || state.effort.is_some()
                || !state.fallback.is_empty()
                || !state.task.trim().is_empty();
            if state.commands() && agents_own {
                return Err(format!(
                    "its state `{name}` runs a command, so no agent works in it: it takes no `task`, `agent`, `model`, \
                     `effort` or `fallback`"
                ));
            }
            match (&state.most, &state.past) {
                (None, None) => {}
                (Some(_), Some(past)) if !state.waits() && known(past) => {}
                (Some(_), Some(past)) if !state.waits() => {
                    return Err(format!("its state `{name}` goes to `{past}`, a state it does not have"));
                }
                _ => {
                    return Err(format!(
                        "its state `{name}` needs `most` and `past` together, and only where an agent or a command \
                         works"
                    ));
                }
            }
            match (&state.tries, &state.failed) {
                (None, None) => {}
                (Some(_), Some(failed)) if !state.waits() && !state.commands() && known(failed) => {}
                (Some(_), Some(failed)) if !state.waits() && !state.commands() => {
                    return Err(format!("its state `{name}` goes to `{failed}`, a state it does not have"));
                }
                _ => {
                    return Err(format!(
                        "its state `{name}` needs `tries` and `failed` together, and only where an agent works"
                    ));
                }
            }
            if let Some(agent) = state.agent.as_ref().filter(|a| !agents.contains(a)) {
                return Err(format!("its state `{name}` has the agent `{agent}`, and there is none of that name"));
            }
        }
        Ok(())
    }

    /// Where `word`, told a run waiting in `state`, leads: the state's own words first, then the flow's.
    fn told(&self, state: &State, word: &str) -> Option<String> {
        let word = word.to_lowercase();
        state.on.iter().chain(&self.on).find(|(k, _)| k.to_lowercase() == word).map(|(_, to)| to.clone())
    }

    /// The words a run waiting in `state` takes: the state's own, the flow's, and `again` for a command or an agent
    /// that may be tried again.
    pub fn words(&self, state: &State) -> Vec<String> {
        let mut words: Vec<String> = Vec::new();
        for key in state.on.keys().chain(self.on.keys()) {
            if !words.iter().any(|w| w.to_lowercase() == key.to_lowercase()) {
                words.push(key.clone());
            }
        }
        if state.again() && !words.iter().any(|w| w.to_lowercase() == AGAIN) {
            words.push(AGAIN.to_string());
        }
        words
    }
}

/// A run of a flow: where it is and what its steps reported. Kept while it waits, as `<runs>/<id>.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    /// Each accepted reply advances this even when the flow waits in the same state again.
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub base: Option<String>,
    pub flow: String,
    pub input: String,
    /// The state it is in.
    pub at: String,
    /// The state before it, where `back` leads.
    #[serde(default)]
    pub came_from: Option<String>,
    #[serde(default)]
    pub reports: BTreeMap<String, String>,
    #[serde(default)]
    pub last: Option<String>,
    /// The steps its agents took, all its legs together.
    #[serde(default)]
    pub steps: usize,
    /// How many times each state worked, all its legs together.
    #[serde(default)]
    pub times: BTreeMap<String, usize>,
    /// How many times in a row each state's agent did not finish.
    #[serde(default)]
    pub failures: BTreeMap<String, usize>,
}

impl Run {
    pub fn prompt(&self, flow: &Flow, state: &State) -> Event {
        Event::FlowWaits {
            run: self.id.clone(),
            revision: self.revision,
            input: self.input.lines().next().unwrap_or_default().chars().take(80).collect(),
            flow: self.flow.clone(),
            state: self.at.clone(),
            words: flow.words(state),
        }
    }
}

/// What a flow runs with: the background agents and the turn's stop, who is shown its work, its hooks, and the
/// folder of the runs that wait (none: a run cannot wait).
pub struct Around<'a> {
    pub agents: &'a Agents,
    pub stop: &'a Interrupt,
    pub frontend: &'a dyn Frontend,
    pub hooks: &'a Hooks,
    pub root: &'a Path,
    pub runs: Option<&'a Path>,
}

impl Around<'_> {
    /// Runs `commands` of the person's hooks with what the flow is at in the environment: `KLEENE_FLOW`,
    /// `KLEENE_RUN`, `KLEENE_STATE`, `KLEENE_FROM` (the state before it), and `KLEENE_WORD` and `KLEENE_REPORT`
    /// where there is one.
    fn hook(&self, commands: &[String], run: &Run, word: &str, report: &str) -> Result<String, String> {
        hooks::run(commands, self.root, &env_of(run, word, report), self.stop)
    }

    /// The same for a hook that follows what was done: what it says is shown, its failure stops nothing.
    fn follow(&self, commands: &[String], run: &Run, word: &str, report: &str) {
        hooks::follow(commands, self.root, &env_of(run, word, report), self.stop, self.frontend);
    }
}

fn env_of<'a>(run: &'a Run, word: &'a str, report: &'a str) -> [(&'static str, &'a str); 7] {
    [
        ("KLEENE_FLOW", run.flow.as_str()),
        ("KLEENE_RUN", run.id.as_str()),
        ("KLEENE_STATE", run.at.as_str()),
        ("KLEENE_FROM", run.came_from.as_deref().unwrap_or_default()),
        ("KLEENE_INPUT", run.input.as_str()),
        ("KLEENE_WORD", word),
        ("KLEENE_REPORT", report),
    ]
}

/// The flows in `dirs` (folders of `<name>.toml`), the first directory's winning over later ones of the same name;
/// with what is wrong with each file that is not a flow.
pub fn load(dirs: &[PathBuf]) -> (Vec<Flow>, Vec<String>) {
    let (mut flows, mut wrong): (Vec<Flow>, Vec<String>) = (Vec::new(), Vec::new());
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        let mut files: Vec<PathBuf> =
            entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "toml")).collect();
        files.sort();
        for file in files {
            match parse(&file) {
                Ok(flow) if !flows.iter().any(|f| f.name == flow.name) => flows.push(flow),
                Ok(_) => {}
                Err(e) => wrong.push(format!("{}: {e}", file.display())),
            }
        }
    }
    (flows, wrong)
}

fn parse(file: &Path) -> Result<Flow, String> {
    let text = fs::read_to_string(file).map_err(|e| e.to_string())?;
    let mut flow: Flow = toml::from_str(&text).map_err(|e| e.to_string())?;
    flow.name = file.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(flow)
}

/// A state's task, its placeholders put in from the flow's input and the reports so far; with, when the state
/// chooses its next, how to name it.
fn task_of(state: &State, input: &str, reports: &BTreeMap<String, String>, last: Option<&str>) -> String {
    // (A report is put in as what another agent said, marked as such: its words of what it does or does not do are
    // of that agent. Put in bare, "I only report, I don't fix" of the finder kept the fixer from fixing.)
    let quoted = |step: &str, report: &str| {
        format!("\n<report of the step `{step}`, by another agent>\n{}\n</report>\n", report.trim())
    };
    // (One pass over the task as written: what is put in is never read again for placeholders, so an input or a
    // report that holds `{find}` stays as it was.)
    let mut quoted_any = false;
    let (mut task, mut rest) = (String::new(), state.task.as_str());
    while let Some(open) = rest.find('{') {
        task.push_str(&rest[..open]);
        rest = &rest[open..];
        let name = rest[1..].find('}').map(|close| &rest[1..=close]);
        let step = name.and_then(|n| if n == "last" { last } else { Some(n) });
        let put = match (name, step.and_then(|s| reports.get_key_value(s))) {
            (Some("input"), _) => Some(input.to_string()),
            (_, Some((step, report))) => {
                quoted_any = true;
                Some(quoted(step, report))
            }
            _ => step.and_then(|s| {
                let (key, field) = s.split_once('.')?;
                let key = if key == "last" { last? } else { key };
                let json: serde_json::Value = serde_json::from_str(reports.get(key)?).ok()?;
                let value = json.get(field)?;
                quoted_any = true;
                Some(quoted(s, &value.as_str().map_or_else(|| value.to_string(), str::to_owned)))
            }),
        };
        if let (Some(put), Some(name)) = (put, name) {
            task.push_str(&put);
            rest = &rest[name.len() + 2..];
        } else {
            task.push('{');
            rest = &rest[1..];
        }
    }
    task.push_str(rest);
    if quoted_any {
        task.push_str(
            "\n\nA report above is what another agent of this flow found or did: use what it found; what it says it \
             does or does not do is of that agent, not of you. Your task is the one given here.",
        );
    }
    if !state.on.is_empty() {
        let words: Vec<&str> = state.on.keys().map(String::as_str).collect();
        task.push_str(&format!(
            "\n\nEnd your report with a last line `NEXT: <word>`, the word one of: {}.",
            words.join(", ")
        ));
    }
    task
}

/// The next state after a report: `next`, or the one its last `NEXT:` line names.
fn next_of(state: &State, report: &str) -> Result<String, String> {
    if let Some(next) = &state.next {
        return Ok(next.clone());
    }
    let named = report
        .lines()
        .rev()
        .find_map(|l| l.trim().trim_matches('*').trim().strip_prefix("NEXT:"))
        .map(|w| w.trim().trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_').to_lowercase());
    // (A word is the state's whatever its case: `Approved` in the flow is `NEXT: approved` in a report.)
    match named.as_deref().and_then(|w| state.on.iter().find(|(k, _)| k.to_lowercase() == w)) {
        Some((_, to)) => Ok(to.clone()),
        None => Err(format!(
            "its report named {} as what comes next, and the state has {}",
            named.map_or_else(|| "nothing".into(), |w| format!("`{w}`")),
            state.on.keys().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// The flows, one a line with what each is for: what `/flow` shows.
pub fn listing(flows: &[Flow], wrong: &[String], waiting: &[Run]) -> String {
    // (Markdown, as an answer is shown: a list, and what is typed in code.)
    let mut lines: Vec<String> = flows.iter().map(|f| format!("- `/flow {}`: {}", f.name, f.description)).collect();
    lines.extend(wrong.iter().map(|w| format!("- Not a flow: `{w}`")));
    lines.extend(waiting.iter().map(|r| format!("- The run `{}` of `{}` waits at `{}`", r.id, r.flow, r.at)));
    let how = if flows.is_empty() {
        "No flows: a flow is `.kleene/flows/<name>.toml` (or `~/.config/kleene/flows/<name>.toml`)."
    } else if waiting.is_empty() {
        "`/flow <name> <input>` runs one; only you run a flow."
    } else {
        "`/flow <name> <input>` runs one, `/flow resume <run> <word> [what to add]` goes on with one that waits; only \
         you run a flow."
    };
    if lines.is_empty() { how.to_string() } else { format!("{}\n\n{how}", lines.join("\n")) }
}

/// The runs that wait in `dir`, oldest first.
pub fn waiting(dir: &Path) -> Vec<Run> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut runs: Vec<(std::time::SystemTime, Run)> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let run = serde_json::from_str(&fs::read_to_string(e.path()).ok()?).ok()?;
            Some((e.metadata().and_then(|m| m.modified()).ok()?, run))
        })
        .collect();
    runs.sort_by_key(|(at, _)| *at);
    runs.into_iter().map(|(_, run)| run).collect()
}

/// Runs `flow` on `input`, each step's agent in the background, one after another, until it ends, waits for a word
/// or `stop` is raised: the steps' reports (and, waiting, how to go on), or why it stopped with the reports so far.
pub fn run(flow: &Flow, input: &str, around: &Around) -> Result<String, String> {
    let kinds: Vec<String> = around.agents.kinds().iter().map(|k| k.name.clone()).collect();
    flow.check(&kinds).map_err(|why| format!("The flow `{}` cannot run: {why}.", flow.name))?;
    let run = Run { id: run_id(&flow.name), flow: flow.name.clone(), input: input.to_string(), ..Run::default() };
    let run = Run { at: flow.start.clone(), ..run };
    around.frontend.emit(Event::FlowStarted { run: run.id.clone(), flow: flow.name.clone(), word: None });
    around.follow(&around.hooks.flow_start, &run, "", "");
    go(flow, run, around, "")
}

/// Goes on with the run `args` names (`<run> <word> [what to add]`) from the state where it waits: the word leads
/// to the next state, and what is added is that state's report.
pub fn resume(flows: &[Flow], args: &str, around: &Around) -> Result<String, String> {
    let mut words = args.trim().splitn(3, char::is_whitespace);
    let (id, word) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
    let added = words.next().unwrap_or_default().trim();
    let (id, expected) = match id.rsplit_once('@') {
        Some((id, v)) => (id, Some(v.parse::<u64>().map_err(|_| "Invalid flow revision.")?)),
        None => (id, None),
    };
    let Some(dir) = around.runs else { return Err("No run of a flow is kept here, so none waits.".into()) };
    if id.is_empty() || word.is_empty() || id.contains(['/', '\\', '.']) {
        return Err("Say which run goes on, and with which word: `/flow resume <run> <word> [what to add]`.".into());
    }
    // (Taken by renaming its file: of two that go on with one run at once, one does.)
    let (file, taken) = (dir.join(format!("{id}.json")), dir.join(format!("{id}.taken-{}", std::process::id())));
    fs::rename(&file, &taken).map_err(|_| format!("No run `{id}` waits."))?;
    let read: Option<Run> = fs::read_to_string(&taken).ok().and_then(|t| serde_json::from_str(&t).ok());
    let found = read.and_then(|run| {
        let flow = flows.iter().find(|f| f.name == run.flow)?;
        Some((flow, run))
    });
    if let Some((flow, run)) = &found
        && expected.is_some_and(|v| v != run.revision)
    {
        fs::rename(&taken, &file).map_err(|e| format!("Could not restore the current run: {e}"))?;
        if let Some(state) = flow.states.get(&run.at) {
            around.frontend.emit(run.prompt(flow, state));
        }
        return Err("Another session advanced this flow. Your answer was not applied. Review the current step.".into());
    }
    let to = found.as_ref().and_then(|(flow, run)| {
        let state = flow.states.get(&run.at)?;
        // (A command's `again` runs it once more, where the flow gives the word no way of its own.)
        let again = || (state.again() && word.eq_ignore_ascii_case(AGAIN)).then(|| run.at.clone());
        flow.told(state, word).or_else(again)
    });
    let (Some((flow, mut run)), Some(to)) = (found, to) else {
        let _ = fs::rename(&taken, &file);
        let words = flows
            .iter()
            .find_map(|f| {
                let run: Run = serde_json::from_str(&fs::read_to_string(&file).ok()?).ok()?;
                Some(words_of(f, f.states.get(&run.at).filter(|_| f.name == run.flow)?))
            })
            .map_or_else(|| "its flow is not there now".into(), |w| format!("it takes {w}"));
        return Err(format!("The run `{id}` does not go on with `{word}`: {words}."));
    };
    let kinds: Vec<String> = around.agents.kinds().iter().map(|k| k.name.clone()).collect();
    if let Err(why) = flow.check(&kinds) {
        let _ = fs::rename(&taken, &file);
        return Err(format!("The flow `{}` cannot run: {why}.", flow.name));
    }
    if run.base.is_some()
        && let Err(why) = crate::agents::Worktree::flow(around.root, &run.id, run.base.as_deref())
    {
        fs::rename(&taken, &file).map_err(|e| e.to_string())?;
        return Err(why);
    }
    run.revision += 1;
    let _ = fs::remove_file(&taken);
    around.frontend.emit(Event::FlowStarted {
        run: run.id.clone(),
        flow: flow.name.clone(),
        word: Some(word.to_lowercase()),
    });
    around.follow(&around.hooks.flow_start, &run, word, added);
    if !added.is_empty() {
        run.reports.insert(run.at.clone(), added.to_string());
        run.last = Some(run.at.clone());
    }
    let back = run.came_from.clone().unwrap_or_else(|| flow.start.clone());
    // (A word told from outside is someone's say that the run goes on: each state's `most` is counted anew. A
    // command's `again` is no such word.)
    if to != run.at {
        run.times.clear();
    }
    // (Once more in the same state came from where it came before.)
    if to != run.at {
        run.came_from = Some(run.at.clone());
        run.at = if to == BACK { back } else { to };
        return go(flow, run, around, "");
    }
    go(flow, run, around, AGAIN)
}

/// The words a run waiting in `state` takes, in words.
fn words_of(flow: &Flow, state: &State) -> String {
    let words: Vec<String> = flow.words(state).iter().map(|w| format!("`{w}`")).collect();
    words.join(", ")
}

/// A name for a new run of `flow`, its own among the runs of every kleene on this computer.
fn run_id(flow: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    let flow: String = flow.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '-' }).collect();
    format!("{flow}-{ms:x}-{:x}-{n}", std::process::id())
}

/// Runs `run` of `flow` on from where it is.
/// `word` is the word the run goes on with where it stays in its state (`again`): the state's command is told it.
fn go(flow: &Flow, mut run: Run, around: &Around, word: &str) -> Result<String, String> {
    let mut word = word;
    let name = &flow.name;
    let most_steps = flow.most_steps.unwrap_or(MOST_STEPS);
    let mut trail: Vec<String> = Vec::new();
    let mut moves = 0;
    let mut tree = if run.base.is_some() {
        crate::agents::Worktree::flow(around.root, &run.id, run.base.as_deref())?.map(std::sync::Arc::new)
    } else {
        None
    };
    loop {
        if run.at == DONE {
            return Ok(ended(around, &run, true, format!("The flow `{name}` is done.\n\n{}", trail.join("\n\n"))));
        }
        let state = &flow.states[&run.at];
        if state.waits() {
            return wait(flow, &run, around, &trail);
        }
        moves += 1;
        if moves > MOST_MOVES {
            let why = format!(
                "The flow `{name}` went through {MOST_MOVES} states without waiting or ending.\n\n{}",
                trail.join("\n\n")
            );
            return Err(ended(around, &run, false, why));
        }
        // (A state that worked its `most` times is passed over: the run goes where `past` says.)
        let worked = run.times.get(&run.at).copied().unwrap_or_default();
        if let (Some(most), Some(past)) = (state.most, &state.past)
            && worked >= most
        {
            trail.push(format!("Step `{}` worked {worked} times, its most: on to `{past}`.", run.at));
            run.came_from = Some(std::mem::replace(&mut run.at, past.clone()));
            continue;
        }
        if state.commands() {
            *run.times.entry(run.at.clone()).or_default() += 1;
            around.frontend.emit(Event::FlowStep {
                run: run.id.clone(),
                flow: name.clone(),
                state: run.at.clone(),
                agent: 0,
            });
            let before = run.last.as_ref().and_then(|s| run.reports.get(s)).cloned().unwrap_or_default();
            // (What it prints is its report; a failure, or no word the state has, leaves the run waiting here.)
            // (Asked once more by `again`, it is told so: `KLEENE_WORD` is empty the first time in the state.)
            let cwd = tree.as_ref().map_or(around.root, |t| t.path.as_path());
            let said = hooks::run(
                std::slice::from_ref(&state.run),
                cwd,
                &env_of(&run, std::mem::take(&mut word), &before),
                around.stop,
            );
            let next = said.as_ref().map_err(Clone::clone).and_then(|said| next_of(state, said));
            if let Ok(said) = &said {
                trail.push(format!("Step `{}` (command):\n{said}", run.at));
                run.reports.insert(run.at.clone(), said.clone());
                run.last = Some(run.at.clone());
            }
            // (A command that says `back` sends the run where it came from, as a person's word does.)
            let next = next.map(|next| match next.as_str() {
                BACK => run.came_from.clone().unwrap_or_else(|| flow.start.clone()),
                _ => next,
            });
            match next {
                Ok(next) => {
                    around.follow(&around.hooks.step_end, &run, &next, said.as_deref().unwrap_or_default());
                    run.came_from = Some(std::mem::replace(&mut run.at, next));
                    continue;
                }
                Err(why) => {
                    trail.push(format!("Step `{}` (command) names no way on yet: {why}.", run.at));
                    return wait(flow, &run, around, &trail);
                }
            }
        }
        let count = state.parallel.len().max(1);
        if run.steps.saturating_add(count) > most_steps {
            let why = format!("The flow `{name}` went past {most_steps} steps.\n\n{}", trail.join("\n\n"));
            return Err(ended(around, &run, false, why));
        }
        run.steps += count;
        *run.times.entry(run.at.clone()).or_default() += 1;

        // (A `step_start` hook says what the step's agent needs to know now, or refuses the step.)
        let extra = match around.hook(&around.hooks.step_start, &run, "", "") {
            Ok(more) => more,
            Err(why) => {
                trail.push(format!("Step `{}` was refused by a hook: {why}", run.at));
                let why = format!("The flow `{name}` stopped at `{}`.\n\n{}", run.at, trail.join("\n\n"));
                return Err(ended(around, &run, false, why));
            }
        };
        if state.parallel.is_empty() && tree.is_none() {
            tree = crate::agents::Worktree::flow(around.root, &run.id, None)
                .map_err(|why| ended(around, &run, false, why))?
                .map(std::sync::Arc::new);
            run.base = tree.as_ref().map(|t| t.base.clone());
        }
        let scoped = tree.as_ref().filter(|_| state.parallel.is_empty()).map(|tree| around.agents.in_tree(tree));
        let step = Around { agents: scoped.as_ref().unwrap_or(around.agents), ..*around };
        let Ok(answer) = run_tasks(flow, state, &run, &step, &extra, &mut trail) else {
            // (A state with `tries` is tried again by `again`; after its last try in a row the run goes to `failed`.
            // A stop is the person's, and no try.)
            if let (Some(tries), Some(failed), false) = (state.tries, &state.failed, around.stop.is_raised()) {
                let failures = run.failures.entry(run.at.clone()).or_default();
                *failures += 1;
                if *failures < tries {
                    return wait(flow, &run, around, &trail);
                }
                trail.push(format!("Step `{}` did not finish {tries} times in a row: on to `{failed}`.", run.at));
                run.failures.remove(&run.at);
                run.came_from = Some(std::mem::replace(&mut run.at, failed.clone()));
                continue;
            }
            let why = format!("The flow `{name}` stopped at `{}`.\n\n{}", run.at, trail.join("\n\n"));
            return Err(ended(around, &run, false, why));
        };
        run.failures.remove(&run.at);
        run.reports.insert(run.at.clone(), answer.clone());
        run.last = Some(run.at.clone());
        let next = match next_of(state, &answer) {
            Ok(next) => next,
            Err(why) => {
                trail.push(format!("Choose the next step: {why}."));
                return wait(flow, &run, around, &trail);
            }
        };
        around.follow(&around.hooks.step_end, &run, &next, &answer);
        run.came_from = Some(std::mem::replace(&mut run.at, next));
    }
}

/// Start all independent tasks before joining. The agent pool bounds actual concurrency.
fn run_tasks(
    flow: &Flow,
    state: &State,
    run: &Run,
    around: &Around,
    extra: &str,
    trail: &mut Vec<String>,
) -> Result<String, ()> {
    let mut jobs = Vec::new();
    let kind = kind_of(flow, state, around.agents);
    let mut start = |name: &str, template: &State| {
        let mut task = task_of(template, &run.input, &run.reports, run.last.as_deref());
        if !extra.is_empty() {
            task.push_str(&format!("\n\n{extra}"));
        }
        let id = around.agents.standalone(&task, kind.as_ref());
        let label = if name.is_empty() { run.at.clone() } else { format!("{}.{name}", run.at) };
        around.frontend.emit(Event::FlowStep {
            run: run.id.clone(),
            flow: flow.name.clone(),
            state: label.clone(),
            agent: id,
        });
        jobs.push((id, name.to_string(), label));
    };
    if state.parallel.is_empty() {
        start("", state);
    } else {
        for (name, task) in &state.parallel {
            if around.stop.is_raised() {
                break;
            }
            start(name, &State { task: task.clone(), ..State::default() });
        }
    }
    let ids: Vec<_> = jobs.iter().map(|job| job.0).collect();
    if let Err(failed) = around.agents.join_group(&ids, Duration::from_hours(24), around.stop) {
        for id in ids {
            around.agents.stop(id);
        }
        let why = around
            .agents
            .result(failed, false, Duration::ZERO, &|| false)
            .and_then(Result::ok)
            .and_then(|r| r.reason)
            .unwrap_or_else(|| "interrupted or timed out".into());
        let label = jobs.iter().find(|j| j.0 == failed).map_or(run.at.as_str(), |j| j.2.as_str());
        trail.push(format!("Step {label} (agent {failed}) did not finish: {why}"));
        return Err(());
    }
    let mut reports = BTreeMap::new();
    for (id, key, label) in &jobs {
        let result = around.agents.result(*id, false, Duration::ZERO, &|| false);
        let Some(Ok(result)) =
            result.filter(|r| r.as_ref().is_ok_and(|r| r.status == Status::Done) && !around.stop.is_raised())
        else {
            for (other, _, _) in &jobs {
                around.agents.stop(*other);
            }
            trail.push(format!("Step {label} (agent {id}) did not finish."));
            return Err(());
        };
        trail.push(format!("Step {label} (agent {id}):\n{}", result.answer));
        if key.is_empty() {
            return Ok(result.answer);
        }
        reports.insert(key, result.answer);
    }
    if around.stop.is_raised() {
        return Err(());
    }
    serde_json::to_string(&reports).map_err(|_| ())
}

/// The agent that works in `state`: its agent of one's own, or the general one, with the model, the effort and the
/// models to fall back on the state and the flow name over its own.
fn kind_of(flow: &Flow, state: &State, agents: &Agents) -> Option<crate::subagents::Subagent> {
    let own = state.agent.as_ref().and_then(|a| agents.kinds().iter().find(|k| &k.name == a)).cloned();
    let fallback = if state.fallback.is_empty() { &flow.fallback } else { &state.fallback };
    if state.model.is_none() && state.effort.is_none() && fallback.is_empty() {
        return own;
    }
    let mut kind = own.unwrap_or_default();
    kind.model = state.model.clone().or(kind.model);
    kind.effort = state.effort.or(kind.effort);
    if !fallback.is_empty() {
        kind.fallback.clone_from(fallback);
    }
    Some(kind)
}

/// Keeps `run`, which waits in a state of `flow` for a word, and says how it goes on.
fn wait(flow: &Flow, run: &Run, around: &Around, trail: &[String]) -> Result<String, String> {
    let (name, at) = (&flow.name, &run.at);
    let kept = around.runs.ok_or_else(|| "no run is kept here".to_string()).and_then(|dir| {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(run).map_err(|e| e.to_string())?;
        // (Written aside and renamed: one that goes on with it never reads half of it.)
        let aside = dir.join(format!("{}.writing", run.id));
        fs::write(&aside, text)
            .and_then(|()| fs::rename(&aside, dir.join(format!("{}.json", run.id))))
            .map_err(|e| e.to_string())
    });
    if let Err(why) = kept {
        let why = format!("The flow `{name}` cannot wait at `{at}`: {why}.\n\n{}", trail.join("\n\n"));
        return Err(ended(around, run, false, why));
    }
    around.frontend.emit(run.prompt(flow, &flow.states[at]));
    around.follow(&around.hooks.flow_waits, run, "", "");
    let how = format!(
        "The flow `{name}` waits at `{at}` for {}. It goes on with `/flow resume {} <word> [what to add]`.",
        words_of(flow, &flow.states[at]),
        run.id
    );
    Ok(if trail.is_empty() { how } else { format!("{how}\n\n{}", trail.join("\n\n")) })
}

/// Tells that `run` ended, `ok` or not, and runs the `flow_end` hooks: `report`, as it was.
fn ended(around: &Around, run: &Run, ok: bool, report: String) -> String {
    around.frontend.emit(Event::FlowEnded { run: run.id.clone(), flow: run.flow.clone(), state: run.at.clone(), ok });
    around.follow(&around.hooks.flow_end, run, if ok { DONE } else { "" }, &report);
    if run.base.is_some()
        && let Ok(Some(tree)) = crate::agents::Worktree::flow(around.root, &run.id, run.base.as_deref())
    {
        if ok {
            tree.remove_if_unused(around.root);
        }
        if tree.path.exists() {
            return format!("{report}\n\nFlow checkout: {} ({})", tree.path.display(), tree.branch);
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIX: &str = r#"
description = "Fix a bug"
start = "find"

[states.find]
agent = "bug-hunter"
task = "Find the cause of: {input}"
next = "fix"

[states.fix]
task = "Fix {find} (last: {last})"
next = "review"

[states.review]
task = "Review"
on = { approved = "done", changes = "fix" }
"#;

    #[test]
    fn a_flow_is_read_checked_and_moves_by_its_reports() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("fix.toml"), FIX).unwrap();
        fs::write(tmp.path().join("broken.toml"), "start = \"a\"\n[states.a]\ntask = \"x\"\nnext = \"b\"\n").unwrap();
        fs::write(tmp.path().join("garbled.toml"), "start = ").unwrap();
        let (flows, wrong) = load(&[tmp.path().to_path_buf()]);
        assert_eq!(flows.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["broken", "fix"]);
        assert_eq!(wrong.len(), 1, "{wrong:?}");
        assert!(flows[0].check(&[]).unwrap_err().contains("`b`, a state it does not have"));
        let fix = &flows[1];
        assert!(fix.check(&[]).unwrap_err().contains("the agent `bug-hunter`"));
        assert_eq!(fix.check(&["bug-hunter".into()]), Ok(()));

        let reports = BTreeMap::from([("find".to_string(), "an off-by-one".to_string())]);
        let task = task_of(&fix.states["fix"], "x", &reports, Some("find"));
        let quoted = "\n<report of the step `find`, by another agent>\nan off-by-one\n</report>\n";
        assert!(task.starts_with(&format!("Fix {quoted} (last: {quoted})")), "{task}");
        assert!(task.contains("is of that agent, not of you"));
        let review = &fix.states["review"];
        assert!(task_of(review, "", &reports, None).ends_with("one of: approved, changes."));
        let odd = State { task: "{input} {nope} {".into(), next: Some("done".into()), ..State::default() };
        assert!(task_of(&odd, "has {find}", &reports, None).starts_with("has {find} {nope} {"));
        let upper = State { on: BTreeMap::from([("Approved".into(), "done".into())]), ..State::default() };
        assert_eq!(next_of(&upper, "NEXT: Approved"), Ok("done".into()));
        assert_eq!(next_of(review, "Looks fine.\n**NEXT: Approved.**"), Ok("done".into()));
        assert_eq!(next_of(review, "NEXT: changes\n"), Ok("fix".into()));
        assert!(next_of(review, "no word").unwrap_err().contains("named nothing"));
        assert_eq!(next_of(&fix.states["find"], "anything"), Ok("fix".into()));
        let listed = listing(&flows, &wrong, &[]);
        assert!(listed.starts_with("- `/flow broken`: \n- `/flow fix`: Fix a bug\n- Not a flow: `"), "{listed}");
        assert!(listed.ends_with("`/flow <name> <input>` runs one; only you run a flow."));
        assert!(listing(&[], &[], &[]).starts_with("No flows"));
    }

    const ASKS: &str = r#"
start = "fix"
on = { closed = "done" }

[states.fix]
task = "Fix {input}"
next = "ask"

[states.ask]
on = { approved = "review", again = "back" }

[states.review]
task = "Review {ask}"
next = "done"
"#;

    /// A frontend that keeps the flow's events.
    #[derive(Default)]
    struct Seen(std::sync::Mutex<Vec<Event>>);
    impl Frontend for Seen {
        fn emit(&self, event: Event) {
            if matches!(
                event,
                Event::FlowStarted { .. } | Event::FlowStep { .. } | Event::FlowWaits { .. } | Event::FlowEnded { .. }
            ) {
                self.0.lock().unwrap().push(event);
            }
        }
        fn ask(&self, _: crate::frontend::Question) -> crate::events::Answer {
            crate::events::Answer::Nobody
        }
        fn mode(&self) -> crate::events::Mode {
            crate::events::Mode::Auto
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn a_flow_waits_for_a_word_kept_and_goes_on_with_it_from_its_file() {
        let tmp = tempfile::tempdir().unwrap();
        let mut flow: Flow = toml::from_str(ASKS).unwrap();
        flow.name = "asks".into();
        let agents = crate::agents::tests::agents_with(
            std::sync::Arc::new(crate::agents::tests::Echo),
            std::sync::Arc::new(crate::frontend::Nobody),
        );
        let hooks = Hooks {
            step_start: vec!["echo the checks are red".into()],
            flow_end: vec!["echo \"$KLEENE_RUN $KLEENE_WORD\" > ended".into()],
            ..Hooks::default()
        };
        let (seen, stop, runs) = (Seen::default(), Interrupt::default(), tmp.path().join("runs"));
        let around = Around {
            agents: &agents,
            stop: &stop,
            frontend: &seen,
            hooks: &hooks,
            root: tmp.path(),
            runs: Some(&runs),
        };

        let said = run(&flow, "the login", &around).unwrap();
        let kept = waiting(&runs);
        assert_eq!(kept.len(), 1);
        let id = kept[0].id.clone();
        assert!(said.starts_with("The flow `asks` waits at `ask` for `again`, `approved`, `closed`."), "{said}");
        assert!(said.contains(&format!("`/flow resume {id} <word> [what to add]`")), "{said}");
        assert!(kept[0].reports["fix"].contains("the checks are red"), "a step_start hook adds to the task");
        assert_eq!((kept[0].at.as_str(), kept[0].steps), ("ask", 1));
        let words = vec!["again".to_string(), "approved".into(), "closed".into()];
        assert_eq!(
            seen.0.lock().unwrap().split_off(0),
            [
                Event::FlowStarted { run: id.clone(), flow: "asks".into(), word: None },
                Event::FlowStep { run: id.clone(), flow: "asks".into(), state: "fix".into(), agent: 1 },
                Event::FlowWaits {
                    run: id.clone(),
                    revision: 0,
                    input: "the login".into(),
                    flow: "asks".into(),
                    state: "ask".into(),
                    words
                },
            ]
        );

        let wrong = resume(std::slice::from_ref(&flow), &format!("{id} nope"), &around).unwrap_err();
        assert!(wrong.ends_with("does not go on with `nope`: it takes `again`, `approved`, `closed`."), "{wrong}");
        assert_eq!(waiting(&runs).len(), 1, "a wrong word leaves the run waiting");

        resume(std::slice::from_ref(&flow), &format!("{id} Again"), &around).unwrap();
        assert_eq!((waiting(&runs)[0].at.as_str(), waiting(&runs)[0].steps), ("ask", 2), "back to `fix`, and again");

        let stale = resume(std::slice::from_ref(&flow), &format!("{id}@0 approved"), &around).unwrap_err();
        assert!(stale.contains("Another session"));
        assert_eq!(waiting(&runs)[0].revision, 1);
        let done = resume(std::slice::from_ref(&flow), &format!("{id} approved ship it on Monday"), &around).unwrap();
        assert!(done.starts_with("The flow `asks` is done.") && done.contains("ship it on Monday"), "{done}");
        assert!(waiting(&runs).is_empty());
        assert_eq!(fs::read_to_string(tmp.path().join("ended")).unwrap().trim(), format!("{id} done"));
        let last = seen.0.lock().unwrap().last().cloned();
        assert_eq!(
            last,
            Some(Event::FlowEnded { run: id.clone(), flow: "asks".into(), state: "done".into(), ok: true })
        );
        let gone = resume(std::slice::from_ref(&flow), &format!("{id} approved"), &around).unwrap_err();
        assert_eq!(gone, format!("No run `{id}` waits."));

        let nowhere = Around { runs: None, ..around };
        assert!(run(&flow, "x", &nowhere).unwrap_err().starts_with("The flow `asks` cannot wait at `ask`"));
        let mut odd = flow.clone();
        odd.states.get_mut("ask").unwrap().agent = Some("reviewer".into());
        assert!(odd.check(&["reviewer".into()]).unwrap_err().contains("has no task, so it waits"));
        odd.states.get_mut("fix").unwrap().next = Some("back".into());
        odd.states.get_mut("ask").unwrap().agent = None;
        assert!(odd.check(&[]).unwrap_err().contains("goes to `back`"), "only a waiting state goes back");

        assert_eq!(kind_of(&flow, &flow.states["fix"], &agents), None, "the general agent as it is");
        let mut chosen = flow.clone();
        chosen.fallback = vec!["cursor:auto".into()];
        chosen.states.get_mut("fix").unwrap().model = Some("codex:gpt-5".into());
        let kind = kind_of(&chosen, &chosen.states["fix"], &agents).unwrap();
        assert_eq!(
            (kind.name.as_str(), kind.model.as_deref(), kind.fallback.as_slice()),
            ("", Some("codex:gpt-5"), ["cursor:auto".to_string()].as_slice())
        );
    }
    const CHECKS: &str = r#"
start = "checks"
most_steps = 5
on = { closed = "done" }

[states.checks]
run = "echo \"from=$KLEENE_FROM\" >> seen; cat state 2>/dev/null"
on = { green = "ship", red = "fix" }

[states.fix]
task = "Fix {checks}"
next = "checks"
most = 2
past = "ask"

[states.ask]
on = { approved = "ship" }

[states.ship]
run = "echo \"shipped after: $KLEENE_REPORT\" | tee shipped"
next = "done"
"#;

    /// A model that refuses every call.
    struct Down;
    impl crate::model::Model for Down {
        fn name(&self) -> &'static str {
            "down"
        }
        fn complete(
            &self,
            _: &crate::model::Request<'_>,
            _: &Interrupt,
            _: &mut dyn FnMut(&crate::model::Delta),
        ) -> Result<crate::model::Reply, crate::model::ModelError> {
            Err(crate::model::ModelError::Refused { status: 400, body: "no".into() })
        }
    }

    const TRIED: &str = r#"
start = "ready"

[states.ready]
run = "echo \"word=$KLEENE_WORD\" >> words; cat go 2>/dev/null"
on = { go = "work" }

[states.work]
task = "Do {input}"
next = "done"
tries = 2
failed = "ask"

[states.ask]
on = { approved = "work" }
"#;

    #[test]
    fn parallel_reports_are_selected_by_field_and_unknown_transitions_wait() {
        let tmp = tempfile::tempdir().unwrap();
        let mut flow: Flow = toml::from_str(
            r#"
start="inspect"
[states.inspect]
parallel={ api="API {input}", ui="UI {input}" }
next="review"
[states.review]
task="Review {inspect.api}"
on={ accept="done", retry="inspect" }
"#,
        )
        .unwrap();
        flow.name = "parallel".into();
        let agents = crate::agents::tests::agents_with(
            std::sync::Arc::new(crate::agents::tests::Echo),
            std::sync::Arc::new(crate::frontend::Nobody),
        );
        let seen = Seen::default();
        let around = Around {
            agents: &agents,
            stop: &Interrupt::default(),
            frontend: &seen,
            hooks: &Hooks::default(),
            root: tmp.path(),
            runs: Some(tmp.path()),
        };
        run(&flow, "audit", &around).unwrap();
        let runs = waiting(tmp.path());
        let kept = &runs[0];
        assert_eq!(kept.steps, 3);
        assert!(kept.reports["review"].contains("API audit"));
        assert!(!kept.reports["review"].contains("UI audit"));
        assert!(agents.unreported(1).is_none());
        assert!(resume(&[flow], &format!("{} accept", kept.id), &around).unwrap().contains("is done"));
    }

    #[test]
    fn an_agent_that_does_not_finish_is_tried_again_and_then_the_run_goes_where_failed_says() {
        let tmp = tempfile::tempdir().unwrap();
        let mut flow: Flow = toml::from_str(TRIED).unwrap();
        flow.name = "tried".into();
        assert_eq!(flow.check(&[]), Ok(()));
        let agents =
            crate::agents::tests::agents_with(std::sync::Arc::new(Down), std::sync::Arc::new(crate::frontend::Nobody));
        let (seen, stop, runs, hooks) =
            (Seen::default(), Interrupt::default(), tmp.path().join("runs"), Hooks::default());
        let around = Around {
            agents: &agents,
            stop: &stop,
            frontend: &seen,
            hooks: &hooks,
            root: tmp.path(),
            runs: Some(&runs),
        };

        // A command is told when it is asked once more: `KLEENE_WORD` is `again` then, and empty the first time.
        run(&flow, "the login", &around).unwrap();
        let id = waiting(&runs)[0].id.clone();
        fs::write(tmp.path().join("go"), "NEXT: go\n").unwrap();
        // The agent's first try does not finish: the run waits at its state, for `again`.
        let said = resume(std::slice::from_ref(&flow), &format!("{id} again"), &around).unwrap();
        assert_eq!(fs::read_to_string(tmp.path().join("words")).unwrap(), "word=\nword=again\n");
        assert!(said.starts_with("The flow `tried` waits at `work` for `again`."), "{said}");
        assert_eq!(waiting(&runs)[0].failures["work"], 1);
        // The second in a row is its last: the run goes to `failed`, and the count starts again.
        let said = resume(std::slice::from_ref(&flow), &format!("{id} again"), &around).unwrap();
        assert!(said.starts_with("The flow `tried` waits at `ask` for `approved`."), "{said}");
        assert!(said.contains("did not finish 2 times in a row: on to `ask`"), "{said}");
        let kept = waiting(&runs);
        assert!(kept[0].failures.is_empty() && kept[0].came_from.as_deref() == Some("work"));

        let mut odd = flow.clone();
        odd.states.get_mut("work").unwrap().failed = None;
        assert!(odd.check(&[]).unwrap_err().contains("needs `tries` and `failed` together"));
        odd.states.get_mut("work").unwrap().failed = Some("nowhere".into());
        assert!(odd.check(&[]).unwrap_err().contains("goes to `nowhere`"));
        odd.states.get_mut("work").unwrap().tries = None;
        odd.states.get_mut("work").unwrap().failed = None;
        odd.states.get_mut("ready").unwrap().tries = Some(2);
        odd.states.get_mut("ready").unwrap().failed = Some("ask".into());
        assert!(odd.check(&[]).unwrap_err().contains("only where an agent works"));
    }

    #[test]
    fn a_command_state_decides_the_way_without_a_model_and_waits_where_it_names_none() {
        let tmp = tempfile::tempdir().unwrap();
        let mut flow: Flow = toml::from_str(CHECKS).unwrap();
        flow.name = "checks".into();
        assert_eq!(flow.check(&[]), Ok(()));
        let agents = crate::agents::tests::agents_with(
            std::sync::Arc::new(crate::agents::tests::Echo),
            std::sync::Arc::new(crate::frontend::Nobody),
        );
        let (seen, stop, runs, hooks) =
            (Seen::default(), Interrupt::default(), tmp.path().join("runs"), Hooks::default());
        let around = Around {
            agents: &agents,
            stop: &stop,
            frontend: &seen,
            hooks: &hooks,
            root: tmp.path(),
            runs: Some(&runs),
        };

        // The command names no word yet: the run waits there, for the state's words, the flow's and `again`.
        let said = run(&flow, "the login", &around).unwrap();
        assert!(
            said.starts_with("The flow `checks` waits at `checks` for `green`, `red`, `closed`, `again`."),
            "{said}"
        );
        let kept = waiting(&runs);
        let id = kept[0].id.clone();
        assert_eq!((kept[0].at.as_str(), kept[0].steps, kept[0].times["checks"]), ("checks", 0, 1));
        let words: Vec<String> = ["green", "red", "closed", "again"].map(String::from).to_vec();
        assert_eq!(
            seen.0.lock().unwrap().split_off(0),
            [
                Event::FlowStarted { run: id.clone(), flow: "checks".into(), word: None },
                Event::FlowStep { run: id.clone(), flow: "checks".into(), state: "checks".into(), agent: 0 },
                Event::FlowWaits {
                    run: id.clone(),
                    revision: 0,
                    input: "the login".into(),
                    flow: "checks".into(),
                    state: "checks".into(),
                    words
                },
            ]
        );

        // Once more with the checks red: fix, check, fix, check, and the third fix is passed over to `ask`.
        fs::write(tmp.path().join("state"), "two tests fail\nNEXT: red\n").unwrap();
        let said = resume(std::slice::from_ref(&flow), &format!("{id} again"), &around).unwrap();
        assert!(said.starts_with("The flow `checks` waits at `ask` for `approved`, `closed`."), "{said}");
        assert!(said.contains("Step `fix` worked 2 times, its most: on to `ask`."), "{said}");
        let kept = waiting(&runs);
        assert_eq!((kept[0].at.as_str(), kept[0].steps, kept[0].times["fix"]), ("ask", 2, 2));
        assert!(kept[0].reports["fix"].contains("two tests fail"), "a command's report is put in a task");
        let from = fs::read_to_string(tmp.path().join("seen")).unwrap();
        assert_eq!(from.lines().collect::<Vec<_>>(), ["from=", "from=", "from=fix", "from=fix"]);

        // A word told from outside counts each state anew: sent back, `fix` works again, twice more. A command
        // state takes `back` too, as a word told to it or as what it says.
        let mut again = flow.clone();
        again.states.get_mut("ask").unwrap().on.insert("more".into(), "back".into());
        again.states.get_mut("checks").unwrap().on.insert("undo".into(), "back".into());
        assert_eq!(again.check(&[]), Ok(()));
        let copy = tmp.path().join("kept-run.json");
        fs::copy(runs.join(format!("{id}.json")), &copy).unwrap();
        let said = resume(std::slice::from_ref(&again), &format!("{id} more"), &around).unwrap();
        assert!(said.starts_with("The flow `checks` waits at `ask` for"), "{said}");
        let kept = waiting(&runs);
        assert_eq!((kept[0].steps, kept[0].times["fix"]), (4, 2), "each state counted from the word on");
        fs::rename(&copy, runs.join(format!("{id}.json"))).unwrap();
        seen.0.lock().unwrap().clear();

        // A command with `next` does what is to be done on the way, with the report before it.
        let done = resume(std::slice::from_ref(&flow), &format!("{id} approved"), &around).unwrap();
        assert!(done.starts_with("The flow `checks` is done."), "{done}");
        let shipped = fs::read_to_string(tmp.path().join("shipped")).unwrap();
        assert!(shipped.starts_with("shipped after: two tests fail"), "{shipped}");

        // A word told from outside goes on from a waiting command as from any waiting state.
        fs::remove_file(tmp.path().join("state")).unwrap();
        run(&flow, "x", &around).unwrap();
        let id = waiting(&runs)[0].id.clone();
        let done = resume(std::slice::from_ref(&flow), &format!("{id} Green"), &around).unwrap();
        assert!(done.starts_with("The flow `checks` is done."), "{done}");

        // A command that fails leaves its run waiting too, and its agents' steps are the flow's own number.
        let mut failing = flow.clone();
        failing.states.get_mut("ship").unwrap().run = "echo no network >&2; exit 3".into();
        fs::write(tmp.path().join("state"), "NEXT: green\n").unwrap();
        let said = run(&failing, "x", &around).unwrap();
        assert!(said.starts_with("The flow `checks` waits at `ship` for `closed`, `again`."), "{said}");
        assert!(said.contains("names no way on yet") && said.contains("no network"), "{said}");
        let id = waiting(&runs)[0].id.clone();
        resume(std::slice::from_ref(&flow), &format!("{id} again"), &around).unwrap();
        assert!(waiting(&runs).is_empty());
        let mut long = flow.clone();
        long.states.get_mut("fix").unwrap().most = Some(9);
        fs::write(tmp.path().join("state"), "NEXT: red\n").unwrap();
        assert!(run(&long, "x", &around).unwrap_err().starts_with("The flow `checks` went past 5 steps."));
        let mut round = flow.clone();
        round.states.get_mut("fix").unwrap().run = "true".into();
        round.states.get_mut("fix").unwrap().task = String::new();
        round.states.get_mut("fix").unwrap().most = Some(1000);
        let spun = run(&round, "x", &around).unwrap_err();
        assert!(spun.starts_with("The flow `checks` went through 200 states without waiting or ending."), "{spun}");

        let mut odd = flow.clone();
        odd.states.get_mut("ship").unwrap().task = "Ship".into();
        assert!(odd.check(&[]).unwrap_err().contains("runs a command, so no agent works in it"));
        odd.states.get_mut("ship").unwrap().task = String::new();
        odd.states.get_mut("fix").unwrap().past = None;
        assert!(odd.check(&[]).unwrap_err().contains("needs `most` and `past` together"));
        odd.states.get_mut("fix").unwrap().past = Some("nowhere".into());
        assert!(odd.check(&[]).unwrap_err().contains("goes to `nowhere`"));
    }
}
