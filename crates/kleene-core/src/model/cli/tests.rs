//! The agents' output as it was recorded from them (Claude Code 2.1.346,
//! codex-cli 0.176.0), played by a script in the agent's place. The agents
//! themselves answer in `tests/agents_live.rs`.

use super::*;
use crate::model::Effort;
use serde_json::json;

/// A program that prints `lines` (and keeps `args` and what it was given on
/// its input beside itself), then waits as an agent does with more to say.
pub(super) fn recorded(dir: &std::path::Path, lines: &[&str], then: &str) -> PathBuf {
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

pub(super) fn ask(model: &CliModel, request: &Request<'_>) -> (Result<Reply, ModelError>, Vec<Delta>) {
    let mut seen = Vec::new();
    let reply = model.complete(request, &Interrupt::default(), &mut |d| seen.push(d.clone()));
    (reply, seen)
}

pub(super) fn tools() -> Value {
    json!([{"type": "function", "function": {"name": "read", "description": "Read a file.",
        "parameters": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}}}])
}

pub(super) fn request<'a>(messages: &'a [Value], tools: &'a Value) -> Request<'a> {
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

pub(super) fn kept(dir: &std::path::Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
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
        let (system, mut pieces, mut pictures) = transcript(&req, cli.agent().prefix());
        pictures[4].push("recent.png".into());
        fit_history(cli.agent(), &req, &system, &mut pieces, &mut pictures).unwrap();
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
fn codex_and_cursor_s_agent_take_nothing_after_their_turn_and_claude_code_does() {
    let none: [String; 0] = [];
    assert!(Cli::Codex.agent().further(&none, &[]).is_none());
    assert!(Cli::Cursor.agent().further(&none, &[]).is_none());
    let said = Cli::Claude.agent().further(&["<user>\nhi\n</user>".to_string()], &[Vec::new()]).unwrap();
    assert!(said.ends_with('\n') && said.contains("\"type\":\"user\""), "{said}");
}
