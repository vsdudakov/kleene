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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpServerConfig {
    pub name: String,
    /// The program of a server kleene starts and talks to over its streams.
    pub command: String,
    pub args: Vec<String>,
    /// Variables the program is started with, beside kleene's own.
    pub env: Vec<(String, String)>,
    /// The address of a server that is running already (MCP over HTTP), in place of a program.
    pub url: Option<String>,
    /// Headers sent with every request to `url`.
    pub headers: Vec<(String, String)>,
    /// Not started with the session: its tools are found with `tool_search` and the
    /// server is started then (`"defer": true`), as Claude Code loads a deferred tool.
    pub defer: bool,
}

/// A value of the settings with `$NAME` or `${NAME}` taken from kleene's own
/// environment, so that a token is named in the file and never written in it.
fn from_environment(value: &str) -> String {
    static NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}|\$([A-Za-z_][A-Za-z0-9_]*)").expect("a name")
    });
    NAME.replace_all(value, |found: &regex::Captures<'_>| {
        let name = found.get(1).or_else(|| found.get(2)).map_or("", |m| m.as_str());
        std::env::var(name).unwrap_or_default()
    })
    .into_owned()
}

fn pairs(value: &Value) -> Vec<(String, String)> {
    let pairs = value.as_object().into_iter().flatten();
    pairs.filter_map(|(name, v)| Some((name.clone(), from_environment(v.as_str()?)))).collect()
}

/// The servers named in settings files, a program to start or an address to reach:
/// `{"mcp": {"<name>": {"command": "…", "args": […], "env": {…}}, "<name>": {"url": "https://…", "headers": {…}}}}`.
/// A server with `"off": true` is not connected (a project turning off one of the person's).
/// A server with `"defer": true` is started only when the model looks for its tools.
pub fn servers_in(files: &[PathBuf]) -> Vec<McpServerConfig> {
    let mut out: Vec<McpServerConfig> = Vec::new();
    for file in files {
        let Some(value) = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        let Some(servers) = value["mcp"].as_object() else { continue };
        for (name, s) in servers {
            out.retain(|o| &o.name != name);
            let url = s["url"].as_str().map(from_environment).filter(|u| !u.is_empty());
            let command = s["command"].as_str().unwrap_or_default();
            if s["off"] == true || (command.is_empty() && url.is_none()) {
                continue;
            }
            let args =
                s["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(from_environment).collect();
            out.push(McpServerConfig {
                name: name.clone(),
                command: command.into(),
                args,
                env: pairs(&s["env"]),
                url,
                headers: pairs(&s["headers"]),
                defer: s["defer"] == true,
            });
        }
    }
    out
}

pub struct McpClient {
    name: String,
    child: Option<Child>,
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
        let (input, writes) = mpsc::channel::<String>();
        let (replies, output) = mpsc::sync_channel(16);
        let child = match &config.url {
            Some(url) => {
                over_http(url.clone(), config.headers.clone(), timeout, writes, replies);
                None
            }
            None => Some(over_streams(config, root, writes, replies)?),
        };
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
                if let Some(child) = &mut self.child {
                    let _ = child.kill();
                }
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
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

type Replies = mpsc::SyncSender<Result<Value, String>>;

/// A server kleene starts: a message a line on its streams.
fn over_streams(
    config: &McpServerConfig,
    root: &Path,
    writes: Receiver<String>,
    replies: Replies,
) -> Result<Child, String> {
    let mut child = Command::new(&config.command)
        .args(&config.args)
        .envs(config.env.iter().map(|(name, value)| (name, value)))
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start MCP server {}: {e}", config.name))?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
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
    Ok(child)
}

/// The answers in an HTTP reply's body: one JSON message, or a stream of
/// events whose `data:` lines are messages.
fn messages_of(body: &str, as_events: bool) -> Vec<Result<Value, String>> {
    let parse = |text: &str| serde_json::from_str(text).map_err(|e| format!("Invalid MCP response: {e}"));
    if !as_events {
        return if body.trim().is_empty() { Vec::new() } else { vec![parse(body)] };
    }
    let data = body.lines().filter_map(|line| line.strip_prefix("data:")).map(str::trim);
    data.filter(|d| !d.is_empty()).map(parse).collect()
}

/// A server that is running already: each message is a POST to its address
/// (MCP's streamable HTTP), the session it names kept for the next.
fn over_http(
    url: String,
    headers: Vec<(String, String)>,
    timeout: Duration,
    writes: Receiver<String>,
    replies: Replies,
) {
    std::thread::spawn(move || {
        let agent = ureq::AgentBuilder::new().timeout(timeout.max(Duration::from_secs(30))).build();
        let mut session: Option<String> = None;
        for line in writes {
            let mut request = agent
                .post(&url)
                .set("Content-Type", "application/json")
                .set("Accept", "application/json, text/event-stream")
                .set("MCP-Protocol-Version", PROTOCOL);
            for (name, value) in &headers {
                request = request.set(name, value);
            }
            if let Some(id) = &session {
                request = request.set("Mcp-Session-Id", id);
            }
            // (Only a message with an id is answered: a notification is taken with 202.)
            let asks = serde_json::from_str::<Value>(&line).is_ok_and(|m| m.get("id").is_some());
            let found = match request.send_string(&line) {
                Ok(answer) => {
                    if let Some(id) = answer.header("Mcp-Session-Id") {
                        session = Some(id.to_string());
                    }
                    let as_events = answer.content_type() == "text/event-stream";
                    let mut body = String::new();
                    match std::io::Read::take(answer.into_reader(), 8 * 1024 * 1024).read_to_string(&mut body) {
                        Ok(_) => messages_of(&body, as_events),
                        Err(e) => vec![Err(e.to_string())],
                    }
                }
                Err(ureq::Error::Status(status, answer)) => {
                    let said: String = answer.into_string().unwrap_or_default().chars().take(300).collect();
                    vec![Err(format!("MCP server answered {status}: {said}"))]
                }
                Err(e) => vec![Err(format!("MCP server unreachable: {e}"))],
            };
            if asks && found.is_empty() {
                let _ = replies.send(Err("MCP server sent no answer".into()));
            }
            for reply in found {
                if replies.send(reply).is_err() {
                    return;
                }
            }
        }
    });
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
        let config = McpServerConfig {
            name: "tracker".into(),
            command: "python3".into(),
            args: vec!["-c".into(), STUB.into()],
            ..McpServerConfig::default()
        };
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
    fn a_deferred_server_starts_on_a_search_and_its_tools_join_the_registry() {
        use crate::tools::{Admission, Gate, ToolRegistry};
        struct Open;
        impl Gate for Open {
            fn admit(&mut self, _: &ToolSpec, _: &str, _: &Value) -> Admission {
                Admission::Allow
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let config = McpServerConfig {
            name: "tracker".into(),
            command: "python3".into(),
            args: vec!["-c".into(), STUB.into()],
            defer: true,
            ..McpServerConfig::default()
        };
        let server = crate::mcp::DeferredServer { config, root: tmp.path().into(), timeout: Duration::from_secs(30) };
        let deferred = crate::mcp::Deferred::new(vec![Box::new(server)]).unwrap();
        let mut registry = ToolRegistry::new(vec![Box::new(deferred)]);
        assert_eq!(registry.names(), ["tool_search"], "nothing started, only the search");
        assert!(registry.find("tool_search").unwrap().description.contains("tracker"), "it names the server");
        let offered = vec!["tool_search".to_string(), "*__*".to_string()];
        let mut cx = CallContext::new(crate::interrupt::Interrupt::default());
        let call = |name: &str, args: Value| crate::model::ToolCall {
            id: "1".into(),
            name: name.into(),
            arguments: args.to_string(),
        };
        let found = registry.call(&call("tool_search", json!({"query": "ticket"})), &offered, &mut Open, &mut cx);
        assert!(found.ok && found.for_model.contains("tracker__ticket"), "{}", found.for_model);
        assert_eq!(registry.names(), ["tool_search", "tracker__ticket"]);
        assert_eq!(registry.schemas(&offered).as_array().unwrap().len(), 2, "offered from the next call on");
        let out = registry.call(&call("tracker__ticket", json!({"key": "PROJ-1"})), &offered, &mut Open, &mut cx);
        assert_eq!(out.for_model, "Ticket PROJ-1: fix the parser");
    }

    #[test]
    fn servers_come_from_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let (mine, project) = (tmp.path().join("mine.json"), tmp.path().join("project.json"));
        std::fs::write(
            &mine,
            r#"{"mcp": {
                "underdy": {"command": "underdy-server", "args": ["mcp"], "env": {"UNDERDY_MCP_URL": "http://127.0.0.1:3000", "HOME_IS": "$HOME"}},
                "tracker": {"url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer ${KLEENE_NO_SUCH_TOKEN}"}},
                "sentry": {"command": "sentry-mcp"},
                "nothing": {}
            }}"#,
        )
        .unwrap();
        // The project turns one of the person's off.
        std::fs::write(&project, r#"{"mcp": {"sentry": {"off": true}}}"#).unwrap();
        let home = std::env::var("HOME").unwrap_or_default();
        assert_eq!(
            servers_in(&[mine, project]),
            vec![
                McpServerConfig {
                    name: "tracker".into(),
                    url: Some("https://mcp.example.com/mcp".into()),
                    headers: vec![("Authorization".into(), "Bearer ".into())],
                    ..McpServerConfig::default()
                },
                McpServerConfig {
                    name: "underdy".into(),
                    command: "underdy-server".into(),
                    args: vec!["mcp".into()],
                    env: vec![("HOME_IS".into(), home), ("UNDERDY_MCP_URL".into(), "http://127.0.0.1:3000".into())],
                    ..McpServerConfig::default()
                },
            ]
        );
    }

    #[test]
    fn a_server_that_is_running_already_is_reached_at_its_address() {
        let tools = vec![json!({"name": "ticket", "description": "A ticket.", "inputSchema": {"type": "object"}})];
        let served = crate::model::cli::stub::serve(tools).unwrap();
        let config = McpServerConfig {
            name: "tracker".into(),
            url: Some(crate::model::cli::stub::url(served.port())),
            ..McpServerConfig::default()
        };
        let mut client = McpClient::start_with_timeout(&config, Path::new("."), Duration::from_secs(10)).unwrap();
        assert_eq!(client.specs().iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["tracker__ticket"]);
        let mut cx = CallContext::new(Interrupt::default());
        let out = client.call("tracker__ticket", &json!({"key": "PROJ-1"}), &mut cx).unwrap();
        assert!(out.for_model.contains("Taken by the harness"), "{}", out.for_model);
        let gone = McpServerConfig {
            name: "gone".into(),
            url: Some("http://127.0.0.1:9/mcp".into()),
            ..McpServerConfig::default()
        };
        let failed = McpClient::start_with_timeout(&gone, Path::new("."), Duration::from_secs(5)).err().unwrap();
        assert!(failed.contains("unreachable"), "{failed}");
        assert_eq!(messages_of("event: message\ndata: {\"id\":1}\n\ndata:\n", true), vec![Ok(json!({"id": 1}))]);
        assert!(messages_of("", false).is_empty());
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
        let config = McpServerConfig {
            name: "git".into(),
            command: "python3".into(),
            args: vec!["-c".into(), stub.into()],
            ..McpServerConfig::default()
        };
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
        let config = McpServerConfig {
            name: "git".into(),
            command: "python3".into(),
            args: vec!["-c".into(), stub],
            ..McpServerConfig::default()
        };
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
