//! Flows of one's own: a state machine, kept by the person or the project in `<name>.toml`, whose states each give
//! a task to an agent (an agent of one's own, [`crate::subagents`], or the general one), and whose transitions
//! follow from what that agent reports. The main agent runs one with the `flow` tool; the person types `/<name>`.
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
//! report of all. `done` ends the flow; a flow ends too after [`MOST_STEPS`] steps, or when a state's agent names
//! no next state it has.

use crate::agents::Agents;
use crate::events::Status;
use crate::frontend::Frontend;
use crate::tools::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The most steps of one flow: a loop between two states ends there.
pub const MOST_STEPS: usize = 20;
/// The state that ends a flow.
const DONE: &str = "done";

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    #[serde(skip)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub start: String,
    pub states: BTreeMap<String, State>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// The agent of one's own that works in it; `None`: the general agent.
    pub agent: Option<String>,
    pub task: String,
    /// The state after it, whatever it reports.
    pub next: Option<String>,
    /// The state after it for each word its report ends with (`NEXT: <word>`).
    #[serde(default)]
    pub on: BTreeMap<String, String>,
}

impl Flow {
    /// What is wrong with it, if anything: a state it goes to that it does not have, an agent there is not.
    fn check(&self, agents: &[String]) -> Result<(), String> {
        let known = |s: &String| s == DONE || self.states.contains_key(s);
        if !known(&self.start) {
            return Err(format!("it starts at `{}`, a state it does not have", self.start));
        }
        for (name, state) in &self.states {
            if let Some(to) = state.next.iter().chain(state.on.values()).find(|s| !known(s)) {
                return Err(format!("its state `{name}` goes to `{to}`, a state it does not have"));
            }
            if state.next.is_some() != state.on.is_empty() {
                return Err(format!("its state `{name}` needs one of `next` and `on`"));
            }
            if let Some(agent) = state.agent.as_ref().filter(|a| !agents.contains(a)) {
                return Err(format!("its state `{name}` has the agent `{agent}`, and there is none of that name"));
            }
        }
        Ok(())
    }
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
    let (mut task, mut rest) = (String::new(), state.task.as_str());
    while let Some(open) = rest.find('{') {
        task.push_str(&rest[..open]);
        rest = &rest[open..];
        let name = rest[1..].find('}').map(|close| &rest[1..=close]);
        let step = name.and_then(|n| if n == "last" { last } else { Some(n) });
        let put = match (name, step.and_then(|s| reports.get_key_value(s))) {
            (Some("input"), _) => Some(input.to_string()),
            (_, Some((step, report))) => Some(quoted(step, report)),
            _ => None,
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
    if !reports.is_empty() {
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

/// `flow`: runs a flow of one's own to its end, each state's agent in the background, one after another.
pub struct FlowTool {
    pub flows: Vec<Flow>,
    pub agents: Agents,
}

impl Tool for FlowTool {
    fn spec(&self) -> Spec {
        let listed: Vec<String> = self.flows.iter().map(|f| format!("`{}`: {}", f.name, f.description)).collect();
        let names: Vec<&str> = self.flows.iter().map(|f| f.name.as_str()).collect();
        Spec {
            name: "flow".into(),
            label: "Flow".into(),
            description: format!(
                "Run a flow the person or the project made: agents one after another, each on its step of the work, \
                 to its end; you get each step's report. Run it when the work is one it is for, with everything \
                 the work needs to be known as `input`. Flows: {}.",
                listed.join("; ")
            ),
            parameters: object(
                json!({"name": {"type": "string", "enum": names}, "input": {"type": "string"}}),
                &["name", "input"],
            ),
            effect: Effect::Observe,
            subject: Some("name".into()),
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let (name, input) = (text(args, "name").trim(), text(args, "input").trim());
        let Some(flow) = self.flows.iter().find(|f| f.name == name) else {
            let names: Vec<&str> = self.flows.iter().map(|f| f.name.as_str()).collect();
            return Outcome::failed(format!("There is no flow `{name}`: there are {}.", names.join(", ")));
        };
        let kinds: Vec<String> = self.agents.kinds().iter().map(|k| k.name.clone()).collect();
        if let Err(why) = flow.check(&kinds) {
            return Outcome::failed(format!("The flow `{name}` cannot run: {why}."));
        }
        let (mut at, mut reports, mut last, mut trail) =
            (flow.start.clone(), BTreeMap::new(), None::<String>, Vec::new());
        for step in 0..=MOST_STEPS {
            if at == DONE {
                return Outcome::done(
                    format!("The flow `{name}` is done.\n\n{}", trail.join("\n\n")),
                    View::Summary(format!("Flow {name} done, {} steps", trail.len())),
                );
            }
            if step == MOST_STEPS {
                break;
            }
            let state = &flow.states[&at];
            let kind = state.agent.as_ref().and_then(|a| self.agents.kinds().iter().find(|k| &k.name == a));
            let id = self.agents.start(&task_of(state, input, &reports, last.as_deref()), kind);
            // (A step waits as long as the turn may; the turn's stop stops the step's agent too.)
            let longest = place.interrupt.remaining().unwrap_or(Duration::from_hours(2));
            let result = self.agents.result(id, true, longest, &place.interrupt);
            let Some(Ok(result)) = result.filter(|r| r.as_ref().is_ok_and(|r| r.status == Status::Done)) else {
                self.agents.stop(id);
                trail.push(format!("Step `{at}` (agent {id}) did not finish."));
                return Outcome::failed(format!("The flow `{name}` stopped at `{at}`.\n\n{}", trail.join("\n\n")));
            };
            trail.push(format!("Step `{at}` (agent {id}):\n{}", result.answer));
            reports.insert(at.clone(), result.answer.clone());
            last = Some(at.clone());
            at = match next_of(state, &result.answer) {
                Ok(next) => next,
                Err(why) => {
                    return Outcome::failed(format!(
                        "The flow `{name}` stopped after `{at}`: {why}.\n\n{}",
                        trail.join("\n\n")
                    ));
                }
            };
        }
        Outcome::failed(format!("The flow `{name}` went past {MOST_STEPS} steps.\n\n{}", trail.join("\n\n")))
    }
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
        let odd =
            State { agent: None, task: "{input} {nope} {".into(), next: Some("done".into()), on: BTreeMap::new() };
        assert!(task_of(&odd, "has {find}", &reports, None).starts_with("has {find} {nope} {"));
        let upper = State {
            agent: None,
            task: String::new(),
            next: None,
            on: BTreeMap::from([("Approved".into(), "done".into())]),
        };
        assert_eq!(next_of(&upper, "NEXT: Approved"), Ok("done".into()));
        assert_eq!(next_of(review, "Looks fine.\n**NEXT: Approved.**"), Ok("done".into()));
        assert_eq!(next_of(review, "NEXT: changes\n"), Ok("fix".into()));
        assert!(next_of(review, "no word").unwrap_err().contains("named nothing"));
        assert_eq!(next_of(&fix.states["find"], "anything"), Ok("fix".into()));
    }
}
