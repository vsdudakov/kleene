//! Speech to words: whisper.cpp's server (`whisper-server`) with
//! large-v3-turbo, kept running with the model in memory, asked over a
//! socket file (no port is opened; on Windows, which has none, over a port
//! of this computer alone). Nothing leaves this computer. The
//! language is found from the speech itself unless the person pins one
//! (`KLEENE_VOICE_LANGUAGE`): one pinned is also what whisper writes in, so
//! English said under a pinned `ru` came out translated. The prompt names
//! the words of the trade to expect.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The recognition's model, as whisper.cpp publishes it (at the revision this was made with), by its size and SHA-256.
pub const MODEL: super::blue::File = super::blue::model(
    "ggml-large-v3-turbo.bin",
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo.bin",
    1_624_555_275,
    "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
);

/// What of the recognition's model is still to be fetched to `model`, in bytes: none for a model of the person's own
/// (`ours` false: `KLEENE_WHISPER_MODEL` names it), which is theirs to put there and never written over.
pub fn missing(model: &Path, ours: bool) -> u64 {
    let ours = ours && model.file_name().is_some_and(|n| n == MODEL.name());
    match model.parent() {
        Some(dir) if ours && !MODEL.kept(dir) => MODEL.size(),
        _ => 0,
    }
}

/// Whether kleene's recognition model is surely still to be fetched to `model`, by its size alone (quick: its
/// checksum is taken when the voice starts): its size in bytes, else 0.
pub fn absent(model: &Path, ours: bool) -> u64 {
    let ours = ours && model.file_name().is_some_and(|n| n == MODEL.name());
    match model.parent() {
        Some(dir) if ours && !MODEL.present(dir) => MODEL.size(),
        _ => 0,
    }
}

/// Fetches kleene's recognition model to `model` if it is not there; `progress` is told how much has come (0 to 1),
/// and the fetch stops when it answers false.
///
/// # Errors
/// It could not be fetched, or it is not the one expected.
pub fn fetch(model: &Path, progress: &mut dyn FnMut(f32) -> bool) -> Result<(), String> {
    if missing(model, true) == 0 {
        return Ok(());
    }
    MODEL.ensure(model.parent().unwrap_or(Path::new(".")), progress)
}

/// Whether whisper.cpp's server is on this computer, and how to get it if not.
pub fn server() -> Result<(), String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = std::env::split_paths(&path)
        .any(|dir| ["whisper-server", "whisper-server.exe"].iter().any(|n| dir.join(n).is_file()));
    if found { Ok(()) } else { Err(format!("the voice needs whisper.cpp's whisper-server: {INSTALL}")) }
}

pub struct Hearing {
    server: Child,
    /// What whisper is told the speech is in: `auto`, or a language's code (`ru`, `en`).
    language: String,
    #[cfg_attr(windows, allow(dead_code))]
    socket: PathBuf,
    #[cfg_attr(unix, allow(dead_code))]
    port: u16,
}

/// How to get whisper.cpp's server on this system.
const INSTALL: &str = if cfg!(target_os = "macos") {
    "brew install whisper-cpp"
} else if cfg!(windows) {
    "put whisper.cpp's whisper-server.exe on the PATH (github.com/ggml-org/whisper.cpp/releases)"
} else {
    "build whisper.cpp and put its whisper-server on the PATH (github.com/ggml-org/whisper.cpp)"
};

trait Line: Read + Write {}
impl<T: Read + Write> Line for T {}

fn wav16(samples: &[f32], rate: u32) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let mut b = Vec::with_capacity(44 + bytes as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + bytes).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&bytes.to_le_bytes());
    for x in samples {
        b.extend_from_slice(&((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    b
}

/// An HTTP answer's body, whether it came with its length or in chunks.
fn body(answer: &[u8]) -> Option<(u16, Vec<u8>)> {
    let split = answer.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&answer[..split]).to_lowercase();
    let status = head.split(' ').nth(1)?.parse().ok()?;
    let rest = &answer[split + 4..];
    if !head.contains("transfer-encoding: chunked") {
        return Some((status, rest.to_vec()));
    }
    let (mut out, mut at) = (Vec::new(), 0);
    // (An answer cut off after a chunk's data, the server gone: there is nothing past its end to read.)
    while let Some(end) = rest.get(at..).and_then(|left| left.windows(2).position(|w| w == b"\r\n")) {
        let size = usize::from_str_radix(String::from_utf8_lossy(&rest[at..at + end]).trim(), 16).ok()?;
        at += end + 2;
        if size == 0 || at + size > rest.len() {
            break;
        }
        out.extend_from_slice(&rest[at..at + size]);
        at += size + 2;
    }
    Some((status, out))
}

impl Hearing {
    /// Starts the server with `model` and waits until it listens (its socket in `dir`).
    pub fn start(model: &Path, dir: &Path, language: &str) -> Result<Hearing, String> {
        if !model.is_file() {
            return Err(format!("no speech model at {}", model.display()));
        }
        let socket = dir.join(format!("whisper-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        // (No socket files on Windows: a port of this computer alone, free a moment ago.)
        let port = if cfg!(windows) {
            let free = std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr());
            free.map_err(|e| format!("no free port for the recognition: {e}"))?.port()
        } else {
            0
        };
        let mut server = Command::new("whisper-server");
        server.arg("-m").arg(model);
        if cfg!(windows) {
            server.args(["--host", "127.0.0.1", "--port", &port.to_string()]);
        } else {
            server.arg("--host").arg(&socket);
        }
        let mut server = server
            .args(["-l", language, "-t", "6", "-nt", "-sns", "-nf", "-bs", "5"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("no whisper-server ({e}): {INSTALL}"))?;
        let until = Instant::now() + Duration::from_secs(60);
        let listens = || {
            if cfg!(windows) { std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() } else { socket.exists() }
        };
        while !listens() {
            if let Ok(Some(status)) = server.try_wait() {
                return Err(format!("whisper-server stopped ({status})"));
            }
            if Instant::now() > until {
                let _ = server.kill();
                return Err("whisper-server did not start in a minute".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(Hearing { server, language: language.to_string(), socket, port })
    }

    fn line(&self) -> std::io::Result<Box<dyn Line>> {
        let wait = Some(Duration::from_secs(120));
        #[cfg(unix)]
        {
            let stream = std::os::unix::net::UnixStream::connect(&self.socket)?;
            stream.set_read_timeout(wait)?;
            Ok(Box::new(stream))
        }
        #[cfg(not(unix))]
        {
            let stream = std::net::TcpStream::connect(("127.0.0.1", self.port))?;
            stream.set_read_timeout(wait)?;
            Ok(Box::new(stream))
        }
    }

    /// Mono 16 kHz to the text said ("" when nothing was).
    pub fn words(&mut self, samples: &[f32], prompt: &str) -> Result<String, String> {
        if let Ok(Some(status)) = self.server.try_wait() {
            return Err(format!("whisper-server stopped ({status})"));
        }
        let edge = format!("----kleene{:x}", std::process::id());
        let mut form = Vec::new();
        for (name, value) in
            [("response_format", "json"), ("temperature", "0.0"), ("language", &self.language), ("prompt", prompt)]
        {
            write!(form, "--{edge}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").ok();
        }
        write!(form, "--{edge}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n").ok();
        form.extend_from_slice(&wav16(samples, 16_000));
        write!(form, "\r\n--{edge}--\r\n").ok();
        let failed = |e: std::io::Error| format!("whisper: {e}");
        let mut stream = self.line().map_err(failed)?;
        write!(
            stream,
            "POST /inference HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: multipart/form-data; boundary={edge}\r\nContent-Length: {}\r\n\r\n",
            form.len()
        )
        .map_err(failed)?;
        stream.write_all(&form).map_err(failed)?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).map_err(failed)?;
        let (status, body) = body(&answer).ok_or("whisper: no answer")?;
        let text = String::from_utf8_lossy(&body);
        if status != 200 {
            return Err(format!("whisper: {}", text.chars().take(200).collect::<String>()));
        }
        let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("whisper: {e}"))?;
        Ok(json["text"].as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

impl Drop for Hearing {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_is_fetched_by_kleene_only_where_it_is_kleene_s() {
        let dir = tempfile::tempdir().unwrap();
        let default = dir.path().join("ggml-large-v3-turbo.bin");
        assert_eq!(missing(&default, true), MODEL.size(), "not there yet");
        assert_eq!(missing(&default, false), 0, "named by the person: theirs, never written over");
        assert_eq!(missing(&dir.path().join("my-own.bin"), true), 0);
        assert_eq!(absent(&default, true), MODEL.size());
        assert_eq!(absent(&default, false), 0);
        assert!(MODEL.size() > 1_000_000_000 && MODEL.name() == "ggml-large-v3-turbo.bin");
    }

    #[test]
    fn an_answer_s_body_is_read_with_its_length_or_in_chunks() {
        let plain = b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"text\":\"hi\"}";
        assert_eq!(body(plain), Some((200, b"{\"text\":\"hi\"}".to_vec())));
        let chunked =
            b"HTTP/1.1 500 Oops\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"te\r\n9\r\nxt\":\"hi\"}\r\n0\r\n\r\n";
        assert_eq!(body(chunked), Some((500, b"{\"text\":\"hi\"}".to_vec())));
        assert_eq!(wav16(&[0.0, 1.0, -2.0], 16_000).len(), 50);
    }

    #[test]
    fn an_answer_cut_off_after_a_chunk_s_data_is_read_as_far_as_it_came() {
        for cut in ["4\r\n{\"te", "4\r\n{\"te\r"] {
            let answer = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{cut}");
            assert_eq!(body(answer.as_bytes()), Some((200, b"{\"te".to_vec())), "{cut:?}");
        }
    }
}
