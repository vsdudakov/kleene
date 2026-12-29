//! A connection to a model's server that whoever waits for the answer can cut.
//!
//! ```text
//!   the request ──► 127.0.0.1:<a port of this call's own> ──► the server
//!                              │
//!                           Relay::cut: both ends closed at once
//! ```
//!
//! The request itself is read on a thread that cannot be stopped while the server says nothing. A stop left it there,
//! and the connection open: a local server went on with the prompt nobody waited for, and the next request stood
//! behind it. Sent through here, the connection is closed the moment the answer is not wanted, and the server sees
//! it. Only a plain `http://` endpoint goes through, as a local server is: an `https://` one is sent to as it was.

use std::io::{self, ErrorKind};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// How long the server has to take the connection.
const REACHING: Duration = Duration::from_secs(10);

/// The way of one request through here, until it is cut.
#[derive(Clone, Default)]
pub(super) struct Relay(Arc<Mutex<Ends>>);

#[derive(Default)]
struct Ends {
    cut: bool,
    /// The connections of the request: to the server, and from what sends the request.
    streams: Vec<TcpStream>,
    /// Where the request's connections are waited for, until the cut.
    waiting: Option<SocketAddr>,
}

impl Relay {
    /// Both ends, locked; a lock poisoned by a panic is taken all the same.
    fn ends(&self) -> std::sync::MutexGuard<'_, Ends> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Connects to the server of `url`: the address to send the request to in its place, and the `Host` to name.
    /// None for an address that does not go through here; an error when the server cannot be reached.
    pub(super) fn to(&self, url: &str) -> io::Result<Option<(String, String)>> {
        let Some((host, path)) = plain(url) else { return Ok(None) };
        let Ok(listener) = TcpListener::bind("127.0.0.1:0") else { return Ok(None) };
        let here = listener.local_addr()?;
        let ported = host.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_ok());
        let address = if ported { host.to_string() } else { format!("{host}:80") };
        let mut first = Some(reach(&address)?);
        // (Under the lock the cut takes: it either finds the listener to wake, or is seen here.)
        let mut ends = self.ends();
        if ends.cut {
            return Err(io::Error::new(ErrorKind::Interrupted, "stopped"));
        }
        ends.streams.extend(first.as_ref().and_then(|server| server.try_clone().ok()));
        ends.waiting = Some(here);
        drop(ends);
        let relay = self.clone();
        std::thread::spawn(move || {
            // (The request's connection, and any it makes after it, as when the server sends it elsewhere on itself:
            // each to a connection of its own to the server, until the cut.)
            while let Ok((client, _)) = listener.accept() {
                if relay.ends().cut {
                    break;
                }
                let server = first.take().map_or_else(|| reach(&address), Ok);
                let _ = client.set_nonblocking(false);
                let Ok(server) = server else { continue };
                if !(relay.keep(&client) && relay.keep(&server)) {
                    break;
                }
                let (Ok(from_client), Ok(to_server)) = (client.try_clone(), server.try_clone()) else { continue };
                std::thread::spawn(move || pump(from_client, to_server));
                std::thread::spawn(move || pump(server, client));
            }
        });
        Ok(Some((format!("http://{here}/{path}"), host.to_string())))
    }

    /// Keeps a connection to close at the cut: false, and it is closed, when the cut came already.
    fn keep(&self, stream: &TcpStream) -> bool {
        let mut ends = self.ends();
        match stream.try_clone() {
            Ok(kept) if !ends.cut => {
                ends.streams.push(kept);
                true
            }
            _ => {
                let _ = stream.shutdown(Shutdown::Both);
                false
            }
        }
    }

    /// Closes the request's connections: the answer is not wanted any more, or is whole.
    pub(super) fn cut(&self) {
        let mut ends = self.ends();
        ends.cut = true;
        for stream in ends.streams.drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
        // (A request that never came is not waited for.)
        if let Some(waiting) = ends.waiting.take() {
            drop(ends);
            let _ = TcpStream::connect_timeout(&waiting, Duration::from_millis(200));
        }
    }
}

/// A connection to the server at `address`, the first of its addresses that takes one.
fn reach(address: &str) -> io::Result<TcpStream> {
    let mut failed = io::Error::new(ErrorKind::NotFound, "no address");
    for at in address.to_socket_addrs()? {
        match TcpStream::connect_timeout(&at, REACHING) {
            Ok(server) => {
                let _ = server.set_nodelay(true);
                return Ok(server);
            }
            Err(e) => failed = e,
        }
    }
    Err(failed)
}

/// The host (with its port, if it names one) and the path of a plain `http://` address; none for any other.
fn plain(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("http://")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    (!host.is_empty() && !host.contains('@')).then_some((host, path))
}

/// Passes on what one end says to the other, until either closes.
fn pump(mut from: TcpStream, mut to: TcpStream) {
    let _ = io::copy(&mut from, &mut to);
    let _ = (to.shutdown(Shutdown::Write), from.shutdown(Shutdown::Read));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_address_goes_through() {
        assert_eq!(plain("http://localhost:8080/v1/chat/completions"), Some(("localhost:8080", "v1/chat/completions")));
        assert_eq!(plain("http://[::1]:1234"), Some(("[::1]:1234", "")));
        assert_eq!(plain("https://api.openai.com/v1"), None);
        assert_eq!(plain("http://user:key@host/v1"), None);
        assert!(Relay::default().to("https://api.openai.com/v1").unwrap().is_none());
    }
}
