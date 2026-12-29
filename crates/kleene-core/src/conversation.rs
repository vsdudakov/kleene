//! The full conversation is saved for replay and rewind. Model requests can use a summary and a recent suffix.

use crate::budget::{Budget, estimate_tokens};
use crate::model::Reply;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::borrow::Cow;

/// Tool results this close to the end are never stubbed.
const KEEP_RECENT: usize = 4;

#[derive(Clone, Debug)]
pub struct Conversation {
    messages: Vec<Value>,
    sizes: Vec<usize>,
    pub(crate) summary: Option<Summary>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Summary {
    /// Index of the first message after the summary.
    pub(crate) end: usize,
    pub(crate) text: String,
}

impl Conversation {
    /// A conversation that holds only the system prompt.
    pub fn new(system: &str) -> Conversation {
        let mut chat = Conversation { messages: Vec::new(), sizes: Vec::new(), summary: None };
        chat.push(json!({"role":"system","content":system}));
        chat
    }

    /// A kept conversation, under a system prompt built afresh.
    pub fn resumed(system: &str, messages: Vec<Value>) -> Conversation {
        let mut conversation = Conversation::new(system);
        for m in messages.into_iter().filter(|m| m["role"] != "system") {
            conversation.push(m);
        }
        conversation
    }

    /// Back to its first `count` messages (the system prompt is always kept).
    pub fn truncate(&mut self, count: usize) {
        self.messages.truncate(count.max(1));
        self.sizes.truncate(self.messages.len());
        if self.summary.as_ref().is_some_and(|summary| summary.end > self.messages.len()) {
            self.summary = None;
        }
    }

    /// Every message, the system prompt first.
    pub fn messages(&self) -> &[Value] {
        &self.messages
    }

    /// Adds a message, its size counted once.
    fn push(&mut self, message: Value) {
        self.sizes.push(tokens(&message));
        self.messages.push(message);
    }

    /// Adds a message of the person's.
    pub fn push_user(&mut self, text: &str) {
        self.push(json!({"role": "user", "content": text}));
    }

    /// The model's reply; with its reasoning when the model continues from it (`replay_reasoning`).
    pub fn push_reply(&mut self, reply: &Reply, with_reasoning: bool) {
        let mut message = reply.message();
        if with_reasoning && !reply.reasoning.is_empty() {
            message["reasoning_content"] = Value::String(reply.reasoning.clone());
        }
        self.push(message);
    }

    /// Adds the result of the tool call `call_id`.
    pub fn push_tool(&mut self, call_id: &str, content: &str) {
        self.push(json!({"role": "tool", "tool_call_id": call_id, "content": content}));
    }

    /// Selects the older messages, aiming to leave about a quarter of the threshold.
    pub(crate) fn summary_end(&self, budget: Budget, user: usize) -> Option<usize> {
        let threshold = budget.compact_after_tokens.min(budget.prompt_tokens().saturating_mul(4) / 5);
        if threshold == 0 {
            return None;
        }
        let start = self.summary.as_ref().map_or(1, |summary| summary.end);
        let fixed = self.sizes[0] + self.summary.as_ref().map_or(0, |s| estimate_tokens(&s.text));
        let sizes = &self.sizes[start..];
        let user = user.min(self.messages.len());
        let user_cost = self
            .messages
            .get(user..start)
            .into_iter()
            .flatten()
            .filter(|message| message["role"] == "user")
            .map(tokens)
            .sum::<usize>();
        if fixed + user_cost + sizes.iter().sum::<usize>() <= threshold {
            return None;
        }
        let tail_budget = (threshold / 4).saturating_sub(fixed + user_cost);
        let mut end = self.messages.len().checked_sub(1)?;
        let mut tail = sizes.last().copied()?;
        let newest_call = self.messages[start.max(user)..]
            .iter()
            .rposition(|message| message["tool_calls"].as_array().is_some_and(|calls| !calls.is_empty()))
            .map_or(end, |index| index + start.max(user));
        while end > start
            && (end > newest_call
                || self.messages[end]["role"] == "tool"
                || tail + sizes[end - start - 1] <= tail_budget)
        {
            end -= 1;
            tail += sizes[end - start];
        }
        let removed = sizes[..end - start].iter().sum::<usize>();
        let kept = self
            .messages
            .get(user.max(start)..end)
            .into_iter()
            .flatten()
            .filter(|message| message["role"] == "user")
            .map(tokens)
            .sum::<usize>();
        (removed.saturating_sub(kept) > 0).then_some(end)
    }

    /// Bounds each summary request at a whole exchange. Only an exchange that alone exceeds this
    /// budget is excerpted. Further exchanges go into the next summary request.
    pub(crate) fn summary_source(&self, end: usize, max_chars: usize) -> (String, usize) {
        use std::fmt::Write;
        let start = self.summary.as_ref().map_or(1, |summary| summary.end);
        let mut source = self.summary.as_ref().map_or_else(String::new, |s| format!("Previous summary:\n{}\n", s.text));
        let mut remaining = max_chars.saturating_sub(json!(source).to_string().chars().count());
        let mut at = start;
        while at < end {
            let mut next = at + 1;
            while next < end && self.messages[next]["role"] == "tool" {
                next += 1;
            }
            let mut exchange = String::new();
            for message in &self.messages[at..next] {
                let mut message = message.clone();
                if let Some(fields) = message.as_object_mut() {
                    fields.remove("reasoning_content");
                }
                let _ = writeln!(exchange, "{message}");
            }
            let size = json!(exchange).to_string().chars().count() - 2;
            if size > remaining {
                if at == start {
                    let half = remaining.saturating_sub(80) / 4;
                    let head: String = exchange.chars().take(half).collect();
                    let tail: String =
                        exchange.chars().rev().take(half).collect::<Vec<_>>().into_iter().rev().collect();
                    let _ = write!(source, "{head}\n[Middle of this exchange omitted for length.]\n{tail}");
                    at = next;
                }
                break;
            }
            source.push_str(&exchange);
            remaining -= size;
            at = next;
        }
        (source, at)
    }

    /// What a model call is sent: the summary in place of what it covers, and old tool results dropped when the budget
    /// is near.
    pub(crate) fn prompt(&self, budget: Budget, user: usize) -> Cow<'_, [Value]> {
        let mut total;
        let mut messages = if let Some(summary) = self.summary.as_ref().filter(|_| budget.compact_after_tokens > 0) {
            let mut prompt = vec![
                self.messages[0].clone(),
                json!({"role": "assistant", "content": format!("Earlier conversation summary:\n{}", summary.text)}),
            ];
            if let Some(current) = self.messages.get(user..summary.end) {
                prompt.extend(current.iter().filter(|message| message["role"] == "user").cloned());
            }
            total = prompt.iter().map(tokens).sum::<usize>() + self.sizes[summary.end..].iter().sum::<usize>();
            prompt.extend_from_slice(&self.messages[summary.end..]);
            Cow::Owned(prompt)
        } else {
            total = self.sizes.iter().sum::<usize>();
            Cow::Borrowed(self.messages())
        };
        let limit = budget.prompt_tokens();
        if total.saturating_mul(5) > limit.saturating_mul(4) {
            let results: Vec<_> = messages
                .iter()
                .enumerate()
                .filter(|(_, m)| m["role"] == "tool" && !is_stub(m))
                .map(|(i, _)| i)
                .collect();
            for &i in &results[..results.len().saturating_sub(KEEP_RECENT)] {
                if total.saturating_mul(5) <= limit.saturating_mul(3) {
                    break;
                }
                let message = &mut messages.to_mut()[i];
                let before = tokens(message);
                message["content"] = Value::String(STUB.into());
                total = total - before + tokens(message);
            }
        }
        messages
    }
}

/// About how many tokens a message takes.
fn tokens(message: &Value) -> usize {
    estimate_tokens(&message.to_string())
}

const STUB: &str = "(an earlier result, dropped to save context: call the tool again if you need it)";

/// Whether a tool result was already dropped to save context.
fn is_stub(message: &Value) -> bool {
    message["content"].as_str() == Some(STUB)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_sizes_survive_rewind_and_resume() {
        let mut chat = Conversation::new("system");
        chat.push_user("проверка");
        chat.push_tool("id", "discard");
        chat.truncate(2);
        chat.push_reply(&Reply { content: "result".into(), ..Reply::default() }, false);
        let resumed = Conversation::resumed("new system", chat.messages.clone());
        for c in [chat, resumed] {
            assert_eq!(c.sizes, c.messages.iter().map(tokens).collect::<Vec<_>>());
        }
    }

    #[test]
    #[ignore = "local timing comparison"]
    fn prompt_accounting_benchmark() {
        let mut chat = Conversation::new("system");
        for i in 0..100 {
            chat.push_tool(&i.to_string(), &"x".repeat(2000));
        }
        let at = std::time::Instant::now();
        for _ in 0..100 {
            std::hint::black_box(chat.messages.iter().map(tokens).sum::<usize>());
        }
        let before = at.elapsed();
        let at = std::time::Instant::now();
        for _ in 0..100 {
            std::hint::black_box(chat.prompt(Budget::default(), 1));
        }
        eprintln!("100 prompt sizes, serialized {before:?}, cached prompt {:?}", at.elapsed());
    }

    #[test]
    fn a_compacted_prompt_keeps_mid_turn_user_messages_verbatim() {
        let mut conversation = Conversation::new("system");
        conversation.push_user("current request");
        conversation.push_reply(&Reply::default(), false);
        conversation.push_user("new constraint");
        conversation.push_reply(&Reply::default(), false);
        conversation.summary = Some(Summary { end: 4, text: "Previous work.".into() });
        let prompt = conversation.prompt(Budget::default(), 1);
        assert_eq!(prompt[2]["content"], "current request");
        assert_eq!(prompt[3]["content"], "new constraint");
        assert_eq!(prompt[4]["role"], "assistant");
    }

    #[test]
    fn summary_chunks_keep_calls_and_results_together() {
        let messages = vec![
            json!({"role": "user", "content": "old request"}),
            json!({"role": "assistant", "tool_calls": [{"id":"first", "function": {"name": "read", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "first", "content": "first result"}),
            json!({"role": "assistant", "tool_calls": [{"id":"second", "function": {"name": "read", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "second", "content": format!("second result {}", "a".repeat(400))}),
            json!({"role": "user", "content": "current request"}),
        ];
        let mut conversation = Conversation::resumed("system", messages);
        let (source, end) = conversation.summary_source(6, 450);
        assert_eq!(end, 4);
        assert!(source.contains("first result"));
        assert!(!source.contains("second result"));
        conversation.summary = Some(Summary { end, text: "The first read succeeded.".into() });
        let (source, end) = conversation.summary_source(6, 450);
        assert_eq!(end, 6);
        assert!(source.contains("The first read succeeded."));
        assert!(source.contains("omitted for length"));
        assert_eq!(conversation.messages()[5]["content"].as_str().unwrap().len(), 414);
    }

    #[test]
    fn old_results_are_stubbed_and_the_beginning_stays_as_it_was() {
        let mut conversation = Conversation::new("system");
        conversation.push_user("task");
        for i in 0..10 {
            conversation.push_tool(&i.to_string(), &"x".repeat(4000));
        }
        let budget = Budget { context_tokens: 12_000, answer_tokens: 0, ..Budget::default() };
        let prompt = conversation.prompt(budget, 1);
        assert!(prompt.iter().any(is_stub));
        assert!(!conversation.messages().iter().any(is_stub));
        assert_eq!(prompt[1]["content"], "task");
        let last: Vec<&Value> = prompt.iter().rev().take(KEEP_RECENT).collect();
        assert!(last.iter().all(|m| !is_stub(m)), "the recent results are kept");
    }
}
