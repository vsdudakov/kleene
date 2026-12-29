//! The person's own browser (Chrome, Firefox) as kleene's tools (tabs, reading a page, clicking, typing,
//! screenshots), through kleene's extension (`extension/` in this repository).
//!
//! An MCP server of its own (`kleene browser mcp`, ADR 0003), which kleene starts for a chat: it listens on the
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
use kleene_core::proof::random;
use serde_json::{Value, json};
use std::io::Write;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use tungstenite::Message;

mod extension;
pub use extension::{Kind, extension_dir, install};
mod link;
use link::{Link, Profile, accept, listen};
mod tools;
use tools::TOOLS;

/// The ports the extension looks for kleene on.
pub const PORTS: std::ops::Range<u16> = 18760..18770;
/// The extension's id in Chrome, fixed by the public key in its manifest.
pub const EXTENSION_ID: &str = "jabbdhnnjliklkdnbkiedhmdfpjhgpjd";
/// How long after its start kleene waits for the extension before a call fails: asleep, it looks for kleene every
/// 30 s.
const LOOKED_FOR: Duration = Duration::from_secs(35);
/// How long a new connection has to prove it is kleene's extension; an older extension never does.
const INTRODUCED: Duration = Duration::from_secs(2);

/// The secret of this person's kleene and its extension, kept in `browser-token` of `dir` (the person's settings
/// folder), theirs alone to read; made the first time it is asked for.
pub fn token(dir: &std::path::Path) -> Result<String, String> {
    kleene_core::proof::token(dir, "browser-token")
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
                    // (A new file under a name nobody could have guessed: in a folder all may write to, a link
                    // put there under a name known beforehand would be written through.)
                    let prefix = format!("shot-{}-{}-", std::process::id(), self.next);
                    let saved = tempfile::Builder::new()
                        .prefix(&prefix)
                        .suffix(".png")
                        .tempfile_in(&self.shots)
                        .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes).map(|()| file))
                        .and_then(|file| file.keep().map_err(|e| e.error));
                    match saved {
                        Ok((_, path)) => format!("The screenshot is {} (read it to see it).", path.display()),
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
        let config = crate::settings::config_dir();
        extension::refresh(&config, secret);
        let link = Link::new(secret, session, port.unwrap_or_default()).reloading(config);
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

#[cfg(test)]
mod tests;
