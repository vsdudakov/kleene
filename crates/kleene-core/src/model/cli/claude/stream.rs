//! Claude Code's output, `--output-format stream-json --include-partial-messages`, read in two ways: in a call
//! of its own to its model's first answer, calls and all ([`OneCall`]); in a session to the end of its turn, the
//! calls being read from the server that holds them ([`InSession`]).

use super::PREFIX;
use crate::model::cli::agent::Output;
use crate::model::{Delta, ModelError, OUT_OF_BUDGET, Reply, ToolCall, Usage};
use serde_json::Value;

/// The tool it answers a `--json-schema` request through.
const STRUCTURED: &str = "StructuredOutput";
/// The `subtype` of the `result` it ends a turn with at its `--max-budget-usd`.
const BUDGET_ENDED: &str = "error_max_budget_usd";

/// The failure its `result` tells.
fn claude_error(m: &Value) -> ModelError {
    let why = m["result"].as_str().map_or_else(|| m["subtype"].to_string(), String::from);
    if why.starts_with("Not logged in") {
        return ModelError::Server(
            "Not logged in to Claude. Run `claude` in another terminal and sign in, then retry.".into(),
        );
    }
    ModelError::Server(why)
}

/// Its stream in a call of its own.
#[derive(Default)]
pub(super) struct OneCall {
    reply: Reply,
    /// The content block being streamed, where it is a call of the step's.
    call: Option<usize>,
    structured: bool,
    /// Its model's answer ended the turn (`end_turn`): the answer is whole, and only its `result` is to come.
    whole: bool,
}

impl Output for OneCall {
    fn event(&mut self, m: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError> {
        match m["type"].as_str().unwrap_or_default() {
            "stream_event" => Ok(self.stream(&m["event"], on)),
            "system" if m["subtype"] == "thinking_tokens" => {
                on(&Delta::Reasoning(String::new()));
                Ok(false)
            }
            "result" => {
                if let Some(cost) = m["total_cost_usd"].as_f64() {
                    self.reply.usage.get_or_insert_with(Usage::default).cost_usd = Some(cost);
                }
                // (It ended at the budget it was given, after the call that passed it: an answer that came whole
                // is the answer, anything less is none.)
                if m["subtype"] == BUDGET_ENDED {
                    if !self.whole {
                        self.reply.finish = Some(OUT_OF_BUDGET.into());
                    }
                    return Ok(true);
                }
                if m["is_error"] == true || m["subtype"].as_str().is_some_and(|s| s != "success") {
                    return Err(claude_error(m));
                }
                if self.reply.content.is_empty() {
                    self.reply.content = match &m["structured_output"] {
                        Value::Null => m["result"].as_str().unwrap_or_default().to_string(),
                        data => data.to_string(),
                    };
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn whole(&self) -> bool {
        self.whole
    }

    fn reply(self: Box<Self>) -> Reply {
        self.reply
    }
}

impl OneCall {
    /// Takes one stream event into the reply.
    fn stream(&mut self, e: &Value, on: &mut dyn FnMut(&Delta)) -> bool {
        match e["type"].as_str().unwrap_or_default() {
            "content_block_start" => {
                self.call = None;
                self.structured = false;
                let block = &e["content_block"];
                if block["type"] == "tool_use" {
                    let name = block["name"].as_str().unwrap_or_default();
                    if let Some(tool) = name.strip_prefix(PREFIX) {
                        self.reply.tool_calls.push(ToolCall {
                            id: block["id"].as_str().unwrap_or_default().into(),
                            name: tool.into(),
                            arguments: String::new(),
                        });
                        self.call = Some(self.reply.tool_calls.len() - 1);
                        on(&Delta::Tool(tool.into()));
                    } else if name == STRUCTURED {
                        self.structured = true;
                        self.reply.content.clear();
                    }
                }
            }
            "content_block_delta" => {
                let delta = &e["delta"];
                match delta["type"].as_str().unwrap_or_default() {
                    "text_delta" => {
                        let text = delta["text"].as_str().unwrap_or_default();
                        self.reply.content.push_str(text);
                        on(&Delta::Text(text.into()));
                    }
                    "thinking_delta" => {
                        let text = delta["thinking"].as_str().unwrap_or_default();
                        self.reply.reasoning.push_str(text);
                        on(&Delta::Reasoning(text.into()));
                    }
                    "input_json_delta" => {
                        let part = delta["partial_json"].as_str().unwrap_or_default();
                        if let Some(call) = self.call {
                            self.reply.tool_calls[call].arguments.push_str(part);
                            on(&Delta::Tool(part.into()));
                        } else if self.structured {
                            self.reply.content.push_str(part);
                            on(&Delta::Text(part.into()));
                        }
                    }
                    _ => {}
                }
            }
            "message_start" | "message_delta" => {
                let usage = if e["type"] == "message_start" { &e["message"]["usage"] } else { &e["usage"] };
                if usage.is_object() {
                    let n = |key: &str| usage[key].as_u64().unwrap_or(0);
                    let cached = n("cache_read_input_tokens");
                    let before = self.reply.usage.unwrap_or_default();
                    self.reply.usage = Some(Usage {
                        estimated: false,
                        prompt: n("input_tokens")
                            .saturating_add(cached)
                            .saturating_add(n("cache_creation_input_tokens"))
                            .max(before.prompt),
                        completion: n("output_tokens").max(before.completion),
                        // (A later count that says nothing of the cache does not take it back.)
                        cached: Some(cached.max(before.cached.unwrap_or(0))),
                        cost_usd: None,
                    });
                }
                if e["delta"]["stop_reason"] == "max_tokens" {
                    self.reply.finish = Some("length".into());
                }
                self.whole |= e["delta"]["stop_reason"] == "end_turn";
            }
            // One answer of the model is the reply: what the agent would do
            // next (run the calls, answer again) is the engine's to do. (After an answer that ends its turn it
            // does nothing more but say what the turn cost, at once: that is read too.)
            "message_stop" => return !(self.whole && self.reply.tool_calls.is_empty()),
            _ => {}
        }
        false
    }
}

/// Its stream in a session: its words, and the tokens of each of its model calls, to the end of its turn
/// (`result`). Its calls are read from the server that holds them.
#[derive(Default)]
pub(super) struct InSession {
    content: String,
    reasoning: String,
    /// The model call being streamed: input (cache included), cached, output.
    current: (u64, u64, u64),
    /// The calls since the last reply, ended.
    spent: (u64, u64, u64),
    /// The last model call ended at the token limit. (Claude Code asks it to go on by itself a few times; then its
    /// turn ends as an error.)
    cut: bool,
    /// The calls of kleene's tools in the model call being streamed.
    calls: usize,
    /// Those of the last model call, once it ended.
    called: Option<usize>,
    /// What its process has cost so far, as it says at the end of its turn (`total_cost_usd`).
    cost: Option<f64>,
    /// The last model call ended the turn with its answer (`end_turn`).
    whole: bool,
    /// It ended its turn at the budget it was given (`--max-budget-usd`) before its model's answer was whole.
    out_of_budget: bool,
}

impl Output for InSession {
    fn called(&self) -> Option<usize> {
        self.called
    }

    fn reply(mut self: Box<Self>) -> Reply {
        let finish = if self.out_of_budget { Some(OUT_OF_BUDGET) } else { self.cut.then_some("length") };
        Reply {
            usage: Some(Usage { cost_usd: self.cost, ..self.usage() }),
            finish: finish.map(String::from),
            content: std::mem::take(&mut self.content),
            reasoning: std::mem::take(&mut self.reasoning),
            ..Reply::default()
        }
    }

    fn event(&mut self, m: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError> {
        match m["type"].as_str().unwrap_or_default() {
            "stream_event" => {
                let e = &m["event"];
                match e["type"].as_str().unwrap_or_default() {
                    "content_block_delta" => {
                        let delta = &e["delta"];
                        match delta["type"].as_str().unwrap_or_default() {
                            "text_delta" => {
                                let text = delta["text"].as_str().unwrap_or_default();
                                self.content.push_str(text);
                                on(&Delta::Text(text.into()));
                            }
                            "thinking_delta" => {
                                let text = delta["thinking"].as_str().unwrap_or_default();
                                self.reasoning.push_str(text);
                                on(&Delta::Reasoning(text.into()));
                            }
                            _ => {}
                        }
                    }
                    "content_block_start" if e["content_block"]["type"] == "text" && !self.content.is_empty() => {
                        // (After a cut it goes on from the middle of a line.)
                        if !self.cut {
                            self.content.push_str("\n\n");
                        }
                    }
                    "content_block_start" => {
                        if let Some(tool) = e["content_block"]["name"].as_str().and_then(|n| n.strip_prefix(PREFIX)) {
                            self.calls += 1;
                            on(&Delta::Tool(tool.into()));
                        }
                    }
                    "message_start" | "message_delta" => {
                        if e["type"] == "message_start" {
                            (self.calls, self.called) = (0, None);
                        }
                        let usage = if e["type"] == "message_start" { &e["message"]["usage"] } else { &e["usage"] };
                        let n = |key: &str| usage[key].as_u64().unwrap_or(0);
                        let cached = n("cache_read_input_tokens");
                        let input =
                            n("input_tokens").saturating_add(cached).saturating_add(n("cache_creation_input_tokens"));
                        self.current = (
                            self.current.0.max(input),
                            self.current.1.max(cached),
                            self.current.2.max(n("output_tokens")),
                        );
                        if let Some(why) = e["delta"]["stop_reason"].as_str() {
                            (self.cut, self.whole) = (why == "max_tokens", why == "end_turn");
                        }
                    }
                    "message_stop" => {
                        self.called = Some(self.calls);
                        let call = std::mem::take(&mut self.current);
                        self.spent = (self.spent.0 + call.0, self.spent.1 + call.1, self.spent.2 + call.2);
                    }
                    _ => {}
                }
                Ok(false)
            }
            "result" => {
                self.cost = m["total_cost_usd"].as_f64();
                if self.cut && !self.content.trim().is_empty() {
                    return Ok(true);
                }
                // (It ends its turn after the model call that passed the budget: an answer that came whole is the
                // answer, and less than that is none.)
                if m["subtype"] == BUDGET_ENDED {
                    self.out_of_budget = !self.whole;
                    return Ok(true);
                }
                if m["is_error"] == true || m["subtype"].as_str().is_some_and(|s| s != "success") {
                    return Err(claude_error(m));
                }
                if self.content.is_empty() {
                    self.content = m["result"].as_str().unwrap_or_default().to_string();
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

impl InSession {
    /// The tokens of the calls since the last reply.
    fn usage(&mut self) -> Usage {
        let (ended, open) = (std::mem::take(&mut self.spent), std::mem::take(&mut self.current));
        Usage {
            prompt: ended.0 + open.0,
            completion: ended.2 + open.2,
            cached: Some(ended.1 + open.1),
            estimated: false,
            cost_usd: None,
        }
    }
}
