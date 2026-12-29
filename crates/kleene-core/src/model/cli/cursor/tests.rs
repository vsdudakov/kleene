//! Cursor's agent's output as it was recorded from it, played by a script in its place.

use super::*;
use crate::model::cli::CliModel;
use crate::model::cli::tests::{ask, recorded, request, tools};
use serde_json::json;
use std::time::{Duration, Instant};

#[test]
fn cursor_s_calls_are_read_as_they_start_and_it_is_ended_at_its_next_model_call() {
    let tmp = tempfile::tempdir().unwrap();
    // (Recorded from cursor-agent 2026.12.15-99da7c2, its long members cut.)
    let lines = [
        r#"{"type":"system","subtype":"init","apiKeySource":"login","model":"Auto Balance"}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"> Auto routed to Claude Haiku 5.5\n\n"}]}}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Reading both."}]}}"#,
        r#"{"type":"tool_call","subtype":"started","call_id":"toolu_1","tool_call":{"mcpToolCall":{"args":{"name":"kleene-read","args":{"path":"a.txt"},"toolName":"read","serverIdentifier":"kleene"}}}}"#,
        r#"{"type":"tool_call","subtype":"completed","call_id":"toolu_1","tool_call":{"mcpToolCall":{"args":{"name":"kleene-read","args":{"path":"a.txt"},"toolName":"read","serverIdentifier":"kleene"},"result":{"rejected":{"reason":"User rejected MCP: kleene-read"}}}}}"#,
        r#"{"type":"tool_call","subtype":"started","call_id":"toolu_2","tool_call":{"mcpToolCall":{"args":{"name":"kleene-read","args":{"path":"b.txt"},"toolName":"read","serverIdentifier":"kleene"}}}}"#,
        r#"{"type":"tool_call","subtype":"completed","call_id":"toolu_2","tool_call":{"mcpToolCall":{"args":{"name":"kleene-read","args":{"path":"b.txt"},"toolName":"read","serverIdentifier":"kleene"},"result":{"rejected":{"reason":"User rejected MCP: kleene-read"}}}}}"#,
        // (A server it made up of `art__guide`'s name, and a tool of its own.)
        r#"{"type":"tool_call","subtype":"started","call_id":"toolu_3","tool_call":{"mcpToolCall":{"args":{"name":"art-guide","args":{"topic":"texture"},"toolName":"guide","serverIdentifier":"art"}}}}"#,
        r#"{"type":"tool_call","subtype":"started","call_id":"toolu_4","tool_call":{"readFileToolCall":{"args":{"path":"c.txt"}}}}"#,
        r#"{"type":"thinking","subtype":"delta","text":"The tool call was rejected"}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"The tool isn't available."}]}}"#,
    ];
    let out = tmp.path().join("out.jsonl");
    std::fs::write(&out, lines.join("\n") + "\n").unwrap();
    let program = tmp.path().join("agent");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}/args'\ncp \".cursor/mcp.json\" '{0}/mcp'\n\
         cat > '{0}/input'\ncat '{1}'\nsleep 30\n",
        tmp.path().display(),
        out.display()
    );
    crate::process::write_script(&program, &script);
    let model = CliModel::new("cursor:grok-4.7-high").unwrap().with_program(&program).one_shot();
    let messages = [json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "go"})];
    let tools = tools();
    let started = Instant::now();
    let (reply, seen) = ask(&model, &request(&messages, &tools));
    let reply = reply.unwrap();
    assert!(started.elapsed() < Duration::from_secs(10), "it was ended at its answer");
    assert_eq!(reply.content, "Reading both.", "which model its Auto chose is not of the answer");
    let calls: Vec<_> = reply.tool_calls.iter().map(|c| (c.id.as_str(), c.name.as_str(), c.args())).collect();
    assert_eq!(
        calls,
        [
            ("toolu_1", "read", json!({"path": "a.txt"})),
            ("toolu_2", "read", json!({"path": "b.txt"})),
            ("toolu_3", "art__guide", json!({"topic": "texture"})),
            ("toolu_4", "read_file", json!({"path": "c.txt"})),
        ]
    );
    assert_eq!(reply.finish.as_deref(), Some("tool_calls"));
    assert!(reply.usage.is_some_and(|u| u.estimated));
    assert!(seen.contains(&Delta::Tool("read".into())));
    let args = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    assert!(args.contains("--allowed-tools\nmcp_tool_call\n") && args.contains("--model\ngrok-4.7-high\n"));
    assert!(!args.contains("--force") && !args.contains("--yolo"), "its calls are refused, never run");
    let servers: Value = serde_json::from_str(&std::fs::read_to_string(tmp.path().join("mcp")).unwrap()).unwrap();
    assert!(servers["mcpServers"]["kleene"]["url"].as_str().unwrap().starts_with("http://127.0.0.1:"));
    let input = std::fs::read_to_string(tmp.path().join("input")).unwrap();
    assert!(input.starts_with("<system>\nS\n\n# How you are called") && input.ends_with("<user>\ngo\n</user>"));
    assert!(
        input.contains("\n- read: Read a file.\n  arguments: {"),
        "its tools' arguments, which Cursor does not show"
    );
    assert!(input.contains(r#""required":["path"]"#));
}

#[test]
fn cursor_is_given_the_pictures_of_the_conversation_as_its_image_options_in_order() {
    let tmp = tempfile::tempdir().unwrap();
    let kept = tmp.path().join(".kleene/images");
    std::fs::create_dir_all(&kept).unwrap();
    let pictures: Vec<_> = ['a', 'b'].iter().map(|c| kept.join(format!("{}.png", c.to_string().repeat(24)))).collect();
    for picture in &pictures {
        std::fs::write(picture, "png").unwrap();
    }
    let lines = [r#"{"type":"result","subtype":"success","is_error":false,"result":"seen"}"#];
    let model = CliModel::new("cursor").unwrap().with_program(recorded(tmp.path(), &lines, ""));
    let said = |p: &std::path::Path| format!("look [[image:{}]]", p.display());
    let messages = [
        json!({"role": "user", "content": said(&pictures[0])}),
        json!({"role": "user", "content": said(&pictures[1])}),
    ];
    let none = json!([]);
    ask(&model, &request(&messages, &none)).0.unwrap();
    let args = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    let expected = format!("--image\n{}\n--image\n{}\n", pictures[0].display(), pictures[1].display());
    assert!(args.contains(&expected), "{args}");
}

#[test]
fn cursor_s_answer_in_words_ends_with_its_result_and_a_failed_one_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let lines = [
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"> Auto routed to Claude Haiku 5.5\n\nhi"}]}}"#,
        r#"{"type":"result","subtype":"success","is_error":false,"result":"> Auto routed to Claude Haiku 5.5\n\nhi","usage":{"inputTokens":6,"outputTokens":7,"cacheReadTokens":900,"cacheWriteTokens":94}}"#,
    ];
    let model = CliModel::new("cursor").unwrap().with_program(recorded(tmp.path(), &lines, ""));
    let messages = [json!({"role": "user", "content": "hi"})];
    let none = json!([]);
    let reply = ask(&model, &request(&messages, &none)).0.unwrap();
    assert_eq!((reply.content.as_str(), reply.finish.as_deref()), ("hi", Some("stop")));
    let usage = Usage { estimated: false, prompt: 1000, completion: 7, cached: Some(900), cost_usd: None };
    assert_eq!(reply.usage, Some(usage));
    let args = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    assert!(!args.contains("--model"), "Cursor's own Auto");

    let tmp = tempfile::tempdir().unwrap();
    let failed = [r#"{"type":"result","subtype":"error","is_error":true,"result":"You've hit your usage limit"}"#];
    let model = CliModel::new("cursor").unwrap().with_program(recorded(tmp.path(), &failed, ""));
    assert!(
        matches!(ask(&model, &request(&messages, &none)).0, Err(ModelError::Server(why)) if why.contains("usage limit"))
    );
}

#[test]
fn cursor_goes_on_in_one_turn_with_its_calls_held_and_run_by_kleene() {
    let tmp = tempfile::tempdir().unwrap();
    let program = tmp.path().join("cursor-agent");
    let script = format!(
        r#"#!/bin/sh
echo started >> '{0}/starts'
printf '%s\n' "$@" > '{0}/args'
url=$(sed 's/.*"url":"\([^"]*\)".*/\1/' ".cursor/mcp.json")
cat > '{0}/input'
echo '{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"Reading."}}]}}}}'
echo '{{"type":"tool_call","subtype":"started","call_id":"toolu_1","tool_call":{{"mcpToolCall":{{"args":{{"args":{{"path":"a.rs"}},"toolName":"read","serverIdentifier":"kleene"}}}}}}}}'
result=$(curl -s -X POST "$url" -H 'Content-Type: application/json' -d '{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"read","arguments":{{"path":"a.rs"}}}}}}')
echo "$result" > '{0}/result'
echo '{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"Read it."}}]}}}}'
echo '{{"type":"result","subtype":"success","is_error":false,"result":"Read it.","usage":{{"inputTokens":100,"outputTokens":40,"cacheReadTokens":8900,"cacheWriteTokens":0}}}}'
"#,
        tmp.path().display()
    );
    crate::process::write_script(&program, &script);
    let model = CliModel::new("cursor:claude-haiku-5-5-low").unwrap().with_program(&program);
    let tools = tools();
    let mut messages = vec![json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "read a.rs"})];
    let first = ask(&model, &request(&messages, &tools)).0.unwrap();
    assert_eq!(first.content, "Reading.");
    assert_eq!(first.tool_calls.len(), 1, "{first:?}");
    assert_eq!(first.tool_calls[0].args(), json!({"path": "a.rs"}));
    let id = first.tool_calls[0].id.clone();
    messages.push(json!({"role": "assistant", "content": "Reading.", "tool_calls": [
        {"id": id, "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"a.rs\"}"}}]}));
    messages.push(json!({"role": "tool", "tool_call_id": id, "content": "fn a() {}"}));
    let second = ask(&model, &request(&messages, &tools)).0.unwrap();
    assert_eq!(second.content, "Read it.");
    assert!(second.tool_calls.is_empty());
    assert!(std::fs::read_to_string(tmp.path().join("result")).unwrap().contains("fn a() {}"));
    assert_eq!(std::fs::read_to_string(tmp.path().join("starts")).unwrap().lines().count(), 1, "one process");
    let args = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    assert!(args.contains("--force\n") && args.contains("--allowed-tools\nmcp_tool_call\n"), "its own tools stay off");
    let input = std::fs::read_to_string(tmp.path().join("input")).unwrap();
    assert!(input.contains("Call them as tools") && input.contains("- read: Read a file."));
    assert_eq!(
        first.usage.unwrap().prompt + second.usage.unwrap().prompt,
        9000,
        "its own count of the turn is the whole"
    );
}

#[test]
fn cursor_is_given_the_picture_a_tool_showed_in_its_result_in_the_same_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let kept = tmp.path().join(".kleene/images");
    std::fs::create_dir_all(&kept).unwrap();
    let picture = kept.join(format!("{}.png", "c".repeat(24)));
    std::fs::write(&picture, "png").unwrap();
    let program = tmp.path().join("cursor-agent");
    let script = format!(
        r#"#!/bin/sh
echo started >> '{0}/starts'
printf '%s\n' "$@" > '{0}/args'
url=$(sed 's/.*"url":"\([^"]*\)".*/\1/' ".cursor/mcp.json")
cat > /dev/null
echo '{{"type":"tool_call","subtype":"started","call_id":"toolu_1","tool_call":{{"mcpToolCall":{{"args":{{"args":{{"path":"pic.png"}},"toolName":"read","serverIdentifier":"kleene"}}}}}}}}'
curl -s -X POST "$url" -H 'Content-Type: application/json' -d '{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"read","arguments":{{"path":"pic.png"}}}}}}' > '{0}/result'
echo '{{"type":"result","subtype":"success","is_error":false,"result":""}}'
"#,
        tmp.path().display()
    );
    crate::process::write_script(&program, &script);
    let model = CliModel::new("cursor:claude-haiku-5-5-low").unwrap().with_program(&program);
    let tools = tools();
    let mut messages =
        vec![json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "what color is pic.png?"})];
    let first = ask(&model, &request(&messages, &tools)).0.unwrap();
    let id = first.tool_calls[0].id.clone();
    messages.push(json!({"role": "assistant", "content": "", "tool_calls": [
        {"id": id, "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"pic.png\"}"}}]}));
    let shown = format!("Looked at pic.png [[image:{}]]", picture.display());
    messages.push(json!({"role": "tool", "tool_call_id": id, "content": shown}));
    ask(&model, &request(&messages, &tools)).0.unwrap();
    assert_eq!(std::fs::read_to_string(tmp.path().join("starts")).unwrap().lines().count(), 1, "one process");
    let result = std::fs::read_to_string(tmp.path().join("result")).unwrap();
    // ("png" in base64.)
    assert!(result.contains(r#"{"data":"cG5n","mimeType":"image/png","type":"image"}"#), "{result}");
}
