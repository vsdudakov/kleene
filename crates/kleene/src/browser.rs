//! `kleene browser`: the person's own Chrome as MCP tools (tabs, reading a page, clicking, typing,
//! screenshots), through kleene's extension (`extension/` in this repository).
//!
//! kleene starts this as an MCP server on its streams (`"mcp": {"browser": {"command": "kleene", "args":
//! ["browser"]}}`, written by `kleene browser install`). It listens on the first free port of
//! [`PORTS`] on 127.0.0.1; the extension's service worker connects to every one of them, so each kleene that
//! runs has the browser. A connection is taken only from the extension itself (its `Origin`, which a web page
//! cannot set): no page can drive the browser through it.
//!
//! A call is `{"id", "tool", "args"}` to the extension and `{"id", "result"}` or `{"id", "error"}` back;
//! a screenshot comes back as a PNG `data:` URL and is given to the model as the file it is saved to.

use base64::Engine as _;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tungstenite::{Message, WebSocket};

/// The ports the extension looks for kleene on.
pub const PORTS: std::ops::Range<u16> = 18760..18770;
/// The extension's id, fixed by the public key in its manifest.
pub const EXTENSION_ID: &str = "jabbdhnnjliklkdnbkiedhmdfpjhgpjd";
const PROTOCOL: &str = "2025-06-18";
/// How long a call waits for the browser.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// A tool: its name, what it does, its arguments, and whether it only reads.
struct Tool {
    name: &'static str,
    description: &'static str,
    properties: fn() -> Value,
    required: &'static [&'static str],
    reads: bool,
}

fn tab() -> Value {
    json!({"tab": {"type": "integer", "description": "The tab's id, from tabs or open."}})
}

fn with_tab(more: &Value) -> Value {
    let mut all = tab();
    all.as_object_mut().expect("an object").extend(more.as_object().expect("an object").clone());
    all
}

fn target() -> Value {
    json!({
        "ref": {"type": "integer", "description": "The element's ref from read or find."},
        "selector": {"type": "string", "description": "A CSS selector, when there is no ref."},
        "text": {"type": "string", "description": "The element's visible text, when there is neither."}
    })
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "tabs",
        description: "List kleene's tabs (its own tab group in Chrome): id, title, address, whether active.",
        properties: || json!({}),
        required: &[],
        reads: true,
    },
    Tool {
        name: "open",
        description: "Open a new tab in kleene's tab group, at an address (else a blank page). Returns its id.",
        properties: || json!({"url": {"type": "string"}}),
        required: &[],
        reads: false,
    },
    Tool {
        name: "navigate",
        description: "Go to an address in a tab, or `back` / `forward` / `reload`, and wait for the page to load.",
        properties: || with_tab(&json!({"url": {"type": "string"}})),
        required: &["tab", "url"],
        reads: false,
    },
    Tool {
        name: "read",
        description: "Read a tab's page: its title and address, its visible text, and every element one can act on, each with a ref for click and type. `interactive` lists only those elements.",
        properties: || with_tab(&json!({"interactive": {"type": "boolean"}})),
        required: &["tab"],
        reads: true,
    },
    Tool {
        name: "find",
        description: "Find elements of a page by their text, label, placeholder or role; returns them with refs.",
        properties: || with_tab(&json!({"query": {"type": "string"}})),
        required: &["tab", "query"],
        reads: true,
    },
    Tool {
        name: "click",
        description: "Click an element of a page (by ref, selector or visible text).",
        properties: || with_tab(&target()),
        required: &["tab"],
        reads: false,
    },
    Tool {
        name: "type",
        description: "Type text into a field (by ref, selector or label; else the focused one), replacing what is there; `submit` presses Enter after.",
        properties: || {
            let mut p = with_tab(&target());
            p["value"] = json!({"type": "string", "description": "The text to type."});
            p["submit"] = json!({"type": "boolean"});
            p
        },
        required: &["tab", "value"],
        reads: false,
    },
    Tool {
        name: "press",
        description: "Press a key in the focused element: Enter, Escape, Tab, ArrowDown, Backspace, …",
        properties: || with_tab(&json!({"key": {"type": "string"}})),
        required: &["tab", "key"],
        reads: false,
    },
    Tool {
        name: "scroll",
        description: "Scroll a page: `up` / `down` by a screen, `top` / `bottom`, or to an element (ref or selector).",
        properties: || {
            let mut p = with_tab(&target());
            p["to"] = json!({"type": "string"});
            p
        },
        required: &["tab"],
        reads: false,
    },
    Tool {
        name: "screenshot",
        description: "A picture of what a tab shows (the tab is brought to the front). Returns the PNG file it is saved to.",
        properties: tab,
        required: &["tab"],
        reads: true,
    },
    Tool {
        name: "wait",
        description: "Wait until a page shows a text, or for a number of milliseconds (at most 30000).",
        properties: || with_tab(&json!({"text": {"type": "string"}, "ms": {"type": "integer"}})),
        required: &["tab"],
        reads: true,
    },
    Tool {
        name: "javascript",
        description: "Run JavaScript in a page (its own world) and return the value of the last expression as JSON. A page's content security policy may forbid it.",
        properties: || with_tab(&json!({"code": {"type": "string"}})),
        required: &["tab", "code"],
        reads: false,
    },
    Tool {
        name: "close",
        description: "Close one of kleene's tabs.",
        properties: tab,
        required: &["tab"],
        reads: false,
    },
];

fn tools_list() -> Value {
    let tools: Vec<Value> = TOOLS
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": {"type": "object", "properties": (t.properties)(), "required": t.required},
                "annotations": {"readOnlyHint": t.reads},
            })
        })
        .collect();
    json!({ "tools": tools })
}

/// The extension's connection, the newest one: calls go to it, its answers come back through `answers`.
#[derive(Clone, Default)]
struct Link {
    socket: Arc<Mutex<Option<WebSocket<TcpStream>>>>,
}

/// Listens on the first free port of [`PORTS`]; `None` when every one is taken.
fn listen() -> Option<(TcpListener, u16)> {
    PORTS.clone().find_map(|port| TcpListener::bind(("127.0.0.1", port)).ok().map(|l| (l, port)))
}

/// Whether a connection's `Origin` is kleene's extension.
fn trusted(origin: Option<&str>, extension: &str) -> bool {
    origin.is_some_and(|o| o.trim_end_matches('/') == format!("chrome-extension://{extension}"))
}

/// Takes the extension's connections as they come, the newest in `link`, and reads what each sends:
/// answers go to `answers`, keep-alive pings are dropped.
fn accept(listener: &TcpListener, link: &Link, answers: &Sender<Value>, extension: &str) {
    for mut stream in listener.incoming().flatten() {
        // (The extension looks for a kleene with a plain request first, which it can fail quietly: a WebSocket
        // to a port nobody listens on is an error in the extension's list, every 30 s, for every port.)
        if !upgrade(&stream) {
            // (Its request is read before the answer: a socket closed with bytes unread is reset, not answered.)
            let mut request = [0_u8; 2048];
            let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
            let _ = std::io::Read::read(&mut stream, &mut request);
            let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = stream.shutdown(std::net::Shutdown::Both);
            continue;
        }
        let check = |request: &tungstenite::handshake::server::Request,
                     response: tungstenite::handshake::server::Response| {
            let origin = request.headers().get("origin").and_then(|v| v.to_str().ok());
            if trusted(origin, extension) {
                Ok(response)
            } else {
                let mut refused =
                    tungstenite::handshake::server::ErrorResponse::new(Some("not kleene's extension".into()));
                *refused.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                Err(refused)
            }
        };
        let Ok(socket) = tungstenite::accept_hdr(stream, check) else { continue };
        let _ = socket.get_ref().set_read_timeout(Some(Duration::from_millis(50)));
        if let Ok(mut held) = link.socket.lock() {
            *held = Some(socket);
        }
        let (link, answers) = (link.clone(), answers.clone());
        std::thread::spawn(move || read(&link, &answers));
    }
}

/// Whether a new connection asks for a WebSocket (else it is the extension looking whether kleene is here).
fn upgrade(stream: &TcpStream) -> bool {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut head = [0_u8; 2048];
    let mut seen = 0;
    // (The request's head may come in pieces: peek until its end, or what fits.)
    for _ in 0..20 {
        match stream.peek(&mut head) {
            Ok(n) if n > 0 => {
                seen = n;
                if head[..n].windows(4).any(|w| w == b"\r\n\r\n") || n == head.len() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => break,
        }
    }
    let _ = stream.set_read_timeout(None);
    String::from_utf8_lossy(&head[..seen]).to_ascii_lowercase().contains("upgrade: websocket")
}

/// Reads the current connection until it closes.
fn read(link: &Link, answers: &Sender<Value>) {
    loop {
        let message = {
            let Ok(mut held) = link.socket.lock() else { return };
            let Some(socket) = held.as_mut() else { return };
            match socket.read() {
                Ok(message) => Some(message),
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
                {
                    None
                }
                Err(_) => {
                    *held = None;
                    return;
                }
            }
        };
        match message {
            Some(Message::Text(text)) => {
                if let Ok(value) = serde_json::from_str::<Value>(&text)
                    && value.get("id").is_some()
                {
                    let _ = answers.send(value);
                }
            }
            Some(Message::Close(_)) => return,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

struct Bridge {
    link: Link,
    answers: Receiver<Value>,
    port: Option<u16>,
    next: u64,
    shots: std::path::PathBuf,
}

impl Bridge {
    /// Asks the extension to run `tool`; its text, or why there is none.
    fn call(&mut self, tool: &str, args: &Value) -> Result<String, String> {
        self.next += 1;
        let id = self.next;
        let request = json!({"id": id, "tool": tool, "args": args}).to_string();
        {
            let mut held = self.link.socket.lock().map_err(|_| "the connection broke")?;
            let Some(socket) = held.as_mut() else {
                return Err(match self.port {
                    Some(_) => format!(
                        "Chrome is not connected: kleene's extension is not loaded or not running (chrome://extensions, Load unpacked: {}). `kleene browser install` says how.",
                        extension_dir().display()
                    ),
                    None => format!(
                        "every port from {} to {} is taken: too many kleenes are running",
                        PORTS.start,
                        PORTS.end - 1
                    ),
                });
            };
            socket.send(Message::text(request)).map_err(|e| format!("could not reach Chrome: {e}"))?;
        }
        loop {
            match self.answers.recv_timeout(CALL_TIMEOUT) {
                Ok(answer) if answer["id"] == id => {
                    if let Some(error) = answer["error"].as_str() {
                        return Err(error.to_string());
                    }
                    return Ok(self.text_of(&answer["result"]));
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    return Err(format!("Chrome did not answer `{tool}` in {}s", CALL_TIMEOUT.as_secs()));
                }
                Err(RecvTimeoutError::Disconnected) => return Err("the connection to Chrome closed".into()),
            }
        }
    }

    /// A result as the model reads it: text as it is; a picture saved to a file, named.
    fn text_of(&self, result: &Value) -> String {
        if let Some(url) = result["image"].as_str() {
            let data = url.split_once(',').map_or(url, |(_, d)| d);
            return match base64::engine::general_purpose::STANDARD.decode(data) {
                Ok(bytes) => {
                    let _ = std::fs::create_dir_all(&self.shots);
                    let path = self.shots.join(format!("shot-{}-{}.png", std::process::id(), self.next));
                    match std::fs::write(&path, bytes) {
                        Ok(()) => format!("The screenshot is {} (read it to see it).", path.display()),
                        Err(e) => format!("The screenshot could not be saved: {e}"),
                    }
                }
                Err(e) => format!("The screenshot came back unreadable: {e}"),
            };
        }
        match result {
            Value::String(text) => text.clone(),
            other => serde_json::to_string_pretty(other).unwrap_or_default(),
        }
    }

    fn answer(&mut self, request: &Value) -> Option<Value> {
        let id = request.get("id")?.clone();
        let result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => json!({
                "protocolVersion": PROTOCOL,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "kleene-browser", "version": env!("CARGO_PKG_VERSION")},
            }),
            "tools/list" => tools_list(),
            "tools/call" => {
                let name = request["params"]["name"].as_str().unwrap_or_default();
                let args = request["params"].get("arguments").cloned().unwrap_or_else(|| json!({}));
                if TOOLS.iter().all(|t| t.name != name) {
                    json!({"content": [{"type": "text", "text": format!("No browser tool `{name}`.")}], "isError": true})
                } else {
                    match self.call(name, &args) {
                        Ok(text) => json!({"content": [{"type": "text", "text": text}]}),
                        Err(why) => json!({"content": [{"type": "text", "text": why}], "isError": true}),
                    }
                }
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
}

/// Serves the browser's tools on `input`/`output` until `input` ends.
pub fn serve(input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    let link = Link::default();
    let (send, answers) = mpsc::channel();
    let port = listen().map(|(listener, port)| {
        let (link, extension) = (link.clone(), EXTENSION_ID.to_string());
        std::thread::spawn(move || accept(&listener, &link, &send, &extension));
        port
    });
    let shots = std::env::temp_dir().join("kleene-browser");
    let mut bridge = Bridge { link, answers, port, next: 0, shots };
    for line in input.lines() {
        let Ok(request) = serde_json::from_str::<Value>(&line?) else { continue };
        let Some(reply) = bridge.answer(&request) else { continue };
        writeln!(output, "{reply}")?;
        output.flush()?;
    }
    Ok(())
}

/// Where the extension's files are: beside the installed kleene's sources, else the folder kleene wrote them to.
pub fn extension_dir() -> std::path::PathBuf {
    let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extension");
    built.canonicalize().unwrap_or(built)
}

/// `kleene browser install`: kleene's settings name the browser's server, and the person is told how to load
/// the extension. Says what it did.
pub fn install(settings: &std::path::Path) -> Result<Vec<String>, String> {
    let mut value: Value = match std::fs::read_to_string(settings) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", settings.display()))?,
        Err(_) => json!({}),
    };
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    if !value.is_object() {
        return Err(format!("{} is not a JSON object", settings.display()));
    }
    let servers = value.as_object_mut().expect("an object").entry("mcp").or_insert_with(|| json!({}));
    let servers = servers.as_object_mut().ok_or("`mcp` in the settings is not an object")?;
    servers.insert("browser".into(), json!({"command": program.display().to_string(), "args": ["browser"]}));
    if let Some(dir) = settings.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    std::fs::write(settings, text + "\n").map_err(|e| e.to_string())?;
    Ok(vec![
        format!("The browser's tools are in {} (`mcp.browser`).", settings.display()),
        "Load the extension once: open chrome://extensions, turn on Developer mode, Load unpacked:".into(),
        format!("  {}", extension_dir().display()),
        format!(
            "Its id is {EXTENSION_ID}. Restart kleene; its tools are browser__open, browser__read, browser__click, …"
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_kleenes_extension_may_connect() {
        assert!(trusted(Some("chrome-extension://abc"), "abc"));
        assert!(trusted(Some("chrome-extension://abc/"), "abc"));
        assert!(!trusted(Some("chrome-extension://other"), "abc"));
        assert!(!trusted(Some("https://evil.example"), "abc"));
        assert!(!trusted(None, "abc"));
    }

    #[test]
    fn every_tool_is_listed_with_its_schema_and_whether_it_only_reads() {
        let list = tools_list();
        let tools = list["tools"].as_array().unwrap();
        assert_eq!(tools.len(), TOOLS.len());
        let read = tools.iter().find(|t| t["name"] == "read").unwrap();
        assert_eq!(read["annotations"]["readOnlyHint"], true);
        assert_eq!(read["inputSchema"]["required"], json!(["tab"]));
        let click = tools.iter().find(|t| t["name"] == "click").unwrap();
        assert_eq!(click["annotations"]["readOnlyHint"], false);
        assert!(click["inputSchema"]["properties"]["ref"].is_object());
    }

    /// A stand-in for the extension: connects as it does, answers one call as it would.
    fn extension(port: u16, origin: &str) -> Result<WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>, String> {
        let mut request =
            tungstenite::client::IntoClientRequest::into_client_request(format!("ws://127.0.0.1:{port}/kleene"))
                .map_err(|e| e.to_string())?;
        request.headers_mut().insert("origin", origin.parse().unwrap());
        tungstenite::connect(request).map(|(socket, _)| socket).map_err(|e| e.to_string())
    }

    #[test]
    fn a_call_goes_to_the_extension_and_its_answer_comes_back_and_a_page_cannot_connect() {
        let (listener, port) = listen().expect("a free port");
        let link = Link::default();
        let (send, answers) = mpsc::channel();
        {
            let link = link.clone();
            std::thread::spawn(move || accept(&listener, &link, &send, "kleenetest"));
        }
        assert!(extension(port, "https://evil.example").is_err(), "a web page is refused");
        // (The extension's quiet look: a plain request is answered, and is no connection.)
        let mut probe = TcpStream::connect(("127.0.0.1", port)).unwrap();
        probe.write_all(b"GET /kleene HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        std::io::Read::read_to_string(&mut probe, &mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 204"), "{answer}");
        let mut chrome = extension(port, "chrome-extension://kleenetest").expect("the extension connects");
        let shots = tempfile::tempdir().unwrap();
        let mut bridge = Bridge { link, answers, port: Some(port), next: 0, shots: shots.path().into() };
        let browser = std::thread::spawn(move || {
            for _ in 0..2 {
                let Message::Text(text) = chrome.read().unwrap() else { panic!("a call") };
                let call: Value = serde_json::from_str(&text).unwrap();
                let result = match call["tool"].as_str().unwrap() {
                    "tabs" => json!("[1] Example — https://example.com (active)"),
                    _ => json!({"image": "data:image/png;base64,iVBORw0KGgo="}),
                };
                chrome.send(Message::text(json!({"id": call["id"], "result": result}).to_string())).unwrap();
            }
        });
        std::thread::sleep(Duration::from_millis(100));
        let listed =
            bridge.answer(&json!({"id": 1, "method": "tools/call", "params": {"name": "tabs", "arguments": {}}}));
        assert_eq!(listed.unwrap()["result"]["content"][0]["text"], "[1] Example — https://example.com (active)");
        let shot = bridge.answer(
            &json!({"id": 2, "method": "tools/call", "params": {"name": "screenshot", "arguments": {"tab": 1}}}),
        );
        let text = shot.unwrap()["result"]["content"][0]["text"].as_str().unwrap().to_string();
        assert!(text.contains(".png"), "{text}");
        browser.join().unwrap();
    }

    #[test]
    fn without_chrome_a_call_says_how_to_load_the_extension() {
        let (_, answers) = mpsc::channel();
        let mut bridge =
            Bridge { link: Link::default(), answers, port: Some(18760), next: 0, shots: std::env::temp_dir() };
        let reply = bridge.answer(&json!({"id": 1, "method": "tools/call", "params": {"name": "tabs"}})).unwrap();
        assert_eq!(reply["result"]["isError"], true);
        assert!(reply["result"]["content"][0]["text"].as_str().unwrap().contains("Load unpacked"));
    }

    #[test]
    fn install_names_the_server_and_keeps_the_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(&file, r#"{"model": "codex", "mcp": {"jira": {"command": "jira-mcp"}}}"#).unwrap();
        install(&file).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(value["model"], "codex");
        assert_eq!(value["mcp"]["jira"]["command"], "jira-mcp");
        assert_eq!(value["mcp"]["browser"]["args"], json!(["browser"]));
    }
}
