//! The MCP client: one server process, its tools named `<server>__<tool>`.

use super::PROTOCOL;
use crate::Interrupt;
use crate::tools::{CallContext, Effect, Outcome, ToolProvider, ToolSpec, ToolView};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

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
    input: Sender<String>,
    output: Receiver<Result<Value, String>>,
    closed: bool,
    timeout: Duration,
    next_id: u64,
    tools: Vec<ToolSpec>,
}

impl McpClient {
    /// Starts the server, introduces itself and reads its tools.
    pub fn start(config: &McpServerConfig, root: &Path) -> Result<McpClient, String> {
        Self::start_with_timeout(config, root, crate::config::Limits::default().shell_timeout)
    }

    pub fn start_with_timeout(config: &McpServerConfig, root: &Path, timeout: Duration) -> Result<McpClient, String> {
        let mut child = Command::new(&config.command)
            .args(&config.args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("could not start MCP server {}: {e}", config.name))?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (input, writes) = mpsc::channel::<String>();
        let (replies, output) = mpsc::sync_channel(16);
        let errors = replies.clone();
        std::thread::spawn(move || {
            for line in writes {
                if let Err(e) = writeln!(stdin, "{line}").and_then(|()| stdin.flush()) {
                    let _ = errors.send(Err(e.to_string()));
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                // Bound a single response even when a server forgets a newline.
                let mut bytes = Vec::new();
                let count = std::io::Read::by_ref(&mut reader).take(8 * 1024 * 1024).read_until(b'\n', &mut bytes);
                let reply = match count {
                    Ok(0) => Err("MCP server closed".into()),
                    Ok(_) if bytes.last() != Some(&b'\n') => Err("MCP response exceeds 8 MiB or is incomplete".into()),
                    Ok(_) => serde_json::from_slice(&bytes).map_err(|e| format!("Invalid MCP response: {e}")),
                    Err(e) => Err(e.to_string()),
                };
                let failed = reply.is_err();
                if replies.send(reply).is_err() || failed {
                    break;
                }
            }
        });
        let mut client = McpClient {
            name: config.name.clone(),
            child,
            input,
            output,
            closed: false,
            timeout,
            next_id: 0,
            tools: Vec::new(),
        };
        let interrupt = Interrupt::default().with_timeout(timeout);
        client.request("initialize", &json!({"protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": {"name": "kleene", "version": env!("CARGO_PKG_VERSION")}}), &interrupt)?;
        client.notify("notifications/initialized")?;
        let mut cursor = None;
        let mut cursors = std::collections::BTreeSet::new();
        let mut catalog_bytes = 0;
        loop {
            let params = cursor.as_ref().map_or_else(|| json!({}), |c: &String| json!({"cursor": c}));
            let listed = client.request("tools/list", &params, &interrupt)?;
            let entries = listed["tools"].as_array().ok_or("MCP tools/list omitted tools")?;
            catalog_bytes += listed.to_string().len();
            if catalog_bytes > 8 * 1024 * 1024 {
                return Err("MCP tool catalog exceeds 8 MiB; narrow the server capabilities".into());
            }
            for tool in entries {
                let spec = spec_of(&client.name, tool);
                if tool["name"].as_str().is_none_or(str::is_empty) || client.tools.iter().any(|t| t.name == spec.name) {
                    return Err("MCP tools/list contains an empty or duplicate tool name".into());
                }
                client.tools.push(spec);
            }
            cursor = listed["nextCursor"].as_str().filter(|c| !c.is_empty()).map(String::from);
            match &cursor {
                None => return Ok(client),
                Some(c) if !cursors.insert(c.clone()) => return Err("MCP repeated a tools/list cursor".into()),
                _ => (),
            }
        }
    }

    fn notify(&mut self, method: &str) -> Result<(), String> {
        let line = json!({"jsonrpc": "2.0", "method": method}).to_string();
        self.input.send(line).map_err(|e| e.to_string())
    }

    fn request(&mut self, method: &str, params: &Value, interrupt: &Interrupt) -> Result<Value, String> {
        if self.closed {
            return Err(format!("MCP client {} is disconnected; restart it before reconciliation", self.name));
        }
        self.next_id += 1;
        let id = self.next_id;
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        if line.len() > 8 * 1024 * 1024 {
            return Err("MCP request exceeds 8 MiB".into());
        }
        self.input.send(line).map_err(|e| e.to_string())?;
        let started = Instant::now();
        loop {
            if interrupt.is_raised() || started.elapsed() >= self.timeout {
                self.closed = true;
                let _ = self.child.kill();
                return Err(format!(
                    "MCP {method} interrupted or timed out. Its effect is unknown; reconcile service state before any retry."
                ));
            }
            let reply = match self.output.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(reply)) => reply,
                Ok(Err(e)) => {
                    self.closed = true;
                    return Err(e);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(e) => {
                    self.closed = true;
                    return Err(e.to_string());
                }
            };
            if reply["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(error) = reply.get("error") {
                return Err(format!("MCP {method}: {}", error["message"].as_str().unwrap_or("error")));
            }
            return reply.get("result").cloned().ok_or_else(|| "MCP response has no result".into());
        }
    }
}

fn spec_of(server: &str, tool: &Value) -> ToolSpec {
    let name = tool["name"].as_str().unwrap_or_default();
    let read_only = tool["annotations"]["readOnlyHint"].as_bool().unwrap_or(false);
    ToolSpec {
        name: format!("{server}__{name}"),
        label: name.to_string(),
        description: format!(
            "[MCP {}; {}] {}",
            server,
            if read_only { "read-only" } else { "may mutate" },
            tool["description"].as_str().unwrap_or_default()
        ),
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

    fn call(&mut self, name: &str, args: &Value, context: &mut CallContext) -> Option<Outcome> {
        let tool = name.strip_prefix(&format!("{}__", self.name))?.to_string();
        if !self.tools.iter().any(|t| t.name == name) {
            return None;
        }
        Some(match self.request("tools/call", &json!({"name": tool, "arguments": args}), &context.interrupt) {
            Ok(result) => {
                let text: Vec<&str> =
                    result["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect();
                let mut text = text.join("\n");
                if let Some(structured) = result.get("structuredContent") {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&structured.to_string());
                }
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
    #[test]
    fn discovery_follows_cursors_and_preserves_structured_results() {
        let stub = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    if m["method"] == "tools/list":
        page = m.get("params", {}).get("cursor")
        r = {"tools": [{"name": "second" if page else "first", "annotations": {"readOnlyHint": True}}]}
        if not page: r["nextCursor"] = "page2"
    elif m["method"] == "tools/call": r = {"structuredContent": {"sha": "abc123"}}
    else: r = {}
    print(json.dumps({"id":m["id"],"result":r}), flush=True)
"#;
        let tmp = tempfile::tempdir().unwrap();
        let config =
            McpServerConfig { name: "git".into(), command: "python3".into(), args: vec!["-c".into(), stub.into()] };
        let mut client = McpClient::start(&config, tmp.path()).unwrap();
        assert_eq!(client.specs().len(), 2);
        let mut context = CallContext::new(Interrupt::default());
        let output = client.call("git__second", &json!({}), &mut context).unwrap();
        assert!(output.ok && output.for_model.contains("abc123"));
    }

    #[test]
    fn a_timed_out_mutation_is_not_replayed_on_the_same_connection() {
        let stub = STUB.replace(
            "elif m[\"method\"] == \"tools/call\": r =",
            "elif m[\"method\"] == \"tools/call\": __import__(\"time\").sleep(10); r =",
        );
        let tmp = tempfile::tempdir().unwrap();
        let config = McpServerConfig { name: "git".into(), command: "python3".into(), args: vec!["-c".into(), stub] };
        let mut client = McpClient::start(&config, tmp.path()).unwrap();
        let mut context = CallContext::new(Interrupt::default().with_timeout(Duration::from_millis(20)));
        let started = Instant::now();
        let output = client.call("git__ticket", &json!({"key":"1"}), &mut context).unwrap();
        assert!(!output.ok && output.for_model.contains("unknown"), "{}", output.for_model);
        assert!(started.elapsed() < Duration::from_secs(2));
        let output =
            client.call("git__ticket", &json!({"key":"1"}), &mut CallContext::new(Interrupt::default())).unwrap();
        assert!(!output.ok && output.for_model.contains("disconnected"));
    }
}
