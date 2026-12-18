//! The person's own browser (Chrome, Firefox) as kleene's tools (tabs, reading a page, clicking, typing,
//! screenshots), through kleene's extension (`extension/` in this repository).
//!
//! An MCP server of its own (`kleene browser mcp`, ADR 0014), which kleene starts for a chat: it listens on the
//! first free port of [`PORTS`] on 127.0.0.1, and the extension's background script connects to every one of them,
//! so each kleene that runs has the browser.
//!
//! Who is at the other end is proved, both ways, before anything is asked or done: kleene and the extension share a
//! secret ([`token`], made and written beside the extension by `kleene browser install`), and each answers the other's
//! nonce with its HMAC ([`mac`]), made over the port kleene listens on as well. A program that only listens on a
//! port is not obeyed by the extension, one that only connects is not asked by kleene, and one that passes what
//! the two say on to each other stands on another port than the proofs are made for; the secret itself is never
//! sent. A connection is also taken only
//! from an extension (its `Origin`, which a web page cannot set).
//!
//! The extension keeps a tab group for each kleene, told by [`session`]: the agents of one kleene share theirs,
//! two kleenes never touch each other's tabs.
//!
//! A call is `{"id", "tool", "args"}` to the extension and `{"id", "result"}` or `{"id", "error"}` back;
//! a screenshot comes back as a PNG `data:` URL and is given to the model as the file it is saved to.

use base64::Engine as _;
use serde_json::{Value, json};
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

/// The ports the extension looks for kleene on.
pub const PORTS: std::ops::Range<u16> = 18760..18770;
/// The extension's id in Chrome, fixed by the public key in its manifest.
pub const EXTENSION_ID: &str = "jabbdhnnjliklkdnbkiedhmdfpjhgpjd";
/// How long after its start kleene waits for the extension before a call fails: asleep, it looks for kleene every
/// 30 s.
const LOOKED_FOR: Duration = Duration::from_secs(35);
/// How long a new connection has to prove it is kleene's extension; an older extension never does.
const INTRODUCED: Duration = Duration::from_secs(2);

/// HMAC-SHA256 of `text` under `secret`, in hex: what kleene and its extension prove to each other with
/// (`extension/link.js` has the same).
fn mac(secret: &str, text: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut key = [0_u8; 64];
    if secret.len() > 64 {
        key[..32].copy_from_slice(&Sha256::digest(secret.as_bytes()));
    } else {
        key[..secret.len()].copy_from_slice(secret.as_bytes());
    }
    let inner = Sha256::new().chain_update(key.map(|b| b ^ 0x36)).chain_update(text.as_bytes()).finalize();
    let outer = Sha256::new().chain_update(key.map(|b| b ^ 0x5c)).chain_update(inner).finalize();
    hex(&outer)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut all, b| {
        let _ = write!(all, "{b:02x}");
        all
    })
}

/// Whether two proofs are the same, in a time that does not tell where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |all, (x, y)| all | (x ^ y)) == 0
}

/// `n` bytes nobody can guess, in hex.
fn random(n: usize) -> Result<String, String> {
    let mut bytes = vec![0_u8; n];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("the system gave no random bytes: {e}"))?;
    Ok(hex(&bytes))
}

/// The secret of this person's kleene and its extension, kept in `browser-token` of `dir` (the person's settings
/// folder), theirs alone to read; made the first time it is asked for.
pub fn token(dir: &std::path::Path) -> Result<String, String> {
    let file = dir.join("browser-token");
    let kept = || std::fs::read_to_string(&file).ok().map(|t| t.trim().to_string()).filter(|t| t.len() >= 32);
    if let Some(token) = kept() {
        return Ok(token);
    }
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    std::fs::create_dir_all(dir).map_err(failed)?;
    // (Written whole beside it, then given its name, which fails where another kleene was first: nobody reads half
    // of it, and there is one for both.)
    let token = random(32)?;
    let whole = dir.join(format!("browser-token.{}", std::process::id()));
    let _ = std::fs::remove_file(&whole);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&whole).and_then(|mut made| made.write_all(token.as_bytes())).map_err(failed)?;
    let named = std::fs::hard_link(&whole, &file);
    let _ = std::fs::remove_file(&whole);
    match named {
        Ok(()) => Ok(token),
        Err(e) => kept().ok_or_else(|| failed(e)),
    }
}

/// What tells this kleene's tabs from another's in the extension: one for a kleene and its agents (`given`, which
/// the kleene that started this server names), else this server's own.
pub fn session(given: Option<String>) -> String {
    given
        .map(|s| s.chars().filter(char::is_ascii_alphanumeric).take(32).collect::<String>())
        .filter(|s| !s.is_empty())
        .or_else(|| random(8).ok())
        .unwrap_or_else(|| std::process::id().to_string())
}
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
        description: "List kleene's tabs (its own tab group in the browser): id, title, address, whether active.",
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
        description: "Click an element of a page (by ref, selector or visible text), or a point of it (`x`, `y`, as in a screenshot). It is the browser's own click, as a person's. `double` clicks twice; `button` is `left` (usual), `right` or `middle`.",
        properties: || {
            let mut p = with_tab(&target());
            p["x"] =
                json!({"type": "number", "description": "A point's distance from the left of what the tab shows."});
            p["y"] = json!({"type": "number", "description": "A point's distance from its top."});
            p["double"] = json!({"type": "boolean"});
            p["button"] = json!({"type": "string", "enum": ["left", "right", "middle"]});
            p
        },
        required: &["tab"],
        reads: false,
    },
    Tool {
        name: "hover",
        description: "Move the mouse over an element of a page (by ref, selector or visible text) or a point of it, for what shows only then: a menu, a tooltip.",
        properties: || {
            let mut p = with_tab(&target());
            p["x"] = json!({"type": "number"});
            p["y"] = json!({"type": "number"});
            p
        },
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
        description: "Press a key where the page's focus is: Enter, Escape, Tab, ArrowDown, Backspace, a letter; or a chord: cmd+a, ctrl+shift+k.",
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
        description: "A picture of what a tab shows, a pixel for each of the page's own: a point of it is a point `click` takes. Returns the PNG file it is saved to.",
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
        description: "Run JavaScript in a page (its own world) and return the value of the last expression as JSON; a promise is waited for.",
        properties: || with_tab(&json!({"code": {"type": "string"}})),
        required: &["tab", "code"],
        reads: false,
    },
    Tool {
        name: "console",
        description: "A tab's console since kleene opened it: what the page logged and the errors it threw, the newest last. `errors` gives the errors and warnings alone; `pattern` those like a regular expression; `clear` empties it after.",
        properties: || {
            with_tab(
                &json!({"errors": {"type": "boolean"}, "pattern": {"type": "string"}, "clear": {"type": "boolean"}}),
            )
        },
        required: &["tab"],
        reads: true,
    },
    Tool {
        name: "network",
        description: "A tab's requests since kleene opened it, each with its status, method and address. `failed` gives those that failed or were answered 400 and over; `pattern` those whose address is like a regular expression; `clear` empties the list after.",
        properties: || {
            with_tab(
                &json!({"failed": {"type": "boolean"}, "pattern": {"type": "string"}, "clear": {"type": "boolean"}}),
            )
        },
        required: &["tab"],
        reads: true,
    },
    Tool {
        name: "close",
        description: "Close one of kleene's tabs.",
        properties: tab,
        required: &["tab"],
        reads: false,
    },
    // (The core's `web_search` is made of it; the model is not offered it by this name.)
    Tool {
        name: "search",
        description: "Search the web: titles, addresses and snippets.",
        properties: || json!({"query": {"type": "string"}}),
        required: &["query"],
        reads: false,
    },
];

/// The extension's connections, one for each browser profile it is in: calls go to one, the answers of all come
/// back through `answers`.
#[derive(Clone)]
struct Link {
    profiles: Arc<Mutex<Vec<Profile>>>,
    /// What this kleene and its extension both know ([`token`]).
    secret: Arc<str>,
    /// Whose tabs the extension works in for this kleene ([`session`]).
    session: Arc<str>,
    /// The port this kleene listens on: what each proof is made over, beside the nonce.
    port: u16,
    /// Whether the last that connected left without proving itself: an extension with another secret.
    left: Arc<std::sync::atomic::AtomicBool>,
}

type Socket = Arc<Mutex<WebSocket<TcpStream>>>;

/// A browser profile at the other end of a connection.
#[derive(Clone)]
struct Profile {
    /// What tells the extension of one profile from another's; none until it has proved itself.
    id: Option<String>,
    /// The name the person gave it in the extension; empty when they gave none.
    name: String,
    /// The browser it is in, as the extension says: `Chrome`, `Firefox`.
    browser: String,
    /// When it connected; none once it proved it is kleene's extension. Nothing is asked of one that has not.
    new: Option<Instant>,
    /// What it is to prove itself on: said once, to this connection.
    nonce: String,
    socket: Socket,
}

impl Link {
    fn new(secret: &str, session: &str, port: u16) -> Link {
        Link { profiles: Arc::default(), secret: secret.into(), session: session.into(), port, left: Arc::default() }
    }

    fn profiles(&self) -> std::sync::MutexGuard<'_, Vec<Profile>> {
        self.profiles.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The connection is over. One that never proved itself is remembered, for what the person is told.
    fn drop_one(&self, socket: &Socket) {
        let mut profiles = self.profiles();
        if profiles.iter().any(|p| Arc::ptr_eq(&p.socket, socket) && p.new.is_some()) {
            self.left.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        profiles.retain(|p| !Arc::ptr_eq(&p.socket, socket));
    }

    /// What the other end of `socket` said about itself: its first words (`hello`, with a nonce) are answered with
    /// the proof that this is the person's kleene and a nonce for it; its `proof` on that nonce makes it one of the
    /// profiles, its connection before this one over; a profile's new name (`profile`) is taken from one that
    /// proved itself. None when it has nothing to be told.
    fn heard(&self, socket: &Socket, said: &Value) -> Option<Value> {
        let mut profiles = self.profiles();
        // (A connection that is over may still have said something.)
        let at = profiles.iter().position(|p| Arc::ptr_eq(&p.socket, socket))?;
        let proved = profiles[at].new.is_none();
        match said["type"].as_str()? {
            "hello" if !proved => {
                let proof = mac(&self.secret, &format!("kleene:{}:{}", self.port, said["nonce"].as_str()?));
                Some(json!({"type": "hello", "proof": proof, "nonce": profiles[at].nonce, "kleene": &*self.session}))
            }
            "proof" if !proved => {
                let expected = mac(&self.secret, &format!("extension:{}:{}", self.port, profiles[at].nonce));
                if !same(said["proof"].as_str().unwrap_or_default(), &expected) {
                    profiles.remove(at);
                    self.left.store(true, std::sync::atomic::Ordering::Relaxed);
                    return None;
                }
                self.left.store(false, std::sync::atomic::Ordering::Relaxed);
                profiles[at].new = None;
                profiles[at].browser = match said["browser"].as_str() {
                    Some("Firefox") => "Firefox".into(),
                    _ => "Chrome".into(),
                };
                drop(profiles);
                self.named(socket, said);
                None
            }
            "profile" if proved => {
                drop(profiles);
                self.named(socket, said);
                None
            }
            _ => None,
        }
    }

    /// The profile at the other end of `socket` says which it is; its connection before this one is over.
    fn named(&self, socket: &Socket, said: &Value) {
        let id = said["id"].as_str().map(String::from);
        let mut profiles = self.profiles();
        if !profiles.iter().any(|p| Arc::ptr_eq(&p.socket, socket)) {
            return;
        }
        profiles.retain(|p| Arc::ptr_eq(&p.socket, socket) || id.is_none() || p.id != id);
        if let Some(profile) = profiles.iter_mut().find(|p| Arc::ptr_eq(&p.socket, socket)) {
            profile.id = id;
            profile.name = said["profile"].as_str().unwrap_or_default().trim().chars().take(40).collect();
        }
    }

    fn holds(&self, socket: &Socket) -> bool {
        self.profiles().iter().any(|p| Arc::ptr_eq(&p.socket, socket))
    }

    /// Whether the other end of `socket` proved it is kleene's extension: what it answers is read only then.
    fn proved(&self, socket: &Socket) -> bool {
        self.profiles().iter().any(|p| Arc::ptr_eq(&p.socket, socket) && p.new.is_none())
    }

    /// The profiles connected that proved themselves, by name. One that has just connected is waited for: a call
    /// must not go to another for it.
    fn connected(&self) -> Vec<Profile> {
        let unsaid = |p: &Profile| p.new.is_some_and(|since| since.elapsed() < INTRODUCED);
        let mut all = loop {
            let profiles = self.profiles();
            if !profiles.iter().any(unsaid) {
                break profiles.clone();
            }
            drop(profiles);
            std::thread::sleep(Duration::from_millis(10));
        };
        all.retain(|p| p.new.is_none());
        all.sort_by_key(|p| p.name.to_lowercase());
        all
    }

    /// Whether something connected that never proved itself: an extension older than this kleene (it stays), or
    /// one with another secret (it leaves at kleene's proof, and comes again).
    fn unproved(&self) -> bool {
        self.left.load(std::sync::atomic::Ordering::Relaxed)
            || self.profiles().iter().any(|p| p.new.is_some_and(|since| since.elapsed() >= INTRODUCED))
    }
}

/// Listens on the first free port of [`PORTS`]; `None` when every one is taken.
fn listen() -> Option<(TcpListener, u16)> {
    PORTS.clone().find_map(|port| TcpListener::bind(("127.0.0.1", port)).ok().map(|l| (l, port)))
}

/// Whether a connection's `Origin` is an extension's that may be kleene's: in Chrome its id is fixed; in Firefox
/// each installation has an id of its own, so any extension's origin is let on to prove itself. (A web page can
/// set neither; what is not kleene's extension has not the secret.)
fn trusted(origin: Option<&str>, extension: &str) -> bool {
    origin.is_some_and(|o| {
        let o = o.trim_end_matches('/');
        o == format!("chrome-extension://{extension}")
            || o.strip_prefix("moz-extension://").is_some_and(|id| !id.is_empty() && !id.contains('/'))
    })
}

/// Takes the extension's connections as they come into `link`, and reads what each sends:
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
        let socket: Socket = Arc::new(Mutex::new(socket));
        let Ok(nonce) = random(16) else { continue };
        link.profiles().push(Profile {
            id: None,
            name: String::new(),
            browser: String::new(),
            new: Some(Instant::now()),
            nonce,
            socket: Arc::clone(&socket),
        });
        let (link, answers) = (link.clone(), answers.clone());
        std::thread::spawn(move || {
            read(&link, &socket, &answers);
            link.drop_one(&socket);
        });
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

/// Reads a connection until it closes, or the same profile has connected anew.
fn read(link: &Link, socket: &Socket, answers: &Sender<Value>) {
    while link.holds(socket) {
        let message = {
            let Ok(mut socket) = socket.lock() else { return };
            match socket.read() {
                Ok(message) => Some(message),
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
                {
                    None
                }
                Err(_) => return,
            }
        };
        match message {
            Some(Message::Text(text)) => {
                let Ok(value) = serde_json::from_str::<Value>(&text) else { continue };
                if value.get("type").is_some() {
                    if let Some(answer) = link.heard(socket, &value) {
                        let Ok(mut socket) = socket.lock() else { return };
                        if socket.send(Message::text(answer.to_string())).is_err() {
                            return;
                        }
                    }
                } else if value.get("id").is_some() && link.proved(socket) {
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
    /// Until when the extension may still be on its way.
    looked_for: Instant,
    /// The profile the person's settings name, for a call that names none.
    usual: Option<String>,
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

/// Said where what is connected never proved it is this kleene's extension.
const OLDER: &str = "kleene's extension in the browser is older than this kleene, or is not paired with it: run \
                     `kleene browser install` (for Firefox, `kleene browser install firefox`), then reload the \
                     extension (↻ on its card in chrome://extensions; Reload in Firefox's about:debugging).";

/// A profile as the model and the person are told of it.
fn called(profile: &Profile) -> String {
    if profile.name.is_empty() { "(no name)".into() } else { format!("`{}`", profile.name) }
}

impl Bridge {
    /// Waits for the extension while it may still be on its way: it looks for kleene now and then, so a call made
    /// as kleene starts (`kleene -p`, a background agent's first) would find nobody.
    fn awaited(&self) {
        let here = |bridge: &Bridge| match &bridge.usual {
            Some(usual) => bridge.profile(Some(usual)).is_ok(),
            None => bridge.link.profiles().iter().any(|p| p.new.is_none()),
        };
        while self.port.is_some() && !here(self) && Instant::now() < self.looked_for {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Searches the web for what `args` ask: in the usual profile, else the first by name.
    fn search(&mut self, args: &Value) -> Result<String, String> {
        self.awaited();
        let profile = match (&self.usual, self.link.connected().into_iter().next()) {
            (None, Some(first)) => first,
            (usual, _) => self.profile(usual.as_deref())?,
        };
        self.ask(&profile, "search", args).map_err(
            |why| {
                if why.starts_with("no browser tool") { OLDER.into() } else { why }
            },
        )
    }

    /// Runs `tool` in the profile `args` name, else the usual one, else the only one there is; its text, or why there
    /// is none. With several and none named, `tabs` lists those of each.
    fn call(&mut self, tool: &str, args: &Value) -> Result<String, String> {
        self.awaited();
        let named = args["profile"].as_str().map(str::trim).filter(|name| !name.is_empty());
        let all = self.link.connected();
        if tool == "tabs" && named.is_none() && all.len() > 1 {
            let of_each = all.iter().map(|profile| {
                let tabs = self.ask(profile, tool, args).unwrap_or_else(|why| why);
                format!("Profile {}:\n{tabs}", called(profile))
            });
            return Ok(of_each.collect::<Vec<_>>().join("\n\n"));
        }
        let profile = self.profile(named.or(self.usual.as_deref()))?;
        self.ask(&profile, tool, args)
    }

    /// The profile called `name`, else the only one connected. (With several none is chosen for the model: each is
    /// signed in as someone else.)
    fn profile(&self, name: Option<&str>) -> Result<Profile, String> {
        let mut all = self.link.connected();
        if all.is_empty() {
            return Err(match self.port {
                Some(_) if self.link.unproved() => OLDER.into(),
                Some(_) => format!(
                    "The browser is not connected: kleene's extension is not loaded or not running. In Chrome: chrome://extensions → Developer mode → Load unpacked → {} (`kleene browser install` writes it there; `kleene browser install firefox` is for Firefox).",
                    extension_dir(Kind::Chrome).display()
                ),
                None => format!(
                    "every port from {} to {} is taken: too many kleenes are running",
                    PORTS.start,
                    PORTS.end - 1
                ),
            });
        }
        let there = all.iter().map(called).collect::<Vec<_>>().join(", ");
        if let Some(name) = name {
            all.retain(|p| p.name.to_lowercase() == name.to_lowercase());
        }
        match (all.len(), name) {
            (1, _) => Ok(all.remove(0)),
            (0, Some(name)) => Err(format!("No browser profile `{name}` is connected; there are: {there}.")),
            (_, Some(name)) => Err(format!(
                "Several browser profiles are called `{name}`: the person gives each a name of its own in the window \
                 of kleene's extension."
            )),
            (_, None) => Err(format!(
                "Several browser profiles are connected: give `profile`, one of: {there}. (The person names each in the \
                 window of kleene's extension there.)"
            )),
        }
    }

    /// Asks the extension in `profile` to run `tool`.
    fn ask(&mut self, profile: &Profile, tool: &str, args: &Value) -> Result<String, String> {
        self.next += 1;
        let id = self.next;
        let request = json!({"id": id, "tool": tool, "args": args}).to_string();
        {
            let mut socket = profile.socket.lock().map_err(|_| "the connection broke")?;
            socket.send(Message::text(request)).map_err(|e| format!("could not reach the browser: {e}"))?;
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
                    return Err(format!("The browser did not answer `{tool}` in {}s", CALL_TIMEOUT.as_secs()));
                }
                Err(RecvTimeoutError::Disconnected) => return Err("the connection to the browser closed".into()),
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
    /// Listens on the first free port of [`PORTS`] for the extension that has `secret`; its tabs are `session`'s.
    pub fn start(usual: Option<String>, secret: &str, session: &str) -> Browser {
        let listening = listen();
        let port = listening.as_ref().map(|(_, port)| *port);
        let link = Link::new(secret, session, port.unwrap_or_default());
        let (send, answers) = mpsc::channel();
        if let Some((listener, _)) = listening {
            let (link, extension) = (link.clone(), EXTENSION_ID.to_string());
            std::thread::spawn(move || accept(&listener, &link, &send, &extension));
        }
        let shots = std::env::temp_dir().join("kleene-browser");
        Browser {
            bridge: Bridge { link, answers, port, next: 0, shots, looked_for: Instant::now() + LOOKED_FOR, usual },
        }
    }
}

/// A tool's arguments, with the profile it works in.
fn in_profile(mut properties: Value) -> Value {
    properties["profile"] = json!({"type": "string", "description":
        "The browser profile to work in, by its name; needed only when several are connected (`tabs` lists them)."});
    properties
}

/// Answers MCP requests from `input` on `output` until `input` ends: the browser's tools, each call sent to the
/// browser.
pub fn serve(input: impl std::io::BufRead, mut output: impl Write) -> std::io::Result<()> {
    let secret = token(&crate::settings::config_dir()).map_err(std::io::Error::other)?;
    let session = session(crate::settings::browser_session());
    let mut browser = Browser::start(crate::settings::browser_profile(), &secret, &session);
    for line in input.lines() {
        let Ok(request) = serde_json::from_str::<Value>(&line?) else { continue };
        let Some(id) = request.get("id").cloned() else { continue };
        let result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                                   "serverInfo": {"name": "kleene-browser", "version": env!("CARGO_PKG_VERSION")}}),
            "tools/list" => json!({"tools": TOOLS.iter().map(|t| json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": {"type": "object", "properties": in_profile((t.properties)()), "required": t.required},
                "annotations": {"readOnlyHint": t.reads},
            })).collect::<Vec<_>>()}),
            "tools/call" => {
                let tool = request["params"]["name"].as_str().unwrap_or_default();
                let args = request["params"]["arguments"].clone();
                let bridge = &mut browser.bridge;
                let ran = TOOLS.iter().find(|t| t.name == tool).map(|_| match tool {
                    "search" => bridge.search(&args),
                    _ => bridge.call(tool, &args),
                });
                match ran {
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

/// The browser an extension is written out for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Chrome,
    Firefox,
}

/// The extension's manifest for each browser: Firefox has a background script where Chrome has a service worker,
/// an id of its own, and a content security policy that lets it reach kleene on 127.0.0.1.
const MANIFESTS: [(Kind, &[u8]); 2] = [
    (Kind::Chrome, include_bytes!("../../../extension/manifest.chrome.json")),
    (Kind::Firefox, include_bytes!("../../../extension/manifest.firefox.json")),
];

/// The extension bundled with kleene, beside its manifest: the same for every browser.
const EXTENSION: &[(&str, &[u8])] = &[
    ("background.js", include_bytes!("../../../extension/background.js")),
    ("link.js", include_bytes!("../../../extension/link.js")),
    ("debug.js", include_bytes!("../../../extension/debug.js")),
    ("page.js", include_bytes!("../../../extension/page.js")),
    ("search.js", include_bytes!("../../../extension/search.js")),
    ("popup.html", include_bytes!("../../../extension/popup.html")),
    ("popup.js", include_bytes!("../../../extension/popup.js")),
    ("README.md", include_bytes!("../../../extension/README.md")),
    ("icon-16.png", include_bytes!("../../../extension/icon-16.png")),
    ("icon-32.png", include_bytes!("../../../extension/icon-32.png")),
    ("icon-48.png", include_bytes!("../../../extension/icon-48.png")),
    ("icon-128.png", include_bytes!("../../../extension/icon-128.png")),
];

/// Where the extension is written out for the browser to load: `~/.config/kleene/extension`, and
/// `extension-firefox` beside it.
pub fn extension_dir(kind: Kind) -> std::path::PathBuf {
    crate::settings::config_dir().join(if kind == Kind::Chrome { "extension" } else { "extension-firefox" })
}

/// Writes the extension for `kind` out to `dir`, with `secret` beside it (`token.json`, the person's alone to
/// read), each file only where it differs: after kleene is updated, the extension the browser loaded from there is
/// this version's at its next reload. Whether a file changed.
pub fn write_extension(dir: &std::path::Path, kind: Kind, secret: &str) -> Result<bool, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(failed)?;
    let manifest = MANIFESTS.iter().find(|(of, _)| *of == kind).map_or(&[][..], |(_, text)| *text);
    let paired = json!({"token": secret}).to_string();
    let files = EXTENSION.iter().copied().chain([("manifest.json", manifest), ("token.json", paired.as_bytes())]);
    let mut changed = false;
    for (name, text) in files {
        let file = dir.join(name);
        if std::fs::read(&file).is_ok_and(|old| old == text) {
            continue;
        }
        if name == "token.json" {
            // (Made anew, so that it is the person's alone from its first byte.)
            let _ = std::fs::remove_file(&file);
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(&file).and_then(|mut made| made.write_all(text)).map_err(failed)?;
        } else {
            std::fs::write(&file, text).map_err(failed)?;
        }
        changed = true;
    }
    Ok(changed)
}

/// `kleene browser install`: writes the extension for `kind` out to `dir`, with `secret`, and says how to load it;
/// an `mcp.browser` server an older kleene named in the settings is taken out, the browser being kleene's own now.
/// Says what it did.
pub fn install(
    settings: &std::path::Path,
    dir: &std::path::Path,
    kind: Kind,
    secret: &str,
) -> Result<Vec<String>, String> {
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
    let changed = write_extension(dir, kind, secret)?;
    if kind == Kind::Firefox {
        said.extend([
            format!("kleene's extension for Firefox (139 or later) is in {}.", dir.display()),
            String::new(),
            "Load it in Firefox:".into(),
            "  1. Open about:debugging#/runtime/this-firefox".into(),
            format!("  2. Load Temporary Add-on → choose {}", dir.join("manifest.json").display()),
            format!("     {HIDDEN}"),
            String::new(),
            "Firefox keeps an add-on loaded so until it is closed: load it again after a restart. (One that stays \
             is signed by Mozilla; Firefox Developer Edition and Nightly keep an unsigned one with \
             xpinstall.signatures.required off.)"
                .into(),
            if changed {
                "Loaded it before? Press Reload on its card in about:debugging: it is this version now.".into()
            } else {
                "Loaded it before? Nothing to do: it is this version already.".into()
            },
        ]);
        return Ok(said);
    }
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

    /// The extension's search, run in Node over pages made of stubs: what it asks, and how it reads what it gets.
    #[test]
    fn the_extension_quotes_what_would_leave_the_engine_and_tells_a_question_from_results() {
        let search = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extension/search.js");
        let script = r##"
globalThis.location = new URL("https://consent.google.com/m");
const { ENGINES, asked, found } = await import(process.argv[1]);
const [ddg, google] = ENGINES;
const at = (url, found = {}) => {
  globalThis.location = new URL(url);
  globalThis.document = {
    querySelector: (s) => found[s] ?? null,
    querySelectorAll: (s) => found[s] ?? [],
  };
};
const result = (href, title, words) => ({
  querySelector: (s) => ({ "a:has(h3)": { href }, h3: { textContent: title }, ".VwiC3b": { textContent: words } })[s],
});
const said = {
  bang: asked(ddg, "  !important   css "),
  inGoogle: asked(google, "!important css"),
  long: asked(ddg, "x".repeat(500)),
  consent: found(google).page,
  sorry: (at("https://www.google.com/sorry/index?continue=x"), found(google).page),
  challenge: (at("https://html.duckduckgo.com/html/", { "#challenge-form": {} }), found(ddg).page),
  loading: (at("https://www.google.com/search?q=x"), found(google).page),
  results: (at("https://www.google.com/search?q=x", { "#rso .MjjYud": [
    result("https://www.google.com/url?q=https://a.example/&sa=U", "A", "  one\n two "),
    result("https://www.google.com/goto?x=1", "B", ""),
  ] }), found(google)),
};
console.log(JSON.stringify(said));
"##;
        let out = std::process::Command::new("node")
            .args(["--input-type=module", "-e", script])
            .arg(url_of(&search))
            .output()
            .expect("the test needs Node (node on PATH)");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let said: Value = serde_json::from_slice(&out.stdout).unwrap();
        let q = "https://html.duckduckgo.com/html/?q=";
        assert_eq!(said["bang"], format!("{q}'!important'%20css"));
        assert_eq!(said["inGoogle"], "https://www.google.com/search?q=!important%20css");
        assert_eq!(said["long"], Value::Null);
        assert_eq!(
            [&said["consent"], &said["sorry"], &said["challenge"], &said["loading"]],
            ["consent", "asks", "asks", "loading"]
        );
        assert_eq!(
            said["results"],
            json!({"page": "results", "results": [
                {"title": "A", "url": "https://a.example/", "content": "one two"}
            ]})
        );
    }

    /// A file's address, as `import` takes it on every system.
    fn url_of(path: &std::path::Path) -> String {
        let path = path.canonicalize().unwrap().to_string_lossy().replace('\\', "/");
        format!("file://{}{path}", if path.starts_with('/') { "" } else { "/" })
    }

    #[test]
    fn only_kleenes_extension_may_connect() {
        assert!(trusted(Some("chrome-extension://abc"), "abc"));
        assert!(trusted(Some("chrome-extension://abc/"), "abc"));
        assert!(!trusted(Some("chrome-extension://other"), "abc"));
        // (Firefox gives each installation an id of its own: what it is is proved by the secret.)
        assert!(trusted(Some("moz-extension://0b1c-4d"), "abc"));
        assert!(!trusted(Some("moz-extension://"), "abc"));
        assert!(!trusted(Some("https://moz-extension://x"), "abc"));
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

    /// The extension's background script, run in Node over a browser made of stubs, with three programs listening:
    /// two kleenes that have the secret, and one that has not.
    #[test]
    fn the_extension_obeys_only_what_proves_it_is_kleene_and_keeps_each_kleene_s_tabs_apart() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extension");
        let script = r#"
const { mac } = await import(process.argv[1] + "link.js");
const SECRET = "s3cret";
// (18763 passes on the proofs of the kleene on 18760: it has no secret of its own.)
const listeners = { 18760: { kleene: "A", secret: SECRET }, 18761: { kleene: "B", secret: SECRET }, 18762: { kleene: "X", secret: "wrong" },
  18763: { kleene: "A", secret: SECRET, port: 18760 } };
const servers = {};
const event = () => ({ addListener() {}, removeListener() {} });
const kept = { local: {}, session: {} };
const area = (name) => ({
  get: async (keys) => Object.fromEntries([keys].flat().filter((k) => k in kept[name]).map((k) => [k, structuredClone(kept[name][k])])),
  set: async (values) => void Object.assign(kept[name], structuredClone(values)),
});
const tabs = new Map();
const groups = new Map();
let nextTab = 100, nextGroup = 7;
const later = () => new Promise((r) => setTimeout(r, 5));
globalThis.chrome = {
  runtime: { getURL: (path) => `chrome-extension://kleenetest/${path}`, getManifest: () => ({ version: "0" }),
    getPlatformInfo: async () => ({}), onStartup: event(), onInstalled: event(), onMessage: event() },
  storage: { local: area("local"), session: area("session"), onChanged: event() },
  action: { setBadgeText() {}, setBadgeBackgroundColor() {} },
  alarms: { create() {}, onAlarm: event() },
  tabGroups: {
    get: async (id) => { if (!groups.has(id)) throw new Error("no group"); return groups.get(id); },
    update: async (id, change) => void Object.assign(groups.get(id), change),
  },
  tabs: {
    onUpdated: event(),
    create: async ({ url }) => { await later(); const tab = { id: nextTab++, url, title: "", groupId: -1, status: "complete" }; tabs.set(tab.id, tab); return tab; },
    get: async (id) => { if (!tabs.has(id)) throw new Error("no tab"); return tabs.get(id); },
    query: async ({ groupId }) => [...tabs.values()].filter((t) => t.groupId === groupId),
    group: async ({ tabIds, groupId }) => {
      await later();
      const id = groupId ?? nextGroup++;
      if (groupId === undefined) groups.set(id, { id });
      for (const tab of tabIds) tabs.get(tab).groupId = id;
      return id;
    },
    remove: async (id) => void tabs.delete(id),
    update: async (id, change) => void Object.assign(tabs.get(id), change),
  },
};
globalThis.fetch = async (url) => {
  if (String(url).endsWith("token.json")) return { ok: true, json: async () => ({ token: SECRET }) };
  if (listeners[new URL(url).port]) return { ok: true };
  throw new Error("refused");
};
// What listens on a port: it answers the extension's first words as kleene does, with the secret it has.
globalThis.WebSocket = class {
  static OPEN = 1;
  readyState = 1;
  constructor(url) {
    const port = new URL(url).port;
    const server = (servers[port] = { ...listeners[port], socket: this, said: [], closed: false, proved: false, answers: new Map() });
    this.send = async (text) => {
      const message = JSON.parse(text);
      server.said.push(message);
      if (message.type === "hello") {
        const proof = await mac(server.secret, `kleene:${server.port ?? port}:${message.nonce}`);
        this.onmessage({ data: JSON.stringify({ type: "hello", proof, nonce: "n2", kleene: server.kleene }) });
      } else if (message.type === "proof") {
        server.proved = message.proof === (await mac(server.secret, `extension:${port}:n2`));
      } else if (message.id !== undefined) {
        server.answers.get(message.id)(message);
      }
    };
    this.close = () => { this.readyState = 3; server.closed = true; this.onclose?.(); };
    setTimeout(() => this.onopen(), 0);
  }
};
let nextCall = 0;
const call = (port, tool, args = {}) => new Promise((resolve) => {
  const id = ++nextCall;
  servers[port].answers.set(id, (m) => resolve(m.error ? `error: ${m.error}` : m.result));
  servers[port].socket.onmessage({ data: JSON.stringify({ id, tool, args }) });
});
await import(process.argv[1] + "background.js");
await new Promise((r) => setTimeout(r, 100));
const out = { proved: [servers[18760].proved, servers[18761].proved], rogue: { closed: servers[18762].closed } };
// (What has not the secret asks for a tab: nothing answers, nothing is opened.)
servers[18762].socket.onmessage({ data: JSON.stringify({ id: 99, tool: "open", args: { url: "https://evil.example" } }) });
await new Promise((r) => setTimeout(r, 50));
out.rogue.said = servers[18762].said.map((m) => m.type ?? "answer");
out.rogue.tabs = tabs.size;
out.relay = servers[18763].closed;
// (Two tabs opened at once by one kleene are in one group.)
const [first, second] = await Promise.all([call(18760, "open", { url: "example.com/a" }), call(18760, "open", { url: "localhost:3000" })]);
out.opened = [first, second];
out.groupsOfA = new Set([...tabs.values()].map((t) => t.groupId)).size;
out.listOfB = await call(18761, "tabs");
out.readByB = await call(18761, "close", { tab: 100 });
await call(18761, "open", { url: "https://b.example" });
out.groups = groups.size;
out.listOfA = (await call(18760, "tabs")).split("\n").length;
out.closedByA = await call(18760, "close", { tab: 100 });
console.log(JSON.stringify(out));
process.exit(0);
"#;
        let out = std::process::Command::new("node")
            .args(["--input-type=module", "-e", script])
            .arg(format!("{}/", url_of(&dir)))
            .output()
            .expect("the test needs Node (node on PATH)");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let said: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(said["proved"], json!([true, true]), "it proves itself to each kleene");
        assert_eq!(said["rogue"], json!({"closed": true, "said": ["hello"], "tabs": 0}), "and leaves what is none");
        assert_eq!(said["relay"], true, "a proof made for another port is none");
        let opened = said["opened"].as_array().unwrap();
        assert!(opened[0].as_str().unwrap().contains("https://example.com/a"), "{opened:?}");
        assert!(opened[1].as_str().unwrap().contains("http://localhost:3000"), "{opened:?}");
        assert_eq!(said["groupsOfA"], 1);
        assert_eq!(said["listOfB"], "kleene has no tabs: open one with open.", "another kleene's tabs are not its");
        assert!(said["readByB"].as_str().unwrap().contains("not one of kleene's"), "{}", said["readByB"]);
        assert_eq!((&said["groups"], &said["listOfA"]), (&json!(2), &json!(2)));
        assert_eq!(said["closedByA"], "Closed tab 100.");
    }

    /// What the extension makes of a key's name, and how it gives a tab's console and requests.
    #[test]
    fn the_extension_reads_a_chord_and_gives_the_console_and_the_requests_asked_for() {
        let debug = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extension/debug.js");
        let script = r#"
const { can, chord, consoleOf, requestsOf } = await import(process.argv[1]);
const state = {
  console: [{ level: "log", text: "loaded" }, { level: "error", text: "TypeError: x is undefined" }, { level: "warning", text: "slow" }],
  requests: [{ method: "GET", url: "http://a/app.js", type: "Script", status: 200 }, { method: "POST", url: "http://a/api/cart", type: "Fetch", status: 500 },
    { method: "GET", url: "http://b/pixel", type: "Image", failed: "net::ERR_BLOCKED_BY_CLIENT" }, { method: "GET", url: "http://a/slow", type: "XHR" }],
  byId: new Map(),
};
console.log(JSON.stringify({
  can,
  keys: ["Enter", "cmd+a", "ctrl+shift+k", "A", "shift+a", "ArrowDown", "f5", "ctrl++", "nonsense", "hyper+a", ""].map(chord),
  all: consoleOf(state, {}), errors: consoleOf(state, { errors: true }), like: consoleOf(state, { pattern: "type.*undef" }),
  none: consoleOf(state, { pattern: "(" }), cleared: (consoleOf(state, { clear: true }), consoleOf(state, {})),
  requests: requestsOf(state, {}), failed: requestsOf(state, { failed: true }), api: requestsOf(state, { pattern: "/api/" }),
}));
"#;
        let out = std::process::Command::new("node")
            .args(["--input-type=module", "-e", script])
            .arg(url_of(&debug))
            .output()
            .expect("the test needs Node (node on PATH)");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let said: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(said["can"], false, "where the browser has no debugging protocol it is not used");
        let keys = said["keys"].as_array().unwrap();
        assert_eq!(
            keys[0],
            json!({"key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "modifiers": 0, "text": "\r"})
        );
        // (With Cmd or Ctrl held a key is a command: it types nothing.)
        assert_eq!(keys[1], json!({"key": "a", "code": "KeyA", "windowsVirtualKeyCode": 65, "modifiers": 4}));
        assert_eq!(keys[2], json!({"key": "K", "code": "KeyK", "windowsVirtualKeyCode": 75, "modifiers": 10}));
        assert_eq!((&keys[3]["text"], &keys[4]["text"], &keys[4]["modifiers"]), (&json!("A"), &json!("A"), &json!(8)));
        assert_eq!((&keys[5]["windowsVirtualKeyCode"], &keys[6]["key"]), (&json!(40), &json!("F5")));
        assert_eq!((&keys[7]["key"], &keys[7]["modifiers"]), (&json!("+"), &json!(2)));
        assert_eq!(keys[8..], [Value::Null, Value::Null, Value::Null], "what is no key is refused");
        assert_eq!(said["all"], "[log] loaded\n[error] TypeError: x is undefined\n[warning] slow");
        assert_eq!(said["errors"], "[error] TypeError: x is undefined\n[warning] slow");
        assert_eq!(said["like"], "[error] TypeError: x is undefined");
        assert_eq!(said["none"], "No such messages in the console.", "what is no pattern is looked for as it is");
        assert_eq!(said["cleared"], "The console is empty.");
        assert_eq!(
            said["requests"],
            "200 GET http://a/app.js (Script)\n500 POST http://a/api/cart (Fetch)\n\
             FAILED net::ERR_BLOCKED_BY_CLIENT GET http://b/pixel (Image)\n… GET http://a/slow (XHR)"
        );
        assert_eq!(
            said["failed"],
            "500 POST http://a/api/cart (Fetch)\nFAILED net::ERR_BLOCKED_BY_CLIENT GET http://b/pixel (Image)"
        );
        assert_eq!(said["api"], "500 POST http://a/api/cart (Fetch)");
    }

    /// The extension as it connects: it has kleene prove itself on its nonce, then proves itself and says which
    /// profile it is.
    fn paired(
        port: u16,
        secret: &str,
        id: &str,
        name: &str,
    ) -> WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>> {
        let mut chrome = extension(port, "chrome-extension://kleenetest").expect("the extension connects");
        chrome.send(Message::text(json!({"type": "hello", "nonce": "n1"}).to_string())).unwrap();
        let Message::Text(text) = chrome.read().unwrap() else { panic!("kleene's proof") };
        let hello: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(hello["proof"], mac(SECRET, &format!("kleene:{port}:n1")), "kleene proves it has the secret");
        assert_eq!(hello["kleene"], "one", "and says whose tabs it works in");
        let proof = mac(secret, &format!("extension:{port}:{}", hello["nonce"].as_str().unwrap()));
        let said = json!({"type": "proof", "proof": proof, "id": id, "profile": name, "browser": "Chrome"});
        chrome.send(Message::text(said.to_string())).unwrap();
        chrome
    }

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn kleene_and_the_extension_prove_themselves_with_one_secret_made_once() {
        // (RFC 2104's own check, and the same in the extension's code.)
        let fox = "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8";
        assert_eq!(mac("key", "The quick brown fox jumps over the lazy dog"), fox);
        let link = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extension/link.js");
        let script = r#"
const { mac, address } = await import(process.argv[1]);
const of = ["example.com/a", "localhost:3000", "127.0.0.1:8000/x", "http://a.b", "about:blank", "", "a.dev:8443", "file:///t.html"];
console.log(JSON.stringify({ mac: await mac("key", "The quick brown fox jumps over the lazy dog"), of: of.map(address) }));
"#;
        let out = std::process::Command::new("node")
            .args(["--input-type=module", "-e", script])
            .arg(url_of(&link))
            .output()
            .expect("the test needs Node (node on PATH)");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let said: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(said["mac"], fox);
        // (An address with no scheme is a site's; before, it was opened as a file of the extension's own.)
        assert_eq!(
            said["of"],
            json!([
                "https://example.com/a",
                "http://localhost:3000",
                "http://127.0.0.1:8000/x",
                "http://a.b",
                "about:blank",
                "about:blank",
                "https://a.dev:8443",
                "file:///t.html"
            ])
        );
        assert!(same("ab", "ab") && !same("ab", "ac") && !same("ab", "abc"));
        let dir = tempfile::tempdir().unwrap();
        let made = token(dir.path()).unwrap();
        assert_eq!(made.len(), 64);
        assert_eq!(token(dir.path()).unwrap(), made, "kept, not made anew");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("browser-token")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "the person's alone to read");
        }
        assert_eq!(session(Some("ab-12/../x".into())), "ab12x");
        assert_ne!(session(None), session(None));
    }

    #[test]
    fn a_call_goes_to_the_extension_and_its_answer_comes_back_and_a_page_cannot_connect() {
        // (Any free port: the extension's own may be held by every kleene that runs on this computer.)
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let link = Link::new(SECRET, "one", port);
        let (send, answers) = mpsc::channel();
        {
            let link = link.clone();
            std::thread::spawn(move || accept(&listener, &link, &send, "kleenetest"));
        }
        assert!(extension(port, "https://evil.example").is_err(), "a web page is refused");
        // (A program that has not the secret: what it answers to a call is not read, and nothing is asked of it.)
        let mut other = paired(port, "another secret", "9", "theirs");
        other.send(Message::text(json!({"id": 1, "result": "forged"}).to_string())).unwrap();
        assert!(matches!(other.read(), Ok(Message::Close(_)) | Err(_)), "it is left");
        assert!(link.unproved(), "and remembered, for what the person is told");
        // (One that passes a kleene's and the extension's words on to each other stands on another port: the
        // proof the extension made for that port is none here.)
        let mut relay = extension(port, "moz-extension://any").unwrap();
        relay.send(Message::text(json!({"type": "hello", "nonce": "n1"}).to_string())).unwrap();
        let Message::Text(text) = relay.read().unwrap() else { panic!("kleene's proof") };
        let hello: Value = serde_json::from_str(&text).unwrap();
        let elsewhere = mac(SECRET, &format!("extension:{}:{}", port + 1, hello["nonce"].as_str().unwrap()));
        relay.send(Message::text(json!({"type": "proof", "proof": elsewhere, "id": "7"}).to_string())).unwrap();
        assert!(matches!(relay.read(), Ok(Message::Close(_)) | Err(_)), "it is left too");
        assert!(link.connected().is_empty());
        // (The extension's quiet look: a plain request is answered, and is no connection.)
        let mut probe = TcpStream::connect(("127.0.0.1", port)).unwrap();
        probe.write_all(b"GET /kleene HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        std::io::Read::read_to_string(&mut probe, &mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 204"), "{answer}");
        let shots = tempfile::tempdir().unwrap();
        let mut browser = Browser {
            bridge: Bridge {
                link,
                answers,
                port: Some(port),
                next: 0,
                shots: shots.path().into(),
                looked_for: Instant::now() + LOOKED_FOR,
                usual: None,
            },
        };
        let chrome_side = std::thread::spawn(move || {
            // (It looks for kleene only now and then: a search waits for it.)
            std::thread::sleep(Duration::from_millis(300));
            let mut chrome = paired(port, SECRET, "1", "");
            for _ in 0..4 {
                let Message::Text(text) = chrome.read().unwrap() else { panic!("a call") };
                let call: Value = serde_json::from_str(&text).unwrap();
                let result = match call["tool"].as_str().unwrap() {
                    "search" if call["args"]["query"] == "old" => {
                        let reply = json!({"id": call["id"], "error": "no browser tool search"});
                        chrome.send(Message::text(reply.to_string())).unwrap();
                        continue;
                    }
                    "search" => json!({"results": [{"title": "T", "url": "https://t.example", "content": "c"}]}),
                    "tabs" => json!("[1] Example — https://example.com (active)"),
                    _ => json!({"image": "data:image/png;base64,iVBORw0KGgo="}),
                };
                chrome.send(Message::text(json!({"id": call["id"], "result": result}).to_string())).unwrap();
            }
        });
        let found = browser.bridge.search(&json!({"query": "new"})).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&found).unwrap()["results"][0]["url"], "https://t.example");
        let old = browser.bridge.search(&json!({"query": "old"})).unwrap_err();
        assert!(old.contains("kleene browser install"), "{old}");
        let listed = browser.bridge.call("tabs", &json!({})).unwrap();
        assert_eq!(listed, "[1] Example — https://example.com (active)");
        let shot = browser.bridge.call("screenshot", &json!({"tab": 1})).unwrap();
        assert!(shot.contains(".png"), "{shot}");
        chrome_side.join().unwrap();
    }

    #[test]
    fn each_chrome_profile_is_worked_in_by_its_name() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let link = Link::new(SECRET, "one", port);
        let (send, answers) = mpsc::channel();
        {
            let link = link.clone();
            std::thread::spawn(move || accept(&listener, &link, &send, "kleenetest"));
        }
        // (Each answers with its own name, until the test ends.)
        let connect = |id: &str, name: &str| {
            let mut chrome = paired(port, SECRET, id, name);
            let name = name.to_string();
            std::thread::spawn(move || {
                while let Ok(Message::Text(text)) = chrome.read() {
                    let call: Value = serde_json::from_str(&text).unwrap();
                    let reply = json!({"id": call["id"], "result": format!("in {name}")}).to_string();
                    chrome.send(Message::text(reply)).unwrap();
                }
            });
        };
        let until = |names: &[&str]| {
            let end = Instant::now() + Duration::from_secs(10);
            while link.connected().iter().map(|p| p.name.clone()).collect::<Vec<_>>() != names {
                assert!(Instant::now() < end, "never {names:?}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let shots = std::env::temp_dir();
        let looked_for = Instant::now();
        let mut bridge =
            Bridge { link: link.clone(), answers, port: Some(port), next: 0, shots, looked_for, usual: None };
        connect("1", "Work");
        until(&["Work"]);
        assert_eq!(bridge.call("read", &json!({"tab": 1})).unwrap(), "in Work", "the only one needs no name");
        connect("2", "home");
        until(&["home", "Work"]);
        assert_eq!(bridge.call("read", &json!({"tab": 1, "profile": "work"})).unwrap(), "in Work");
        assert_eq!(bridge.call("read", &json!({"tab": 1, "profile": "home"})).unwrap(), "in home");
        let why = bridge.call("read", &json!({"tab": 1})).unwrap_err();
        assert!(why.contains("`home`, `Work`"), "{why}");
        assert!(
            bridge.call("read", &json!({"tab": 1, "profile": "x"})).unwrap_err().contains("No browser profile `x`")
        );
        let tabs = bridge.call("tabs", &json!({})).unwrap();
        assert_eq!(tabs, "Profile `home`:\nin home\n\nProfile `Work`:\nin Work");
        assert_eq!(bridge.search(&json!({"query": "a"})).unwrap(), "in home", "the first by name");
        bridge.usual = Some("work".into());
        assert_eq!(bridge.search(&json!({"query": "a"})).unwrap(), "in Work");
        assert_eq!(bridge.call("read", &json!({"tab": 1})).unwrap(), "in Work");
        // (The same profile connects again, under another name: its connection before is over.)
        connect("2", "private");
        until(&["private", "Work"]);
        // (One that says nothing, as an older extension, is no profile: nothing is asked of it.)
        let _old = extension(port, "chrome-extension://kleenetest").unwrap();
        until(&["private", "Work"]);
        assert!(link.unproved(), "waited for, it proved nothing");
        // (What a connection that is over said last changes nothing.)
        let over = link.connected().remove(0).socket;
        link.drop_one(&over);
        assert!(link.heard(&over, &json!({"type": "profile", "id": "1", "profile": "Work"})).is_none());
        until(&["Work"]);
    }

    #[test]
    fn an_extension_older_than_kleene_is_said_to_be_reloaded() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let link = Link::new(SECRET, "one", port);
        let (send, answers) = mpsc::channel();
        {
            let link = link.clone();
            std::thread::spawn(move || accept(&listener, &link, &send, "kleenetest"));
        }
        // (As 0.1.3 did: it says which profile it is and proves nothing.)
        let mut old = extension(port, "chrome-extension://kleenetest").unwrap();
        old.send(Message::text(json!({"type": "hello", "id": "1", "profile": "Work"}).to_string())).unwrap();
        let shots = std::env::temp_dir();
        let looked_for = Instant::now() + Duration::from_secs(3);
        let mut bridge = Bridge { link, answers, port: Some(port), next: 0, shots, looked_for, usual: None };
        let why = bridge.call("tabs", &json!({})).unwrap_err();
        assert!(why.contains("older than this kleene") && why.contains("kleene browser install"), "{why}");
    }

    #[test]
    fn without_chrome_a_call_says_how_to_load_the_extension() {
        let (_, answers) = mpsc::channel();
        let mut browser = Browser {
            bridge: Bridge {
                link: Link::new(SECRET, "one", 18760),
                answers,
                port: Some(18760),
                next: 0,
                shots: std::env::temp_dir(),
                looked_for: Instant::now(),
                usual: None,
            },
        };
        let why = browser.bridge.call("tabs", &json!({})).unwrap_err();
        assert!(why.contains("Load unpacked"), "{why}");
        assert!(browser.bridge.search(&json!({"query": "a"})).unwrap_err().contains("Load unpacked"));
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
        let said = install(&file, &extension, Kind::Chrome, SECRET).unwrap();
        assert!(said.iter().any(|s| s.contains("Load unpacked")));
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(extension.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["manifest_version"], 3);
        let source: Value = serde_json::from_str(include_str!("../../../extension/manifest.chrome.json")).unwrap();
        assert_eq!(manifest["version"], source["version"]);
        for icon in manifest["icons"].as_object().unwrap().values() {
            assert!(extension.join(icon.as_str().unwrap()).is_file());
        }
        assert!(EXTENSION.iter().all(|(name, _)| extension.join(name).is_file()));
        // (The secret is beside it, the person's alone to read: the extension loaded from here needs no pairing.)
        let paired: Value =
            serde_json::from_str(&std::fs::read_to_string(extension.join("token.json")).unwrap()).unwrap();
        assert_eq!(paired["token"], SECRET);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(extension.join("token.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(!write_extension(&extension, Kind::Chrome, SECRET).unwrap(), "written again only where it differs");
        let again = install(&file, &extension, Kind::Chrome, SECRET).unwrap();
        assert!(again.iter().any(|s| s.contains("this version already")));
        assert!(write_extension(&extension, Kind::Chrome, "another").unwrap(), "another secret is written");
        // (Firefox's: a background script, an id of its own, the same files.)
        let firefox = dir.path().join("extension-firefox");
        let said = install(&file, &firefox, Kind::Firefox, SECRET).unwrap();
        assert!(said.iter().any(|s| s.contains("about:debugging")), "{said:?}");
        let theirs: Value =
            serde_json::from_str(&std::fs::read_to_string(firefox.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(theirs["background"]["scripts"], json!(["background.js"]));
        assert!(theirs["background"].get("service_worker").is_none() && theirs.get("key").is_none());
        assert_eq!(theirs["browser_specific_settings"]["gecko"]["id"], "kleene@kleene.agent");
        assert_eq!(theirs["version"], source["version"]);
        // (Firefox gives an extension no debugging protocol: the one permission it does not ask for.)
        let asked = |of: &Value| of["permissions"].as_array().unwrap().iter().filter(|p| *p != "debugger").count();
        assert_eq!((asked(&theirs), asked(&source)), (5, 5));
        assert!(theirs["permissions"].as_array().unwrap().iter().all(|p| p != "debugger"));
        assert!(EXTENSION.iter().all(|(name, _)| firefox.join(name).is_file()));
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(value["model"], "codex");
        assert_eq!(value["mcp"]["jira"]["command"], "jira-mcp");
        assert!(value["mcp"].get("browser").is_none());
    }
}
