//! Searches by the agents' programs, their output as it was recorded, played by a script in their place.

use super::*;
use crate::model::cli::codex::CODEX_OFF;
use crate::model::cli::tests::{kept, recorded};
use serde_json::json;
use std::time::{Duration, Instant};

#[test]
fn a_search_is_one_run_of_claude_code_with_its_web_search_alone_and_none_of_the_person_s_settings() {
    let tmp = tempfile::tempdir().unwrap();
    // (Recorded from Claude Code 2.1.352 `--output-format json`, its other members left out.)
    let lines = [
        r#"{"type":"result","subtype":"success","is_error":false,"num_turns":4,"result":"{\"results\":[{\"title\":\"Announcing Rust 1.92.0\",\"url\":\"https://blog.rust-lang.org/2025/12/11/Rust-1.92.0/\",\"content\":\"The official Rust blog post.\"}]}","structured_output":{"results":[{"title":"Announcing Rust 1.92.0","url":"https://blog.rust-lang.org/2025/12/11/Rust-1.92.0/","content":"The official Rust blog post."},{"title":"releases.rs","url":"https://releases.rs/docs/1.92.0/","content":"A detailed changelog."}]}}"#,
    ];
    let program = by("claude:opus").unwrap().with_program(recorded(tmp.path(), &lines, ""));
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
        let program = by(chosen).unwrap().with_program(recorded(tmp.path(), &lines, ""));
        assert!(program.search("q", &Interrupt::default()).is_ok());
        assert!(!kept(tmp.path(), "args").contains("--model"), "{chosen}");
    }
    assert!(by("inkling-2-mini").is_none(), "an endpoint's model has no program to search with");
}

#[test]
fn a_search_by_codex_turns_its_web_search_on_and_a_failed_turn_says_why() {
    let tmp = tempfile::tempdir().unwrap();
    let lines = [
        r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"Searching."}}"#,
        r#"{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"{\"results\":[{\"title\":\"Tokio\",\"url\":\"https://tokio.rs\",\"content\":\"An async runtime.\"}]}"}}"#,
        r#"{"type":"turn.completed","usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":7}}"#,
    ];
    let program = by("codex:gpt-6.2-sol").unwrap().with_program(recorded(tmp.path(), &lines, ""));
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
    let program = by("codex").unwrap().with_program(recorded(tmp.path(), &failed, ""));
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
    let program = by("cursor").unwrap().with_program(recorded(tmp.path(), &lines, ""));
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
    let program = by("cursor:gpt-6.2-sol-low").unwrap().with_program(recorded(tmp.path(), &fenced, ""));
    assert_eq!(program.search("q", &Interrupt::default()), Ok(json!([])));
    assert!(kept(tmp.path(), "args").contains("--model\ngpt-6.2-sol-low\n"));

    let tmp = tempfile::tempdir().unwrap();
    let refused = [r#"{"type":"result","subtype":"error","is_error":true,"result":"You've hit your usage limit"}"#];
    let program = by("cursor").unwrap().with_program(recorded(tmp.path(), &refused, ""));
    assert_eq!(program.search("q", &Interrupt::default()), Err("You've hit your usage limit".into()));
}

#[test]
fn a_search_that_gives_no_results_or_no_answer_says_so_and_an_interrupt_ends_it() {
    let tmp = tempfile::tempdir().unwrap();
    let words = [r#"{"type":"result","subtype":"success","is_error":false,"result":"I could not search."}"#];
    let program = by("claude").unwrap().with_program(recorded(tmp.path(), &words, ""));
    let why = program.search("q", &Interrupt::default()).unwrap_err();
    assert!(why.contains("no list of results") && why.contains("I could not search."), "{why}");

    let tmp = tempfile::tempdir().unwrap();
    let program = by("claude").unwrap().with_program(recorded(tmp.path(), &[], "echo 'Not logged in' >&2"));
    let why = program.search("q", &Interrupt::default()).unwrap_err();
    assert!(why.contains("`claude`") && why.contains("Not logged in"), "{why}");

    let gone = by("codex").unwrap().with_program(tmp.path().join("no-such-program"));
    assert!(gone.search("q", &Interrupt::default()).unwrap_err().contains("cannot run"));

    let tmp = tempfile::tempdir().unwrap();
    let program = by("claude").unwrap().with_program(recorded(tmp.path(), &[], "sleep 30"));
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
