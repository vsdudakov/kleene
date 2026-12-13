//! Claude Code and Codex themselves as models (`claude -p`, `codex exec`):
//! these spend the login's own allowance, so they run only when asked for:
//!
//! ```sh
//! cargo test -p kleene-core --test agents_live -- --ignored
//! ```
//!
//! `KLEENE_LIVE_CLAUDE` and `KLEENE_LIVE_CODEX` name the models (`claude:haiku`
//! and `codex` when unset).

use kleene_flows::Interrupt;
use kleene_flows::model::cli::CliModel;
use kleene_flows::model::{Effort, Model, Reply, Request};
use serde_json::{Value, json};

fn model(variable: &str, usual: &str) -> CliModel {
    let name = std::env::var(variable).unwrap_or_else(|_| usual.into());
    let model = CliModel::new(&name).expect("an agent's name");
    eprintln!("{name}: {}", model.version().expect("the agent is installed"));
    model
}

fn tools() -> Value {
    json!([
        {"type": "function", "function": {"name": "read", "description": "Read a file of the project.",
            "parameters": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}}},
        {"type": "function", "function": {"name": "search", "description": "Find a pattern in the project's code; returns file:line matches.",
            "parameters": {"type": "object", "properties": {"pattern": {"type": "string"}}, "required": ["pattern"]}}},
    ])
}

fn ask(model: &CliModel, messages: &[Value], tools: &Value, schema: Option<(&str, &Value)>) -> Reply {
    let request = Request { messages, tools, effort: Effort::Low, max_tokens: 4096, require_tool: false, schema };
    let started = std::time::Instant::now();
    let reply = model.complete(&request, &Interrupt::default(), &mut |_| {}).expect("an answer");
    eprintln!(
        "  {:.1}s  {:?}  calls {:?}  usage {:?}",
        started.elapsed().as_secs_f32(),
        reply.content.chars().take(120).collect::<String>(),
        reply.tool_calls.iter().map(|c| format!("{}({})", c.name, c.arguments)).collect::<Vec<_>>(),
        reply.usage
    );
    reply
}

const SYSTEM: &str =
    "You are a coding model. The project is in Rust. Answer briefly. The word of the day is `marmalade`.";

fn works_as_a_model(model: &CliModel) {
    let none = json!([]);
    let tools = tools();
    let system = json!({"role": "system", "content": SYSTEM});

    // Words, with the system prompt its own.
    let reply = ask(
        model,
        &[system.clone(), json!({"role": "user", "content": "What is the word of the day? One word."})],
        &none,
        None,
    );
    assert!(reply.content.to_lowercase().contains("marmalade"), "{}", reply.content);
    assert!(reply.tool_calls.is_empty() && reply.finish.as_deref() == Some("stop"));

    // Calls of the step's tools, more than one at once, and none of its own.
    let task = json!({"role": "user", "content": "Read src/main.rs and src/lib.rs (two read calls at once), then tell me which defines `parse_config`."});
    let reply = ask(model, &[system.clone(), task.clone()], &tools, None);
    let mut read: Vec<String> = reply
        .tool_calls
        .iter()
        .filter(|c| c.name == "read")
        .filter_map(|c| c.args()["path"].as_str().map(String::from))
        .collect();
    read.sort();
    assert_eq!(read, ["src/lib.rs", "src/main.rs"], "{:?}", reply.tool_calls);
    assert_eq!(reply.finish.as_deref(), Some("tool_calls"));

    // The results come back in the transcript and are answered from.
    let calls: Vec<Value> = reply
        .tool_calls
        .iter()
        .enumerate()
        .map(|(i, c)| json!({"id": format!("call_{i}"), "type": "function", "function": {"name": c.name, "arguments": c.arguments}}))
        .collect();
    let mut messages =
        vec![system.clone(), task, json!({"role": "assistant", "content": reply.content, "tool_calls": calls})];
    for (i, call) in reply.tool_calls.iter().enumerate() {
        let text = if call.args()["path"] == "src/lib.rs" {
            "pub fn parse_config(text: &str) -> Config { todo!() }"
        } else {
            "fn main() { println!(\"quince\"); }"
        };
        messages.push(json!({"role": "tool", "tool_call_id": format!("call_{i}"), "content": text}));
    }
    let reply = ask(model, &messages, &tools, None);
    assert!(reply.tool_calls.is_empty(), "it has what it asked for: {:?}", reply.tool_calls);
    assert!(reply.content.contains("lib.rs"), "{}", reply.content);

    // Data, decoded to a schema.
    let schema = json!({"type": "object", "properties": {"files": {"type": "array", "items": {"type": "string"}}},
        "required": ["files"], "additionalProperties": false});
    messages.push(json!({"role": "assistant", "content": reply.content}));
    messages.push(json!({"role": "user", "content": "List the files you were shown."}));
    let reply = ask(model, &messages, &none, Some(("files", &schema)));
    let data: Value = serde_json::from_str(&reply.content).unwrap_or_else(|e| panic!("{e}: {}", reply.content));
    let mut files: Vec<&str> = data["files"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    files.sort_unstable();
    assert_eq!(files, ["src/lib.rs", "src/main.rs"]);
}

#[test]
#[ignore = "asks Claude Code itself"]
fn claude_code_answers_as_a_model() {
    works_as_a_model(&model("KLEENE_LIVE_CLAUDE", "claude:haiku"));
}

#[test]
#[ignore = "asks Codex itself"]
fn codex_answers_as_a_model() {
    works_as_a_model(&model("KLEENE_LIVE_CODEX", "codex"));
}
