//! A conversation with the model: the system prompt first, then messages only appended.
//!
//! When the history outgrows the budget, the oldest tool results become one-line stubs. Everything before the
//! first stub stays byte for byte as it was, so the model's provider keeps serving it from its prefix cache.

use crate::budget::{Budget, estimate_tokens};
use crate::model::Reply;
use serde_json::{Value, json};

/// Tool results this close to the end are never stubbed.
const KEEP_RECENT: usize = 4;

#[derive(Clone, Debug)]
pub struct Conversation {
    messages: Vec<Value>,
}

impl Conversation {
    pub fn new(system: &str) -> Conversation {
        Conversation { messages: vec![json!({"role": "system", "content": system})] }
    }

    /// A kept conversation, under a system prompt built afresh.
    pub fn resumed(system: &str, messages: Vec<Value>) -> Conversation {
        let mut conversation = Conversation::new(system);
        conversation.messages.extend(messages.into_iter().filter(|m| m["role"] != "system"));
        conversation
    }

    /// Back to its first `count` messages (the system prompt is always kept).
    pub fn truncate(&mut self, count: usize) {
        self.messages.truncate(count.max(1));
    }

    pub fn messages(&self) -> &[Value] {
        &self.messages
    }

    pub fn push_user(&mut self, text: &str) {
        self.messages.push(json!({"role": "user", "content": text}));
    }

    /// The model's reply; with its reasoning when the model continues from it (`replay_reasoning`).
    pub fn push_reply(&mut self, reply: &Reply, with_reasoning: bool) {
        let mut message = reply.message();
        if with_reasoning && !reply.reasoning.is_empty() {
            message["reasoning_content"] = Value::String(reply.reasoning.clone());
        }
        self.messages.push(message);
    }

    pub fn push_tool(&mut self, call_id: &str, content: &str) {
        self.messages.push(json!({"role": "tool", "tool_call_id": call_id, "content": content}));
    }

    /// The text of the model's last reply.
    pub fn last_answer(&self) -> &str {
        self.messages
            .iter()
            .rev()
            .find(|m| m["role"] == "assistant")
            .and_then(|m| m["content"].as_str())
            .unwrap_or_default()
    }

    pub fn estimate_tokens(&self) -> usize {
        self.messages.iter().map(|m| estimate_tokens(&m.to_string())).sum()
    }

    /// Past 80% of the prompt budget, stubs the oldest tool results until under 60%. Returns how many.
    pub fn compact(&mut self, budget: &Budget) -> usize {
        let limit = budget.prompt_tokens();
        if self.estimate_tokens() * 5 <= limit * 4 {
            return 0;
        }
        let results: Vec<usize> = (0..self.messages.len())
            .filter(|&i| self.messages[i]["role"] == "tool" && !is_stub(&self.messages[i]))
            .collect();
        let mut stubbed = 0;
        for &i in &results[..results.len().saturating_sub(KEEP_RECENT)] {
            if self.estimate_tokens() * 5 <= limit * 3 {
                break;
            }
            self.messages[i]["content"] = Value::String(STUB.into());
            stubbed += 1;
        }
        stubbed
    }
}

const STUB: &str = "(an earlier result, dropped to save context: call the tool again if you need it)";

fn is_stub(message: &Value) -> bool {
    message["content"].as_str() == Some(STUB)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_results_are_stubbed_and_the_beginning_stays_as_it_was() {
        let mut conversation = Conversation::new("system");
        conversation.push_user("task");
        for i in 0..10 {
            conversation.push_tool(&i.to_string(), &"x".repeat(4000));
        }
        let budget = Budget { context_tokens: 12_000, answer_tokens: 0, ..Budget::default() };
        assert!(conversation.compact(&budget) > 0);
        assert_eq!(conversation.messages()[1]["content"], "task");
        let last: Vec<&Value> = conversation.messages().iter().rev().take(KEEP_RECENT).collect();
        assert!(last.iter().all(|m| !is_stub(m)), "the recent results are kept");
    }
}
