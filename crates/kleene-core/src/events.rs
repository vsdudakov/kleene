//! The words between the core and a frontend (the terminal, the headless JSON, the voice, the bench).
//!
//! A frontend sends [`Command`]s and answers questions with an [`Answer`]; the core sends [`Event`]s. A turn ends
//! with a [`TurnResult`]. All of it is JSON, so a frontend may log or forward it as it is.

use crate::model::Effort;
use crate::tools::{Effect, View};
use serde::{Deserialize, Serialize};

/// What may happen without asking the person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Asks before every change and every command that may change something.
    #[default]
    /// (`ask` where it is written for others: an MCP server is told the mode by the name it knows.)
    #[serde(rename = "ask", alias = "manual", alias = "default")]
    Manual,
    /// Changes of files go ahead, by the file tools and by plain commands (`mkdir`, `mv`, `rm` … inside the project);
    /// other commands that may change something ask.
    #[serde(alias = "acceptEdits")]
    AcceptEdits,
    /// Nothing is changed: the agent reads, and presents a plan the person approves.
    Plan,
    /// Changes and commands go ahead. A publication (a push, a pull request, a comment) still asks, and so does what
    /// cannot be undone ([`crate::gate::danger`]).
    Auto,
}

impl Mode {
    /// The next mode on Shift+Tab: manual → accept edits → plan → auto → manual, as in Claude Code.
    pub fn cycled(self) -> Mode {
        match self {
            Mode::Manual => Mode::AcceptEdits,
            Mode::AcceptEdits => Mode::Plan,
            Mode::Plan => Mode::Auto,
            Mode::Auto => Mode::Manual,
        }
    }
}

/// By the names Claude Code gives them (`--permission-mode`), and kleene's earlier `ask`.
impl std::str::FromStr for Mode {
    type Err = String;

    fn from_str(name: &str) -> Result<Mode, String> {
        match name.trim().to_lowercase().replace(['-', '_'], "").as_str() {
            "manual" | "default" | "ask" => Ok(Mode::Manual),
            "acceptedits" => Ok(Mode::AcceptEdits),
            "plan" => Ok(Mode::Plan),
            "auto" => Ok(Mode::Auto),
            _ => Err(format!("No permission mode `{name}`: manual, acceptEdits, plan or auto.")),
        }
    }
}

/// What the core tells a frontend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// A turn began: the agent works on a message.
    TurnStarted {
        turn: String,
    },
    /// A model call began.
    ModelStarted {
        effort: Effort,
        /// The model chosen for this turn, when the one in the settings chooses by the request (`claude:auto`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    /// While a reply streams: what it is doing and how many tokens came.
    ModelProgress {
        phase: Phase,
        tokens: u64,
    },
    /// What one model call cost: the time to its first token, its whole time, its tokens, and its price in dollars
    /// where the model says it ([`crate::model::Usage::cost_usd`]).
    ModelUsage {
        ttft_ms: u64,
        ms: u64,
        prompt: u64,
        cached: Option<u64>,
        completion: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost_usd: Option<f64>,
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
        /// What it waits on can go on in the background ([`Command::SendToBackground`]).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        waits: bool,
    },
    /// The last lines the running tool has printed, newest last: each replaces the one before.
    ToolProgress {
        lines: Vec<String>,
    },
    ToolFinished {
        title: String,
        ok: bool,
        view: View,
    },
    /// A call waits for [`Command::Answer`] with this id.
    PermissionAsked {
        id: u64,
        title: String,
        question: String,
        effect: Effect,
        preview: Option<View>,
        /// It would push or post outside this computer: no mode answers it, only the person or their rule.
        publication: bool,
        /// The kind of command [`Answer::AlwaysKind`] would allow; none when there is none.
        kind: Option<String>,
    },
    /// The command the main agent waited on was sent to the background: it runs on under the number `agent`, and the
    /// turn goes on.
    SentToBackground {
        agent: u32,
        title: String,
        /// Not by the person's key: it made way for a message they typed, and the turn goes back to it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        quiet: bool,
    },
    /// An agent was started in the background on a task: it runs under the number `agent`, and is listed as `title`.
    AgentStarted {
        agent: u32,
        title: String,
        /// Only an explicit /bg request can be replayed from its title.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        retryable: bool,
    },
    /// The agent has no more turns. A `TurnFinished` alone may be followed by a pending clarification.
    AgentFinished {
        agent: u32,
    },
    /// The conversation is kept, or goes on, under `id`: what continues it later. None: a new one, not kept yet.
    Kept {
        id: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        resumed: bool,
    },
    /// The plan of plan mode: whether to carry it out. A yes ([`Answer`]) comes after the mode to do it in
    /// ([`Command::SetMode`]).
    PlanAsked {
        id: u64,
        plan: String,
    },
    /// A question to the person, answered in words (`Answer::No`'s `say`).
    QuestionAsked {
        id: u64,
        title: String,
        question: String,
    },
    Note {
        tone: Tone,
        text: String,
    },
    /// A message of the conversation that goes on (`--resume`, `/resume`), said before: the person's when `user`,
    /// else the model's.
    Earlier {
        user: bool,
        text: String,
    },
    /// A message sent while the agent worked goes to the model now: until this, it waited.
    Heard {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<u64>,
        text: String,
    },
    /// What the person typed while a turn worked and no model read before they stopped it: theirs again, not sent.
    Unsent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<u64>,
        text: String,
    },
    /// A turn ended.
    TurnFinished {
        result: TurnResult,
    },
    /// Something a background agent did: its own event, under its number.
    Agent {
        agent: u32,
        event: Box<Event>,
    },
    /// The settings now, after a command changed them or on request.
    Settings {
        mode: Mode,
        effort: Effort,
        model: String,
    },
    /// A run of a flow started, or went on from where it waited with `word`.
    FlowStarted {
        run: String,
        flow: String,
        word: Option<String>,
    },
    /// A run of a flow entered `state`, where background agent `agent` works; `0`: the state's own command does.
    FlowStep {
        run: String,
        flow: String,
        state: String,
        agent: u32,
    },
    /// A run of a flow waits in `state` for one of `words` from outside, kept until then.
    FlowWaits {
        run: String,
        #[serde(default)]
        revision: u64,
        #[serde(default)]
        input: String,
        flow: String,
        state: String,
        words: Vec<String>,
    },
    /// A run of a flow ended in `state`: done when `ok`, else stopped.
    FlowEnded {
        run: String,
        flow: String,
        state: String,
        ok: bool,
    },
    /// The conversation that goes on (`--resume`, `/resume`) has these runs of flows waiting, oldest first. Sent
    /// after its [`Event::Kept`], and only when there is one.
    FlowsWaiting {
        runs: Vec<Waiting>,
    },
}

/// A run of a flow that waits in `state` for one of `words`: what [`Event::FlowWaits`] says of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub run: String,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub input: String,
    pub flow: String,
    pub state: String,
    pub words: Vec<String>,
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

/// What a frontend asks of the core.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// A message of the person's: a turn of the agent. Sent while a turn works, the turn takes it at its next step.
    Say {
        text: String,
    },
    /// A follow-up with a client-assigned receipt. Agent zero is the main conversation.
    Submit {
        agent: u32,
        message: u64,
        text: String,
    },
    /// The answer to a question with this id.
    Answer {
        id: u64,
        answer: Answer,
    },
    /// Stops the turn in progress.
    Cancel,
    /// Starts an agent in the background on a task, as the main agent's `start_agent` does.
    Background {
        task: String,
    },
    /// Sends what an agent waits on (a command, an MCP call, another agent) to the background: the turn goes on.
    /// `agent`: a background agent's number; none, the main agent.
    SendToBackground {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<u32>,
    },
    /// What the person wrote while the turn works is read now: what the turn waits on goes to the background, and what
    /// cannot go there is stopped.
    SendNow,
    /// What the person wrote and the turn has not read yet is theirs again, to change it (`Event::Unsent`).
    TakeBack,
    /// Back to before turn `turn` (from 0): the files (`code`), the conversation (`chat`). With no turn, the turns
    /// are listed.
    Rewind {
        turn: Option<usize>,
        code: bool,
        chat: bool,
    },
    /// Shows the memory blocks.
    ShowMemory,
    /// Keeps a line in memory: the project's, or the person's own (`everywhere`).
    Remember {
        text: String,
        everywhere: bool,
    },
    /// Something more for a background agent while it works: it reads it at its next step.
    TellAgent {
        agent: u32,
        text: String,
    },
    /// Stops a background agent.
    StopAgent {
        agent: u32,
    },
    /// A background agent or command ended, and the main agent has not taken its report: the session sends this to
    /// itself, and the main agent reads the report as a turn of its own when it has none at work.
    AgentEnded {
        agent: u32,
    },
    SetMode {
        mode: Mode,
    },
    SetEffort {
        effort: Effort,
    },
    /// Another model; with `endpoint`, of that endpoint (its URL and key), else of the one in use.
    SetModel {
        model: String,
        endpoint: Option<(String, Option<crate::model::Key>)>,
    },
    /// Starts a new conversation.
    Clear,
    /// Continues a kept conversation (`None`: the most recent).
    Resume {
        id: Option<String>,
    },
    /// Reports the kept conversations as a note.
    ListSessions,
    /// Reports the permission rules as a note.
    ShowPermissions,
    /// `/flow`: the flows listed (no `args`), or `args` `<name> <input>`, that flow run ([`crate::chat::Chat::flow`]).
    Flow {
        args: String,
    },
    Shutdown,
}

/// The person's answer to a question.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Answer {
    Yes,
    /// Yes, and the same command (or any change) never asks again.
    Always,
    /// Yes, and no command of the same kind asks again (`git push *`).
    AlwaysKind,
    /// No; `say` is what the person said with it, for the agent.
    No {
        say: Option<String>,
    },
    /// There is nobody to ask (a run with no person, as on the bench).
    Nobody,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The agent answered.
    Done,
    /// The turn stopped before the agent answered: see [`Stop`].
    Stopped,
    /// The model could not be reached, or failed.
    Failed,
}

impl Status {
    /// The status as one word, for reports and logs.
    pub fn word(self) -> &'static str {
        match self {
            Status::Done => "done",
            Status::Stopped => "stopped",
            Status::Failed => "failed",
        }
    }
}

/// Why a turn stopped before the agent answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    /// The model's replies were cut off at the token limit again and again: the answer is not whole.
    CutOff,
    /// The person said no.
    Refused,
    /// The person stopped the turn.
    Cancelled,
    /// The work on the message took the model calls it may ([`crate::limits::Limits`], `max_turns`).
    MaxTurns,
    /// The run spent its budget (`max_budget_usd`).
    #[serde(rename = "max_budget_usd")]
    MaxBudget,
}

impl Stop {
    /// A limit of the run stopped the turn: nothing goes on after it.
    pub fn is_limit(self) -> bool {
        matches!(self, Stop::MaxTurns | Stop::MaxBudget)
    }
}

/// What one model call or a whole turn cost.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub elapsed_ms: u64,
    pub model_calls: u32,
    pub tool_calls: u32,
    pub tokens_sent: u64,
    pub tokens_received: u64,
    /// What its model calls cost in dollars, summed over those that said it; none when no call did (Codex, Cursor
    /// and most endpoints tell tokens only, and Claude Code tells its cost as its own turn ends).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

/// How a turn ended.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnResult {
    pub turn: String,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<Stop>,
    /// Why it stopped or failed, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The agent's last words.
    pub answer: String,
    pub files_changed: Vec<String>,
    pub stats: Stats,
}

impl TurnResult {
    /// This turn and the one that went on from it, as one: both answers, all the files, the whole cost.
    pub fn followed_by(self, next: TurnResult) -> TurnResult {
        let answers = [self.answer.trim_end(), next.answer.trim_end()];
        let answer = answers.into_iter().filter(|a| !a.is_empty()).collect::<Vec<_>>().join("\n\n");
        let mut files_changed = self.files_changed;
        for file in next.files_changed {
            if !files_changed.contains(&file) {
                files_changed.push(file);
            }
        }
        let stats = Stats {
            elapsed_ms: self.stats.elapsed_ms + next.stats.elapsed_ms,
            model_calls: self.stats.model_calls + next.stats.model_calls,
            tool_calls: self.stats.tool_calls + next.stats.tool_calls,
            tokens_sent: self.stats.tokens_sent + next.stats.tokens_sent,
            tokens_received: self.stats.tokens_received + next.stats.tokens_received,
            cost_usd: match (self.stats.cost_usd, next.stats.cost_usd) {
                (None, None) => None,
                (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
            },
        };
        TurnResult { answer, files_changed, stats, ..next }
    }

    /// The final report, ending with the `Outcome: <word>` line.
    pub fn report(&self) -> String {
        let mut out = String::new();
        if !self.answer.trim().is_empty() {
            out.push_str(&format!("{}\n", self.answer.trim_end()));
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
        let e = Event::ToolFinished { title: "Read(a)".into(), ok: true, view: View::Summary("Read 3 lines".into()) };
        assert!(serde_json::to_string(&e).unwrap().starts_with(r#"{"type":"tool_finished""#));
        let c: Command = serde_json::from_str(r#"{"type":"answer","id":3,"answer":{"type":"always"}}"#).unwrap();
        assert_eq!(c, Command::Answer { id: 3, answer: Answer::Always });
    }

    #[test]
    fn the_report_ends_with_the_outcome() {
        let result = TurnResult {
            turn: "t".into(),
            status: Status::Stopped,
            stop: Some(Stop::Refused),
            reason: Some("the person said no".into()),
            answer: "Half done.".into(),
            files_changed: vec!["a.rs".into()],
            stats: Stats::default(),
        };
        let report = result.report();
        assert!(report.starts_with("Half done.\nStopped: the person said no\nChanged: a.rs\n"), "{report}");
        assert!(report.ends_with("Outcome: stopped"));
    }
}
