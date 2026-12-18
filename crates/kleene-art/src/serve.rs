//! `kleene art mcp`: the artist's tools served over MCP (JSON-RPC, one message a line on stdin and stdout), for
//! kleene's agent to use as `art__<tool>`. A tool that only looks is said to be read-only, so the gate lets it
//! run where it would ask before a command.

use crate::tool::Art;
use crate::tools::{CallContext, Effect};
use kleene_core::Interrupt;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Blender builds and renders in minutes where a command answers in seconds.
const BLENDER: Duration = Duration::from_secs(600);

/// Where the programs the tools run are, from the settings files' `tools` (`blender`, `imagegen`, `modelgen`, `unity`, `godot`);
/// each is found on PATH when left out.
pub fn configure(settings_files: &[PathBuf]) {
    let mut tools = Value::Null;
    for file in settings_files {
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        let Ok(Value::Object(mut all)) = serde_json::from_str::<Value>(&text) else { continue };
        if let Some(Value::Object(later)) = all.remove("tools") {
            match &mut tools {
                Value::Object(earlier) => earlier.extend(later),
                _ => tools = Value::Object(later),
            }
        }
    }
    let tool = |name: &str| tools[name].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    crate::blender::configure(tool("blender").map(PathBuf::from));
    crate::generate::configure(tool("imagegen"));
    crate::generate::configure_models(tool("modelgen"));
    crate::unity::configure(tool("unity").map(PathBuf::from));
    crate::godot::configure(tool("godot").map(PathBuf::from));
}

/// Answers MCP requests from `input` on `output` until `input` ends, for the project at `root`.
pub fn serve(root: &Path, input: impl std::io::BufRead, mut output: impl Write) -> std::io::Result<()> {
    let mut art = Art::new(root.to_path_buf(), Vec::new(), BLENDER);
    for line in input.lines() {
        let Ok(request) = serde_json::from_str::<Value>(&line?) else { continue };
        let Some(id) = request.get("id").cloned() else { continue };
        let result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                                   "serverInfo": {"name": "kleene-art", "version": env!("CARGO_PKG_VERSION")}}),
            "tools/list" => json!({"tools": art.specs().iter().map(|t| json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": t.parameters,
                "annotations": {"readOnlyHint": t.effect == Effect::Observe},
            })).collect::<Vec<_>>()}),
            "tools/call" => {
                let tool = request["params"]["name"].as_str().unwrap_or_default();
                let args = request["params"]["arguments"].clone();
                let args = if args.is_null() { json!({}) } else { args };
                match art.call(tool, &args, &mut CallContext::new(Interrupt::default())) {
                    Some(done) => json!({"content": [{"type": "text", "text": done.for_model}], "isError": !done.ok}),
                    None => json!({"content": [{"type": "text", "text": format!("No artist's tool {tool}.")}],
                                   "isError": true}),
                }
            }
            _ => json!({}),
        };
        writeln!(output, "{}", json!({"jsonrpc": "2.0", "id": id, "result": result}))?;
        output.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tools_are_listed_and_called_over_mcp() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let input = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "guide", "arguments": {"work": "sculpt"}}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "nope", "arguments": {}}}),
        ]
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
        let mut out = Vec::new();
        serve(&root, input.as_bytes(), &mut out).unwrap();
        let answers: Vec<Value> =
            String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let tools = answers[0]["result"]["tools"].as_array().unwrap();
        let named = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap();
        assert_eq!(named("model_facts")["annotations"]["readOnlyHint"], true);
        assert_eq!(named("image_cutout")["annotations"]["readOnlyHint"], false);
        assert!(named("guide")["inputSchema"].is_object());
        assert_eq!(answers[1]["result"]["isError"], true);
        assert!(answers[1]["result"]["content"][0]["text"].as_str().unwrap().contains("model3d"));
        assert_eq!(answers[2]["result"]["isError"], true);
    }
}
