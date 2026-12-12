//! The agents' output as it was recorded from them (Claude Code 2.1.346,
//! codex-cli 0.176.0), played by a script in the agent's place. The agents
//! themselves answer in `tests/agents_live.rs`.

use super::*;
use std::os::unix::fs::PermissionsExt;

/// A program that prints `lines` (and keeps `args` and what it was given on
/// its input beside itself), then waits as an agent does with more to say.
fn recorded(dir: &std::path::Path, lines: &[&str], then: &str) -> PathBuf {
    let out = dir.join("out.jsonl");
    std::fs::write(&out, lines.join("\n") + "\n").unwrap();
    let program = dir.join("agent");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}/args'\ncat > '{0}/input'\ncat '{1}'\n{then}\n",
        dir.display(),
        out.display()
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

fn ask(model: &CliModel, request: &Request<'_>) -> (Result<Reply, ModelError>, Vec<Delta>) {
    let mut seen = Vec::new();
    let reply = model.complete(request, &Interrupt::default(), &mut |d| seen.push(d.clone()));
    (reply, seen)
}

fn tools() -> Value {
    json!([{"type": "function", "function": {"name": "read", "description": "Read a file.",
        "parameters": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}}}])
}

fn request<'a>(messages: &'a [Value], tools: &'a Value) -> Request<'a> {
    Request { messages, tools, effort: Effort::None, max_tokens: 4096, require_tool: false, schema: None }
}

#[test]
fn a_name_says_which_agent_and_which_of_its_models() {
    assert_eq!(parse("claude"), Some((Cli::Claude, None)));
    assert_eq!(parse("claude:opus"), Some((Cli::Claude, Some("opus"))));
    assert_eq!(parse("codex:gpt-5.2"), Some((Cli::Codex, Some("gpt-5.2"))));
    assert_eq!(parse("codex:"), Some((Cli::Codex, None)));
    assert_eq!(parse("inkling-2-mini"), None);
    assert_eq!(parse("claude-opus"), None, "an endpoint's model of a like name is the endpoint's");
    assert_eq!(CliModel::new("claude:opus").unwrap().name(), "claude:opus");
}

#[test]
fn the_conversation_goes_as_a_transcript_a_piece_a_message() {
    let messages = [
        json!({"role": "system", "content": "You fix code."}),
        json!({"role": "user", "content": "Fix the tax."}),
        json!({"role": "assistant", "content": "Looking.", "tool_calls": [
            {"id": "c1", "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"tax.py\"}"}}]}),
        json!({"role": "tool", "tool_call_id": "c1", "content": "def tax(): ..."}),
    ];
    let tools = tools();
    let (system, pieces, _) = transcript(&Request { require_tool: true, ..request(&messages, &tools) });
    assert!(system.starts_with("You fix code.") && system.contains("MCP server `kleene`"));
    assert_eq!(pieces[0], "<user>\nFix the tax.\n</user>");
    assert_eq!(
        pieces[1],
        "<assistant>\nLooking.\n<tool_call id=\"c1\" name=\"read\">{\"path\":\"tax.py\"}</tool_call>\n</assistant>"
    );
    assert_eq!(pieces[2], "<tool_result id=\"c1\">\ndef tax(): ...\n</tool_result>");
    assert!(pieces[3].contains("must call a tool"));
    assert_eq!(mcp_tools(&tools)[0]["inputSchema"]["required"][0], "path");
}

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
    let model = CliModel::new("claude:opus").unwrap().with_program(&program);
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
    assert_eq!(reply.usage, Some(Usage { prompt: 1002, completion: 40, cached: Some(900) }));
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
fn a_refusal_of_the_agent_s_is_an_error_and_an_end_without_an_answer_says_why() {
    let tmp = tempfile::tempdir().unwrap();
    let refused =
        [r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}"#];
    let model = CliModel::new("claude").unwrap().with_program(recorded(tmp.path(), &refused, ""));
    let messages = [json!({"role": "user", "content": "hi"})];
    let none = json!([]);
    let error = ask(&model, &request(&messages, &none)).0.unwrap_err();
    assert!(matches!(&error, ModelError::Server(why) if why.contains("Not logged in")), "{error}");

    let tmp = tempfile::tempdir().unwrap();
    let model = CliModel::new("codex").unwrap().with_program(recorded(
        tmp.path(),
        &[],
        "echo 'stream disconnected' >&2; exit 1",
    ));
    let error = ask(&model, &request(&messages, &none)).0.unwrap_err();
    assert!(matches!(&error, ModelError::Stream(why) if why.contains("stream disconnected")), "{error}");
    assert!(crate::model::is_transport_failure(&error.to_string()), "asked again, as a dropped connection is");

    let absent = CliModel::new("codex").unwrap().with_program("/nonexistent/codex");
    assert!(matches!(ask(&absent, &request(&messages, &none)).0, Err(ModelError::Unreachable(_))));
    assert!(absent.version().is_err());
}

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
    let model = CliModel::new("codex:gpt-x").unwrap().with_program(&program);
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
    assert_eq!(reply.usage, Some(Usage { prompt: 100, completion: 7, cached: Some(60) }));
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
fn an_interrupt_ends_the_agent_and_the_reply_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let model = CliModel::new("claude").unwrap().with_program(recorded(tmp.path(), &[], "sleep 30"));
    let messages = [json!({"role": "user", "content": "hi"})];
    let none = json!([]);
    let interrupt = Interrupt::default();
    let raised = interrupt.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        raised.raise();
    });
    let started = Instant::now();
    let reply = model.complete(&request(&messages, &none), &interrupt, &mut |_| {}).unwrap();
    assert!(reply.interrupted && started.elapsed() < Duration::from_secs(5));
}
