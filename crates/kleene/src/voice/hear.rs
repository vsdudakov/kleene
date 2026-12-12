//! Speech to words: whisper.cpp's server (`whisper-server`) with
//! large-v3-turbo, kept running with the model in memory, asked over a
//! socket file (no port is opened; on Windows, which has none, over a port
//! of this computer alone). Nothing leaves this computer. The
//! language is Russian with English words of the trade in it; the prompt
//! names the words to expect.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const MODEL_FROM: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin";

pub struct Hearing {
    server: Child,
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
    pub fn start(model: &Path, dir: &Path) -> Result<Hearing, String> {
        if !model.is_file() {
            return Err(format!("no speech model: download {MODEL_FROM} to {}", model.display()));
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
            .args(["-l", "ru", "-t", "6", "-nt", "-sns", "-nf", "-bs", "5"])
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
        Ok(Hearing { server, socket, port })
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
            [("response_format", "json"), ("temperature", "0.0"), ("language", "ru"), ("prompt", prompt)]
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
