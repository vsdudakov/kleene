//! The pipes of an agent's program, read and written beside the work: its input written by one thread, what it
//! writes on its error output collected by another, and its output given line by line through a channel by a
//! third. A call of its own, a session and a search all start their program this way.

use super::POLL;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long a program that closed its output has to end by itself.
const LEAVING: Duration = Duration::from_secs(5);

/// A started program's three pipes.
pub(super) struct Pipes {
    /// Its input: none once it is closed.
    pub stdin: Arc<Mutex<Option<ChildStdin>>>,
    /// What it wrote on its error output, whole once it has closed it.
    pub said: Arc<Mutex<String>>,
    /// Its output, a line at a time; disconnected when it has closed it.
    pub lines: mpsc::Receiver<String>,
    /// The thread that writes its input.
    pub writer: std::thread::JoinHandle<()>,
}

/// Takes the pipes of `child` and writes `input` to it. (Written beside the reading: a long transcript does not
/// fit a pipe.) Its input is closed after that, which is the end of the request to a program that takes no more;
/// with `keep_open` it stays open for what is said next.
pub(super) fn pipe(child: &mut Child, input: String, keep_open: bool) -> Pipes {
    let stdin = Arc::new(Mutex::new(child.stdin.take()));
    let pipe = Arc::clone(&stdin);
    let writer = std::thread::spawn(move || {
        let Ok(mut pipe) = pipe.lock() else { return };
        let written = pipe.as_mut().is_some_and(|to| to.write_all(input.as_bytes()).and_then(|()| to.flush()).is_ok());
        if !(written && keep_open) {
            *pipe = None;
        }
    });
    let said = Arc::new(Mutex::new(String::new()));
    if let Some(mut stderr) = child.stderr.take() {
        let said = Arc::clone(&said);
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            if let Ok(mut said) = said.lock() {
                *said = text;
            }
        });
    }
    let (tx, lines) = mpsc::channel::<String>();
    if let Some(stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    Pipes { stdin, said, lines, writer }
}

/// Waits for a program that closed its output to end, as one on its way out does at once; one that lives on
/// (its output closed, itself hung) is stopped, with all it started.
fn leave(child: &mut Child, group: u32) {
    let until = Instant::now() + LEAVING;
    while !matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
        if Instant::now() >= until {
            crate::process::kill_group(group, child);
            return;
        }
        std::thread::sleep(POLL);
    }
}

/// What a program that closed its output wrote on its way out, which says why: its last lines, once it has ended.
pub(super) fn last_words(child: &mut Child, group: u32, said: &Mutex<String>) -> String {
    leave(child, group);
    std::thread::sleep(POLL);
    let said = said.lock().map(|s| s.clone()).unwrap_or_default();
    let last: Vec<&str> = said.trim().lines().rev().take(6).collect();
    let last = last.into_iter().rev().collect::<Vec<_>>().join("\n");
    if last.is_empty() { "it ended without an answer".to_string() } else { last }
}
