//! One connection to an MCP server: a program kleene starts (a message a line on its streams), or a server
//! running already at an address (each message a POST).
//!
//! A request waits for its answer. Meanwhile the server may send messages of its own: a notification (its
//! progress), or a request to kleene (to ask the person). Both go to the caller's [`Handler`].

use super::PROTOCOL;
use super::servers::Server;
use crate::interrupt::Interrupt;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The largest message either side may send.
const LARGEST: u64 = 8 * 1024 * 1024;
/// How long a call may take when the server's settings name no time.
pub const USUAL_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a server has to introduce itself and to list its tools, whatever its calls may take: a chat does not
/// begin until each server did, or is given up.
pub const STARTING: Duration = Duration::from_secs(30);
/// How long a server at an address has to take the connection.
const REACHING: Duration = Duration::from_secs(10);
/// The longest a person may take over the questions a server asks in one call, over HTTP.
const ASKED: Duration = Duration::from_hours(1);

/// What the caller does with the messages a server sends while it works.
pub trait Handler {
    /// A request of the server's (`elicitation/create`): the result to answer with, or an error.
    fn request(&mut self, method: &str, params: &Value) -> Result<Value, String>;
    /// A notification of the server's (`notifications/message`, `notifications/progress`).
    fn notify(&mut self, method: &str, params: &Value);
}

/// A handler that refuses every request and ignores every notification.
pub struct Ignore;

impl Handler for Ignore {
    fn request(&mut self, method: &str, _: &Value) -> Result<Value, String> {
        Err(format!("kleene does not answer {method} here"))
    }
    fn notify(&mut self, _: &str, _: &Value) {}
}

pub struct Connection {
    pub name: String,
    /// The server kleene started, in a process group of its own: stopped with all it started (a Blender, a
    /// browser, the program `npx` runs), and by [`crate::process::stop_all`] when kleene ends.
    child: Option<(Child, crate::process::AtWork)>,
    input: Sender<String>,
    output: Receiver<Result<Value, String>>,
    /// Broken: a request was stopped or timed out, or the server went away. Its effect is unknown; it is not used
    /// again: the next call is to a server started anew ([`super::McpTool`]).
    closed: bool,
    timeout: Duration,
    next_id: u64,
}

impl Connection {
    /// Starts or reaches the server and introduces kleene, which can ask the person for the server.
    pub fn open(server: &Server, root: &Path) -> Result<Connection, String> {
        let timeout = server.timeout.map_or(USUAL_TIMEOUT, Duration::from_secs);
        let (input, writes) = mpsc::channel::<String>();
        let (replies, output) = mpsc::sync_channel(64);
        let child = match &server.url {
            Some(url) => {
                over_http(url.clone(), server.headers.clone(), timeout, writes, replies);
                None
            }
            None => Some(over_streams(server, root, writes, replies)?),
        };
        let mut connection =
            Connection { name: server.name.clone(), child, input, output, closed: false, timeout, next_id: 0 };
        let hello = json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {"elicitation": {}},
            "clientInfo": {"name": "kleene", "version": env!("CARGO_PKG_VERSION")}
        });
        let starting = Interrupt::default().with_timeout(STARTING);
        connection.request("initialize", &hello, &starting, &mut Ignore)?;
        connection
            .input
            .send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string())
            .map_err(|e| e.to_string())?;
        Ok(connection)
    }

    /// Whether the connection is of no use any more: it was closed (the server did not answer in time, or broke
    /// off), or the server's process has ended since its last call. (Seen only at the next request, a server that
    /// died between two calls cost a call that failed before the one after started it anew.)
    pub fn is_closed(&mut self) -> bool {
        self.closed || self.child.as_mut().is_some_and(|(child, _)| !matches!(child.try_wait(), Ok(None)))
    }

    /// Sends a request and waits for its answer, handing what the server sends meanwhile to `handler`.
    pub fn request(
        &mut self,
        method: &str,
        params: &Value,
        interrupt: &Interrupt,
        handler: &mut dyn Handler,
    ) -> Result<Value, String> {
        if self.closed {
            return Err(format!("The MCP server {} is disconnected.", self.name));
        }
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let mut started = Instant::now();
        loop {
            if interrupt.is_raised() || started.elapsed() >= self.timeout {
                self.close();
                return Err(format!(
                    "MCP {method} of {} was stopped or timed out: its effect is unknown, check before trying again.",
                    self.name
                ));
            }
            let message = match self.output.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(message)) => message,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Ok(Err(e)) => {
                    self.close();
                    return Err(e);
                }
                Err(e) => {
                    self.close();
                    return Err(e.to_string());
                }
            };
            // The server's own request or notification, while ours waits.
            if let Some(asked) = message["method"].as_str() {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                match message.get("id") {
                    Some(their) => {
                        let asked_at = Instant::now();
                        let answer = match handler.request(asked, &params) {
                            Ok(result) => json!({"jsonrpc": "2.0", "id": their, "result": result}),
                            Err(e) => json!({"jsonrpc": "2.0", "id": their, "error": {"code": -32601, "message": e}}),
                        };
                        // (The person's time to answer is not the server's time to work: a call whose question
                        // waited longer than its limit was ended, and its server stopped, as soon as it was answered.)
                        started += asked_at.elapsed();
                        self.send(&answer)?;
                    }
                    None => handler.notify(asked, &params),
                }
                continue;
            }
            if message["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(error) = message.get("error") {
                return Err(format!("MCP {method}: {}", error["message"].as_str().unwrap_or("error")));
            }
            return message.get("result").cloned().ok_or_else(|| "The MCP answer has no result.".into());
        }
    }

    /// Sends the server one message, as a line.
    ///
    /// # Errors
    ///
    /// When the message is over 8 MiB, or the server reads no more.
    fn send(&mut self, message: &Value) -> Result<(), String> {
        let line = message.to_string();
        if line.len() as u64 > LARGEST {
            return Err("The MCP message is over 8 MiB.".into());
        }
        self.input.send(line).map_err(|e| e.to_string())
    }

    /// Stops the server's process and marks the connection closed.
    fn close(&mut self) {
        self.closed = true;
        // (Taken out once stopped: its number may be another process's later, which nothing here is to stop.)
        if let Some((mut child, at_work)) = self.child.take() {
            crate::process::kill_group(child.id(), &mut child);
            drop(at_work);
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.close();
    }
}

type Replies = mpsc::SyncSender<Result<Value, String>>;

/// A server kleene starts: a message a line on its streams.
fn over_streams(
    server: &Server,
    root: &Path,
    writes: Receiver<String>,
    replies: Replies,
) -> Result<(Child, crate::process::AtWork), String> {
    let mut command = Command::new(&server.command);
    crate::process::own_group(&mut command);
    let mut child = command
        .args(&server.args)
        .envs(server.env.iter().map(|(name, value)| (name, value)))
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start the MCP server {}: {e}", server.name))?;
    let at_work = crate::process::AtWork::new(child.id());
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let errors = replies.clone();
    std::thread::spawn(move || {
        for line in writes {
            if let Err(e) = writeln!(stdin, "{line}").and_then(|()| stdin.flush()) {
                let _ = errors.send(Err(e.to_string()));
                break;
            }
        }
    });
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut bytes = Vec::new();
            let message = match reader.by_ref().take(LARGEST).read_until(b'\n', &mut bytes) {
                Ok(0) => Err("The MCP server closed.".into()),
                Ok(_) if bytes.last() != Some(&b'\n') => Err("An MCP message is over 8 MiB or cut short.".into()),
                Ok(_) if bytes.iter().all(u8::is_ascii_whitespace) => continue,
                Ok(_) => serde_json::from_slice(&bytes).map_err(|e| format!("Not an MCP message: {e}")),
                Err(e) => Err(e.to_string()),
            };
            let failed = message.is_err();
            if replies.send(message).is_err() || failed {
                break;
            }
        }
    });
    Ok((child, at_work))
}

/// The message of an event of an event stream, as its lines come: the `data:` lines of one event are one message,
/// which the empty line after them ends. `None` until then.
fn event_data(line: &str, data: &mut String) -> Option<Result<Value, String>> {
    if let Some(more) = line.strip_prefix("data:") {
        if !data.is_empty() {
            data.push('\n');
        }
        data.push_str(more.strip_prefix(' ').unwrap_or(more));
        return None;
    }
    if !line.is_empty() {
        return None;
    }
    let whole = std::mem::take(data);
    (!whole.trim().is_empty()).then(|| serde_json::from_str(&whole).map_err(|e| format!("Not an MCP message: {e}")))
}

/// A server running already: each message a POST to its address (MCP's streamable HTTP), its session kept.
/// Each POST is on a thread of its own and an event stream is read as it comes: a request the server sends in the
/// stream of a call (a question for the person) is answered by a POST of its own while that stream stays open.
fn over_http(
    url: String,
    headers: Vec<(String, String)>,
    timeout: Duration,
    writes: Receiver<String>,
    replies: Replies,
) {
    let agent =
        // (The time a call may take is counted where it is waited for, without the time the person takes to answer
        // a server's question: here only what ends a stream nobody waits for any more.)
        ureq::AgentBuilder::new().timeout_connect(REACHING).timeout(timeout.max(Duration::from_secs(30)) + ASKED).build();
    let session: Arc<Mutex<Option<String>>> = Arc::default();
    std::thread::spawn(move || {
        let mut first = true;
        for line in writes {
            let mut request = agent
                .post(&url)
                .set("Content-Type", "application/json")
                .set("Accept", "application/json, text/event-stream")
                .set("MCP-Protocol-Version", PROTOCOL);
            for (name, value) in &headers {
                request = request.set(name, value);
            }
            if let Some(id) = &*session.lock().unwrap_or_else(PoisonError::into_inner) {
                request = request.set("Mcp-Session-Id", id);
            }
            // (Only a request is answered: a notification or an answer of ours is taken with 202.)
            let message = serde_json::from_str::<Value>(&line).unwrap_or_default();
            let asks = message.get("id").is_some() && message.get("method").is_some();
            // (The first message, `initialize`, is posted and read before any other: it names the session, if the
            // server keeps one. So is the word that follows it, that the session is begun: a server may refuse
            // what reaches it before that word.)
            let begins = message["method"] == "notifications/initialized";
            let (session, replies) = (Arc::clone(&session), replies.clone());
            let post = move || post_one(request, &line, asks, &session, &replies);
            if std::mem::take(&mut first) || begins {
                post();
            } else {
                std::thread::spawn(post);
            }
        }
    });
}

/// Posts one message and sends on what the server answers, message by message.
fn post_one(request: ureq::Request, line: &str, asks: bool, session: &Mutex<Option<String>>, replies: &Replies) {
    let answer = match request.send_string(line) {
        Ok(answer) => answer,
        Err(ureq::Error::Status(status, answer)) => {
            let said: String = answer.into_string().unwrap_or_default().chars().take(300).collect();
            let _ = replies.send(Err(format!("The MCP server answered {status}: {said}")));
            return;
        }
        Err(e) => {
            let _ = replies.send(Err(format!("The MCP server is unreachable: {e}")));
            return;
        }
    };
    if let Some(id) = answer.header("Mcp-Session-Id") {
        *session.lock().unwrap_or_else(PoisonError::into_inner) = Some(id.to_string());
    }
    let mut sent = false;
    if answer.content_type() == "text/event-stream" {
        let mut data = String::new();
        // (A stream that ends without the empty line after its last event has still said that event.)
        let lines = BufReader::new(answer.into_reader().take(LARGEST)).lines().chain([Ok(String::new())]);
        for line in lines {
            let message = match line {
                Ok(line) => event_data(line.trim_end_matches('\r'), &mut data),
                Err(e) => Some(Err(e.to_string())),
            };
            if let Some(message) = message {
                sent = true;
                if replies.send(message).is_err() {
                    return;
                }
            }
        }
    } else {
        let mut body = String::new();
        let message = match answer.into_reader().take(LARGEST).read_to_string(&mut body) {
            Ok(_) if body.trim().is_empty() => None,
            Ok(_) => Some(serde_json::from_str(&body).map_err(|e| format!("Not an MCP message: {e}"))),
            Err(e) => Some(Err(e.to_string())),
        };
        if let Some(message) = message {
            sent = true;
            let _ = replies.send(message);
        }
    }
    if asks && !sent {
        let _ = replies.send(Err("The MCP server sent no answer.".into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_in_events_is_read_from_its_data_lines() {
        let read = |lines: &[&str]| {
            let mut data = String::new();
            lines.iter().filter_map(|line| event_data(line, &mut data)).collect::<Vec<_>>()
        };
        assert_eq!(read(&["event: message", "data: {\"id\":1}", ""]), [Ok(json!({"id": 1}))]);
        // (Nothing is said before the event ends, and an event with no data says nothing.)
        assert_eq!(read(&["data: {\"id\":1}"]), []);
        assert_eq!(read(&["data:", "", ": a comment", ""]), []);
    }

    #[test]
    fn the_data_lines_of_one_event_are_one_message_and_each_event_its_own() {
        let mut data = String::new();
        let lines = ["data: {\"jsonrpc\":\"2.0\",", "data: \"id\":1,\"result\":{}}", "", "data: {\"id\":2}", ""];
        let read: Vec<_> = lines.iter().filter_map(|line| event_data(line, &mut data)).collect();
        assert_eq!(read, [Ok(json!({"jsonrpc": "2.0", "id": 1, "result": {}})), Ok(json!({"id": 2}))]);
    }
}
