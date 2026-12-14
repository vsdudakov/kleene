//! The person's own Chrome as kleene's tools (tabs, reading a page, clicking, typing, screenshots),
//! through kleene's extension (`extension/` in this repository).
//!
//! An MCP server of its own (`kleene browser mcp`, ADR 0013), which kleene starts for a chat: it listens on the
//! first free port of [`PORTS`] on 127.0.0.1, and the extension's service worker connects to every one of them,
//! so each kleene that runs has the browser. A connection is taken only from
//! the extension itself (its `Origin`, which a web page cannot set): no page can drive the browser through it.
//!
//! A call is `{"id", "tool", "args"}` to the extension and `{"id", "result"}` or `{"id", "error"}` back;
//! a screenshot comes back as a PNG `data:` URL and is given to the model as the file it is saved to.

use base64::Engine as _;
use serde_json::{Value, json};
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tungstenite::{Message, WebSocket};

/// The ports the extension looks for kleene on.
pub const PORTS: std::ops::Range<u16> = 18760..18770;
/// The extension's id, fixed by the public key in its manifest.
pub const EXTENSION_ID: &str = "jabbdhnnjliklkdnbkiedhmdfpjhgpjd";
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

/// How to reach the extension's folder in the window that chooses it: it is under a folder whose name starts with
/// a dot, which that window hides.
const HIDDEN: &str = if cfg!(target_os = "macos") {
    "(The folder is hidden: in that window press ⌘⇧G and paste the path, or ⌘⇧. to show hidden folders.)"
} else if cfg!(windows) {
    "(Paste the path into the window's address bar.)"
} else {
    "(The folder is hidden: in that window press Ctrl+L and paste the path, or Ctrl+H to show hidden folders.)"
};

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
                        "Chrome is not connected: kleene's extension is not loaded or not running. In Chrome: chrome://extensions → Developer mode → Load unpacked → {} (`kleene browser install` writes it there).",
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
}

/// The browser's tools; kleene listens for the extension from the moment it is made.
pub struct Browser {
    bridge: Bridge,
}

impl Browser {
    /// Listens on the first free port of [`PORTS`] for the extension.
    pub fn start() -> Browser {
        let link = Link::default();
        let (send, answers) = mpsc::channel();
        let port = listen().map(|(listener, port)| {
            let (link, extension) = (link.clone(), EXTENSION_ID.to_string());
            std::thread::spawn(move || accept(&listener, &link, &send, &extension));
            port
        });
        let shots = std::env::temp_dir().join("kleene-browser");
        Browser { bridge: Bridge { link, answers, port, next: 0, shots } }
    }
}

/// Answers MCP requests from `input` on `output` until `input` ends: the browser's tools, each call sent to Chrome.
pub fn serve(input: impl std::io::BufRead, mut output: impl Write) -> std::io::Result<()> {
    let mut browser = Browser::start();
    for line in input.lines() {
        let Ok(request) = serde_json::from_str::<Value>(&line?) else { continue };
        let Some(id) = request.get("id").cloned() else { continue };
        let result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                                   "serverInfo": {"name": "kleene-browser", "version": env!("CARGO_PKG_VERSION")}}),
            "tools/list" => json!({"tools": TOOLS.iter().map(|t| json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": {"type": "object", "properties": (t.properties)(), "required": t.required},
                "annotations": {"readOnlyHint": t.reads},
            })).collect::<Vec<_>>()}),
            "tools/call" => {
                let tool = request["params"]["name"].as_str().unwrap_or_default();
                let args = request["params"]["arguments"].clone();
                match TOOLS.iter().find(|t| t.name == tool).map(|_| browser.bridge.call(tool, &args)) {
                    Some(Ok(text)) => json!({"content": [{"type": "text", "text": text}]}),
                    Some(Err(why)) => json!({"content": [{"type": "text", "text": why}], "isError": true}),
                    None => {
                        json!({"content": [{"type": "text", "text": format!("No browser tool {tool}.")}], "isError": true})
                    }
                }
            }
            _ => json!({}),
        };
        writeln!(output, "{}", json!({"jsonrpc": "2.0", "id": id, "result": result}))?;
        output.flush()?;
    }
    Ok(())
}

/// The extension, carried in this program: what an installed kleene has of it, on every system, with no
/// repository beside it. Its version is this kleene's.
const EXTENSION: &[(&str, &str)] = &[
    ("manifest.json", include_str!("../../../extension/manifest.json")),
    ("background.js", include_str!("../../../extension/background.js")),
    ("page.js", include_str!("../../../extension/page.js")),
    ("popup.html", include_str!("../../../extension/popup.html")),
    ("popup.js", include_str!("../../../extension/popup.js")),
    ("README.md", include_str!("../../../extension/README.md")),
];

/// The manifest with this kleene's version, as the release's zip has it: Chrome shows which kleene it came with.
fn versioned(manifest: &str) -> Result<String, String> {
    let mut value: Value = serde_json::from_str(manifest).map_err(|e| format!("the extension's manifest: {e}"))?;
    value["version"] = json!(env!("CARGO_PKG_VERSION"));
    Ok(serde_json::to_string_pretty(&value).map_err(|e| e.to_string())? + "\n")
}

/// Where the extension is written out for Chrome to load: `~/.config/kleene/extension`.
pub fn extension_dir() -> std::path::PathBuf {
    crate::settings::config_dir().join("extension")
}

/// Writes the extension out to `dir`, each file only where it differs: after kleene is updated, the extension
/// Chrome loaded from there is this version's at its next reload. Whether a file changed.
pub fn write_extension(dir: &std::path::Path) -> Result<bool, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(failed)?;
    let mut changed = false;
    for (name, text) in EXTENSION {
        let file = dir.join(name);
        let text = if *name == "manifest.json" { versioned(text)? } else { (*text).to_string() };
        if std::fs::read_to_string(&file).is_ok_and(|old| old == text) {
            continue;
        }
        std::fs::write(&file, text).map_err(failed)?;
        changed = true;
    }
    Ok(changed)
}

/// `kleene browser install`: writes the extension out to `dir` and says how to load it in Chrome; an
/// `mcp.browser` server an older kleene named in the settings is taken out, the browser being kleene's own now.
/// Says what it did.
pub fn install(settings: &std::path::Path, dir: &std::path::Path) -> Result<Vec<String>, String> {
    let mut said = Vec::new();
    if let Ok(text) = std::fs::read_to_string(settings) {
        let mut value: Value =
            serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", settings.display()))?;
        if value["mcp"].as_object_mut().and_then(|servers| servers.remove("browser")).is_some() {
            let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
            std::fs::write(settings, text + "\n").map_err(|e| e.to_string())?;
            said.push(format!(
                "The old `mcp.browser` server is out of {}: the browser is built in.",
                settings.display()
            ));
        }
    }
    let changed = write_extension(dir)?;
    said.extend([
        format!("kleene's extension for Chrome is in {}.", dir.display()),
        String::new(),
        "Load it in Chrome once:".into(),
        "  1. Open chrome://extensions".into(),
        "  2. Turn on Developer mode (top right)".into(),
        format!("  3. Load unpacked → choose {}", dir.display()),
        format!("     {HIDDEN}"),
        String::new(),
        if changed {
            "Loaded it before? Press ↻ on kleene's card in chrome://extensions: it is this version now.".into()
        } else {
            "Loaded it before? Nothing to do: it is this version already.".into()
        },
        format!("(Its id is {EXTENSION_ID}. Any Chromium browser loads it the same way: Edge, Brave, Arc.)"),
    ]);
    Ok(said)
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
    fn every_tool_is_served_with_its_schema_and_whether_it_only_reads() {
        let input = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n";
        let mut out = Vec::new();
        serve(input.as_bytes(), &mut out).unwrap();
        let reply: Value = serde_json::from_slice(&out).unwrap();
        let tools = reply["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), TOOLS.len());
        let read = tools.iter().find(|t| t["name"] == "read").unwrap();
        assert_eq!(read["annotations"]["readOnlyHint"], true);
        assert_eq!(read["inputSchema"]["required"], json!(["tab"]));
        let click = tools.iter().find(|t| t["name"] == "click").unwrap();
        assert_eq!(click["annotations"]["readOnlyHint"], false);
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
        // (Any free port: the extension's own may be held by every kleene that runs on this computer.)
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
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
        let mut browser =
            Browser { bridge: Bridge { link, answers, port: Some(port), next: 0, shots: shots.path().into() } };
        let chrome_side = std::thread::spawn(move || {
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
        let listed = browser.bridge.call("tabs", &json!({})).unwrap();
        assert_eq!(listed, "[1] Example — https://example.com (active)");
        let shot = browser.bridge.call("screenshot", &json!({"tab": 1})).unwrap();
        assert!(shot.contains(".png"), "{shot}");
        chrome_side.join().unwrap();
    }

    #[test]
    fn without_chrome_a_call_says_how_to_load_the_extension() {
        let (_, answers) = mpsc::channel();
        let mut browser = Browser {
            bridge: Bridge { link: Link::default(), answers, port: Some(18760), next: 0, shots: std::env::temp_dir() },
        };
        let why = browser.bridge.call("tabs", &json!({})).unwrap_err();
        assert!(why.contains("Load unpacked"), "{why}");
    }

    #[test]
    fn install_takes_out_the_old_server_and_keeps_the_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(
            &file,
            r#"{"model": "codex", "mcp": {"jira": {"command": "jira-mcp"}, "browser": {"command": "kleene", "args": ["browser"]}}}"#,
        )
        .unwrap();
        let extension = dir.path().join("extension");
        let said = install(&file, &extension).unwrap();
        assert!(said.iter().any(|s| s.contains("Load unpacked")));
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(extension.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["manifest_version"], 3);
        assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
        assert!(EXTENSION.iter().all(|(name, _)| extension.join(name).is_file()));
        assert!(!write_extension(&extension).unwrap(), "written again only where it differs");
        assert!(install(&file, &extension).unwrap().iter().any(|s| s.contains("this version already")));
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(value["model"], "codex");
        assert_eq!(value["mcp"]["jira"]["command"], "jira-mcp");
        assert!(value["mcp"].get("browser").is_none());
    }
}
