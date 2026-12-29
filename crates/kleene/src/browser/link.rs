//! The link to the extension: the socket it connects to, and the profiles of the browser behind it.

use super::{INTRODUCED, PORTS};
use kleene_core::proof::{mac, random, same};
use serde_json::{Value, json};
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

/// The extension's connections, one for each browser profile it is in: calls go to one, the answers of all come
/// back through `answers`.
#[derive(Clone)]
pub(super) struct Link {
    profiles: Arc<Mutex<Vec<Profile>>>,
    /// What this kleene and its extension both know ([`token`]).
    secret: Arc<str>,
    /// Whose tabs the extension works in for this kleene ([`session`]).
    session: Arc<str>,
    /// The port this kleene listens on: what each proof is made over, beside the nonce.
    port: u16,
    /// Whether the last that connected left without proving itself: an extension with another secret.
    left: Arc<std::sync::atomic::AtomicBool>,
    /// Where the extensions are written out ([`reloading`](Link::reloading)); none tells no extension to reload.
    written: Option<Arc<std::path::Path>>,
    /// The profiles told to load themselves again: each once, so one that comes back the same is left alone.
    reloaded: Arc<Mutex<Vec<String>>>,
}

type Socket = Arc<Mutex<WebSocket<TcpStream>>>;

/// A browser profile at the other end of a connection.
#[derive(Clone)]
pub(super) struct Profile {
    /// What tells the extension of one profile from another's; none until it has proved itself.
    id: Option<String>,
    /// The name the person gave it in the extension; empty when they gave none.
    pub(super) name: String,
    /// The browser it is in, as the extension says: `Chrome`, `Firefox`.
    browser: String,
    /// When it connected; none once it proved it is kleene's extension. Nothing is asked of one that has not.
    pub(super) new: Option<Instant>,
    /// What it is to prove itself on: said once, to this connection.
    nonce: String,
    pub(super) socket: Socket,
}

impl Link {
    /// A link with no browser connected yet, for the session and port given.
    pub(super) fn new(secret: &str, session: &str, port: u16) -> Link {
        Link {
            profiles: Arc::default(),
            secret: secret.into(),
            session: session.into(),
            port,
            left: Arc::default(),
            written: None,
            reloaded: Arc::default(),
        }
    }

    /// An extension running from an older build than the one written out under `config` is told to load itself
    /// again.
    pub(super) fn reloading(mut self, config: std::path::PathBuf) -> Link {
        self.written = Some(config.into());
        self
    }

    /// Whether the extension that says `said` of itself runs an older build than this kleene wrote out for its
    /// browser. Not when the files are another kleene's: loaded again, it would be the same.
    pub(super) fn stale(&self, said: &Value) -> bool {
        let own = crate::update::current();
        let Some(config) = &self.written else { return false };
        let Some(id) = said["id"].as_str() else { return false };
        let folder = if said["browser"] == "Firefox" { "extension-firefox" } else { "extension" };
        if said["build"] == own || super::extension::build(&config.join(folder)).as_deref() != Some(own) {
            return false;
        }
        let mut reloaded = self.reloaded.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if reloaded.iter().any(|told| told == id) {
            return false;
        }
        reloaded.push(id.to_string());
        true
    }

    /// The profiles connected now; a lock a panic poisoned is read all the same.
    pub(super) fn profiles(&self) -> std::sync::MutexGuard<'_, Vec<Profile>> {
        self.profiles.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The connection is over. One that never proved itself is remembered, for what the person is told.
    pub(super) fn drop_one(&self, socket: &Socket) {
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
    pub(super) fn heard(&self, socket: &Socket, said: &Value) -> Option<Value> {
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
                self.stale(said).then(|| json!({"type": "reload"}))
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

    /// Whether `socket` is that of a connected profile.
    fn holds(&self, socket: &Socket) -> bool {
        self.profiles().iter().any(|p| Arc::ptr_eq(&p.socket, socket))
    }

    /// Whether the other end of `socket` proved it is kleene's extension: what it answers is read only then.
    fn proved(&self, socket: &Socket) -> bool {
        self.profiles().iter().any(|p| Arc::ptr_eq(&p.socket, socket) && p.new.is_none())
    }

    /// The profiles connected that proved themselves, by name. One that has just connected is waited for: a call
    /// must not go to another for it.
    pub(super) fn connected(&self) -> Vec<Profile> {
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
    pub(super) fn unproved(&self) -> bool {
        self.left.load(std::sync::atomic::Ordering::Relaxed)
            || self.profiles().iter().any(|p| p.new.is_some_and(|since| since.elapsed() >= INTRODUCED))
    }
}

/// Listens on the first free port of [`PORTS`]; `None` when every one is taken.
pub(super) fn listen() -> Option<(TcpListener, u16)> {
    PORTS.clone().find_map(|port| TcpListener::bind(("127.0.0.1", port)).ok().map(|l| (l, port)))
}

/// Whether a connection's `Origin` is an extension's that may be kleene's: in Chrome its id is fixed; in Firefox
/// each installation has an id of its own, so any extension's origin is let on to prove itself. (A web page can
/// set neither; what is not kleene's extension has not the secret.)
pub(super) fn trusted(origin: Option<&str>, extension: &str) -> bool {
    origin.is_some_and(|o| {
        let o = o.trim_end_matches('/');
        o == format!("chrome-extension://{extension}")
            || o.strip_prefix("moz-extension://").is_some_and(|id| !id.is_empty() && !id.contains('/'))
    })
}

/// Takes the extension's connections as they come into `link`, and reads what each sends:
/// answers go to `answers`, keep-alive pings are dropped.
pub(super) fn accept(listener: &TcpListener, link: &Link, answers: &Sender<Value>, extension: &str) {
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
        // (A client that never ends its request is not waited for: the others connect meanwhile.)
        let _ = stream.set_read_timeout(Some(HANDSHAKE));
        let _ = stream.set_write_timeout(Some(HANDSHAKE));
        let Ok(socket) = tungstenite::accept_hdr(stream, check) else { continue };
        // (An extension that reads no more does not hold a call, and the reader with it, for ever.)
        let _ = socket.get_ref().set_write_timeout(Some(WRITTEN_IN));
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

/// How long the extension has to take what is written to it.
const WRITTEN_IN: Duration = Duration::from_secs(10);

/// How long a connection has to say its whole request, and to take the answer.
const HANDSHAKE: Duration = Duration::from_secs(2);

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
pub(super) fn read(link: &Link, socket: &Socket, answers: &Sender<Value>) {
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
