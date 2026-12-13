//! `kleene mcp`: kleene's code index and memory as MCP tools on stdio.

use super::PROTOCOL;
use crate::tools::{CallContext, Effect, ToolProvider};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// The tools served: lookups and memory, never edits or commands.
const SERVED: &[&str] = &[
    "symbol",
    "usages",
    "implementations",
    "outline",
    "search",
    "memory_get",
    "memory_set",
    "memory_add",
    "memory_replace",
];

/// Answers requests from `input` on `output` until `input` ends.
pub fn serve(provider: &mut dyn ToolProvider, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    let mut context = CallContext::new(crate::interrupt::Interrupt::default());
    for line in input.lines() {
        let Ok(request) = serde_json::from_str::<Value>(&line?) else { continue };
        let Some(reply) = answer(provider, &request, &mut context) else { continue };
        writeln!(output, "{reply}")?;
        output.flush()?;
    }
    Ok(())
}

fn answer(provider: &mut dyn ToolProvider, request: &Value, context: &mut CallContext) -> Option<Value> {
    let id = request.get("id")?.clone();
    let result = match request["method"].as_str().unwrap_or_default() {
        "initialize" => {
            json!({"protocolVersion": PROTOCOL, "capabilities": {"tools": {}}, "serverInfo": {"name": "kleene", "version": env!("CARGO_PKG_VERSION")}})
        }
        "tools/list" => {
            let tools: Vec<Value> = provider
                .specs()
                .into_iter()
                .filter(|s| SERVED.contains(&s.name.as_str()))
                .map(|s| json!({"name": s.name, "description": s.description, "inputSchema": s.parameters, "annotations": {"readOnlyHint": s.effect == Effect::Observe && !s.name.starts_with("memory_set") && !s.name.starts_with("memory_add") && !s.name.starts_with("memory_replace")}}))
                .collect();
            json!({"tools": tools})
        }
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or_default();
            if !SERVED.contains(&name) {
                return Some(
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": format!("no tool {name}")}}),
                );
            }
            let args = request["params"]["arguments"].clone();
            let outcome = provider.call(name, &args, context)?;
            json!({"content": [{"type": "text", "text": outcome.for_model}], "isError": !outcome.ok})
        }
        "ping" => json!({}),
        other => {
            return Some(
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("no method {other}")}}),
            );
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// Serves the project of `config` on stdin and stdout.
pub fn serve_project(config: &crate::config::Config) -> std::io::Result<()> {
    let index: std::sync::Arc<dyn crate::code_index::CodeIndex> =
        std::sync::Arc::new(crate::code_index::AstIndex::prepare(&config.root));
    let memory = std::sync::Arc::new(std::sync::Mutex::new(crate::memory::MemoryStore::open(&config.memory)));
    let mut builtin = crate::tools::builtin::Builtin::new(
        config.root.clone(),
        config.protect.clone(),
        config.limits,
        config.budget,
        index,
        memory,
    );
    serve(&mut builtin, std::io::stdin().lock(), std::io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{Outcome, ToolSpec, ToolView};

    struct Lookups;

    impl ToolProvider for Lookups {
        fn specs(&self) -> Vec<ToolSpec> {
            ["symbol", "shell"]
                .iter()
                .map(|n| ToolSpec {
                    name: (*n).into(),
                    label: (*n).into(),
                    description: String::new(),
                    parameters: json!({}),
                    effect: Effect::Observe,
                    subject: None,
                })
                .collect()
        }
        fn call(&mut self, name: &str, args: &Value, _: &mut CallContext) -> Option<Outcome> {
            Some(Outcome::done(format!("{name} {}", args["name"]), ToolView::Summary(String::new())))
        }
    }

    #[test]
    fn serves_lookups_and_refuses_the_rest() {
        let input = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "symbol", "arguments": {"name": "Session"}}}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "shell", "arguments": {}}}),
        ]
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
        let mut out = Vec::new();
        serve(&mut Lookups, input.as_bytes(), &mut out).unwrap();
        let replies: Vec<Value> =
            String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(replies.len(), 4, "the notification gets no reply");
        assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 1);
        assert_eq!(replies[2]["result"]["content"][0]["text"], "symbol \"Session\"");
        assert!(replies[3]["error"]["message"].as_str().unwrap().contains("no tool shell"));
    }
}
