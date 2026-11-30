//! Running a program with a timeout and an interrupt: the one place that
//! spawns processes (the check, `shell`, `ast-index`).

use crate::interrupt::Interrupt;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Output kept from one process; the rest is dropped.
const KEPT_BYTES: usize = 4 << 20;
const POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Exited(i32),
    Signalled,
    TimedOut,
    Interrupted,
}

#[derive(Debug)]
pub struct Output {
    pub ended: Ended,
    /// Standard output and error, in the order they arrived.
    pub text: String,
}

impl Output {
    pub fn success(&self) -> bool {
        self.ended == Ended::Exited(0)
    }

    /// How it ended, in words, for a person or the model.
    pub fn status(&self) -> String {
        match self.ended {
            Ended::Exited(code) => format!("exit code {code}"),
            Ended::Signalled => "killed by a signal".into(),
            Ended::TimedOut => "timed out".into(),
            Ended::Interrupted => "interrupted".into(),
        }
    }
}

/// `sh -c command` in `root`.
pub fn shell(command: &str, root: &Path) -> Command {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command).current_dir(root);
    cmd
}

/// A program with its arguments in `root`, no shell between.
pub fn program(name: &str, args: &[&str], root: &Path) -> Command {
    let mut cmd = Command::new(name);
    cmd.args(args).current_dir(root);
    cmd
}

/// Runs `cmd` to its end, its timeout, or the interrupt, whichever is first.
/// The process gets a group of its own so everything it started is stopped too.
pub fn run(mut cmd: Command, timeout: Duration, interrupt: &Interrupt) -> std::io::Result<Output> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    let mut child = cmd.spawn()?;
    let sink = Arc::new(Mutex::new(Vec::new()));
    let readers: Vec<_> = [
        child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
        child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    .map(|stream| collect(stream, Arc::clone(&sink)))
    .collect();
    let started = Instant::now();
    let ended = loop {
        if let Some(status) = child.try_wait()? {
            break status.code().map_or(Ended::Signalled, Ended::Exited);
        }
        let stop = if interrupt.is_raised() {
            Some(Ended::Interrupted)
        } else if started.elapsed() > timeout {
            Some(Ended::TimedOut)
        } else {
            None
        };
        if let Some(stop) = stop {
            kill_group(child.id());
            let _ = child.wait();
            break stop;
        }
        thread::sleep(POLL);
    };
    for reader in readers {
        let _ = reader.join();
    }
    let bytes = sink.lock().map(|b| b.clone()).unwrap_or_default();
    Ok(Output { ended, text: String::from_utf8_lossy(&bytes).into_owned() })
}

fn collect(mut stream: Box<dyn Read + Send>, sink: Arc<Mutex<Vec<u8>>>) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = stream.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if let Ok(mut kept) = sink.lock() {
                let room = KEPT_BYTES.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..n.min(room)]);
            }
        }
    })
}

fn kill_group(pid: u32) {
    let _ = Command::new("kill")
        .args(["-9", &format!("-{pid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_both_streams_and_the_exit_code() {
        let out = run(shell("echo out; echo err >&2; exit 3", Path::new(".")), Duration::from_secs(5), &Interrupt::default())
            .unwrap();
        assert_eq!(out.ended, Ended::Exited(3));
        assert!(out.text.contains("out") && out.text.contains("err"));
    }

    #[test]
    fn stops_at_the_timeout() {
        let out = run(shell("sleep 5", Path::new(".")), Duration::from_millis(100), &Interrupt::default()).unwrap();
        assert_eq!(out.ended, Ended::TimedOut);
    }
}
