//! Codex's output as it was recorded from it, played by a script in its place.

use super::*;
use crate::model::Request;
use crate::model::cli::CliModel;
use crate::model::cli::tests::{ask, recorded, request, tools};
use crate::model::cli::transcript::transcript;
use serde_json::json;
use std::time::{Duration, Instant};

#[test]
fn codex_s_calls_are_its_batch_and_what_it_says_after_them_is_not_waited_for() {
    let tmp = tempfile::tempdir().unwrap();
    let lines = [
        r#"{"type":"thread.started","thread_id":"t"}"#,
        r#"{"type":"turn.started"}"#,
        r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"I'll read both."}}"#,
        r#"{"type":"item.started","item":{"id":"item_1","type":"mcp_tool_call","server":"kleene","tool":"read","arguments":{"path":"a.rs"},"status":"in_progress"}}"#,
        r#"{"type":"item.completed","item":{"id":"item_1","type":"mcp_tool_call","server":"kleene","tool":"read","arguments":{"path":"a.rs"},"error":{"message":"MCP tool call cancelled"},"status":"failed"}}"#,
        r#"{"type":"item.started","item":{"id":"item_2","type":"mcp_tool_call","server":"kleene","tool":"read","arguments":{"path":"b.rs"},"status":"in_progress"}}"#,
        r#"{"type":"item.completed","item":{"id":"item_2","type":"mcp_tool_call","server":"kleene","tool":"read","arguments":{"path":"b.rs"},"error":{"message":"MCP tool call cancelled"},"status":"failed"}}"#,
    ];
    let program = recorded(tmp.path(), &lines, "sleep 30");
    let model = CliModel::new("codex:gpt-x").unwrap().with_program(&program).one_shot();
    let messages =
        [json!({"role": "system", "content": "S \"quoted\"\nline"}), json!({"role": "user", "content": "go"})];
    let tools = tools();
    let started = Instant::now();
    let reply = ask(&model, &Request { effort: Effort::Max, ..request(&messages, &tools) }).0.unwrap();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(reply.content, "I'll read both.");
    let calls: Vec<_> = reply.tool_calls.iter().map(|c| (c.name.as_str(), c.args())).collect();
    assert_eq!(calls, [("read", json!({"path": "a.rs"})), ("read", json!({"path": "b.rs"}))]);
    assert_eq!(reply.finish.as_deref(), Some("tool_calls"));
    let args = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    assert!(args.contains("-m\ngpt-x\n") && args.contains("model_reasoning_effort=\"xhigh\""));
    assert!(args.contains(r#"developer_instructions="S \"quoted\"\nline"#), "{args}");
    assert!(args.contains("mcp_servers.kleene.url=\"http://127.0.0.1:"));
    assert_eq!(std::fs::read_to_string(tmp.path().join("input")).unwrap(), "<user>\ngo\n</user>");
}

#[test]
fn codex_limits_the_joined_text_in_characters_before_starting_a_turn() {
    let none = json!([]);
    let tmp = tempfile::tempdir().unwrap();
    let lines = [
        r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"hi"}}"#,
        r#"{"type":"turn.completed","usage":{"input_tokens":100,"output_tokens":7}}"#,
    ];
    let model = CliModel::new("codex").unwrap().with_program(recorded(tmp.path(), &lines, ""));
    let input = || std::fs::read_to_string(tmp.path().join("input")).unwrap();
    for size in [1_048_576, 1_098_808] {
        let overhead = "<assistant>\n\n</assistant>\n\n<user>\nnext\n</user>".len();
        let messages = [
            json!({"role":"assistant","content":"я".repeat(size - overhead)}),
            json!({"role":"user","content":"next"}),
        ];
        let req = Request { prompt_tokens: 500_000, ..request(&messages, &none) };
        assert_eq!(transcript(&req, "").1.join("\n\n").chars().count(), size);
        ask(&model, &req).0.unwrap();
        let sent = input();
        assert!(sent.ends_with("<user>\nnext\n</user>"));
        if size == 1_048_576 {
            assert_eq!(sent.chars().count(), size);
        } else {
            assert!(sent.contains("omitted") && sent.chars().count() < 1_048_576);
        }
    }
    let final_text = "x".repeat(1_048_576 - "<user>\n\n</user>".len());
    let messages = [json!({"role":"assistant","content":"old"}), json!({"role":"user","content":final_text})];
    let req = Request { prompt_tokens: 500_000, ..request(&messages, &none) };
    ask(&model, &req).0.unwrap();
    assert_eq!(input().chars().count(), 1_048_576);
    assert!(input().starts_with("<user>\n"));

    let messages = [json!({"role":"user","content":"x".repeat(1_048_577)})];
    let req = Request { prompt_tokens: 500_000, ..request(&messages, &none) };
    assert!(matches!(ask(&model, &req).0, Err(ModelError::Limit(_))));
}

#[test]
fn codex_input_errors_do_not_trigger_connection_retries() {
    for tools in [json!([]), tools()] {
        let tmp = tempfile::tempdir().unwrap();
        let model = CliModel::new("codex").unwrap().with_program(recorded(
            tmp.path(),
            &[],
            "echo 'turn/start failed: input_too_large' >&2; exit 1",
        ));
        let messages = [json!({"role":"user","content":"hi"})];
        let error = ask(&model, &request(&messages, &tools)).0.unwrap_err();
        assert!(matches!(error, ModelError::Limit(ref why) if why.contains("input_too_large")), "{error}");
    }
}

#[test]
fn codex_s_answer_ends_with_its_turn_and_a_failed_turn_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let lines = [
        r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"hi"}}"#,
        r#"{"type":"turn.completed","usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":7}}"#,
    ];
    let model = CliModel::new("codex").unwrap().with_program(recorded(tmp.path(), &lines, ""));
    let messages = [json!({"role": "user", "content": "hi"})];
    let none = json!([]);
    let reply = ask(&model, &request(&messages, &none)).0.unwrap();
    assert_eq!((reply.content.as_str(), reply.finish.as_deref()), ("hi", Some("stop")));
    let usage = Usage { estimated: false, prompt: 100, completion: 7, cached: Some(60), cost_usd: None };
    assert_eq!(reply.usage, Some(usage));
    let args = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    assert!(!args.contains("mcp_servers") && !args.contains("\n-m\n"));

    let tmp = tempfile::tempdir().unwrap();
    let failed = [
        r#"{"type":"error","message":"Reconnecting... 1/5 (429 Too Many Requests)"}"#,
        r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"hi"}}"#,
        r#"{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}"#,
    ];
    let model = CliModel::new("codex").unwrap().with_program(recorded(tmp.path(), &failed, ""));
    assert_eq!(ask(&model, &request(&messages, &none)).0.unwrap().content, "hi", "a try that failed is not the turn");

    let tmp = tempfile::tempdir().unwrap();
    let failed = [r#"{"type":"turn.failed","error":{"message":"usage limit reached"}}"#];
    let model = CliModel::new("codex").unwrap().with_program(recorded(tmp.path(), &failed, ""));
    assert!(
        matches!(ask(&model, &request(&messages, &none)).0, Err(ModelError::Server(why)) if why.contains("usage limit"))
    );
}

#[test]
fn an_answer_that_is_no_json_or_an_object_of_its_own_is_left_alone() {
    assert_eq!(codex_answer("not JSON at all", true), "not JSON at all");
    // (An object the step itself asked for, whose one member happens to be named as the wrapper's, stays whole.)
    assert_eq!(codex_answer(r#"{"answer": "text"}"#, false), r#"{"answer":"text"}"#);
    assert_eq!(codex_answer(r#"{"answer": 1, "other": 2}"#, true), r#"{"answer":1,"other":2}"#);
}

/// An agent in Codex's place that calls the session's `read` through its MCP server, as Codex does, waits for
/// the result, and ends its turn saying it: one process for the whole of it.
fn codex_in_session(dir: &std::path::Path) -> PathBuf {
    let program = dir.join("agent");
    let script = format!(
        r#"#!/bin/sh
echo started >> '{0}/starts'
for a in "$@"; do case "$a" in mcp_servers.kleene.url=*) url=$(echo "$a" | sed 's/^[^=]*="\(.*\)"$/\1/');; esac; done
cat > '{0}/input'
echo '{{"type":"item.started","item":{{"type":"mcp_tool_call","server":"kleene","tool":"read","arguments":{{"path":"a.rs"}}}}}}'
result=$(curl -s -X POST "$url" -H 'Content-Type: application/json' -d '{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"read","arguments":{{"path":"a.rs"}}}}}}')
echo "$result" > '{0}/result'
echo '{{"type":"item.completed","item":{{"type":"mcp_tool_call","server":"kleene","tool":"read","status":"completed"}}}}'
echo '{{"type":"item.completed","item":{{"type":"agent_message","text":"Read it."}}}}'
echo '{{"type":"turn.completed","usage":{{"input_tokens":9000,"cached_input_tokens":8000,"output_tokens":40}}}}'
"#,
        dir.display()
    );
    crate::process::write_script(&program, &script);
    program
}

#[test]
fn codex_goes_on_in_one_turn_and_a_call_s_result_reaches_it_as_the_tool_s() {
    let tmp = tempfile::tempdir().unwrap();
    let model = CliModel::new("codex").unwrap().with_program(codex_in_session(tmp.path()));
    let tools = tools();
    let mut messages = vec![
        json!({"role": "system", "content": "S"}),
        json!({"role": "user", "content": "read a.rs"}),
        json!({"role": "user", "content": "Step: work."}),
    ];
    let first = ask(&model, &request(&messages, &tools)).0.unwrap();
    assert_eq!(first.tool_calls.len(), 1, "{first:?}");
    assert_eq!(first.tool_calls[0].args(), json!({"path": "a.rs"}));
    assert!(first.usage.unwrap().estimated);
    // (The engine's conversation goes on: its reply, the result, a note, and its instruction again.)
    messages.pop();
    let id = first.tool_calls[0].id.clone();
    messages.push(json!({"role": "assistant", "content": "", "tool_calls": [
        {"id": id, "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"a.rs\"}"}}]}));
    messages.push(json!({"role": "tool", "tool_call_id": id, "content": "fn a() {}"}));
    messages.push(json!({"role": "user", "content": "The person added: in Russian."}));
    messages.push(json!({"role": "user", "content": "Step: work."}));
    let second = ask(&model, &request(&messages, &tools)).0.unwrap();
    assert_eq!(second.content, "Read it.");
    assert!(second.tool_calls.is_empty());
    let result = std::fs::read_to_string(tmp.path().join("result")).unwrap();
    assert!(result.contains("fn a() {}") && result.contains("in Russian"), "{result}");
    assert!(!result.contains("Step: work."), "an instruction said before is not said again: {result}");
    assert_eq!(std::fs::read_to_string(tmp.path().join("starts")).unwrap().lines().count(), 1, "one process");
    let (one, two) = (first.usage.unwrap(), second.usage.unwrap());
    assert_eq!(one.prompt + two.prompt, 9000, "its own count of the turn is the whole");
    assert!(!two.estimated);
}

#[test]
fn codex_is_given_no_shell_and_no_tools_of_its_own() {
    let model = CliModel::new("codex:gpt-6-luna").unwrap();
    let (messages, tools) = ([json!({"role": "user", "content": "go"})], tools());
    let command = model.command(&request(&messages, &tools), "S", Some(1), std::path::Path::new("/"), &[]);
    let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    for off in CODEX_OFF {
        assert!(args.windows(2).any(|w| w == ["-c", off]), "{off}: {args:?}");
    }
}

#[test]
fn another_conversation_is_a_session_of_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let model = CliModel::new("codex").unwrap().with_program(codex_in_session(tmp.path()));
    let tools = tools();
    let a = [json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "one"})];
    let b = [json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "two"})];
    assert_eq!(ask(&model, &request(&a, &tools)).0.unwrap().tool_calls.len(), 1);
    assert_eq!(ask(&model, &request(&b, &tools)).0.unwrap().tool_calls.len(), 1);
    assert_eq!(std::fs::read_to_string(tmp.path().join("starts")).unwrap().lines().count(), 2);
}

#[test]
fn a_list_given_as_the_form_of_an_answer_is_put_in_an_object_for_codex_and_taken_out() {
    let list = json!({"type": "array", "items": {"type": "string"}});
    let schema = codex_schema(&list);
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["required"], json!(["answer"]));
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(codex_answer(r#"{"answer": ["src/a.rs", "src/b.rs"]}"#, true), r#"["src/a.rs","src/b.rs"]"#);
}
