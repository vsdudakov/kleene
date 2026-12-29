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
        let mut length = 0usize;
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let header = line.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap_or(0);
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
                Ok(message) => match answer(&message, tools, calls) {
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

/// The answer to one JSON-RPC message; none to a notification.
fn answer(message: &Value, tools: &[Value], calls: Option<&Calls>) -> Option<Value> {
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
            let text = match (calls.send(held).is_ok(), patience) {
                (false, _) => Err("Not run: the harness ended the session."),
                (true, None) => result.recv().map_err(|_| "Not run: the harness ended the session."),
                (true, Some(patience)) => match result.recv_timeout(*patience) {
                    Ok(text) => Ok(text),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        expired.store(true, Ordering::Relaxed);
                        Ok(LATER.into())
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => Err("Not run: the harness ended the session."),
                },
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
