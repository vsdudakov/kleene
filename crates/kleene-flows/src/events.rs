//! What a run tells its caller ([`Event`]), what the caller sends back
//! ([`Command`], [`Answer`]), and how a run ends ([`RunResult`]). All of it
//! serializes to JSON, so an embedder can log or forward it as it is.

use crate::config::Mode;
use crate::model::Effort;
use crate::tools::{Effect, ToolView};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    RunStarted {
        run: String,
        flow: String,
    },
    StateEntered {
        state: String,
    },
    ModelStarted {
        effort: Effort,
    },
    /// While a reply streams: what it is doing and how many tokens came.
    ModelProgress {
        phase: Phase,
        tokens: u64,
    },
    /// What one model call cost: the time to its first token, its whole
    /// time, and its tokens (with those served from the prefix cache).
    ModelUsage {
        ttft_ms: u64,
        ms: u64,
        prompt: u64,
        cached: Option<u64>,
        completion: u64,
    },
    /// The reasoning of one reply, once it is complete.
    Thought {
        text: String,
        seconds: f64,
    },
    /// The words of one reply, once it is complete (markdown).
    Answer {
        text: String,
    },
    ToolStarted {
        title: String,
    },
    ToolFinished {
        title: String,
        ok: bool,
        view: ToolView,
    },
    /// A call waits for [`Command::Answer`] with this id.
    PermissionAsked {
        id: u64,
        title: String,
        question: String,
        effect: Effect,
        preview: Option<ToolView>,
        /// It would post or push outside this computer: no mode answers it, only a person or a rule.
        #[serde(default)]
        publication: bool,
    },
    /// A person step waits for [`Command::Answer`] with this id and [`Answer::Text`].
    PersonAsked {
        id: u64,
        question: String,
    },
    Note {
        tone: Tone,
        text: String,
    },
    /// The run waits for something other than the person (another run's write lease).
    Waiting {
        reason: String,
    },
    RunFinished {
        result: RunResult,
    },
    /// The run hands units to child agents and waits for [`Command::Answer`]
    /// with [`Answer::Results`] under this id; any other answer runs them in sequence.
    Delegated {
        id: u64,
        units: Vec<crate::split::Unit>,
    },
    UnitsWaiting {
        count: usize,
    },
    /// The model asked for a background agent: the harness starts (or
    /// queues) it and answers [`Answer::Text`] with its id under this id, or
    /// [`Answer::No`] with why not.
    AgentRequested {
        id: u64,
        flow: String,
        task: String,
    },
    /// The model asked how an agent it started ended: [`Answer::Text`] with
    /// its report, or that it is still running.
    AgentResultAsked {
        id: u64,
        agent: u32,
    },
    /// The session's settings, after a command changed them or on request.
    Settings {
        mode: Mode,
        effort: Effort,
        model: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Thinking,
    Writing,
    Calling,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// Runs a flow on a task. The chat flow continues the session's conversation.
    Start {
        flow: String,
        task: String,
    },
    Answer {
        id: u64,
        answer: Answer,
    },
    /// Stops the run in progress (an embedder also raises the interrupt).
    Cancel,
    /// Runs one unit of a split: its own check, and edits only to its files.
    StartUnit {
        unit: crate::split::Unit,
    },
    SetMode {
        mode: Mode,
    },
    SetEffort {
        effort: Effort,
    },
    SetModel {
        model: String,
    },
    /// Runs a command the person typed (`!cmd`) without the model; its output
    /// joins the next chat message as context.
    Shell {
        command: String,
    },
    /// Continues a kept conversation (`None`: the most recent).
    Resume {
        id: Option<String>,
    },
    /// Reports the kept conversations as a note.
    ListSessions,
    /// Reports the permission rules as a note.
    ShowPermissions,
    /// Goes back to before a chat turn (`None`: lists the turns).
    Rewind {
        turn: Option<usize>,
        code: bool,
        chat: bool,
    },
    /// Starts a new conversation.
    Clear,
    /// Reports the memory blocks as a note.
    ShowMemory,
    /// Adds a line to memory: the `human` block when it is about the person
    /// everywhere, else the project's.
    Remember {
        text: String,
        everywhere: bool,
    },
    /// Reports the endpoint's models as a note.
    ListModels,
    /// A message the person typed while a run works: the run in progress takes it at its next step, as
    /// Claude Code does; with none running it is a request of its own.
    Add {
        text: String,
    },
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Answer {
    Yes,
    /// Yes, and the same command or edits never ask again this session.
    Always,
    No {
        say: Option<String>,
    },
    Text {
        text: String,
    },
    /// The results of delegated units, in their order.
    Results {
        results: Vec<RunResult>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Done,
    Stuck,
    Cancelled,
    Failed,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Done => "done",
            Status::Stuck => "stuck",
            Status::Cancelled => "cancelled",
            Status::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    pub elapsed_ms: u64,
    pub model_calls: u32,
    pub tool_calls: u32,
    pub tokens_sent: u64,
    pub tokens_received: u64,
}

impl Stats {
    /// Adds `other`'s calls and tokens: work done inside this run (its time is already in this run's).
    pub fn add_calls(&mut self, other: &Stats) {
        self.model_calls += other.model_calls;
        self.tool_calls += other.tool_calls;
        self.tokens_sent += other.tokens_sent;
        self.tokens_received += other.tokens_received;
    }

    /// Adds all of `other`: a stage run before or after this one.
    pub fn add(&mut self, other: &Stats) {
        self.add_calls(other);
        self.elapsed_ms += other.elapsed_ms;
    }
}

/// Why a run that did not finish stopped, set where it was decided (ADR 0010). Only an `Internal` stop is
/// carried on by the general agent: the others are the person's, their rules', or the world's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopKind {
    /// A step of kleene's own failed: a workflow's contract, a stage, a tool.
    Internal,
    /// The request's shared budget is spent.
    Budget,
    /// A confirmed obstacle outside kleene: another project, access a service refused.
    External,
    /// A question was needed and there was nobody to ask.
    NoOneToAsk,
    /// The person stopped the run.
    Cancelled,
    /// A rule of the person's (a deny rule, a hook, a forbidden path) refused a step.
    RuleDenied,
    /// The person answered no.
    Refused,
}

impl StopKind {
    /// Whether the general agent carries the request on after a stop of this kind.
    pub fn carries_on(self) -> bool {
        self == StopKind::Internal
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunResult {
    pub run: String,
    pub flow: String,
    pub status: Status,
    /// Why it stopped, when it did not finish.
    pub reason: Option<String>,
    /// What kind of stop that was, when it is known (see [`StopKind`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<StopKind>,
    pub summary: String,
    /// The model's last words in this run (a review, an answer).
    #[serde(default)]
    pub answer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub findings: Option<crate::artifacts::findings::Findings>,
    /// Internal obligations passed to a parent pipeline. Pins can contain
    /// configuration bytes, so they are never printed in the public event stream.
    #[serde(default, skip_serializing)]
    pub checks: Vec<crate::artifacts::CheckSpec>,
    #[serde(default, skip_serializing)]
    pub patch: Option<crate::workspace::Patch>,
    pub files_changed: Vec<String>,
    pub stats: Stats,
    /// The files the run touched, as they were before it (`None`: absent).
    #[serde(default, skip_serializing)]
    pub before: std::collections::BTreeMap<String, Option<String>>,
}

impl RunResult {
    /// The final report, ending with the `Outcome: <word>` line.
    pub fn report(&self) -> String {
        let mut out = String::new();
        let text = if self.summary.is_empty() { &self.answer } else { &self.summary };
        if !text.is_empty() {
            let text = text.lines().filter(|l| !l.trim_start().starts_with("Outcome:")).collect::<Vec<_>>().join("\n");
            out.push_str(&format!("{}\n", text.trim_end()));
        }
        if let Some(reason) = &self.reason {
            out.push_str(&format!("Stopped: {reason}\n"));
        }
        if !self.files_changed.is_empty() {
            out.push_str(&format!("Changed: {}\n", self.files_changed.join(", ")));
        }
        let s = &self.stats;
        out.push_str(&format!(
            "Took {:.1}s, {} model calls, {} tokens sent.\nOutcome: {}",
            s.elapsed_ms as f64 / 1000.0,
            s.model_calls,
            s.tokens_sent,
            self.status.word()
        ));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_and_commands_are_json() {
        let e =
            Event::ToolFinished { title: "Read(a)".into(), ok: true, view: ToolView::Summary("Read 3 lines".into()) };
        let text = serde_json::to_string(&e).unwrap();
        assert!(text.starts_with(r#"{"type":"tool_finished""#), "{text}");
        let c: Command = serde_json::from_str(r#"{"type":"answer","id":3,"answer":{"type":"always"}}"#).unwrap();
        assert_eq!(c, Command::Answer { id: 3, answer: Answer::Always });
    }

    #[test]
    fn the_report_ends_with_the_outcome() {
        let r = RunResult {
            stop: None,
            run: "r".into(),
            flow: "fix".into(),
            status: Status::Done,
            reason: None,
            summary: "Fixed the discount.".into(),
            answer: String::new(),
            findings: None,
            checks: Vec::new(),
            patch: None,
            files_changed: vec!["src/a.rs".into()],
            stats: Stats { elapsed_ms: 5800, model_calls: 2, ..Stats::default() },
            before: std::collections::BTreeMap::new(),
        };
        let report = r.report();
        assert!(report.starts_with("Fixed the discount.\nChanged: src/a.rs\nTook 5.8s, 2 model calls"));
        assert!(report.ends_with("\nOutcome: done"));
    }
}
