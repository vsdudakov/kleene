//! The step's tools as an MCP server an agent can list (HTTP on a port of
//! this computer alone, for the length of one model call). It runs nothing:
//! a call that reaches it is answered as taken by the harness, which reads
//! the call from the agent's own output.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const TAKEN: &str = "Taken by the harness, which runs it and gives you its result in your next call. Stop now.";
const MOST_BODY: usize = 8 << 20;

pub fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

/// Serves until it is dropped.
pub struct Stub {
    port: u16,
    closed: Arc<AtomicBool>,
}

impl Stub {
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

/// `tools` as MCP has them: `{name, description, inputSchema}`.
pub fn serve(tools: Vec<Value>) -> std::io::Result<Stub> {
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
            let (tools, stop) = (Arc::clone(&tools), Arc::clone(&stop));
            std::thread::spawn(move || {
                let _ = connection(stream, &tools, &stop);
            });
        }
    });
    Ok(Stub { port, closed })
}

/// One connection, a request after another for as long as the agent keeps it.
fn connection(stream: TcpStream, tools: &[Value], closed: &AtomicBool) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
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
                Ok(message) => match answer(&message, tools) {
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

fn respond(out: &mut TcpStream, status: &str, body: Option<&str>) -> std::io::Result<()> {
    let body = body.unwrap_or_default();
    let kind = if body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
    write!(out, "HTTP/1.1 {status}\r\n{kind}Content-Length: {}\r\n\r\n{body}", body.len())?;
    out.flush()
}

/// The answer to one JSON-RPC message; none to a notification.
fn answer(message: &Value, tools: &[Value]) -> Option<Value> {
    let id = message.get("id")?.clone();
    let result = match message["method"].as_str().unwrap_or_default() {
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
}
