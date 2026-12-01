//! The MCP client: one server process, its tools named `<server>__<tool>`.

use super::PROTOCOL;
use crate::tools::{CallContext, Effect, Outcome, ToolProvider, ToolSpec, ToolView};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServerConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

/// The servers named in settings files: `{"mcp": {"<name>": {"command": "…", "args": […]}}}`.
pub fn servers_in(files: &[PathBuf]) -> Vec<McpServerConfig> {
    let mut out: Vec<McpServerConfig> = Vec::new();
    for file in files {
        let Some(value) = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        let Some(servers) = value["mcp"].as_object() else { continue };
        for (name, s) in servers {
            let Some(command) = s["command"].as_str() else { continue };
            let args = s["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
            out.retain(|o| &o.name != name);
            out.push(McpServerConfig { name: name.clone(), command: command.into(), args });
        }
    }
    out
}

pub struct McpClient {
    name: String,
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next_id: u64,
    tools: Vec<ToolSpec>,
}

impl McpClient {
    /// Starts the server, introduces itself and reads its tools.
    pub fn start(config: &McpServerConfig, root: &Path) -> Result<McpClient, String> {
        let mut child = Command::new(&config.command)
            .args(&config.args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("could not start MCP server {}: {e}", config.name))?;
        let input = child.stdin.take().ok_or("no stdin")?;
        let output = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        let mut client = McpClient { name: config.name.clone(), child, input, output, next_id: 0, tools: Vec::new() };
        client.request("initialize", &json!({"protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": {"name": "kleene", "version": env!("CARGO_PKG_VERSION")}}))?;
        client.notify("notifications/initialized")?;
        let listed = client.request("tools/list", &json!({}))?;
        client.tools = listed["tools"].as_array().into_iter().flatten().map(|t| spec_of(&client.name, t)).collect();
        Ok(client)
    }

    fn notify(&mut self, method: &str) -> Result<(), String> {
        let line = json!({"jsonrpc": "2.0", "method": method}).to_string();
        writeln!(self.input, "{line}").map_err(|e| e.to_string())
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        writeln!(self.input, "{line}").map_err(|e| e.to_string())?;
        self.input.flush().map_err(|e| e.to_string())?;
        loop {
            let mut text = String::new();
            if self.output.read_line(&mut text).map_err(|e| e.to_string())? == 0 {
                return Err(format!("MCP server {} closed", self.name));
            }
            let Ok(reply) = serde_json::from_str::<Value>(&text) else { continue };
            if reply["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(error) = reply.get("error") {
                return Err(format!("MCP {method}: {}", error["message"].as_str().unwrap_or("error")));
            }
            return Ok(reply["result"].clone());
        }
    }
}

fn spec_of(server: &str, tool: &Value) -> ToolSpec {
    let name = tool["name"].as_str().unwrap_or_default();
    let read_only = tool["annotations"]["readOnlyHint"].as_bool().unwrap_or(false);
    ToolSpec {
        name: format!("{server}__{name}"),
        label: name.to_string(),
        description: tool["description"].as_str().unwrap_or_default().to_string(),
        parameters: tool.get("inputSchema").cloned().unwrap_or_else(|| json!({"type": "object"})),
        effect: if read_only { Effect::Observe } else { Effect::Execute },
        subject: None,
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl ToolProvider for McpClient {
    fn specs(&self) -> Vec<ToolSpec> {
        self.tools.clone()
    }

    fn call(&mut self, name: &str, args: &Value, _: &mut CallContext) -> Option<Outcome> {
        let tool = name.strip_prefix(&format!("{}__", self.name))?.to_string();
        if !self.tools.iter().any(|t| t.name == name) {
            return None;
        }
        Some(match self.request("tools/call", &json!({"name": tool, "arguments": args})) {
            Ok(result) => {
                let text: Vec<&str> =
                    result["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect();
                let text = text.join("\n");
                let lines = text.lines().map(String::from).collect();
                if result["isError"].as_bool().unwrap_or(false) {
                    Outcome::failed(text)
                } else {
                    Outcome::done(text, ToolView::Lines(lines))
                }
            }
            Err(e) => Outcome::failed(e),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STUB: &str = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    if m["method"] == "initialize": r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "stub"}}
    elif m["method"] == "tools/list": r = {"tools": [{"name": "ticket", "description": "Read a ticket", "inputSchema": {"type": "object", "properties": {"key": {"type": "string"}}}, "annotations": {"readOnlyHint": True}}]}
    elif m["method"] == "tools/call": r = {"content": [{"type": "text", "text": "Ticket " + m["params"]["arguments"]["key"] + ": fix the parser"}]}
    else: r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

    #[test]
    fn a_stub_server_s_tools_are_listed_and_called() {
        let tmp = tempfile::tempdir().unwrap();
        let config =
            McpServerConfig { name: "tracker".into(), command: "python3".into(), args: vec!["-c".into(), STUB.into()] };
        let mut client = McpClient::start(&config, tmp.path()).unwrap();
        let specs = client.specs();
        assert_eq!(specs[0].name, "tracker__ticket");
        assert_eq!(specs[0].effect, Effect::Observe);
        let mut cx = CallContext::new(crate::interrupt::Interrupt::default());
        let out = client.call("tracker__ticket", &json!({"key": "PROJ-1"}), &mut cx).unwrap();
        assert_eq!(out.for_model, "Ticket PROJ-1: fix the parser");
        assert!(client.call("other__x", &json!({}), &mut cx).is_none());
    }

    #[test]
    fn servers_come_from_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("s.json");
        std::fs::write(&f, r#"{"mcp": {"underdy": {"command": "underdy-server", "args": ["mcp"]}}}"#).unwrap();
        assert_eq!(
            servers_in(&[f]),
            vec![McpServerConfig {
                name: "underdy".into(),
                command: "underdy-server".into(),
                args: vec!["mcp".into()]
            }]
        );
    }
}
