//! How kleene and a bridge of its own inside a program the person has open find and know each other: the bridge
//! listens on the loopback, on one of a few ports (one for each of the program's windows open), and each side
//! proves one secret to the other before anything is asked (ADR 0022), as kleene and its browser extension do.
//! One [`Link`] for each program; what is asked over it, and what is made of the answers, is the program's own.

use kleene_core::proof::{mac, random, same, token};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The person's own folder of kleene: `KLEENE_CONFIG_DIR`, else `~/.config/kleene`.
pub fn config_dir() -> PathBuf {
    match std::env::var("KLEENE_CONFIG_DIR") {
        Ok(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
        _ => kleene_core::home().map_or_else(|| PathBuf::from("."), PathBuf::from).join(".config/kleene"),
    }
}

/// A program's bridge, as kleene looks for it.
#[derive(Clone, Debug)]
pub struct Link {
    /// The program in the proof (`blender:<port>:<nonce>`).
    pub name: &'static str,
    /// As a person writes it.
    pub title: &'static str,
    /// One port for each of the program's windows open with the bridge.
    pub ports: std::ops::Range<u16>,
    /// The file of the person's settings folder the secret is kept in.
    pub token: &'static str,
    /// The version of the bridge this kleene speaks with.
    pub version: u64,
    /// What of its state names what a window has open (`file`, `project`).
    pub open: &'static str,
    /// The command that installs the bridge.
    pub install: &'static str,
    /// What to do without it, said when none is open.
    pub without: &'static str,
}

/// Why a port gave no answer of the bridge's.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// Nothing listens there, or what does is not the bridge.
    Nothing,
    /// A bridge that holds another secret (an add-on installed by another person's kleene, or before the secret
    /// was made anew), or a program posing as one.
    Stranger,
    /// Something listens there and says nothing: the program, busy with work of its own (a render, an import).
    Busy,
    /// The bridge answered with a failure of its own.
    Failed(String),
}

/// A program open with the bridge.
#[derive(Clone, Debug)]
pub struct Open {
    pub port: u16,
    pub state: Value,
}

impl Link {
    /// The secret of this person's kleene and this bridge; made the first time it is asked for.
    pub fn secret(&self) -> Result<String, String> {
        token(&config_dir(), self.token)
    }

    /// One request of the bridge on `port`, each side proving the secret first.
    pub fn ask(&self, port: u16, secret: &str, request: &Value, wait: Duration) -> Result<Value, Refused> {
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        let stream = TcpStream::connect_timeout(&address, Duration::from_millis(400)).map_err(|_| Refused::Nothing)?;
        // (Its first answer comes at the program's next tick; one that is busy answers when it is done.)
        stream.set_write_timeout(Some(Duration::from_secs(4))).map_err(|_| Refused::Nothing)?;
        let mut reader = BufReader::new(stream.try_clone().map_err(|_| Refused::Nothing)?);
        let mut stream = stream;
        let mine = random(16).map_err(Refused::Failed)?;
        // (One line, within `wait` for the whole of it and never longer than a state is: what sends a byte now
        // and then, or without end, is not read without end.)
        let mut heard = |stream: &mut TcpStream, said: Value, wait: Duration| -> Result<Value, Refused> {
            writeln!(stream, "{said}").map_err(|_| Refused::Nothing)?;
            let (until, mut line) = (Instant::now() + wait, Vec::new());
            loop {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() || line.len() > (16 << 20) {
                    return Err(Refused::Busy);
                }
                stream.set_read_timeout(Some(left)).map_err(|_| Refused::Nothing)?;
                let got = match reader.fill_buf() {
                    Ok([]) => return Err(Refused::Nothing),
                    Ok(got) => got,
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                        return Err(Refused::Busy);
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => return Err(Refused::Nothing),
                };
                let end = got.iter().position(|b| *b == b'\n');
                let taken = end.map_or(got.len(), |end| end + 1);
                line.extend_from_slice(&got[..end.unwrap_or(got.len())]);
                reader.consume(taken);
                if end.is_some() {
                    return serde_json::from_slice(&line).map_err(|_| Refused::Nothing);
                }
            }
        };
        let first = heard(&mut stream, json!({"hello": mine}), Duration::from_secs(4))?;
        let expected = mac(secret, &format!("{}:{port}:{mine}", self.name));
        let Some(theirs) = first["nonce"].as_str() else { return Err(Refused::Nothing) };
        if !same(first["proof"].as_str().unwrap_or_default(), &expected) {
            return Err(Refused::Stranger);
        }
        if first["version"].as_u64() != Some(self.version) {
            return Err(Refused::Failed(format!(
                "the bridge in {0} is of another version than this kleene: run `{1}` and start {0} again",
                self.title, self.install
            )));
        }
        let mut request = request.clone();
        request["proof"] = json!(mac(secret, &format!("kleene:{port}:{theirs}")));
        let answer = heard(&mut stream, request, wait)?;
        match answer.get("error").and_then(Value::as_str) {
            Some(why) => Err(Refused::Failed(why.to_string())),
            None => Ok(answer["ok"].clone()),
        }
    }

    /// Every one open with this person's bridge; whether one was met that holds another secret, and whether one
    /// that listens and does not answer.
    pub fn open(&self, secret: &str) -> (Vec<Open>, bool, bool) {
        let (mut found, mut stranger, mut busy) = (Vec::new(), false, false);
        for port in self.ports.clone() {
            match self.ask(port, secret, &json!({"op": "state"}), Duration::from_secs(20)) {
                Ok(state) => found.push(Open { port, state }),
                Err(Refused::Stranger) => stranger = true,
                Err(Refused::Busy) => busy = true,
                Err(_) => {}
            }
        }
        (found, stranger, busy)
    }

    /// What one has open, as a person names it.
    pub fn named(&self, state: &Value) -> String {
        match state[self.open].as_str().filter(|f| !f.is_empty()) {
            Some(file) => file.to_string(),
            None => format!("a {} not saved yet", self.open),
        }
    }

    /// The one meant: the only one open, or the one whose file's (or project's) path ends with `which`.
    pub fn chosen(&self, which: Option<&str>) -> Result<(Open, String), String> {
        let secret = self.secret()?;
        let (mut found, stranger, busy) = self.open(&secret);
        if let Some(which) = which.map(str::trim).filter(|f| !f.is_empty()) {
            found.retain(|open| Path::new(&self.named(&open.state)).ends_with(which));
        }
        let (title, install) = (self.title, self.install);
        match found.len() {
            1 => Ok((found.remove(0), secret)),
            0 if busy => Err(format!(
                "A {title} is open and does not answer: it is busy with work of its own (a render, an import, a window that waits for an answer). Ask again when it is done."
            )),
            0 if stranger => Err(format!(
                "A {title} is open with a bridge that holds another secret than this kleene's: run `{install}` and start {title} again."
            )),
            0 => Err(format!(
                "No {title} is open with kleene's bridge{}. The person installs it once with `{install}` and starts {title} again; then the {title} they have open is seen here. ({})",
                which.map_or(String::new(), |f| format!(" on a {} named {f}", self.open)),
                self.without
            )),
            _ => Err(format!(
                "{} {title}s are open: say which with `{}`: {}.",
                found.len(),
                self.open,
                found.iter().map(|open| self.named(&open.state)).collect::<Vec<_>>().join("; ")
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    const VERSION: u64 = 1;
    const LINK: Link = Link {
        name: "blender",
        title: "Blender",
        ports: 1..2,
        token: "test-token",
        version: VERSION,
        open: "file",
        install: "kleene art install",
        without: "",
    };

    /// A bridge as the add-on is one, for one connection: it proves `secret` and answers `answer` to what proves it.
    fn bridge(listener: TcpListener, secret: &'static str, answer: Value) -> std::thread::JoinHandle<Option<Value>> {
        std::thread::spawn(move || {
            let port = listener.local_addr().unwrap().port();
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut stream = stream;
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let hello: Value = serde_json::from_str(&line).unwrap();
            let proof = mac(secret, &format!("blender:{port}:{}", hello["hello"].as_str().unwrap()));
            writeln!(stream, "{}", json!({"proof": proof, "nonce": "0123456789abcdef", "version": VERSION})).unwrap();
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return None;
            }
            let asked: Value = serde_json::from_str(&line).unwrap();
            // (As the add-on: what does not prove the secret is not answered.)
            if asked["proof"] != json!(mac(secret, &format!("kleene:{port}:0123456789abcdef"))) {
                return None;
            }
            writeln!(stream, "{answer}").unwrap();
            Some(asked)
        })
    }

    #[test]
    fn kleene_and_the_bridge_prove_the_secret_to_each_other_before_anything_is_asked() {
        let listen = || TcpListener::bind("127.0.0.1:0").unwrap();
        let wait = Duration::from_secs(5);
        // Both hold the secret: the request is answered.
        let listener = listen();
        let port = listener.local_addr().unwrap().port();
        let ours = bridge(listener, "the secret of this person's kleene!!", json!({"ok": {"scene": "Scene"}}));
        let answer = LINK.ask(port, "the secret of this person's kleene!!", &json!({"op": "state"}), wait);
        assert_eq!(answer, Ok(json!({"scene": "Scene"})));
        assert_eq!(ours.join().unwrap().unwrap()["op"], "state");
        // A program that listens on the port without the secret gets no request: kleene stops at its proof.
        let listener = listen();
        let port = listener.local_addr().unwrap().port();
        let other = bridge(listener, "another secret, of some other program", json!({"ok": {}}));
        assert_eq!(
            LINK.ask(port, "the secret of this person's kleene!!", &json!({"op": "run", "code": "x"}), wait),
            Err(Refused::Stranger)
        );
        assert_eq!(other.join().unwrap(), None, "nothing was asked of it");
        // The bridge's own failure is said as it is; a port nothing listens on is nothing.
        let listener = listen();
        let port = listener.local_addr().unwrap().port();
        bridge(listener, "the secret of this person's kleene!!", json!({"error": "RuntimeError: no 3D viewport"}));
        assert_eq!(
            LINK.ask(port, "the secret of this person's kleene!!", &json!({"op": "look"}), wait),
            Err(Refused::Failed("RuntimeError: no 3D viewport".into()))
        );
        let free = listen().local_addr().unwrap().port();
        assert_eq!(
            LINK.ask(free, "the secret of this person's kleene!!", &json!({"op": "state"}), wait),
            Err(Refused::Nothing)
        );
    }
}
