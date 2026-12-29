//! Parsing a streamed completion: server-sent events folded into a reply.

use super::{Delta, Reply, ToolCall, Usage};
use serde_json::Value;

/// How far past the calls there are a streamed call's index may be.
const MOST_CALLS_AHEAD: usize = 64;

/// Server-sent events: `data:` lines, an event ending at a blank line.
#[derive(Default)]
pub struct Sse {
    data: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum SseItem {
    Data(String),
    Done,
}

impl Sse {
    /// Takes one line of the stream: an event's data once its blank line comes, `[DONE]` the end.
    pub fn line(&mut self, line: &str) -> Option<SseItem> {
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if self.data.is_empty() {
                return None;
            }
            let data = std::mem::take(&mut self.data).join("\n");
            return Some(if data.trim() == "[DONE]" { SseItem::Done } else { SseItem::Data(data) });
        }
        if let Some(rest) = line.strip_prefix("data:") {
            self.data.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        }
        None
    }

    /// What is left when the stream ends without a blank line.
    pub fn finish(&mut self) -> Option<SseItem> {
        self.line("")
    }
}

/// Folds stream chunks into a [`Reply`].
#[derive(Default)]
pub struct Accumulator {
    pub reply: Reply,
}

impl Accumulator {
    /// Takes one chunk into the reply: the deltas it brought.
    pub fn chunk(&mut self, chunk: &Value) -> Vec<Delta> {
        let mut out = Vec::new();
        if let Some(usage) = chunk.get("usage").filter(|u| u.is_object()) {
            self.reply.usage = Some(Usage {
                estimated: false,
                prompt: usage["prompt_tokens"].as_u64().unwrap_or(0),
                completion: usage["completion_tokens"].as_u64().unwrap_or(0),
                cached: usage["prompt_tokens_details"]["cached_tokens"].as_u64(),
                // (Where the endpoint says it: OpenRouter's `cost`, the dollars charged for the call.)
                cost_usd: usage["cost"].as_f64(),
            });
        }
        let Some(choice) = chunk["choices"].get(0) else { return out };
        if let Some(finish) = choice["finish_reason"].as_str() {
            self.reply.finish = Some(finish.to_string());
        }
        let delta = &choice["delta"];
        // The engine sends the same text as `reasoning_content` and `reasoning`.
        let reasoning = delta["reasoning_content"].as_str().or_else(|| delta["reasoning"].as_str());
        if let Some(text) = reasoning.filter(|t| !t.is_empty()) {
            self.reply.reasoning.push_str(text);
            out.push(Delta::Reasoning(text.to_string()));
        }
        if let Some(text) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            self.reply.content.push_str(text);
            out.push(Delta::Text(text.to_string()));
        }
        if let Some(calls) = delta["tool_calls"].as_array() {
            for call in calls {
                let index = call["index"].as_u64().unwrap_or(self.reply.tool_calls.len() as u64) as usize;
                // (An index far past the calls there are is no call: a slot for each one before it would be made.)
                if index > self.reply.tool_calls.len() + MOST_CALLS_AHEAD {
                    continue;
                }
                while self.reply.tool_calls.len() <= index {
                    self.reply.tool_calls.push(ToolCall::default());
                }
                let slot = &mut self.reply.tool_calls[index];
                if let Some(id) = call["id"].as_str() {
                    slot.id = id.to_string();
                }
                if let Some(name) = call["function"]["name"].as_str() {
                    slot.name.push_str(name);
                    out.push(Delta::Tool(name.to_string()));
                }
                if let Some(args) = call["function"]["arguments"].as_str() {
                    slot.arguments.push_str(args);
                }
            }
        }
        out
    }

    /// The reply whole: calls without an id get one, and those without a name are dropped.
    pub fn finish(mut self) -> Reply {
        for (i, call) in self.reply.tool_calls.iter_mut().enumerate() {
            if call.id.is_empty() {
                call.id = format!("call_{i}");
            }
        }
        self.reply.tool_calls.retain(|c| !c.name.is_empty());
        self.reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn feed(lines: &[&str]) -> Reply {
        let mut sse = Sse::default();
        let mut acc = Accumulator::default();
        for line in lines {
            if let Some(SseItem::Data(d)) = sse.line(line) {
                acc.chunk(&serde_json::from_str(&d).unwrap());
            }
        }
        acc.finish()
    }

    #[test]
    fn sse_joins_data_lines_and_sees_done() {
        let mut sse = Sse::default();
        assert_eq!(sse.line("data: {\"a\":"), None);
        assert_eq!(sse.line("data: 1}"), None);
        assert_eq!(sse.line(""), Some(SseItem::Data("{\"a\":\n1}".into())));
        assert_eq!(sse.line(": comment"), None);
        assert_eq!(sse.line(""), None);
        sse.line("data: [DONE]");
        assert_eq!(sse.line("\r\n"), Some(SseItem::Done));
    }

    #[test]
    fn reasoning_text_and_tool_calls_accumulate() {
        let reply = feed(&[
            r#"data: {"choices":[{"delta":{"reasoning":"Think","reasoning_content":"Think"}}]}"#,
            "",
            r#"data: {"choices":[{"delta":{"content":"При"}}]}"#,
            "",
            r#"data: {"choices":[{"delta":{"content":"вет"}}]}"#,
            "",
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"read","arguments":"{\"pa"}}]}}]}"#,
            "",
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\": \"a\"}"}}]},"finish_reason":"tool_calls"}]}"#,
            "",
            r#"data: {"choices":[],"usage":{"prompt_tokens":23,"completion_tokens":5,"cost":0.0125}}"#,
            "",
        ]);
        assert_eq!(reply.reasoning, "Think");
        assert_eq!(reply.content, "Привет");
        assert_eq!(reply.tool_calls.len(), 1);
        assert_eq!(reply.tool_calls[0].name, "read");
        assert_eq!(reply.tool_calls[0].args()["path"], "a");
        assert_eq!(reply.finish.as_deref(), Some("tool_calls"));
        // (The cost is the endpoint's own word, where it says one, as OpenRouter does.)
        let usage = Usage { estimated: false, prompt: 23, completion: 5, cached: None, cost_usd: Some(0.0125) };
        assert_eq!(reply.usage, Some(usage));
        let message = reply.message();
        assert_eq!(message["tool_calls"][0]["function"]["name"], "read");
        assert!(message.get("reasoning").is_none());
    }

    #[test]
    fn broken_arguments_read_as_empty_and_missing_ids_are_named() {
        let reply = feed(&[
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"edit","arguments":"{oops"}}]}}]}"#,
            "",
        ]);
        assert_eq!(reply.tool_calls[0].id, "call_0");
        assert_eq!(reply.tool_calls[0].args(), json!({}));
    }
}
