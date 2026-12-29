//! Claude Code's output as it was recorded from it, played by a script in its place.

use super::*;
use crate::model::cli::CliModel;
use crate::model::cli::tests::{ask, recorded, request, tools};
use crate::model::{Delta, Model, Request, Usage};
use serde_json::json;
use std::time::{Duration, Instant};

#[test]
fn claude_s_calls_are_read_from_its_stream_and_it_is_not_let_go_on() {
    let tmp = tempfile::tempdir().unwrap();
    let lines = [
        r#"{"type":"system","subtype":"init","tools":["mcp__kleene__read"]}"#,
        r#"{"type":"stream_event","event":{"type":"message_start","message":{"usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":900,"output_tokens":1}}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Reading "}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"both."}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"mcp__kleene__read","input":{}}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\": \"a"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":".rs\"}"}}}"#,
        r#"{"type":"system","subtype":"permission_denied","tool_name":"mcp__kleene__read"}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_2","name":"mcp__kleene__read","input":{}}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"path\": \"b.rs\"}"}}}"#,
        r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":900,"output_tokens":40}}}"#,
        r#"{"type":"stream_event","event":{"type":"message_stop"}}"#,
    ];
    // (Left to itself it would answer again that its calls were refused.)
    let program = recorded(tmp.path(), &lines, "sleep 30");
    let model = CliModel::new("claude:opus").unwrap().with_program(&program).one_shot();
    let messages = [json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "go"})];
    let tools = tools();
    let started = Instant::now();
    let (reply, seen) = ask(&model, &request(&messages, &tools));
    let reply = reply.unwrap();
    assert!(started.elapsed() < Duration::from_secs(10), "it was ended at its answer");
    assert_eq!(reply.content, "Reading both.");
    let calls: Vec<_> = reply.tool_calls.iter().map(|c| (c.id.as_str(), c.name.as_str(), c.args())).collect();
    assert_eq!(calls, [("toolu_1", "read", json!({"path": "a.rs"})), ("toolu_2", "read", json!({"path": "b.rs"}))]);
    assert_eq!(reply.finish.as_deref(), Some("tool_calls"));
    // (Ended at its calls, it never said what they cost.)
    let usage = Usage { estimated: false, prompt: 1002, completion: 40, cached: Some(900), cost_usd: None };
    assert_eq!(reply.usage, Some(usage));
    assert_eq!(seen[0], Delta::Text("Reading ".into()));
    assert!(seen.contains(&Delta::Tool("read".into())));
    let args = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    assert!(args.contains("--model\nopus\n") && args.contains("--effort\nlow\n") && args.contains("--tools\n\n"));
    assert!(args.contains("http://127.0.0.1:") && args.contains("--system-prompt\nS\n"));
    let input: Value = serde_json::from_str(std::fs::read_to_string(tmp.path().join("input")).unwrap().trim()).unwrap();
    assert_eq!(input["message"]["content"][0]["text"], "<user>\ngo\n</user>");
}

#[test]
fn claude_s_answer_in_words_ends_with_its_result_and_data_comes_as_json() {
    let tmp = tempfile::tempdir().unwrap();
    let lines = [
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t","name":"StructuredOutput","input":{}}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"files\":[\"a.rs\"]}"}}}"#,
        r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"input_tokens":5,"output_tokens":9}}}"#,
        r#"{"type":"stream_event","event":{"type":"message_stop"}}"#,
    ];
    let model = CliModel::new("claude").unwrap().with_program(recorded(tmp.path(), &lines, "sleep 30"));
    let messages = [json!({"role": "user", "content": "which files"})];
    let (none, schema) = (json!([]), json!({"type": "object", "properties": {"files": {"type": "array"}}}));
    let (reply, _) = ask(&model, &Request { schema: Some(("scope", &schema)), ..request(&messages, &none) });
    let reply = reply.unwrap();
    assert_eq!(serde_json::from_str::<Value>(&reply.content).unwrap(), json!({"files": ["a.rs"]}));
    assert!(reply.tool_calls.is_empty() && reply.finish.as_deref() == Some("stop"));
    let args = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    assert!(args.contains("--json-schema\n") && !args.contains("--mcp-config"), "no tools, no server");
}

#[test]
fn claude_s_answer_cut_off_at_the_token_limit_says_so_and_one_it_went_on_with_is_whole() {
    let text = |text: &str, stop: &str| {
        [
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
            json!({"type": "message_delta", "delta": {"stop_reason": stop}, "usage": {"output_tokens": 9}}),
            json!({"type": "message_stop"}),
        ]
        .map(|event| json!({"type": "stream_event", "event": event}).to_string())
    };
    let failed = json!({"type": "result", "subtype": "success", "is_error": true, "result": "exceeded the maximum"});
    let ended = json!({"type": "result", "subtype": "success", "is_error": false, "result": "o."});
    let messages = [json!({"role": "user", "content": "count"})];
    let tools = tools();
    for (then, last, one_shot, content, finish) in [
        (text("o, thr", "max_tokens"), &failed, false, "One, two, thr", "length"),
        (text("o.", "end_turn"), &ended, false, "One, two.", "stop"),
        // (Ended by kleene at its first reply.)
        (text("o.", "end_turn"), &ended, true, "One, tw", "length"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let mut lines: Vec<String> = text("One, tw", "max_tokens").into_iter().chain(then).collect();
        lines.push(last.to_string());
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let model = CliModel::new("claude:opus").unwrap().with_program(recorded(tmp.path(), &lines, ""));
        let model = if one_shot { model.one_shot() } else { model };
        let reply = ask(&model, &request(&messages, &tools)).0.unwrap();
        assert_eq!((reply.content.as_str(), reply.finish.as_deref()), (content, Some(finish)));
        assert_eq!(reply.cut_off(), finish == "length");
    }
}

#[test]
fn claude_says_what_its_turn_cost_as_it_ends_and_keeps_to_what_is_left_of_a_budget() {
    let text = |text: &str, stop: &str| {
        [
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
            json!({"type": "message_delta", "delta": {"stop_reason": stop}, "usage": {"output_tokens": 9}}),
            json!({"type": "message_stop"}),
        ]
        .map(|event| json!({"type": "stream_event", "event": event}).to_string())
    };
    let result = |subtype: &str, cost: f64| json!({"type": "result", "subtype": subtype, "is_error": subtype != "success", "total_cost_usd": cost});
    let messages = [json!({"role": "user", "content": "count"})];
    let tools = tools();
    let asked = |stop: &str, last: &Value, one_shot: bool, left_usd: Option<f64>| {
        let tmp = tempfile::tempdir().unwrap();
        let lines: Vec<String> = text("One.", stop).into_iter().chain([last.to_string()]).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let model = CliModel::new("claude:opus").unwrap().with_program(recorded(tmp.path(), &lines, ""));
        let model = if one_shot { model.one_shot() } else { model };
        let reply = ask(&model, &Request { left_usd, ..request(&messages, &tools) }).0.unwrap();
        (reply, std::fs::read_to_string(tmp.path().join("args")).unwrap())
    };
    for one_shot in [false, true] {
        let (reply, args) = asked("end_turn", &result("success", 0.0125), one_shot, Some(0.5));
        assert_eq!((reply.content.as_str(), reply.finish.as_deref()), ("One.", Some("stop")));
        assert_eq!(reply.usage.and_then(|usage| usage.cost_usd), Some(0.0125), "one shot: {one_shot}");
        assert!(args.contains("--max-budget-usd\n0.5\n"), "{args}");
        // (It ends its turn at the budget after the call that passed it: the answer that call gave is whole.)
        let (reply, _) = asked("end_turn", &result("error_max_budget_usd", 0.75), one_shot, Some(0.5));
        assert_eq!((reply.content.as_str(), reply.out_of_budget()), ("One.", false));
        assert_eq!(reply.usage.and_then(|usage| usage.cost_usd), Some(0.75));
        // (With no budget of the run it is given none.)
        let (_, args) = asked("end_turn", &result("success", 0.0125), one_shot, None);
        assert!(!args.contains("--max-budget-usd"), "{args}");
    }
    // (Ended at the budget with its work not done, its model about to call a tool: no answer, and no error.)
    let (reply, _) = asked("tool_use", &result("error_max_budget_usd", 0.75), false, Some(0.5));
    assert!(reply.out_of_budget() && reply.tool_calls.is_empty(), "{:?}", reply.finish);
    assert_eq!(reply.usage.and_then(|usage| usage.cost_usd), Some(0.75));
    // (Codex and Cursor tell tokens only.)
    assert_eq!(CliModel::new("claude:opus").unwrap().tells_cost(), Some(true));
    assert_eq!(CliModel::new("codex").unwrap().tells_cost(), Some(false));
    assert_eq!(CliModel::new("cursor:auto").unwrap().tells_cost(), Some(false));
}

/// Codex itself takes the forms as they are sent to it (it refused a list and a choice at the root, a
/// member that may be absent, and a fixed value with no type). Needs `codex` signed in:
/// `cargo test -p kleene-core codex_itself -- --ignored`.
#[test]
fn claude_code_is_given_an_object_for_an_answer_that_is_a_choice_of_forms() {
    let object = json!({"type": "object", "properties": {"a": {"type": "string"}}});
    assert_eq!(claude_schema(&object), object);
    let choice = json!({"oneOf": [{"type": "object", "properties": {"files": {"type": "array"}}}, {"type": "null"}]});
    let given = claude_schema(&choice);
    assert_eq!(given["type"], "object");
    assert_eq!(given["properties"]["answer"], choice);
    assert_eq!(unwrapped(r#"{"answer": {"files": ["a.rs"]}}"#), json!({"files": ["a.rs"]}));
    assert_eq!(unwrapped(r#"{"files": ["a.rs"]}"#), json!({"files": ["a.rs"]}));
}

/// An agent in Claude Code's place, as [`codex_in_session`] is in Codex's: its stream, a call through the MCP
/// server named in `--mcp-config`, and its result at the end of its turn.
fn claude_in_session(dir: &std::path::Path) -> PathBuf {
    let program = dir.join("agent");
    let script = format!(
        r#"#!/bin/sh
echo started >> '{0}/starts'
printf '%s\n' "$@" > '{0}/args'
url=$(printf '%s\n' "$@" | grep -o 'http://127.0.0.1:[0-9]*/mcp' | head -1)
IFS= read -r line
printf '%s\n' "$line" > '{0}/input'
echo '{{"type":"stream_event","event":{{"type":"message_start","message":{{"usage":{{"input_tokens":10,"cache_read_input_tokens":3000,"cache_creation_input_tokens":0,"output_tokens":1}}}}}}}}'
echo '{{"type":"stream_event","event":{{"type":"content_block_start","content_block":{{"type":"tool_use","name":"mcp__kleene__read"}}}}}}'
echo '{{"type":"stream_event","event":{{"type":"message_delta","usage":{{"output_tokens":20}}}}}}'
echo '{{"type":"stream_event","event":{{"type":"message_stop"}}}}'
result=$(curl -s -X POST "$url" -H 'Content-Type: application/json' -d '{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"read","arguments":{{"path":"a.rs"}}}}}}')
echo "$result" > '{0}/result'
echo '{{"type":"stream_event","event":{{"type":"message_start","message":{{"usage":{{"input_tokens":50,"cache_read_input_tokens":3010,"cache_creation_input_tokens":0,"output_tokens":1}}}}}}}}'
echo '{{"type":"stream_event","event":{{"type":"content_block_start","content_block":{{"type":"text","text":""}}}}}}'
echo '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"Read it."}}}}}}'
echo '{{"type":"stream_event","event":{{"type":"message_delta","usage":{{"output_tokens":5}}}}}}'
echo '{{"type":"stream_event","event":{{"type":"message_stop"}}}}'
echo '{{"type":"result","subtype":"success","is_error":false,"result":"Read it."}}'
while IFS= read -r line; do
printf '%s\n' "$line" >> '{0}/further'
echo '{{"type":"stream_event","event":{{"type":"message_start","message":{{"usage":{{"input_tokens":7,"cache_read_input_tokens":3070,"cache_creation_input_tokens":0,"output_tokens":1}}}}}}}}'
echo '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"And that."}}}}}}'
echo '{{"type":"stream_event","event":{{"type":"message_delta","usage":{{"output_tokens":3}}}}}}'
echo '{{"type":"stream_event","event":{{"type":"message_stop"}}}}'
echo '{{"type":"result","subtype":"success","is_error":false,"result":"And that."}}'
done
"#,
        dir.display()
    );
    crate::process::write_script(&program, &script);
    program
}

#[test]
fn claude_goes_on_in_one_turn_with_its_tokens_told_call_by_call() {
    let tmp = tempfile::tempdir().unwrap();
    let model = CliModel::new("claude:haiku").unwrap().with_program(claude_in_session(tmp.path()));
    let tools = tools();
    let mut messages = vec![json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "read a.rs"})];
    let first = ask(&model, &request(&messages, &tools)).0.unwrap();
    assert_eq!(first.tool_calls.len(), 1, "{first:?}");
    let args = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    assert!(args.contains("--allowedTools\nmcp__kleene\n"), "{args}");
    let id = first.tool_calls[0].id.clone();
    messages.push(json!({"role": "assistant", "content": "", "tool_calls": [
        {"id": id, "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"a.rs\"}"}}]}));
    messages.push(json!({"role": "tool", "tool_call_id": id, "content": "fn a() {}"}));
    let second = ask(&model, &request(&messages, &tools)).0.unwrap();
    assert_eq!(second.content, "Read it.");
    assert!(std::fs::read_to_string(tmp.path().join("result")).unwrap().contains("fn a() {}"));
    assert_eq!(std::fs::read_to_string(tmp.path().join("starts")).unwrap().lines().count(), 1, "one process");
    let (one, two) = (first.usage.unwrap(), second.usage.unwrap());
    assert_eq!((one.prompt, one.cached, one.completion, one.estimated), (3010, Some(3000), 20, false));
    assert_eq!((two.prompt, two.cached, two.completion), (3060, Some(3010), 5));
}

/// A turn of Claude Code's in a session, to its answer "Read it.": the messages as the engine has them after it.
fn turn_of_claude(model: &CliModel, tools: &Value) -> Vec<Value> {
    let mut messages = vec![json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "read a.rs"})];
    let first = ask(model, &request(&messages, tools)).0.unwrap();
    let id = first.tool_calls[0].id.clone();
    messages.push(json!({"role": "assistant", "content": "", "tool_calls": [
        {"id": id, "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"a.rs\"}"}}]}));
    messages.push(json!({"role": "tool", "tool_call_id": id, "content": "fn a() {}"}));
    assert_eq!(ask(model, &request(&messages, tools)).0.unwrap().content, "Read it.");
    messages.push(json!({"role": "assistant", "content": "Read it."}));
    messages
}

#[test]
fn what_is_said_after_claude_s_turn_goes_to_the_same_process_and_is_all_it_is_given() {
    let tmp = tempfile::tempdir().unwrap();
    let model = CliModel::new("claude:haiku").unwrap().with_program(claude_in_session(tmp.path()));
    let tools = tools();
    let mut messages = turn_of_claude(&model, &tools);
    messages.push(json!({"role": "user", "content": "and b.rs?"}));
    let next = ask(&model, &request(&messages, &tools)).0.unwrap();
    assert_eq!((next.content.as_str(), next.finish.as_deref()), ("And that.", Some("stop")));
    let usage = next.usage.unwrap();
    assert_eq!((usage.prompt, usage.cached, usage.completion, usage.estimated), (3077, Some(3070), 3, false));
    let starts = || std::fs::read_to_string(tmp.path().join("starts")).unwrap().lines().count();
    assert_eq!(starts(), 1, "no new process for the turn after");
    let further = std::fs::read_to_string(tmp.path().join("further")).unwrap();
    assert!(further.contains("<user>\\nand b.rs?\\n</user>"), "{further}");
    assert!(!further.contains("read a.rs") && !further.contains("Read it."), "only what is new: {further}");
    // (And the turn after that one, the same way.)
    messages.push(json!({"role": "assistant", "content": "And that."}));
    messages.push(json!({"role": "user", "content": "thanks"}));
    assert_eq!(ask(&model, &request(&messages, &tools)).0.unwrap().content, "And that.");
    assert_eq!((starts(), std::fs::read_to_string(tmp.path().join("further")).unwrap().lines().count()), (1, 2));
}

#[test]
fn a_conversation_that_is_not_the_one_claude_s_session_saw_is_given_whole_to_a_new_process() {
    type Change = fn(&mut Vec<Value>);
    let tools = tools();
    let said = |content: &str| json!({"role": "user", "content": content});
    let changes: [(&str, Change); 5] = [
        ("an earlier message changed (rewound, shortened)", |m| m[3]["tool_call_id"] = json!("other")),
        ("another answer than the one it gave", |m| m[4]["content"] = json!("Something else.")),
        ("nothing new said", |m| {
            m.pop();
        }),
        ("a result among what is new", |m| m.push(json!({"role": "tool", "tool_call_id": "x", "content": "r"}))),
        ("the conversation cut before its answer", |m| m.truncate(3)),
    ];
    for (why, change) in changes {
        let tmp = tempfile::tempdir().unwrap();
        let model = CliModel::new("claude:haiku").unwrap().with_program(claude_in_session(tmp.path()));
        let mut messages = turn_of_claude(&model, &tools);
        messages.push(said("and b.rs?"));
        change(&mut messages);
        let _ = ask(&model, &request(&messages, &tools));
        let starts = std::fs::read_to_string(tmp.path().join("starts")).unwrap().lines().count();
        assert_eq!(starts, 2, "{why}");
        assert!(!tmp.path().join("further").exists(), "{why}");
    }
    // (An old result the engine dropped to save context is not a change: the process has it whole.)
    let tmp = tempfile::tempdir().unwrap();
    let model = CliModel::new("claude:haiku").unwrap().with_program(claude_in_session(tmp.path()));
    let mut messages = turn_of_claude(&model, &tools);
    messages.push(said("and b.rs?"));
    messages[3]["content"] = json!("(an earlier result, dropped to save context: call the tool again if you need it)");
    let _ = ask(&model, &request(&messages, &tools));
    assert_eq!(std::fs::read_to_string(tmp.path().join("starts")).unwrap().lines().count(), 1);
    // (Another effort is another process too: it is an option of its start.)
    let tmp = tempfile::tempdir().unwrap();
    let model = CliModel::new("claude:haiku").unwrap().with_program(claude_in_session(tmp.path()));
    let mut messages = turn_of_claude(&model, &tools);
    messages.push(said("and b.rs?"));
    let _ = ask(&model, &Request { effort: Effort::Max, ..request(&messages, &tools) });
    assert_eq!(std::fs::read_to_string(tmp.path().join("starts")).unwrap().lines().count(), 2);
}

#[test]
fn claude_s_stream_says_how_many_calls_of_kleene_s_tools_its_model_made_once_the_call_ended() {
    let mut turn = stream::InSession::default();
    let mut on = |_: &Delta| {};
    let event = |e: Value| json!({"type": "stream_event", "event": e});
    let block =
        |name: &str| event(json!({"type": "content_block_start", "content_block": {"type": "tool_use", "name": name}}));
    turn.event(&event(json!({"type": "message_start", "message": {"usage": {}}})), &mut on).unwrap();
    for name in ["mcp__kleene__read", "mcp__kleene__grep", "mcp__other__x"] {
        turn.event(&block(name), &mut on).unwrap();
    }
    assert_eq!(turn.called(), None, "not before the model's call ended");
    turn.event(&event(json!({"type": "message_stop"})), &mut on).unwrap();
    assert_eq!(turn.called(), Some(2));
    turn.event(&event(json!({"type": "message_start", "message": {"usage": {}}})), &mut on).unwrap();
    assert_eq!(turn.called(), None, "a new call of the model");
}
