//! How kleene and a bridge of its own inside a program the person has open find and know each other: the bridge
//! listens on the loopback, on one of a few ports (one for each of the program's windows open), and each side
//! proves one secret to the other before anything is asked (ADR 0011), as kleene and its browser extension do.
//! One [`Link`] for each program; what is asked over it, and what is made of the answers, is the program's own.

use kleene_core::Interrupt;
use kleene_core::interrupt::POLL;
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
    /// What the person does for a bridge just written to be the one that answers.
    pub then: &'static str,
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
    /// The call was interrupted while it waited.
    Stopped,
}

/// Why none of the open programs is the one meant.
#[derive(Debug, PartialEq, Eq)]
pub struct Unchosen {
    /// What the model is told.
    pub why: String,
    /// No bridge answered at all: the program is not open, or the bridge is not in it.
    pub none: bool,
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

    /// One request of the bridge on `port`, each side proving the secret first. The wait ends when `interrupt` is
    /// raised.
    pub fn ask(
        &self,
        port: u16,
        secret: &str,
        request: &Value,
        wait: Duration,
        interrupt: &Interrupt,
    ) -> Result<Value, Refused> {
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
                if interrupt.is_raised() {
                    return Err(Refused::Stopped);
                }
                if left.is_zero() || line.len() > (16 << 20) {
                    return Err(Refused::Busy);
                }
                stream.set_read_timeout(Some(left.min(POLL))).map_err(|_| Refused::Nothing)?;
                let got = match reader.fill_buf() {
                    Ok([]) => return Err(Refused::Nothing),
                    Ok(got) => got,
                    Err(e)
                        if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) =>
                    {
                        continue;
                    }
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
                "the bridge in {} is of another version than this kleene. The person has to {}; if it is still so \
                 after that, to run `{}`.",
                self.title, self.then, self.install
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
    pub fn open(&self, secret: &str, interrupt: &Interrupt) -> (Vec<Open>, bool, bool) {
        let (mut found, mut stranger, mut busy) = (Vec::new(), false, false);
        for port in self.ports.clone() {
            if interrupt.is_raised() {
                break;
            }
            match self.ask(port, secret, &json!({"op": "state"}), Duration::from_secs(20), interrupt) {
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
    pub fn chosen(&self, which: Option<&str>, interrupt: &Interrupt) -> Result<(Open, String), Unchosen> {
        let secret = self.secret().map_err(|why| Unchosen { why, none: false })?;
        let (mut found, stranger, busy) = self.open(&secret, interrupt);
        if let Some(which) = which.map(str::trim).filter(|f| !f.is_empty()) {
            found.retain(|open| Path::new(&self.named(&open.state)).ends_with(which));
        }
        let (title, install, then) = (self.title, self.install, self.then);
        let other = |why: String| Unchosen { why, none: false };
        match found.len() {
            1 => Ok((found.remove(0), secret)),
            0 if interrupt.is_raised() => Err(other("Stopped.".into())),
            0 if busy => Err(other(format!(
                "A {title} is open and does not answer: it is busy with work of its own (a render, an import, a window that waits for an answer). Ask again when it is done."
            ))),
            0 if stranger => Err(other(format!(
                "A {title} is open with a bridge that holds another secret than this kleene's: the person has to run `{install}` and {then}."
            ))),
            0 => Err(Unchosen {
                why: format!(
                    "No {title} is open with kleene's bridge{}. ({})",
                    which.map_or(String::new(), |f| format!(" on a {} named {f}", self.open)),
                    self.without
                ),
                none: true,
            }),
            _ => Err(other(format!(
                "{} {title}s are open: say which with `{}`: {}.",
                found.len(),
                self.open,
                found.iter().map(|open| self.named(&open.state)).collect::<Vec<_>>().join("; ")
            ))),
        }
    }
}

/// Why a bridge wrote no picture of its view, when it says so.
pub fn no_picture(answer: &Value) -> Option<String> {
    answer["no_picture"].as_str().filter(|why| !why.is_empty()).map(String::from)
}

/// Writes `files` (a name within `folder`, and its text) where what is there differs; whether any was written.
pub fn written(folder: &Path, files: &[(&str, &str)]) -> Result<bool, String> {
    let mut changed = false;
    for (name, text) in files {
        let file = folder.join(name);
        if std::fs::read_to_string(&file).is_ok_and(|there| there == *text) {
            continue;
        }
        let within = file.parent().unwrap_or(folder);
        std::fs::create_dir_all(within).map_err(|e| format!("{}: {e}", within.display()))?;
        std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
        changed = true;
    }
    Ok(changed)
}

/// The number a bridge's main file carries (`kleene-bridge-build: 3`), raised whenever the bridge's files change;
/// 0 in a file with none, as the bridges before the number.
pub fn build(text: &str) -> u64 {
    let Some((_, after)) = text.split_once("kleene-bridge-build: ") else { return 0 };
    after.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)
}

/// Makes the bridge installed in `folder` this kleene's (`files`, of which `main` carries the number) where it
/// is an older one; whether it was written. A later one is left: two kleene of different versions on one
/// computer would else write over each other's in turn.
pub fn renewed(folder: &Path, main: &str, files: &[(&str, &str)]) -> bool {
    let ours = files.iter().find(|(name, _)| *name == main).map_or(0, |(_, text)| build(text));
    let older = std::fs::read_to_string(folder.join(main)).is_ok_and(|there| build(&there) < ours);
    older && written(folder, files) == Ok(true)
}

/// Keeps `folder` of `project` out of what git offers to commit, in the repository's own `info/exclude`, which is
/// not shared; whether it is kept out now. (Not a repository, or no git: nothing is done.)
pub fn excluded(project: &Path, folder: &str) -> bool {
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(project).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end_matches(['\r', '\n']).to_string())
    };
    let (Some(file), Some(prefix)) =
        (git(&["rev-parse", "--git-path", "info/exclude"]), git(&["rev-parse", "--show-prefix"]))
    else {
        return false;
    };
    let file = project.join(file);
    let line = format!("/{prefix}{folder}/");
    let there = std::fs::read_to_string(&file).unwrap_or_default();
    if there.lines().any(|l| l.trim() == line) {
        return true;
    }
    let ends = if there.is_empty() || there.ends_with('\n') { "" } else { "\n" };
    file.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
        && std::fs::write(&file, format!("{there}{ends}{line}\n")).is_ok()
}

#[cfg(test)]
pub(crate) mod tests {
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
        then: "start Blender again",
        without: "",
    };

    /// Folders of the tests' own for kleene's settings and Blender's add-ons, for the tests that make a secret or
    /// look for the bridges installed: the person's own are neither written to nor read.
    pub(crate) fn settings_apart() {
        static APART: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        APART.get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            // SAFETY: set once, to the same folders for every test that reads them.
            unsafe {
                std::env::set_var("KLEENE_CONFIG_DIR", dir.path());
                std::env::set_var("BLENDER_USER_SCRIPTS", dir.path().join("blender"));
            };
            dir
        });
    }

    #[test]
    fn the_wait_for_a_busy_program_ends_when_the_call_is_interrupted() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // (It takes the connection and says nothing, as a program at work of its own.)
        let busy = std::thread::spawn(move || {
            let held = listener.accept().unwrap();
            std::thread::sleep(Duration::from_secs(3));
            drop(held);
        });
        let stop = Interrupt::default();
        let raiser = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            raiser.raise();
        });
        let started = Instant::now();
        let answer = LINK.ask(
            port,
            "the secret of this person's kleene!!",
            &json!({"op": "state"}),
            Duration::from_secs(600),
            &stop,
        );
        assert_eq!(answer, Err(Refused::Stopped));
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
        busy.join().unwrap();
    }

    #[test]
    fn a_bridge_s_files_are_written_where_they_differ_and_kept_out_of_git_once() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("game");
        let files = [("package.json", "{}"), ("Editor/Bridge.cs", "// this version")];
        assert_eq!(written(&project.join("Packages/bridge"), &files), Ok(true));
        assert_eq!(written(&project.join("Packages/bridge"), &files), Ok(false), "the same: nothing is written");
        std::fs::write(project.join("Packages/bridge/Editor/Bridge.cs"), "// an older one").unwrap();
        assert_eq!(written(&project.join("Packages/bridge"), &files), Ok(true));
        assert_eq!(
            std::fs::read_to_string(project.join("Packages/bridge/Editor/Bridge.cs")).unwrap(),
            "// this version"
        );
        assert!(!excluded(&project, "Packages/bridge"), "not a repository: nothing to keep it out of");
        // (The repository is the folder above: the line is from its root.)
        let made = std::process::Command::new("git").arg("init").arg("-q").arg(tmp.path()).status().unwrap();
        assert!(made.success());
        assert!(excluded(&project, "Packages/bridge") && excluded(&project, "Packages/bridge"));
        let kept = std::fs::read_to_string(tmp.path().join(".git/info/exclude")).unwrap();
        assert_eq!(kept.lines().filter(|line| *line == "/game/Packages/bridge/").count(), 1, "{kept}");
        assert_eq!(
            no_picture(&json!({"no_picture": "the window is minimized"})).as_deref(),
            Some("the window is minimized")
        );
        assert_eq!(no_picture(&json!({"no_picture": ""})), None);
    }

    /// A sum of a bridge's files, for the test that its number is raised when they change. (Without the line
    /// ends, which a checkout may write its own way.)
    pub(crate) fn sum(files: &[(&str, &str)]) -> u64 {
        let bytes = files.iter().flat_map(|(_, text)| text.bytes()).filter(|byte| *byte != b'\r');
        bytes.fold(0xcbf2_9ce4_8422_2325, |sum, byte| (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
    }

    #[test]
    fn an_installed_bridge_is_replaced_by_a_later_one_only() {
        let tmp = tempfile::tempdir().unwrap();
        let ours = [("plugin.cfg", "a"), ("bridge.gd", "# kleene-bridge-build: 12\nthis kleene's")];
        assert!(!renewed(tmp.path(), "bridge.gd", &ours), "none is installed: none is written");
        assert!(!tmp.path().join("plugin.cfg").exists());
        for (there, replaced) in [
            ("an early one, with no number", true),
            ("# kleene-bridge-build: 11\n", true),
            ("# kleene-bridge-build: 12\nthe same number", false),
            ("# kleene-bridge-build: 13\na later kleene's", false),
        ] {
            std::fs::write(tmp.path().join("bridge.gd"), there).unwrap();
            assert_eq!(renewed(tmp.path(), "bridge.gd", &ours), replaced, "{there}");
            let now = std::fs::read_to_string(tmp.path().join("bridge.gd")).unwrap();
            assert_eq!(now, if replaced { ours[1].1 } else { there });
        }
        assert_eq!((build("x"), build("# kleene-bridge-build: 7\n"), build("kleene-bridge-build: x")), (0, 7, 0));
    }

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
        let go = Interrupt::default();
        // Both hold the secret: the request is answered.
        let listener = listen();
        let port = listener.local_addr().unwrap().port();
        let ours = bridge(listener, "the secret of this person's kleene!!", json!({"ok": {"scene": "Scene"}}));
        let answer = LINK.ask(port, "the secret of this person's kleene!!", &json!({"op": "state"}), wait, &go);
        assert_eq!(answer, Ok(json!({"scene": "Scene"})));
        assert_eq!(ours.join().unwrap().unwrap()["op"], "state");
        // A program that listens on the port without the secret gets no request: kleene stops at its proof.
        let listener = listen();
        let port = listener.local_addr().unwrap().port();
        let other = bridge(listener, "another secret, of some other program", json!({"ok": {}}));
        assert_eq!(
            LINK.ask(port, "the secret of this person's kleene!!", &json!({"op": "run", "code": "x"}), wait, &go),
            Err(Refused::Stranger)
        );
        assert_eq!(other.join().unwrap(), None, "nothing was asked of it");
        // The bridge's own failure is said as it is; a port nothing listens on is nothing.
        let listener = listen();
        let port = listener.local_addr().unwrap().port();
        bridge(listener, "the secret of this person's kleene!!", json!({"error": "RuntimeError: no 3D viewport"}));
        assert_eq!(
            LINK.ask(port, "the secret of this person's kleene!!", &json!({"op": "look"}), wait, &go),
            Err(Refused::Failed("RuntimeError: no 3D viewport".into()))
        );
        let free = listen().local_addr().unwrap().port();
        assert_eq!(
            LINK.ask(free, "the secret of this person's kleene!!", &json!({"op": "state"}), wait, &go),
            Err(Refused::Nothing)
        );
    }
}
