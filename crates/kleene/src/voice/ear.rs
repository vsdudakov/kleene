//! The microphone and the speakers: an app of kleene's own (`mic.swift`,
//! built once into the cache; macOS asks for the microphone for it, not for
//! the terminal), started here and talked to over a local socket. The sound
//! it plays is taken out of what it hears by macOS, so the voice does not
//! hear itself.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SOURCE: &str = include_str!("mic.swift");
const NAME: &str = "Kleene Voice";
const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.kleene.voice</string>
<key>CFBundleName</key><string>Kleene Voice</string>
<key>CFBundleExecutable</key><string>voice</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1</string>
<key>LSUIElement</key><true/>
<key>NSMicrophoneUsageDescription</key><string>Kleene listens to the microphone to hear a model's name and write down what is said after it. The sound is not kept and does not leave this computer.</string>
</dict></plist>
"#;

/// What the app says.
pub enum FromEar {
    /// The microphone: mono 16 kHz, every 20 ms.
    Mic(Vec<f32>),
    /// All that was given to play has been played.
    Played,
    Gone(String),
}

pub struct Ear {
    stream: Mutex<TcpStream>,
}

/// Runs a command to its end, `what` naming it in the error.
///
/// # Errors
///
/// The command could not start, or failed: the last line of what it said.
pub(super) fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("{what}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    Err(format!("{what} failed: {}", said.lines().last().unwrap_or_default()))
}

/// The app in `dir`, built when it is not there or its source has changed.
pub fn built(dir: &Path) -> Result<PathBuf, String> {
    let app = dir.join(format!("{NAME}.app"));
    // (The source it was built from, kept beside it: outside the app, whose signature seals what is in it.)
    let stamp = dir.join("mic.built.swift");
    if app.is_dir() && std::fs::read_to_string(&stamp).is_ok_and(|kept| kept == SOURCE) {
        return Ok(app);
    }
    if !cfg!(target_os = "macos") {
        return Err("the voice needs macOS (its microphone is an app of the system's sound)".into());
    }
    let io = |e: std::io::Error| format!("cannot build the microphone's app: {e}");
    // (Built in a folder of its own and then put in place: another kleene may be building it, or using the one
    // there.)
    std::fs::create_dir_all(dir).map_err(io)?;
    let work = dir.join(format!(".mic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    let made = work.join(format!("{NAME}.app"));
    std::fs::create_dir_all(made.join("Contents/MacOS")).map_err(io)?;
    let source = work.join("mic.swift");
    std::fs::write(&source, SOURCE).map_err(io)?;
    run(
        Command::new("swiftc")
            .args(["-O", "-suppress-warnings"])
            .arg(&source)
            .arg("-o")
            .arg(made.join("Contents/MacOS/voice")),
        "swiftc (xcode-select --install)",
    )?;
    std::fs::write(made.join("Contents/Info.plist"), PLIST).map_err(io)?;
    run(Command::new("codesign").args(["--force", "-s", "-"]).arg(&made), "codesign")?;
    let _ = std::fs::remove_file(&stamp);
    let _ = std::fs::remove_dir_all(&app);
    std::fs::rename(&made, &app).map_err(io)?;
    let _ = std::fs::remove_dir_all(&work);
    // (Written last: a build cut short is built again.)
    std::fs::write(&stamp, SOURCE).map_err(io)?;
    Ok(app)
}

/// Sixteen random bytes the microphone's app is started with, to know its connection from another's.
///
/// # Errors
///
/// `/dev/urandom` could not be read.
fn token() -> std::io::Result<[u8; 16]> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Reads one message of the microphone's app: its kind, then a body of the length given.
///
/// # Errors
///
/// The stream closed or could not be read.
fn frame(stream: &mut TcpStream) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    stream.read_exact(&mut head)?;
    let mut body = vec![0u8; u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize];
    stream.read_exact(&mut body)?;
    Ok((head[0], body))
}

/// Opens the microphone and the speakers; `on` is called with what the app
/// says, from a thread of its own. Returns once the app hears (the
/// microphone allowed, the sound started).
pub fn open(app: &Path, mut on: impl FnMut(FromEar) + Send + 'static) -> Result<Ear, String> {
    let io = |e: std::io::Error| format!("the microphone's app: {e}");
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(io)?;
    let port = listener.local_addr().map_err(io)?.port();
    let token = token().map_err(io)?;
    let hex = token.iter().fold(String::new(), |hex, b| hex + &format!("{b:02x}"));
    // (`open`: the app is then its own, and macOS asks for the microphone for it.)
    run(
        Command::new("open").args(["-n", "-g"]).arg(app).args(["--args", "--port", &port.to_string(), "--token", &hex]),
        "starting the microphone's app",
    )?;
    listener.set_nonblocking(true).map_err(io)?;
    let until = Instant::now() + Duration::from_secs(90);
    let mut stream = loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).map_err(io)?;
                stream.set_read_timeout(Some(Duration::from_secs(5))).map_err(io)?;
                let mut said = [0u8; 16];
                if stream.read_exact(&mut said).is_ok() && said == token {
                    break stream;
                }
                // (Not the app this one started.)
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() > until {
                    return Err("the microphone's app did not join in 90 s (was the microphone allowed?)".into());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(io(e)),
        }
    };
    stream.set_nodelay(true).map_err(io)?;
    // The person may be answering macOS's question about the microphone.
    stream.set_read_timeout(Some(Duration::from_secs(120))).map_err(io)?;
    loop {
        match frame(&mut stream).map_err(|_| "the microphone's app closed before it could hear".to_string())? {
            (b'R', _) => break,
            (b'E', why) => return Err(String::from_utf8_lossy(&why).into_owned()),
            _ => {}
        }
    }
    stream.set_read_timeout(None).map_err(io)?;
    let mut reading = stream.try_clone().map_err(io)?;
    std::thread::spawn(move || {
        loop {
            match frame(&mut reading) {
                Ok((b'M', body)) => {
                    on(FromEar::Mic(body.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()));
                }
                Ok((b'D', _)) => on(FromEar::Played),
                Ok((b'E', why)) => return on(FromEar::Gone(String::from_utf8_lossy(&why).into_owned())),
                Ok(_) => {}
                Err(_) => return on(FromEar::Gone("the microphone's app closed".into())),
            }
        }
    });
    Ok(Ear { stream: Mutex::new(stream) })
}

impl Ear {
    /// Sends one message to the microphone's app; a write that fails is dropped.
    fn send(&self, kind: u8, body: &[u8]) {
        if let Ok(mut stream) = self.stream.lock() {
            let mut head = vec![kind];
            head.extend_from_slice(&(body.len() as u32).to_le_bytes());
            let _ = stream.write_all(&head).and_then(|()| stream.write_all(body));
        }
    }

    /// Sound (mono, 48 kHz) after what is waiting.
    pub fn play(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let bytes: Vec<u8> = samples.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.send(b'P', &bytes);
    }

    /// Silence now: what is waiting is dropped.
    pub fn hush(&self) {
        self.send(b'S', &[]);
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        // (The socket closed, the app quits.)
        if let Ok(stream) = self.stream.lock() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}
