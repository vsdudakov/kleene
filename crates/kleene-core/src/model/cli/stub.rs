//! The step's tools as an MCP server an agent can list (HTTP on a port of
//! this computer alone). It runs nothing. For one model call, a call that
//! reaches it is answered as taken by the harness, which reads the call from
//! the agent's own output. For a session ([`serve_held`]), a call is handed to
//! the harness and held open until the harness gives its result, which goes
//! back to the agent as the tool's own: the agent goes on in the same turn.

use crate::model::images;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

const TAKEN: &str = "Taken by the harness, which runs it and gives you its result in your next call. Stop now.";
const MOST_BODY: usize = 8 << 20;
/// How often the answer to a held call says that it is still to come. (An agent gives up on a call that says
/// nothing for a while of its own, whatever time it gives a tool: Claude Code 2.1.358 after 300 s, "sent no response
/// or progress for 300s; aborting", and a command of six minutes, or an agent waited for, came back to its model as
/// a failed call, to be made again or asked about in steps.)
const BEAT: Duration = if cfg!(test) { Duration::from_millis(50) } else { Duration::from_secs(20) };
/// What is written between two events of a streamed answer, to say so: a comment, which its reader passes over.
const STILL: &str = ": the harness is still at work on it\n\n";

/// The address of the stub MCP server on `port`.
pub fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

/// Serves until it is dropped.
pub struct Stub {
    port: u16,
    closed: Arc<AtomicBool>,
}

impl Stub {
    /// The local port the stub listens on.
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
        // (The listener waits in `accept`: a connection lets it see it is closed.)
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// A call of the agent's, held open until the harness answers it.
pub struct Held {
    pub name: String,
    pub arguments: Value,
    answer: mpsc::Sender<String>,
    expired: Arc<AtomicBool>,
}

impl Held {
    /// Gives the call its result: the agent reads it as the tool's.
    pub fn answer(self, result: String) {
        let _ = self.answer.send(result);
    }

    /// The agent was told to end its turn without the result: it waits no more ([`serve_held`]'s `patience`).
    pub fn expired(&self) -> bool {
        self.expired.load(Ordering::Relaxed)
    }
}

/// What the agent is told of a call that outlasted its patience.
const LATER: &str = "This call goes on in the harness, and its result comes to you in your next input. End your turn \
now: say nothing and call nothing more.";

/// `tools` as MCP has them: `{name, description, inputSchema}`.
pub fn serve(tools: Vec<Value>) -> std::io::Result<Stub> {
    start(tools, None)
}

/// The tools of a session: each call comes out of the receiver, held, for the harness to run and answer. An agent
/// that gives up on a call after a while of its own is told before then (`patience`) to end its turn, and the call
/// is [`Held::expired`]. With `pictures`, the pictures a result names go with its text, as MCP's image blocks.
pub fn serve_held(
    tools: Vec<Value>,
    patience: Option<Duration>,
    pictures: bool,
) -> std::io::Result<(Stub, mpsc::Receiver<Held>)> {
    let (calls, held) = mpsc::channel();
    Ok((start(tools, Some((calls, patience, pictures)))?, held))
}

type Calls = (mpsc::Sender<Held>, Option<Duration>, bool);

/// Starts the stub on a free local port, a thread for each connection; with `calls`, tool calls are held for the
/// harness.
///
/// # Errors
///
/// When no local port can be opened.
fn start(tools: Vec<Value>, calls: Option<Calls>) -> std::io::Result<Stub> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let closed = Arc::new(AtomicBool::new(false));
    let (tools, stop) = (Arc::new(tools), Arc::clone(&closed));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Ok(stream) = stream else { continue };
            let (tools, stop, calls) = (Arc::clone(&tools), Arc::clone(&stop), calls.clone());
            std::thread::spawn(move || {
                let _ = connection(stream, &tools, &stop, calls.as_ref());
            });
        }
    });
    Ok(Stub { port, closed })
}

/// One connection, a request after another for as long as the agent keeps it.
fn connection(stream: TcpStream, tools: &[Value], closed: &AtomicBool, calls: Option<&Calls>) -> std::io::Result<()> {
    // (A session's agent waits on the harness between its calls, as long as the harness works.)
    stream.set_read_timeout(if calls.is_some() { None } else { Some(Duration::from_secs(30)) })?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut out = stream;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || closed.load(Ordering::Relaxed) {
            break;
        }
        let method = line.split(' ').next().unwrap_or_default().to_string();
        let (mut length, mut streams) = (0usize, false);
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let header = line.trim_end();
            if header.is_empty() {
                break;
            }
            let Some((name, value)) = header.split_once(':') else { continue };
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("accept") {
                streams = value.to_ascii_lowercase().contains("text/event-stream");
            }
        }
        if length > MOST_BODY {
            respond(&mut out, "413 Payload Too Large", None)?;
            break;
        }
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body)?;
        match method.as_str() {
            "POST" => match serde_json::from_slice::<Value>(&body) {
                // (A held call's answer may be minutes away: it is begun at once and kept alive until it comes.)
                Ok(message) if streams && calls.is_some() && held(&message) => {
                    write!(out, "HTTP/1.1 200 OK\r\n{STREAM}\r\n")?;
                    out.flush()?;
                    // (Progress, where the agent asked for it by a token: what it counts as the call being alive.)
                    let token = &message["params"]["_meta"]["progressToken"];
                    let mut beats = 0u64;
                    let mut beat = || {
                        beats += 1;
                        let progress = json!({"jsonrpc": "2.0", "method": "notifications/progress",
                            "params": {"progressToken": token, "progress": beats}});
                        let said = if token.is_null() {
                            STILL.into()
                        } else {
                            format!("event: message\ndata: {progress}\n\n")
                        };
                        chunk(&mut out, &said).is_ok()
                    };
                    let result = answer(&message, tools, calls, &mut beat).unwrap_or_default();
                    chunk(&mut out, &format!("event: message\ndata: {result}\n\n"))?;
                    out.write_all(b"0\r\n\r\n")?;
                    out.flush()?;
                }
                Ok(message) => match answer(&message, tools, calls, &mut || true) {
                    Some(result) => respond(&mut out, "200 OK", Some(&result.to_string()))?,
                    None => respond(&mut out, "202 Accepted", None)?,
                },
                Err(_) => respond(&mut out, "400 Bad Request", None)?,
            },
            // (No stream of the server's own to listen to; a session ended is ended.)
            "DELETE" => respond(&mut out, "200 OK", None)?,
            _ => respond(&mut out, "405 Method Not Allowed", None)?,
        }
    }
    let _ = out.shutdown(Shutdown::Both);
    Ok(())
}

/// Writes one HTTP response, its body JSON when there is one.
///
/// # Errors
///
/// When the connection cannot be written.
fn respond(out: &mut TcpStream, status: &str, body: Option<&str>) -> std::io::Result<()> {
    let body = body.unwrap_or_default();
    let kind = if body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
    write!(out, "HTTP/1.1 {status}\r\n{kind}Content-Length: {}\r\n\r\n{body}", body.len())?;
    out.flush()
}

/// The headers of an answer that comes as a stream of events, in chunks, on a connection that is kept.
const STREAM: &str = "Content-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\n";

/// Whether `message` is a call of a tool, whose answer a session holds until the harness gives it.
fn held(message: &Value) -> bool {
    message["method"] == "tools/call" && message.get("id").is_some()
}

/// Writes `text` as one chunk of a streamed answer.
///
/// # Errors
///
/// When the connection cannot be written: the agent reads it no more.
fn chunk(out: &mut TcpStream, text: &str) -> std::io::Result<()> {
    write!(out, "{:x}\r\n{text}\r\n", text.len())?;
    out.flush()
}

/// The answer to one JSON-RPC message; none to a notification. While a held call's result is waited for, `beat`
/// is asked every [`BEAT`] to say so to the agent: false when the agent reads it no more.
fn answer(message: &Value, tools: &[Value], calls: Option<&Calls>, beat: &mut dyn FnMut() -> bool) -> Option<Value> {
    let id = message.get("id")?.clone();
    let result = match message["method"].as_str().unwrap_or_default() {
        "tools/call" if let Some((calls, patience, pictures)) = calls => {
            let (answer, result) = mpsc::channel();
            let params = &message["params"];
            let expired = Arc::new(AtomicBool::new(false));
            let held = Held {
                name: params["name"].as_str().unwrap_or_default().to_string(),
                arguments: if params["arguments"].is_null() { json!({}) } else { params["arguments"].clone() },
                answer,
                expired: Arc::clone(&expired),
            };
            // (A session the harness let go of answers nothing more: the call was not run.)
            let gone = "Not run: the harness ended the session.";
            let started = std::time::Instant::now();
            let text = if calls.send(held).is_err() {
                Err(gone)
            } else {
                loop {
                    let left = patience.map(|patience| patience.saturating_sub(started.elapsed()));
                    match result.recv_timeout(left.map_or(BEAT, |left| left.min(BEAT))) {
                        Ok(text) => break Ok(text),
                        Err(mpsc::RecvTimeoutError::Disconnected) => break Err(gone),
                        Err(mpsc::RecvTimeoutError::Timeout) if left.is_some_and(|left| left <= BEAT) => {
                            expired.store(true, Ordering::Relaxed);
                            break Ok(LATER.into());
                        }
                        // (An agent that reads the answer no more waits for no result: its session is let go.)
                        Err(mpsc::RecvTimeoutError::Timeout) if !beat() => {
                            expired.store(true, Ordering::Relaxed);
                            break Err(gone);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            };
            let failed = text.is_err();
            let text = text.unwrap_or_else(String::from);
            let mut content = vec![json!({"type": "text", "text": text})];
            if *pictures {
                for path in images::shown(&text) {
                    if let Ok(bytes) = std::fs::read(&path) {
                        let (data, kind) = (images::base64(&bytes), images::media_type(&path));
                        content.push(json!({"type": "image", "data": data, "mimeType": kind}));
                    }
                }
            }
            json!({"content": content, "isError": failed})
        }
        "initialize" => json!({
            "protocolVersion": message["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "kleene", "version": env!("CARGO_PKG_VERSION")},
        }),
        "tools/list" => json!({"tools": tools}),
        "tools/call" => json!({"content": [{"type": "text", "text": TAKEN}], "isError": false}),
        "ping" => json!({}),
        _ => {
            return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}}));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(port: u16, body: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn the_tools_are_listed_and_a_call_is_taken_not_run() {
        let stub = serve(vec![json!({"name": "read", "description": "", "inputSchema": {"type": "object"}})]).unwrap();
        let started = post(
            stub.port(),
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
        );
        assert!(started.starts_with("HTTP/1.1 200") && started.contains("2025-11-25"));
        assert!(
            post(stub.port(), r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).starts_with("HTTP/1.1 202")
        );
        assert!(post(stub.port(), r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).contains(r#""name":"read""#));
        assert!(
            post(stub.port(), r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read"}}"#)
                .contains("Taken by the harness")
        );
        assert!(post(stub.port(), r#"{"jsonrpc":"2.0","id":3,"method":"server/discover"}"#).contains("-32601"));
    }

    #[test]
    fn a_session_s_call_is_held_until_the_harness_answers_it() {
        let tools = vec![json!({"name": "read", "inputSchema": {"type": "object"}})];
        let (stub, calls) = serve_held(tools, None, false).unwrap();
        let port = stub.port();
        let asked = std::thread::spawn(move || {
            post(
                port,
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read","arguments":{"path":"a"}}}"#,
            )
        });
        let held = calls.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((held.name.as_str(), held.arguments["path"].as_str()), ("read", Some("a")));
        held.answer("fn main() {}".into());
        let said = asked.join().unwrap();
        assert!(said.contains("fn main() {}") && said.contains(r#""isError":false"#), "{said}");
        drop(calls);
        let gone = post(port, r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"read"}}"#);
        assert!(gone.contains("Not run") && gone.contains(r#""isError":true"#), "{gone}");
    }

    /// As an agent's client asks: it takes the answer as a stream of events too.
    fn post_streaming(port: u16, body: &str) -> TcpStream {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: x\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream
    }

    #[test]
    fn a_held_call_s_answer_begins_at_once_and_says_it_is_still_to_come_until_it_comes() {
        let tools = vec![json!({"name": "shell", "inputSchema": {"type": "object"}})];
        let (stub, calls) = serve_held(tools, None, false).unwrap();
        let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"shell"}}"#;
        let mut stream = post_streaming(stub.port(), call);
        stream.shutdown(Shutdown::Write).unwrap();
        let held = calls.recv_timeout(Duration::from_secs(5)).unwrap();
        std::thread::sleep(BEAT * 4);
        held.answer("built".into());
        let mut said = String::new();
        stream.read_to_string(&mut said).unwrap();
        assert!(said.starts_with("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream"), "{said}");
        let (waited, answered) = said.split_once("event: message\ndata: ").expect(&said);
        assert!(waited.matches(STILL).count() >= 2, "{said}");
        let answer: Value = serde_json::from_str(answered.lines().next().unwrap()).unwrap();
        assert_eq!((&answer["id"], &answer["result"]["content"][0]["text"]), (&json!(2), &json!("built")));
        assert!(said.ends_with("\n\n\r\n0\r\n\r\n"), "{said:?}");
        // (An agent that asked for progress is told it, under its token.)
        let asked = r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"shell","_meta":{"progressToken":"t7"}}}"#;
        let mut stream = post_streaming(stub.port(), asked);
        stream.shutdown(Shutdown::Write).unwrap();
        let held = calls.recv_timeout(Duration::from_secs(5)).unwrap();
        std::thread::sleep(BEAT * 3);
        held.answer("built".into());
        said.clear();
        stream.read_to_string(&mut said).unwrap();
        assert!(
            said.contains(r#""method":"notifications/progress","params":{"progress":1,"progressToken":"t7"}"#),
            "{said}"
        );
        assert!(said.contains(r#""id":4"#) && !said.contains(STILL), "{said}");
        // (What is not a held call is answered as before, whole.)
        let mut listed = post_streaming(stub.port(), r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#);
        listed.shutdown(Shutdown::Write).unwrap();
        said.clear();
        listed.read_to_string(&mut said).unwrap();
        assert!(said.contains("Content-Type: application/json") && said.contains(r#""name":"shell""#), "{said}");
    }

    #[test]
    fn a_held_call_whose_agent_went_away_is_expired() {
        let tools = vec![json!({"name": "shell", "inputSchema": {"type": "object"}})];
        let (stub, calls) = serve_held(tools, None, false).unwrap();
        let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"shell"}}"#;
        let stream = post_streaming(stub.port(), call);
        let held = calls.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!held.expired());
        drop(stream);
        let started = std::time::Instant::now();
        while !held.expired() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(BEAT);
        }
        assert!(held.expired());
    }

    #[test]
    fn a_call_that_outlasts_the_agent_s_patience_tells_it_to_end_its_turn() {
        let tools = vec![json!({"name": "shell", "inputSchema": {"type": "object"}})];
        let (stub, calls) = serve_held(tools, Some(Duration::from_millis(200)), false).unwrap();
        let said = post(stub.port(), r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"shell"}}"#);
        assert!(said.contains("End your turn now") && said.contains(r#""isError":false"#), "{said}");
        assert!(calls.recv_timeout(Duration::from_secs(5)).unwrap().expired());
    }

    #[test]
    fn a_picture_a_result_names_goes_with_it_as_an_image_block_where_pictures_are_asked() {
        let tmp = tempfile::tempdir().unwrap();
        let kept = tmp.path().join(".kleene/images");
        std::fs::create_dir_all(&kept).unwrap();
        let picture = kept.join(format!("{}.png", "d".repeat(24)));
        std::fs::write(&picture, "Man").unwrap();
        let result = format!("Looked at pic.png [[image:{}]]", picture.display());
        let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read"}}"#;
        for pictures in [true, false] {
            let tools = vec![json!({"name": "read", "inputSchema": {"type": "object"}})];
            let (stub, calls) = serve_held(tools, None, pictures).unwrap();
            let port = stub.port();
            let asked = std::thread::spawn(move || post(port, call));
            calls.recv_timeout(Duration::from_secs(5)).unwrap().answer(result.clone());
            let said = asked.join().unwrap();
            let body: Value = serde_json::from_str(&said[said.find("\r\n\r\n").unwrap() + 4..]).unwrap();
            let content = &body["result"]["content"];
            assert_eq!(content[0]["text"], result.as_str());
            if pictures {
                assert_eq!(content[1], json!({"type": "image", "data": "TWFu", "mimeType": "image/png"}));
            } else {
                assert_eq!(content.as_array().unwrap().len(), 1, "{content}");
            }
        }
    }
}
