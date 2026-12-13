//! A conversation with the model: the system prompt first, never changed,
//! then messages only appended. When the history outgrows its budget, old
//! tool results far back become one-line stubs; the system prompt and
//! everything before the first stub stay byte-identical for the prefix cache.

use crate::budget::{Budget, estimate_tokens};
use crate::model::Reply;
use serde_json::{Value, json};

/// Whether a tool call is a search, whose output goes stale.
fn is_search(call: &Value) -> bool {
    let name = call["function"]["name"].as_str().unwrap_or_default();
    if matches!(name, "search" | "matches" | "literals" | "usages" | "implementations") {
        return true;
    }
    let args: Value =
        serde_json::from_str(call["function"]["arguments"].as_str().unwrap_or("{}")).unwrap_or(Value::Null);
    let command = args["command"].as_str().unwrap_or_default().trim_start();
    name == "shell" && ["grep ", "rg ", "find ", "ag ", "git grep "].iter().any(|p| command.starts_with(p))
}

/// Tool results this close to the end are never stubbed.
const KEEP_RECENT_RESULTS: usize = 4;
const STUB_PREFIX: &str = "(earlier result of ";

#[derive(Clone)]
pub struct Conversation {
    messages: Vec<Value>,
    /// Files the model has been shown whole in this conversation.
    pub shown: Vec<String>,
}

impl Conversation {
    pub fn new(system: &str) -> Conversation {
        Conversation { messages: vec![json!({"role": "system", "content": system})], shown: Vec::new() }
    }

    /// Tells the model something between its calls: added to the last tool
    /// result when the history ends with one, else as the person's message.
    pub fn tell(&mut self, text: &str) {
        if let Some(last) = self.messages.last_mut().filter(|m| m["role"] == "tool") {
            let joined = format!("{}\n\n{text}", last["content"].as_str().unwrap_or_default());
            last["content"] = Value::String(joined);
        } else {
            self.push_user(text);
        }
    }

    /// The text of the last message the model wrote.
    pub fn last_answer(&self) -> Option<&str> {
        self.messages.iter().rev().find(|m| m["role"] == "assistant").and_then(|m| m["content"].as_str())
    }

    /// A kept conversation under a freshly built system prompt.
    pub fn resumed(system: &str, messages: Vec<Value>) -> Conversation {
        let mut c = Conversation::new(system);
        c.messages.extend(messages.into_iter().filter(|m| m["role"] != "system"));
        c
    }

    /// Back to the first `len` messages (never the system prompt).
    pub fn truncate(&mut self, len: usize) {
        self.messages.truncate(len.max(1));
    }

    pub fn messages(&self) -> &[Value] {
        &self.messages
    }

    /// Adds messages a copy of this conversation said, and the files it was shown.
    pub fn extend(&mut self, messages: &[Value], shown: &[String]) {
        self.messages.extend_from_slice(messages);
        for path in shown {
            if !self.shown.contains(path) {
                self.shown.push(path.clone());
            }
        }
    }

    pub fn push_user(&mut self, text: &str) {
        self.messages.push(json!({"role": "user", "content": text}));
    }

    /// The reply with its reasoning, for a model that continues a tool-calling
    /// turn from its own reasoning (see `Config::replay_reasoning`).
    pub fn push_reply_with_reasoning(&mut self, reply: &Reply) {
        let mut message = reply.message();
        if !reply.reasoning.is_empty() {
            message["reasoning_content"] = Value::String(reply.reasoning.clone());
        }
        self.messages.push(message);
    }

    pub fn push_reply(&mut self, reply: &Reply) {
        self.messages.push(reply.message());
    }

    pub fn push_tool(&mut self, call_id: &str, content: &str) {
        self.messages.push(json!({"role": "tool", "tool_call_id": call_id, "content": content}));
    }

    pub fn estimate_tokens(&self) -> usize {
        self.messages.iter().map(|m| estimate_tokens(&m.to_string())).sum()
    }

    /// Stubs the oldest tool results once the history passes 80% of the
    /// prompt budget, until it is under 60%. Returns how many were stubbed.
    pub fn compact(&mut self, budget: &Budget) -> usize {
        let limit = budget.prompt_tokens();
        if self.estimate_tokens() * 5 <= limit * 4 {
            return 0;
        }
        let results: Vec<usize> = (0..self.messages.len()).filter(|&i| self.is_live_result(i)).collect();
        let stubbable = results.len().saturating_sub(KEEP_RECENT_RESULTS);
        let mut stubbed = 0;
        for &i in &results[..stubbable] {
            if self.estimate_tokens() * 5 <= limit * 3 {
                break;
            }
            let stub =
                format!("{STUB_PREFIX}{} dropped to save context; call it again if you need it)", self.call_of(i));
            self.messages[i]["content"] = Value::String(stub);
            stubbed += 1;
        }
        stubbed
    }

    /// Stubs the results of earlier `read`s of `path`: after an edit they
    /// show text the file no longer has, which a small model copies into its
    /// next edit. Returns how many were stubbed.
    pub fn forget_reads_of(&mut self, path: &str) -> usize {
        let mut stubbed = 0;
        for i in 0..self.messages.len() {
            if !self.is_live_result(i) {
                continue;
            }
            let read_of_path = self.call_value(i).is_some_and(|c| {
                let args: Value =
                    serde_json::from_str(c["function"]["arguments"].as_str().unwrap_or("{}")).unwrap_or(Value::Null);
                c["function"]["name"] == "read"
                    && args["path"].as_str().map(|p| p.trim_start_matches("./")) == Some(path)
            });
            if read_of_path {
                let stub =
                    format!("{STUB_PREFIX}read({path}): the file has changed since; read it again if you need it)");
                self.messages[i]["content"] = Value::String(stub);
                stubbed += 1;
            }
        }
        stubbed
    }

    /// Stubs the output of every search but the last `keep` (`search`,
    /// `matches`, `literals`, `usages`, and `grep`/`rg`/`find` through the
    /// shell): a search's output is what it found then, and old ones fill the
    /// context with lists the model has already used. Returns how many.
    pub fn stub_old_searches(&mut self, keep: usize) -> usize {
        let searches: Vec<usize> = (0..self.messages.len())
            .filter(|&i| self.is_live_result(i) && self.call_value(i).is_some_and(is_search))
            .collect();
        let old = searches.len().saturating_sub(keep);
        for &i in &searches[..old] {
            let lines = self.messages[i]["content"].as_str().unwrap_or_default().lines().count();
            let stub = format!("{STUB_PREFIX}{}: {lines} lines; run it again if you need them)", self.call_of(i));
            self.messages[i]["content"] = Value::String(stub);
        }
        old
    }

    fn call_value(&self, result: usize) -> Option<&Value> {
        let id = &self.messages[result]["tool_call_id"];
        self.messages[..result]
            .iter()
            .rev()
            .filter_map(|m| m["tool_calls"].as_array())
            .flatten()
            .find(|c| &c["id"] == id)
    }

    fn is_live_result(&self, i: usize) -> bool {
        let m = &self.messages[i];
        m["role"] == "tool" && !m["content"].as_str().unwrap_or_default().starts_with(STUB_PREFIX)
    }

    /// `name(arguments)` of the call a tool result answers.
    fn call_of(&self, result: usize) -> String {
        let id = &self.messages[result]["tool_call_id"];
        self.messages[..result]
            .iter()
            .rev()
            .filter_map(|m| m["tool_calls"].as_array())
            .flatten()
            .find(|c| &c["id"] == id)
            .map_or_else(
                || "a tool".into(),
                |c| {
                    let args: String =
                        c["function"]["arguments"].as_str().unwrap_or_default().chars().take(80).collect();
                    format!("{}({args})", c["function"]["name"].as_str().unwrap_or("tool"))
                },
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ToolCall;

    fn with_results(n: usize, size: usize) -> Conversation {
        let mut c = Conversation::new("system");
        c.push_user("task");
        for i in 0..n {
            let call =
                ToolCall { id: format!("c{i}"), name: "read".into(), arguments: format!("{{\"path\":\"f{i}\"}}") };
            c.push_reply(&Reply { tool_calls: vec![call], ..Reply::default() });
            c.push_tool(&format!("c{i}"), &"x".repeat(size));
        }
        c
    }

    #[test]
    fn telling_joins_the_last_tool_result_or_speaks_as_the_person() {
        let mut c = with_results(1, 3);
        c.tell("The check passes.");
        assert_eq!(c.messages().last().unwrap()["content"], "xxx\n\nThe check passes.");
        c.push_reply(&Reply { content: "Done.".into(), ..Reply::default() });
        c.tell("next");
        assert_eq!(c.messages().last().unwrap()["role"], "user");
        assert_eq!(c.last_answer(), Some("Done."));
    }

    #[test]
    fn small_histories_stay_as_they_are() {
        let mut c = with_results(3, 100);
        assert_eq!(c.compact(&Budget::default()), 0);
    }

    #[test]
    fn old_results_become_stubs_and_the_prefix_stays() {
        let budget = Budget { context_tokens: 6_000, answer_tokens: 1_000, ..Budget::default() };
        let mut c = with_results(10, 3_500);
        let prefix: Vec<Value> = c.messages()[..3].to_vec();
        let stubbed = c.compact(&budget);
        assert!(stubbed > 0 && stubbed <= 6);
        assert_eq!(&c.messages()[..2], &prefix[..2]);
        assert_eq!(
            c.messages()[3]["content"],
            "(earlier result of read({\"path\":\"f0\"}) dropped to save context; call it again if you need it)"
        );
        let last = c.messages().last().unwrap();
        assert_eq!(last["content"].as_str().unwrap().len(), 3_500);
        assert!(c.estimate_tokens() * 5 <= budget.prompt_tokens() * 3 || stubbed == 6);
        assert_eq!(c.compact(&budget), 0, "a second pass under the budget changes nothing");
    }

    #[test]
    fn reads_of_an_edited_file_are_forgotten() {
        let mut c = Conversation::new("sys");
        c.push_user("task");
        let call = |id: &str, name: &str, args: &str| json!({"role": "assistant", "content": "", "tool_calls": [{"id": id, "type": "function", "function": {"name": name, "arguments": args}}]});
        c.messages.push(call("1", "read", r#"{"path": "./src/a.rs"}"#));
        c.push_tool("1", "fn a() { old }");
        c.messages.push(call("2", "read", r#"{"path": "src/b.rs"}"#));
        c.push_tool("2", "fn b() {}");
        assert_eq!(c.forget_reads_of("src/a.rs"), 1);
        assert!(c.messages()[3]["content"].as_str().unwrap().contains("has changed since"));
        assert_eq!(c.messages()[5]["content"], "fn b() {}");
        assert_eq!(c.forget_reads_of("src/a.rs"), 0);
    }

    #[test]
    fn only_the_last_two_searches_keep_their_output() {
        let mut c = Conversation::new("sys");
        c.push_user("task");
        let call = |id: &str, name: &str, args: &str| json!({"role": "assistant", "content": "", "tool_calls": [{"id": id, "type": "function", "function": {"name": name, "arguments": args}}]});
        for (i, (name, args)) in [
            ("shell", r#"{"command": "grep -rn foo src"}"#),
            ("read", r#"{"path": "a.rs"}"#),
            ("matches", r#"{"pattern": "x"}"#),
            ("shell", r#"{"command": "cargo test"}"#),
            ("search", r#"{"query": "y"}"#),
        ]
        .iter()
        .enumerate()
        {
            let id = i.to_string();
            c.messages.push(call(&id, name, args));
            c.push_tool(&id, "line one\nline two\nline three");
        }
        assert_eq!(c.stub_old_searches(2), 1);
        let contents: Vec<&str> =
            c.messages().iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap()).collect();
        assert!(contents[0].contains("3 lines"), "the oldest search is a stub: {}", contents[0]);
        assert_eq!(contents[1], "line one\nline two\nline three", "a read is no search");
        assert_eq!(contents[2], "line one\nline two\nline three");
        assert_eq!(contents[3], "line one\nline two\nline three", "a check is no search");
        assert_eq!(contents[4], "line one\nline two\nline three");
    }
}
