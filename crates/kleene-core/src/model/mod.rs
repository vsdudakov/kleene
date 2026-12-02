//! The model: request and reply types, and the [`Model`] interface the agent
//! and the fix harness call. [`http::HttpModel`] is the OpenAI-compatible one.

pub mod budgeted;
pub mod http;
pub mod profile;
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
            other => Err(format!("unknown effort `{other}`: none, minimal, low, medium, high, xhigh or max")),
        }
    }
}

/// One completion request. `tools` is the function list as the endpoint takes it.
pub struct Request<'a> {
    pub messages: &'a [Value],
    pub tools: &'a Value,
    pub effort: Effort,
    pub max_tokens: u32,
    /// The answer must call a tool (`tool_choice: "required"`).
    pub require_tool: bool,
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
}

/// A chat model that streams. `on` sees every delta as it arrives.
pub trait Model: Send + Sync {
    fn name(&self) -> &str;

    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError>;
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub prompt: u64,
    pub completion: u64,
    /// Prompt tokens the engine served from its prefix cache, when it says.
    pub cached: Option<u64>,
}

/// One model answer, put together from its stream.
#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub content: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Option<Usage>,
    pub finish: Option<String>,
    pub interrupted: bool,
}

impl Reply {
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
