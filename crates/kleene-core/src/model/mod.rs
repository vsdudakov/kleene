//! The model: request and reply types, and the [`Model`] interface the agent
//! and the fix harness call. [`http::HttpModel`] is the OpenAI-compatible one;
//! [`cli::CliModel`] is Claude Code or Codex run headless (`claude -p`,
//! `codex exec`), [`auto::Auto`] the one of their models a request needs. [`open`] makes the one a model's name asks for.

pub mod auto;
pub mod budgeted;
pub mod cli;
pub mod fallback;
pub mod http;
pub mod images;
pub mod profile;
mod relay;
pub mod repair;
pub mod stream;

use crate::interrupt::Interrupt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;
use std::str::FromStr;

/// How hard the model thinks: the endpoint's `reasoning_effort`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    /// `low`, and `medium` where a step needs more: the turn's first (what the work is) and the one after a call
    /// that failed (a command, a check, an edit). Measured on the bench: `low` all through was twice as fast as
    /// `medium` and lost tasks; this is the same speed where the work goes well. A model that works through a turn
    /// at one effort has one for the turn instead ([`Model::turn_effort`]).
    Auto,
}

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Effort::None => "none",
            Effort::Minimal => "minimal",
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
            Effort::Auto => "auto",
        }
    }

    /// The effort of one step: `auto` as `medium` when the step is `careful`, else as `low`; any other as it is.
    pub fn at_step(self, careful: bool) -> Effort {
        match self {
            Effort::Auto if careful => Effort::Medium,
            Effort::Auto => Effort::Low,
            other => other,
        }
    }
}

impl fmt::Display for Effort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Effort {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_lowercase().as_str() {
            "none" => Ok(Effort::None),
            "minimal" => Ok(Effort::Minimal),
            "low" => Ok(Effort::Low),
            "medium" => Ok(Effort::Medium),
            "high" => Ok(Effort::High),
            "xhigh" => Ok(Effort::Xhigh),
            "max" => Ok(Effort::Max),
            "auto" => Ok(Effort::Auto),
            other => Err(format!("unknown effort `{other}`: auto, none, minimal, low, medium, high, xhigh or max")),
        }
    }
}

/// One completion request. `tools` is the function list as the endpoint takes it.
pub struct Request<'a> {
    pub messages: &'a [Value],
    /// The original opening messages, used to find a live CLI session after compaction.
    pub session_prefix: Option<&'a [Value]>,
    /// Estimated space left for the prompt after reserving the answer.
    pub prompt_tokens: usize,
    pub tools: &'a Value,
    pub effort: Effort,
    pub max_tokens: u32,
    /// The answer must call a tool (`tool_choice: "required"`).
    pub require_tool: bool,
    /// The answer in words must be JSON of this schema (its name, the schema):
    /// sent as `response_format`, so the endpoint decodes to it.
    pub schema: Option<(&'a str, &'a Value)>,
    /// What the run may still spend, in dollars, where it has a budget ([`crate::limits`]): given to an agent that
    /// keeps to one itself (Claude Code), which makes several model calls before it says what they cost.
    pub left_usd: Option<f64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error(
        "Cannot reach model server: {0}. Check that the server is running, the endpoint is correct, and any SSH tunnel is connected; then retry."
    )]
    Unreachable(String),
    #[error("the model answered {status}: {body}")]
    Refused { status: u16, body: String },
    #[error("the model's stream broke: {0}")]
    Stream(String),
    /// The server answered the request and then reported an error of its own.
    #[error("the model server reported an error: {0}")]
    Server(String),
    /// A limit on the request size or the number of model calls.
    #[error("{0}")]
    Limit(String),
}

/// Whether a run's stop reason is the connection to the model failing (an
/// endpoint down, a tunnel dropped, a stream cut) and not the agent's work.
/// Reads the texts of [`ModelError::Unreachable`] and [`ModelError::Stream`],
/// which reach a nested run's parent only as its reason. The wording must
/// open the reason (after the `subprocess: ` of each nested run), where
/// kleene's own words stand: further in is text from outside, such as the
/// body of a reachable server's HTTP 400.
pub fn is_transport_failure(reason: &str) -> bool {
    let mut own = reason.trim_start();
    while let Some(inner) = own.strip_prefix("subprocess: ") {
        own = inner.trim_start();
    }
    own.starts_with("Cannot reach model server:") || own.starts_with("the model's stream broke:")
}

/// A chat model that streams. `on` sees every delta as it arrives.
pub trait Model: Send + Sync {
    fn name(&self) -> &str;

    /// The model for the turn that begins with the last of `messages`, where this one chooses by the request
    /// ([`auto::Auto`]); none when it does the work itself.
    fn for_turn(&self, _messages: &[Value], _interrupt: &Interrupt) -> Option<ForTurn> {
        None
    }

    /// How the turn this model worked through went, for the choice of the next one ([`auto::Auto`]): why it failed at
    /// the work, or none when the work was done. Not said where neither is known.
    fn worked(&self, _failure: Option<&str>) {}

    /// What `auto` is for the whole turn, where the model cannot change its effort between the turn's steps
    /// (Claude Code and Codex, one process a turn); none where each step has its own ([`Effort::at_step`]).
    fn turn_effort(&self) -> Option<Effort> {
        None
    }

    /// Whether its calls say what they cost in dollars ([`Usage::cost_usd`]): Claude Code's do, Codex's and Cursor's
    /// tell tokens only; none where it is the endpoint's to say or not (`usage.cost`, as `OpenRouter` does).
    fn tells_cost(&self) -> Option<bool> {
        None
    }

    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError>;
}

/// A model chosen for one turn, and the tokens the choice took.
pub struct ForTurn {
    pub model: std::sync::Arc<dyn Model>,
    pub usage: Option<Usage>,
    /// What the person is told of the choice: that a stronger model takes over, and why.
    pub note: Option<String>,
}

/// An endpoint's API key, sent as `Authorization: Bearer`. Never printed: its `Debug` shows only that there is one.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Key(pub String);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(…)")
    }
}

impl Key {
    /// A key of words, none when it is empty.
    pub fn of(text: &str) -> Option<Key> {
        let text = text.trim();
        (!text.is_empty()).then(|| Key(text.to_string()))
    }

    /// The key as a person may see it again: its start and its last four characters (`sk-p…a1b2`).
    pub fn hint(&self) -> String {
        let chars: Vec<char> = self.0.chars().collect();
        if chars.len() <= 12 {
            return "…".into();
        }
        let start: String = chars[..4].iter().collect();
        let end: String = chars[chars.len() - 4..].iter().collect();
        format!("{start}…{end}")
    }
}

/// The model `name` names: Claude Code, Codex or Cursor's agent for `claude:<model>`, `codex:<model>` and
/// `cursor:<model>` (`default`: its own default), the one of their models each request needs for `claude`,
/// `codex` and `cursor` alone or with `:auto` (judged by what the agent does itself, when it `hands_over` work to
/// background agents), else that model of the endpoint at `base_url`, asked with `key`.
pub fn open(
    base_url: &str,
    key: Option<&Key>,
    name: &str,
    profile: profile::Profile,
    hands_over: bool,
) -> std::sync::Arc<dyn Model> {
    if let Some(auto) = auto::Auto::new(name) {
        return std::sync::Arc::new(if hands_over { auto.handing_over() } else { auto });
    }
    match cli::CliModel::new(name) {
        Some(agent) => std::sync::Arc::new(agent),
        None => std::sync::Arc::new(http::HttpModel::new(base_url, name).with_key(key.cloned()).with_profile(profile)),
    }
}

/// Where `name` is answered and the models to be had there: the endpoint
/// and what it serves, or the agent's version and its usual models. An error
/// when the endpoint cannot be reached or the agent is not installed.
pub fn served(base_url: &str, key: Option<&Key>, name: &str) -> Result<(String, Vec<String>), ModelError> {
    let Some(agent) = cli::CliModel::new(name) else {
        return Ok((base_url.to_string(), http::HttpModel::new(base_url, name).with_key(key.cloned()).list()?));
    };
    let version = agent.version()?;
    let mut models = vec![name.trim().to_string()];
    let usual: &[&str] = match cli::parse(name) {
        Some((cli::Cli::Claude, _)) => {
            &["claude:auto", "claude:default", "claude:fable", "claude:opus", "claude:sonnet", "claude:haiku"]
        }
        Some((cli::Cli::Cursor, _)) => &["cursor:auto", "cursor:default"],
        _ => &["codex:auto", "codex:default"],
    };
    models.extend(usual.iter().map(ToString::to_string).filter(|m| m != name.trim()));
    let place = match cli::parse(name) {
        Some((cli::Cli::Claude, _)) => format!("claude -p ({version})"),
        Some((cli::Cli::Cursor, _)) => format!("cursor-agent -p ({version})"),
        _ => format!("codex exec ({version})"),
    };
    Ok((place, models))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

impl ToolCall {
    /// The arguments as JSON, mended where a small model broke them
    /// ([`repair::json`]); what cannot be mended reads as `{}`.
    pub fn args(&self) -> Value {
        let text = if self.arguments.trim().is_empty() { "{}" } else { &self.arguments };
        repair::json(text).filter(Value::is_object).unwrap_or_else(|| json!({}))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub prompt: u64,
    pub completion: u64,
    /// Prompt tokens the engine served from its prefix cache, when it says.
    pub cached: Option<u64>,
    /// Counted by kleene, not told by the model's provider (an agent ended before it said its usage).
    pub estimated: bool,
    /// What the call cost in dollars, as the model's provider says: Claude Code's `total_cost_usd` (told as its own
    /// turn ends, for all the model calls of that turn), an endpoint's `usage.cost`. Never priced by kleene.
    pub cost_usd: Option<f64>,
}

/// One model answer, put together from its stream.
#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub content: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Option<Usage>,
    /// Why it ended, as chat completions name it: `stop`, `tool_calls`, `length` ([`Reply::cut_off`]); and `budget`
    /// ([`Reply::out_of_budget`]).
    pub finish: Option<String>,
    pub interrupted: bool,
}

/// The finish of a reply that the model's own agent ended at the budget it was given ([`Request::left_usd`]).
pub const OUT_OF_BUDGET: &str = "budget";

impl Reply {
    /// The model's agent stopped its work at the budget it was given, before an answer: this is no answer.
    pub fn out_of_budget(&self) -> bool {
        self.finish.as_deref() == Some(OUT_OF_BUDGET)
    }

    /// It ended at the token limit, not where the model meant to. (`max_tokens`: an endpoint that passes on the
    /// word of Anthropic's API.)
    pub fn cut_off(&self) -> bool {
        matches!(self.finish.as_deref(), Some("length" | "max_tokens"))
    }

    /// The calls (by their place) whose arguments a cut left unfinished; their arguments are emptied. They are
    /// never mended and run ([`ToolCall::args`]): half a file would be written. Nor kept: an endpoint that reads
    /// them back as JSON would refuse the conversation.
    pub fn drop_cut_arguments(&mut self) -> Vec<usize> {
        if !self.cut_off() {
            return Vec::new();
        }
        let mut cut = Vec::new();
        for (i, call) in self.tool_calls.iter_mut().enumerate() {
            if serde_json::from_str::<Value>(&call.arguments).is_err() {
                call.arguments = "{}".into();
                cut.push(i);
            }
        }
        cut
    }

    /// The assistant message for the history. Reasoning is never replayed:
    /// it costs context and the next request's prefix stays what was cached.
    pub fn message(&self) -> Value {
        let mut message = json!({"role": "assistant", "content": self.content});
        if !self.tool_calls.is_empty() {
            message["tool_calls"] = self
                .tool_calls
                .iter()
                .map(
                    |c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.arguments}}),
                )
                .collect();
        }
        message
    }
}

/// What arrives while a reply streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delta {
    Reasoning(String),
    Text(String),
    Tool(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_failed_connection_is_a_transport_failure() {
        let nested = |e: ModelError| format!("subprocess: {e}");
        assert!(is_transport_failure(&nested(ModelError::Unreachable("connection refused".into()))));
        assert!(is_transport_failure(&nested(ModelError::Stream("Error while decoding chunks".into()))));
        assert!(!is_transport_failure(&nested(ModelError::Server("context length exceeded".into()))));
        assert!(!is_transport_failure(&nested(ModelError::Limit("task model call limit reached".into()))));
        assert!(!is_transport_failure(&nested(ModelError::Refused { status: 400, body: "bad request".into() })));
        assert!(!is_transport_failure("Required evidence is missing"));
    }

    #[test]
    fn a_reachable_server_quoting_the_words_of_a_failed_connection_is_not_a_transport_failure() {
        let nested = |e: ModelError| format!("subprocess: subprocess: {e}");
        let quoted = "Cannot reach model server: upstream down; the model's stream broke: eof";
        assert!(!is_transport_failure(&ModelError::Refused { status: 400, body: quoted.into() }.to_string()));
        assert!(!is_transport_failure(&nested(ModelError::Refused { status: 502, body: quoted.into() })));
        assert!(!is_transport_failure(&nested(ModelError::Server(quoted.into()))));
        assert!(!is_transport_failure(&ModelError::Limit(format!("stopped after: {quoted}")).to_string()));
        assert!(is_transport_failure(&nested(ModelError::Unreachable("the model answered 400: no".into()))));
        assert!(is_transport_failure(&ModelError::Stream("connection reset".into()).to_string()));
    }

    #[test]
    fn a_key_is_never_printed_whole() {
        let key = Key::of("  sk-proj-0123456789abcdef  ").unwrap();
        assert_eq!(key.0, "sk-proj-0123456789abcdef");
        assert_eq!(format!("{key:?}"), "Key(…)");
        assert_eq!(key.hint(), "sk-p…cdef");
        assert_eq!(Key("short".into()).hint(), "…");
        assert!(Key::of("   ").is_none());
    }

    #[test]
    fn effort_reads_its_names() {
        assert_eq!("High".parse::<Effort>(), Ok(Effort::High));
        for name in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
            let effort = name.parse::<Effort>().unwrap();
            assert_eq!(effort.as_str(), name);
            assert_eq!(serde_json::to_value(effort).unwrap(), name);
        }
        assert!("unknown".parse::<Effort>().is_err());
        assert!(Effort::None < Effort::Minimal && Effort::Medium < Effort::High && Effort::Xhigh < Effort::Max);
    }
}
