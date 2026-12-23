//! The agents' output as it was recorded from them (Claude Code 2.1.346,
//! codex-cli 0.176.0), played by a script in the agent's place. The agents
//! themselves answer in `tests/agents_live.rs`.

use super::*;

/// A program that prints `lines` (and keeps `args` and what it was given on
/// its input beside itself), then waits as an agent does with more to say.
fn recorded(dir: &std::path::Path, lines: &[&str], then: &str) -> PathBuf {
    let out = dir.join("out.jsonl");
    std::fs::write(&out, lines.join("\n") + "\n").unwrap();
    let program = dir.join("agent");
    let script = format!(
        // (Claude Code's input is a stream of messages, a line each, left open for the next: read as such.)
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}/args'\n\
         if printf '%s\\n' \"$@\" | grep -q -- --input-format; then IFS= read -r line; printf '%s\\n' \"$line\" > '{0}/input'; \
         else cat > '{0}/input'; fi\ncat '{1}'\n{then}\n",
        dir.display(),
        out.display()
    );
    crate::process::write_script(&program, &script);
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
    Request {
        messages,
        tools,
        effort: Effort::None,
        max_tokens: 4096,
        session_prefix: None,
        prompt_tokens: crate::budget::Budget::default().prompt_tokens(),
        require_tool: false,
        schema: None,
        left_usd: None,
    }
}

#[test]
fn a_name_says_which_agent_and_which_of_its_models() {
    assert_eq!(parse("claude"), Some((Cli::Claude, None)));
    assert_eq!(parse("claude:opus"), Some((Cli::Claude, Some("opus"))));
    assert_eq!(parse("codex:gpt-5.2"), Some((Cli::Codex, Some("gpt-5.2"))));
    assert_eq!(parse("codex:"), Some((Cli::Codex, None)));
    assert_eq!(parse("cursor:composer-2.5"), Some((Cli::Cursor, Some("composer-2.5"))));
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
    let (system, pieces, _) = transcript(&Request { require_tool: true, ..request(&messages, &tools) }, "");
    let (_, claude, _) = transcript(&request(&messages, &tools), "mcp__kleene__");
    assert!(claude[1].contains("name=\"mcp__kleene__read\""), "Claude Code is shown the name it calls");
    assert!(system.starts_with("You fix code.") && system.contains("MCP server `kleene`"));
    assert_eq!(pieces[0], "<user>\nFix the tax.\n</user>");
    assert_eq!(
        pieces[1],
        "<assistant>\nLooking.\n<tool_call id=\"c1\" name=\"read\">{\"path\":\"tax.py\"}</tool_call>\n</assistant>"
    );
    assert_eq!(pieces[2], "<tool_result id=\"c1\">\ndef tax(): ...\n</tool_result>");
    assert!(pieces[3].contains("must call a tool"));
    assert_eq!(mcp_tools(&tools)[0]["inputSchema"]["required"][0], "path");
    assert_eq!(mcp_tools(&tools)[0]["annotations"]["readOnlyHint"], true, "a read may be made beside others");
    let shell = json!([{"type": "function", "function": {"name": "shell", "parameters": {"type": "object"}}}]);
    assert_eq!(mcp_tools(&shell)[0]["annotations"]["readOnlyHint"], false);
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
    assert!(error.to_string().contains("another terminal"));
    assert!(!error.to_string().contains("/login"));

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
fn new_cli_processes_keep_the_request_and_whole_recent_exchanges() {
    let messages = [
        json!({"role":"system","content":"instructions"}),
        json!({"role":"user","content":"keep me"}),
        json!({"role":"assistant","content":"a".repeat(40_000)}),
        json!({"role":"tool","tool_call_id":"old","content":"old result"}),
        json!({"role":"assistant","tool_calls":[{"id":"recent","function":{"name":"read","arguments":"{}"}}]}),
        json!({"role":"tool","tool_call_id":"recent","content":"new result"}),
    ];
    let tools = tools();
    let req = Request { prompt_tokens: 8_000, require_tool: true, ..request(&messages, &tools) };
    for cli in [Cli::Claude, Cli::Cursor, Cli::Codex] {
        let (system, mut pieces, mut pictures) = transcript(&req, cli.live().prefix());
        pictures[4].push("recent.png".into());
        fit_history(cli, &req, &system, &mut pieces, &mut pictures).unwrap();
        assert!(system.contains("instructions"));
        assert_eq!(pieces.len(), 5);
        assert_eq!(pictures.len(), pieces.len());
        assert!(pieces[0].contains("omitted") && pieces[1].contains("keep me"));
        assert!(pieces[2].contains("recent") && pieces[3].contains("new result"));
        assert_eq!(pictures[3], [PathBuf::from("recent.png")]);
        assert!(pieces[4].contains("must call a tool"));
    }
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
fn an_agent_that_says_nothing_is_stopped_and_the_call_fails_as_a_dropped_connection() {
    // (Before, a program that hung held the turn until the person stopped it; a background agent's, for ever.)
    for with_tools in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let model = CliModel::new("claude")
            .unwrap()
            .with_program(recorded(tmp.path(), &[], "sleep 30"))
            .with_silence(Duration::from_millis(300));
        let messages = [json!({"role": "user", "content": "hi"})];
        let offered = if with_tools { tools() } else { json!([]) };
        let started = Instant::now();
        let reply = model.complete(&request(&messages, &offered), &Interrupt::default(), &mut |_| {});
        assert!(matches!(&reply, Err(ModelError::Stream(why)) if why.contains("said nothing")), "{reply:?}");
        assert!(started.elapsed() < Duration::from_secs(10), "took {:?}", started.elapsed());
    }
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

#[test]
fn an_answer_that_is_no_json_or_an_object_of_its_own_is_left_alone() {
    assert_eq!(codex_answer("not JSON at all", true), "not JSON at all");
    // (An object the step itself asked for, whose one member happens to be named as the wrapper's, stays whole.)
    assert_eq!(codex_answer(r#"{"answer": "text"}"#, false), r#"{"answer":"text"}"#);
    assert_eq!(codex_answer(r#"{"answer": 1, "other": 2}"#, true), r#"{"answer":1,"other":2}"#);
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
fn codex_and_cursor_s_agent_take_nothing_after_their_turn_and_claude_code_does() {
    let none: [String; 0] = [];
    assert!(Cli::Codex.live().further(&none, &[]).is_none());
    assert!(Cli::Cursor.live().further(&none, &[]).is_none());
    let said = Cli::Claude.live().further(&["<user>\nhi\n</user>".to_string()], &[Vec::new()]).unwrap();
    assert!(said.ends_with('\n') && said.contains("\"type\":\"user\""), "{said}");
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

#[test]
fn cursor_s_agent_is_given_who_is_signed_in_from_its_run_before_and_nothing_else_of_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (first, second, known) =
        (tmp.path().join("first"), tmp.path().join("second"), tmp.path().join("kept/who.json"));
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    super::seed_from(&second, &known);
    assert!(!second.join("cli-config.json").exists(), "nothing kept yet: its folder stays empty");
    let wrote = json!({"authInfo": {"userId": 7}, "model": {"modelId": "the one chosen last"}});
    std::fs::write(first.join("cli-config.json"), wrote.to_string()).unwrap();
    super::keep_in(&first, &known);
    super::seed_from(&second, &known);
    let given: Value = serde_json::from_slice(&std::fs::read(second.join("cli-config.json")).unwrap()).unwrap();
    assert_eq!(given, json!({"authInfo": {"userId": 7}}), "the model of one run is not the next one's");
    // (What is not its settings, or names no one, leaves what is kept as it was.)
    std::fs::write(first.join("cli-config.json"), "{ not json").unwrap();
    super::keep_in(&first, &known);
    std::fs::write(first.join("cli-config.json"), "{}").unwrap();
    super::keep_in(&first, &known);
    assert_eq!(std::fs::read_to_string(&known).unwrap(), json!({"authInfo": {"userId": 7}}).to_string());
}

fn kept(dir: &std::path::Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

#[test]
fn a_search_is_one_run_of_claude_code_with_its_web_search_alone_and_none_of_the_person_s_settings() {
    let tmp = tempfile::tempdir().unwrap();
    // (Recorded from Claude Code 2.1.352 `--output-format json`, its other members left out.)
    let lines = [
        r#"{"type":"result","subtype":"success","is_error":false,"num_turns":4,"result":"{\"results\":[{\"title\":\"Announcing Rust 1.92.0\",\"url\":\"https://blog.rust-lang.org/2025/12/11/Rust-1.92.0/\",\"content\":\"The official Rust blog post.\"}]}","structured_output":{"results":[{"title":"Announcing Rust 1.92.0","url":"https://blog.rust-lang.org/2025/12/11/Rust-1.92.0/","content":"The official Rust blog post."},{"title":"releases.rs","url":"https://releases.rs/docs/1.92.0/","content":"A detailed changelog."}]}}"#,
    ];
    let program = search::by("claude:opus").unwrap().with_program(recorded(tmp.path(), &lines, ""));
    let found = program.search("rust 1.92 release notes", &Interrupt::default()).unwrap();
    assert_eq!(found.as_array().unwrap().len(), 2);
    assert_eq!(found[0]["url"], "https://blog.rust-lang.org/2025/12/11/Rust-1.92.0/");
    assert_eq!(
        (found[1]["title"].as_str(), found[1]["content"].as_str()),
        (Some("releases.rs"), Some("A detailed changelog."))
    );
    let args = kept(tmp.path(), "args");
    assert!(args.contains("--tools\nWebSearch\n--allowedTools\nWebSearch\n"), "{args}");
    assert!(args.contains("--setting-sources\n\n--strict-mcp-config\n") && !args.contains("--mcp-config"), "{args}");
    assert!(args.contains("--model\nopus\n") && args.contains("--effort\nlow\n") && args.contains("--json-schema\n"));
    assert!(args.contains("--system-prompt\nYou are a web search."), "{args}");
    assert_eq!(kept(tmp.path(), "input"), "Search the web for: rust 1.92 release notes");

    // (The model kleene chooses by the request is no model of the program's: its own default searches.)
    for chosen in ["claude", "claude:auto", "claude:default"] {
        let tmp = tempfile::tempdir().unwrap();
        let program = search::by(chosen).unwrap().with_program(recorded(tmp.path(), &lines, ""));
        assert!(program.search("q", &Interrupt::default()).is_ok());
        assert!(!kept(tmp.path(), "args").contains("--model"), "{chosen}");
    }
    assert!(search::by("inkling-2-mini").is_none(), "an endpoint's model has no program to search with");
}

#[test]
fn a_search_by_codex_turns_its_web_search_on_and_a_failed_turn_says_why() {
    let tmp = tempfile::tempdir().unwrap();
    let lines = [
        r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"Searching."}}"#,
        r#"{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"{\"results\":[{\"title\":\"Tokio\",\"url\":\"https://tokio.rs\",\"content\":\"An async runtime.\"}]}"}}"#,
        r#"{"type":"turn.completed","usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":7}}"#,
    ];
    let program = search::by("codex:gpt-6.2-sol").unwrap().with_program(recorded(tmp.path(), &lines, ""));
    let found = program.search("tokio", &Interrupt::default()).unwrap();
    assert_eq!(found, json!([{"title": "Tokio", "url": "https://tokio.rs", "content": "An async runtime."}]));
    let args = kept(tmp.path(), "args");
    assert!(args.contains("-c\nweb_search=\"live\"\n") && !args.contains("web_search=\"disabled\""), "{args}");
    for off in CODEX_OFF.iter().filter(|off| !off.starts_with("web_search=")) {
        assert!(args.contains(&format!("-c\n{off}\n")), "{off}: {args}");
    }
    assert!(args.contains("--sandbox\nread-only\n") && args.contains("--ignore-user-config\n"), "{args}");
    assert!(args.contains("-m\ngpt-6.2-sol\n") && args.contains("--output-schema\n") && args.ends_with("\n-\n"));
    assert!(!args.contains("mcp_servers"), "{args}");
    assert_eq!(kept(tmp.path(), "input"), "Search the web for: tokio");

    let tmp = tempfile::tempdir().unwrap();
    // (Recorded from codex-cli 0.176.0, of an account over its limit.)
    let failed = [
        r#"{"type":"thread.started","thread_id":"01a28e9e-bb40-72a0-81fe-a1a62e9074de"}"#,
        r#"{"type":"turn.started"}"#,
        r#"{"type":"error","message":"You’ve hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase more credits or try again at Dec 21st, 2026 11:19 AM."}"#,
        r#"{"type":"turn.failed","error":{"message":"You’ve hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase more credits or try again at Dec 21st, 2026 11:19 AM."}}"#,
    ];
    let program = search::by("codex").unwrap().with_program(recorded(tmp.path(), &failed, ""));
    let why = program.search("tokio", &Interrupt::default()).unwrap_err();
    assert!(why.starts_with("You’ve hit your usage limit."), "{why}");
    assert!(!kept(tmp.path(), "args").contains("\n-m\n"));
}

#[test]
fn a_search_by_cursor_s_agent_leaves_it_its_web_search_alone_and_reads_the_results_from_its_words() {
    let tmp = tempfile::tempdir().unwrap();
    // (Recorded from cursor-agent 2026.12.15-99da7c2, its long members cut.)
    let lines = [
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"> Auto routed to Claude Haiku 5.5\n\n"}]}}"#,
        r#"{"type":"tool_call","subtype":"started","call_id":"toolu_018L","tool_call":{"webSearchToolCall":{"args":{"searchTerm":"rust 1.92 release notes","toolCallId":"toolu_018L"}}}}"#,
        r#"{"type":"interaction_query","subtype":"response","query_type":"webSearchRequestQuery","response":{"id":0,"webSearchRequestResponse":{"approved":{}}}}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"{\"results\": [{\"title\": \"Rust 1.92.0\", \"url\": \"https://github.com/rust-lang/rust/releases/tag/1.92.0\", \"content\": \"The GitHub release lists the changes {by area}.\"}]}"}]}}"#,
        r#"{"type":"result","subtype":"success","duration_ms":12909,"is_error":false,"result":"> Auto routed to Claude Haiku 5.5\n\n{\"results\": [{\"title\": \"Rust 1.92.0\", \"url\": \"https://github.com/rust-lang/rust/releases/tag/1.92.0\", \"content\": \"The GitHub release lists the changes {by area}.\"}]}"}"#,
    ];
    let program = search::by("cursor").unwrap().with_program(recorded(tmp.path(), &lines, ""));
    let found = program.search("rust 1.92 release notes", &Interrupt::default()).unwrap();
    assert_eq!(found[0]["url"], "https://github.com/rust-lang/rust/releases/tag/1.92.0");
    assert_eq!(found[0]["content"], "The GitHub release lists the changes {by area}.");
    let args = kept(tmp.path(), "args");
    assert!(args.contains("--force\n--allowed-tools\nweb_search_tool_call\n"), "{args}");
    assert!(!args.contains("mcp_tool_call") && !args.contains("--model"), "{args}");
    let input = kept(tmp.path(), "input");
    assert!(input.starts_with("<system>\nYou are a web search.") && input.contains("Answer with JSON alone"));
    assert!(input.ends_with("</system>\n\nSearch the web for: rust 1.92 release notes"), "{input}");

    // (In a fence of Markdown, with a model of its own named.)
    let tmp = tempfile::tempdir().unwrap();
    let fenced =
        [r#"{"type":"result","subtype":"success","is_error":false,"result":"```json\n{\"results\": []}\n```"}"#];
    let program = search::by("cursor:gpt-6.2-sol-low").unwrap().with_program(recorded(tmp.path(), &fenced, ""));
    assert_eq!(program.search("q", &Interrupt::default()), Ok(json!([])));
    assert!(kept(tmp.path(), "args").contains("--model\ngpt-6.2-sol-low\n"));

    let tmp = tempfile::tempdir().unwrap();
    let refused = [r#"{"type":"result","subtype":"error","is_error":true,"result":"You've hit your usage limit"}"#];
    let program = search::by("cursor").unwrap().with_program(recorded(tmp.path(), &refused, ""));
    assert_eq!(program.search("q", &Interrupt::default()), Err("You've hit your usage limit".into()));
}

#[test]
fn a_search_that_gives_no_results_or_no_answer_says_so_and_an_interrupt_ends_it() {
    let tmp = tempfile::tempdir().unwrap();
    let words = [r#"{"type":"result","subtype":"success","is_error":false,"result":"I could not search."}"#];
    let program = search::by("claude").unwrap().with_program(recorded(tmp.path(), &words, ""));
    let why = program.search("q", &Interrupt::default()).unwrap_err();
    assert!(why.contains("no list of results") && why.contains("I could not search."), "{why}");

    let tmp = tempfile::tempdir().unwrap();
    let program = search::by("claude").unwrap().with_program(recorded(tmp.path(), &[], "echo 'Not logged in' >&2"));
    let why = program.search("q", &Interrupt::default()).unwrap_err();
    assert!(why.contains("`claude`") && why.contains("Not logged in"), "{why}");

    let gone = search::by("codex").unwrap().with_program(tmp.path().join("no-such-program"));
    assert!(gone.search("q", &Interrupt::default()).unwrap_err().contains("cannot run"));

    let tmp = tempfile::tempdir().unwrap();
    let program = search::by("claude").unwrap().with_program(recorded(tmp.path(), &[], "sleep 30"));
    let interrupt = Interrupt::default();
    let raised = interrupt.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        raised.raise();
    });
    let started = Instant::now();
    assert_eq!(program.search("q", &interrupt), Err("stopped".into()));
    assert!(started.elapsed() < Duration::from_secs(5));
}
