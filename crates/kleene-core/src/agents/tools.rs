//! The tools the agent has for agents in the background: start, result, list, tell and stop.

use super::{Agents, Entry, not_yours};
use crate::background::{Background, GO_ON, Waiting};
use crate::events::Status;
use crate::frontend::Frontend;
use crate::tools::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use serde_json::{Value, json};
use std::time::Duration;

pub struct StartAgent(pub(super) Agents);
pub struct AgentResult(pub(super) Agents);
pub struct ListAgents(pub(super) Agents);
pub struct TellAgent(pub(super) Agents);
pub struct StopAgent(pub(super) Agents);

/// The agent a call names. (A model may write the number as a string, `"1"`: read as 0, the report of agent 1 was
/// never taken.)
pub(super) fn number(args: &Value) -> Option<u32> {
    let agent = &args["agent"];
    agent.as_u64().or_else(|| agent.as_str()?.trim().parse().ok())?.try_into().ok()
}

impl Tool for StartAgent {
    fn spec(&self) -> Spec {
        let mut description = "Start an agent in the background on a task of its own, with the same tools. It works \
            in parallel with you; take its report with `agent_result`. Give it everything it needs to know: it sees \
            nothing of this conversation. In a Git repository it works in a worktree of its own, on its own branch, so \
            that agents never disturb each other or you; when the agents have finished, merge their branches into \
            yours (`git merge <branch>`), settle the conflicts, then remove the worktrees and branches."
            .to_string();
        let mut parameters = json!({"task": {"type": "string"}});
        let kinds = self.0.kinds();
        if !kinds.is_empty() {
            // (As Claude Code's: the person's agents are named here, each with what it is for; one the person names
            // with @ is the one to give the work to.)
            let listed: Vec<String> = kinds.iter().map(|k| format!("`{}`: {}", k.name, k.description)).collect();
            description.push_str(&format!(
                " With `agent`, it is one of the person's own agents, with its own instructions and tools: start one \
                 when the work is one it is for, and always the one the person names with @. Theirs: {}.",
                listed.join("; ")
            ));
            let names: Vec<&str> = kinds.iter().map(|k| k.name.as_str()).collect();
            parameters["agent"] = json!({"type": "string", "enum": names});
        }
        Spec {
            name: "start_agent".into(),
            label: "Agent".into(),
            description,
            parameters: object(parameters, &["task"]),
            effect: Effect::Observe,
            subject: Some("task".into()),
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let task = text(args, "task").trim();
        if task.is_empty() {
            return Outcome::failed("Give `task`.");
        }
        let name = text(args, "agent").trim();
        let kind = self.0.kinds().iter().find(|k| k.name == name);
        if !name.is_empty() && kind.is_none() {
            let names: Vec<&str> = self.0.kinds().iter().map(|k| k.name.as_str()).collect();
            return Outcome::failed(format!("There is no agent `{name}`: there are {}.", names.join(", ")));
        }
        let id = self.0.start(task, kind);
        let who = kind.map_or_else(String::new, |k| format!(" ({})", k.name));
        Outcome::done(format!("Agent {id}{who} started."), View::Summary(format!("Agent {id}{who} started")))
    }
}

impl Tool for AgentResult {
    fn spec(&self) -> Spec {
        Spec {
            name: "agent_result".into(),
            label: "Agent result".into(),
            description: "The report of an agent you started, or the output of a command the person sent to the \
                background: with `wait` true, waits for it to finish (up to 30 minutes)."
                .into(),
            parameters: object(json!({"agent": {"type": "integer"}, "wait": {"type": "boolean"}}), &["agent"]),
            effect: Effect::Observe,
            subject: None,
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let Some(id) = number(args) else { return Outcome::failed("Give `agent`, its number.") };
        if !self.0.yours(id) {
            return Outcome::failed(not_yours(id));
        }
        let wait = args["wait"].as_bool().unwrap_or(false);
        // (Waiting stops when the main agent is stopped.)
        let longest = place.interrupt.remaining().unwrap_or(Duration::from_mins(30)).min(Duration::from_mins(30));
        let waiting = place.background.as_ref().filter(|_| wait).map(Background::wait);
        let sent = || waiting.as_ref().is_some_and(Waiting::sent);
        let word = self.0.registry().agents.get(&id).map_or("Agent", Entry::word);
        match self.0.result(id, wait, longest, &|| place.interrupt.is_raised() || sent()) {
            None if sent() && waiting.as_ref().is_some_and(Waiting::taken_back) => Outcome::done(
                format!(
                    "{word} {id} is still working. The person wrote meanwhile, then took their message back: wait \
                     for {id} again when you need its result. {GO_ON}"
                ),
                View::Summary(format!("{word} {id} works on in the background")),
            ),
            None if sent() && waiting.as_ref().is_some_and(Waiting::for_message) => Outcome::done(
                format!(
                    "{word} {id} is still working. The person wrote meanwhile, and their message comes first: answer \
                     it, then wait for {id} again when you need its result."
                ),
                View::Summary(format!("{word} {id} works on in the background")),
            ),
            None if sent() => Outcome::done(
                format!("{word} {id} is still working: the person wants you not to wait for it. {GO_ON}"),
                View::Summary(format!("{word} {id} works on in the background")),
            ),
            None => {
                Outcome::done(format!("{word} {id} is still working."), View::Summary(format!("{word} {id} works")))
            }
            Some(Err(why)) => Outcome::failed(why),
            Some(Ok(result)) if word == "Command" => Outcome::done(
                format!("Command {id} ended.\n{}", result.answer),
                View::Summary(format!("Command {id}: {}", result.reason.as_deref().unwrap_or("done"))),
            ),
            Some(Ok(result)) => {
                let word = if result.status == Status::Done { "finished" } else { "stopped" };
                Outcome::done(
                    format!("Agent {id} {word}.\n{}", result.report()),
                    View::Summary(format!("Agent {id} {word}")),
                )
            }
        }
    }

    fn waits(&self, args: &Value) -> bool {
        args["wait"].as_bool().unwrap_or(false)
    }
}

/// The most characters of a task shown in the list.
const LISTED_TASK: usize = 160;

impl Tool for ListAgents {
    fn spec(&self) -> Spec {
        Spec {
            name: "list_agents".into(),
            label: "Agents".into(),
            description: "The background agents of this conversation, and the commands the person sent to the \
                background: each one's number, whether it works (or waits its turn: a few work at once), and its \
                task."
                .into(),
            parameters: object(json!({}), &[]),
            effect: Effect::Observe,
            subject: None,
        }
    }

    fn call(&mut self, _: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let registry = self.0.registry();
        let listed: Vec<String> = registry
            .agents
            .iter()
            .map(|(id, entry)| {
                let mut task = entry.task.split_whitespace().collect::<Vec<_>>().join(" ");
                if task.chars().count() > LISTED_TASK {
                    task = task.chars().take(LISTED_TASK).chain(['…']).collect();
                }
                format!("{} {id}, {}: {task}", entry.word(), entry.state())
            })
            .collect();
        if listed.is_empty() {
            return Outcome::done("There are no background agents.", View::Summary("No agents".into()));
        }
        Outcome::done(listed.join("\n"), View::Lines(listed))
    }
}

impl Tool for TellAgent {
    fn spec(&self) -> Spec {
        Spec {
            name: "tell_agent".into(),
            label: "Tell agent".into(),
            description: "Tell a background agent something more while it works (a correction, a new fact, a further \
                task): it reads it at its next step."
                .into(),
            parameters: object(
                json!({"agent": {"type": "integer"}, "message": {"type": "string"}}),
                &["agent", "message"],
            ),
            effect: Effect::Observe,
            subject: Some("message".into()),
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let message = text(args, "message").trim();
        let (Some(id), false) = (number(args), message.is_empty()) else {
            return Outcome::failed("Give `agent`, its number, and `message`.");
        };
        match self.0.tell(id, message) {
            Ok(()) => Outcome::done(
                format!("Agent {id} reads it at its next step."),
                View::Summary(format!("Agent {id} was told")),
            ),
            Err(why) => Outcome::failed(why),
        }
    }
}

impl Tool for StopAgent {
    fn spec(&self) -> Spec {
        Spec {
            name: "stop_agent".into(),
            label: "Stop agent".into(),
            description: "Stop a background agent or command: the one with the number `agent`, or with `all` true \
                every one that still works. What it changed stays."
                .into(),
            parameters: object(json!({"agent": {"type": "integer"}, "all": {"type": "boolean"}}), &[]),
            effect: Effect::Observe,
            subject: None,
        }
    }

    fn call(&mut self, args: &Value, _: &Place, _: &dyn Frontend) -> Outcome {
        let stopped = match (number(args), args["all"].as_bool().unwrap_or(false)) {
            (Some(id), false) if !self.0.yours(id) => return Outcome::failed(not_yours(id)),
            (None, true) if self.0.only.is_some() => {
                let ids: Vec<u32> = self.0.registry().agents.keys().copied().collect();
                let mine: Vec<u32> = ids.into_iter().filter(|id| self.0.yours(*id)).collect();
                self.0.stop_those(|id| mine.contains(&id))
            }
            (Some(id), false) if self.0.registry().agents.contains_key(&id) => {
                if !self.0.stop(id) {
                    return Outcome::done(
                        format!("Agent {id} had ended already."),
                        View::Summary(format!("Agent {id} had ended")),
                    );
                }
                vec![id]
            }
            (Some(id), false) => return Outcome::failed(format!("There is no agent {id}.")),
            (None, true) => self.0.stop_all(),
            _ => return Outcome::failed("Give `agent`, its number, or `all` true: one of the two."),
        };
        if stopped.is_empty() {
            return Outcome::done("No agent was working.", View::Summary("No agent was working".into()));
        }
        let names: Vec<String> = stopped.iter().map(ToString::to_string).collect();
        let said = format!("Stopped: agent {}.", names.join(", "));
        Outcome::done(said.clone(), View::Summary(said))
    }
}
