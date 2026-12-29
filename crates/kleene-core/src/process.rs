//! Running a program with a timeout and an interrupt: the one place that
//! spawns processes (the check, `shell`, `ast-index`).

use crate::interrupt::Interrupt;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// An executable with literal argv; model-authored code is never interpolated
/// into a shell command. The display form is for permission prompts and logs.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgramCommand {
    pub program: String,
    pub args: Vec<String>,
}
impl ProgramCommand {
    /// The command as one shell line, each word quoted when it needs it.
    pub fn display(&self) -> String {
        /// A word as the shell reads it back: in single quotes unless it is plain.
        fn quote(value: &str) -> String {
            if !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || "_./-".contains(c)) {
                value.into()
            } else {
                format!("'{}'", value.replace('\'', "'\\''"))
            }
        }
        std::iter::once(&self.program).chain(&self.args).map(|s| quote(s)).collect::<Vec<_>>().join(" ")
    }
    /// The command ready to start in `root`, inside `sandbox` when there is one.
    pub fn build(&self, root: &Path, sandbox: Option<&crate::sandbox::Sandbox>) -> Command {
        let args: Vec<_> = self.args.iter().map(String::as_str).collect();
        match sandbox {
            Some(sandbox) => sandbox.program(&self.program, &args, root),
            None => program(&self.program, &args, root),
        }
    }
}

/// Output kept from one process; the rest is dropped.
const KEPT_BYTES: usize = 4 << 20;
const POLL: Duration = Duration::from_millis(25);
/// The first look at a process that still runs comes this soon, and each next one twice as late, up to [`POLL`]: a
/// command of a few milliseconds is not waited for a whole one.
const FIRST_POLL: Duration = Duration::from_millis(1);
/// What a running command printed last, for whoever watches it: so many lines, out of so many of its last bytes,
/// told at most so often.
const NEWS_LINES: usize = 15;
const NEWS_BYTES: usize = 8 << 10;
const NEWS_EVERY: Duration = Duration::from_millis(400);

/// The newest output of a process (of all of it, past what is kept too) and how many bytes it has printed.
#[derive(Default)]
struct Newest {
    bytes: Vec<u8>,
    printed: u64,
}

impl Newest {
    /// Takes in what was printed, keeping only the last `NEWS_BYTES`.
    fn add(&mut self, chunk: &[u8]) {
        self.printed += chunk.len() as u64;
        self.bytes.extend_from_slice(chunk);
        let over = self.bytes.len().saturating_sub(NEWS_BYTES);
        self.bytes.drain(..over);
    }

    /// The last `NEWS_LINES` lines that are not blank.
    fn lines(&self) -> Vec<String> {
        let text = String::from_utf8_lossy(&self.bytes);
        let mut lines: Vec<String> =
            text.lines().rev().filter(|l| !l.trim().is_empty()).take(NEWS_LINES).map(String::from).collect();
        lines.reverse();
        lines
    }
}

/// The news of a running process's output: its last lines, when it has printed more since they were last asked for.
pub struct News {
    newest: Arc<Mutex<Newest>>,
    told: std::cell::Cell<(Instant, u64)>,
}

impl News {
    /// The newest lines printed, at most once per `NEWS_EVERY` and only when something new came.
    pub fn lines(&self) -> Option<Vec<String>> {
        let (when, printed) = self.told.get();
        if when.elapsed() < NEWS_EVERY {
            return None;
        }
        let newest = self.newest.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if newest.printed == printed {
            return None;
        }
        self.told.set((Instant::now(), newest.printed));
        Some(newest.lines())
    }
}

/// How long output may stay open after the process exited.
const DRAIN_GRACE: Duration = Duration::from_millis(500);
/// Between SIGTERM and SIGKILL.
const TERM_GRACE: Duration = Duration::from_millis(100);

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
    /// Whether it exited with code 0.
    pub fn success(&self) -> bool {
        self.ended == Ended::Exited(0)
    }

    /// How it ended, in words, for a person or the model.
    pub fn status(&self) -> String {
        match self.ended {
            Ended::Exited(141) => "exit code 141 (a pipe closed by its reader, as `| head` does: not a failure)".into(),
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
    own_scratch(&mut cmd);
    cmd
}

/// A program with its arguments in `root`, no shell between.
pub fn program(name: &str, args: &[&str], root: &Path) -> Command {
    let mut cmd = Command::new(name);
    cmd.args(args).current_dir(root);
    own_scratch(&mut cmd);
    cmd
}

/// Gives a command this session's scratch folder as its `TMPDIR`, when there is one.
pub(crate) fn own_scratch(cmd: &mut Command) {
    if let Some(dir) = scratch() {
        cmd.env("TMPDIR", dir);
    }
}

/// This program's folder for scratch files, made when first asked for and removed by [`remove_scratch`].
static SCRATCH: Mutex<Option<tempfile::TempDir>> = Mutex::new(None);

/// Where the commands kleene runs keep scratch files (their `TMPDIR`): a folder of this program's own, so that two
/// kleene at once never write over each other's files, as two would in `/tmp`.
pub fn scratch() -> Option<PathBuf> {
    let mut scratch = SCRATCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if scratch.is_none() {
        *scratch = tempfile::Builder::new().prefix("kleene-").tempdir().ok();
    }
    scratch.as_ref().map(|dir| dir.path().to_path_buf())
}

/// Removes the folder of [`scratch`], with what is in it: when the program ends.
pub fn remove_scratch() {
    SCRATCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
}

/// Runs `cmd` to its end, its timeout, or the interrupt, whichever is first.
pub fn run(cmd: Command, timeout: Duration, interrupt: &Interrupt) -> std::io::Result<Output> {
    let mut running = start(cmd)?;
    loop {
        if let Some(out) = running.wait(Some(timeout), interrupt, &|| false)? {
            return Ok(out);
        }
    }
}

/// A process at work, and what it has said so far.
pub struct Running {
    child: std::process::Child,
    /// Its group: everything it started.
    group: u32,
    sink: Arc<Mutex<Vec<u8>>>,
    newest: Arc<Mutex<Newest>>,
    /// Each of its outputs tells here that it closed; and how many are open.
    finished: mpsc::Receiver<()>,
    open: usize,
    /// [`Running::wait`] saw its end, or stopped it.
    ended: bool,
    _at_work: AtWork,
}

/// Dropped while it still runs (whoever waited for it failed, or panicked), it is stopped with all it started:
/// nobody is left to stop it later.
impl Drop for Running {
    fn drop(&mut self) {
        if !self.ended {
            kill_group(self.group, &mut self.child);
        }
    }
}

/// Starts `cmd`. The process gets a group of its own so everything it started is stopped with it.
pub fn start(mut cmd: Command) -> std::io::Result<Running> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    own_group(&mut cmd);
    // (Started and written among those at work as one: the program told to end between the two would stop every
    // process but this one, which goes on in a group of its own.)
    let mut at_work = AT_WORK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut child = cmd.spawn()?;
    let group = child.id();
    at_work.insert(group);
    drop(at_work);
    let registered = AtWork(group);
    let sink = Arc::new(Mutex::new(Vec::new()));
    let newest = Arc::new(Mutex::new(Newest::default()));
    let (done, finished) = mpsc::channel();
    let mut open = 0;
    for stream in [
        child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
        child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        collect(stream, Arc::clone(&sink), Arc::clone(&newest), done.clone());
        open += 1;
    }
    Ok(Running { child, group, sink, newest, finished, open, ended: false, _at_work: registered })
}

/// The groups of the processes at work.
static AT_WORK: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

/// Stops every process still at work: when the program ends, or a command sent to the background would go on with
/// nobody to stop it.
pub fn stop_all() {
    for group in std::mem::take(&mut *AT_WORK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)) {
        signal_group(group, "KILL");
    }
}

/// A group among those [`stop_all`] stops, until it is dropped.
pub(crate) struct AtWork(u32);

impl AtWork {
    /// Counts the process group `group` among those at work.
    pub(crate) fn new(group: u32) -> AtWork {
        AT_WORK.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(group);
        AtWork(group)
    }
}

impl Drop for AtWork {
    fn drop(&mut self) {
        AT_WORK.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.0);
    }
}

impl Running {
    /// What it has said so far.
    pub fn said(&self) -> String {
        let bytes = self.sink.lock().map(|b| b.clone()).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// What it goes on to print, for whoever watches it run.
    pub fn news(&self) -> News {
        News { newest: Arc::clone(&self.newest), told: std::cell::Cell::new((Instant::now(), 0)) }
    }

    /// Waits for its end, `timeout` (none: however long it takes) or the interrupt, whichever is first; or until
    /// `let_go` says to wait no more: `None` then, and it goes on.
    /// The deadline and the interrupt hold while its output is drained as
    /// well: once the process exits, what it left running (and holding the
    /// output) gets `DRAIN_GRACE` within the deadline, then its group is stopped
    /// (SIGTERM, then SIGKILL), and what was collected is returned.
    pub fn wait(
        &mut self,
        timeout: Option<Duration>,
        interrupt: &Interrupt,
        let_go: &dyn Fn() -> bool,
    ) -> std::io::Result<Option<Output>> {
        let deadline = timeout.map(|timeout| Instant::now() + timeout);
        let stop_reason = || {
            if interrupt.is_raised() {
                Some(Ended::Interrupted)
            } else if deadline.is_some_and(|deadline| Instant::now() > deadline) {
                Some(Ended::TimedOut)
            } else {
                None
            }
        };
        let mut nap = FIRST_POLL;
        let mut ended = loop {
            if let Some(status) = self.child.try_wait()? {
                break status.code().map_or(Ended::Signalled, Ended::Exited);
            }
            if let Some(stop) = stop_reason() {
                stop_group(self.group, &mut self.child);
                break stop;
            }
            if let_go() {
                return Ok(None);
            }
            thread::sleep(nap);
            nap = (nap * 2).min(POLL);
        };
        self.ended = true;
        // Drain: the output closes when nothing holds it any more.
        let now = Instant::now();
        let grace = deadline.map_or(now + DRAIN_GRACE, |deadline| (now + DRAIN_GRACE).min(deadline.max(now)));
        while self.open > 0 {
            match self.finished.recv_timeout(POLL) {
                Ok(()) => self.open -= 1,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if self.open > 0 && (Instant::now() > grace || interrupt.is_raised()) {
                if interrupt.is_raised() {
                    ended = Ended::Interrupted;
                }
                stop_group(self.group, &mut self.child);
                // The pipes close as the group goes; a holder outside the group
                // (one that left it) is not waited for.
                let last = Instant::now() + Duration::from_millis(200);
                while self.open > 0 && Instant::now() < last {
                    if self.finished.recv_timeout(POLL).is_ok() {
                        self.open -= 1;
                    }
                }
                break;
            }
        }
        // Whatever the command left in its group goes with it.
        signal_group(self.group, "KILL");
        Ok(Some(Output { ended, text: self.said() }))
    }
}

/// Reads a command's output on a thread of its own: the newest for the news, the first `KEPT_BYTES` kept.
fn collect(
    mut stream: Box<dyn Read + Send>,
    sink: Arc<Mutex<Vec<u8>>>,
    newest: Arc<Mutex<Newest>>,
    done: mpsc::Sender<()>,
) {
    thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = stream.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if let Ok(mut newest) = newest.lock() {
                newest.add(&chunk[..n]);
            }
            if let Ok(mut kept) = sink.lock() {
                let room = KEPT_BYTES.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..n.min(room)]);
            }
        }
        let _ = done.send(());
    });
}

/// SIGTERM to the group, then SIGKILL to what is left after `TERM_GRACE`;
/// the process itself is reaped.
fn stop_group(group: u32, child: &mut std::process::Child) {
    signal_group(group, "TERM");
    let until = Instant::now() + TERM_GRACE;
    while Instant::now() < until && child.try_wait().ok().flatten().is_none() {
        thread::sleep(Duration::from_millis(10));
    }
    signal_group(group, "KILL");
    let _ = child.wait();
}

/// Ends a process group at once and reaps its leader: for a process whose
/// answer has been read and whose further work is not wanted.
pub(crate) fn kill_group(group: u32, child: &mut std::process::Child) {
    signal_group(group, "KILL");
    let _ = child.wait();
}

/// Gives the process `cmd` starts a group of its own, so that what it starts can be stopped with it.
pub(crate) fn own_group(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_PROCESS_GROUP
        cmd.creation_flags(0x0000_0200);
    }
}

/// Asks a process group to end (`TERM`) or ends it (`KILL`). (By the system's own call: a `kill` program started for
/// each signal was a process more at the end of every command.)
#[cfg(unix)]
pub(crate) fn signal_group(group: u32, signal: &str) {
    let signal = if signal == "KILL" { libc::SIGKILL } else { libc::SIGTERM };
    // (Group 0 is this program's own, and 1 every process there is: never signalled.)
    if let Ok(group) = libc::pid_t::try_from(group)
        && group > 1
    {
        // SAFETY: `killpg` takes two numbers and touches no memory; a group that is gone is an error it returns.
        unsafe {
            libc::killpg(group, signal);
        }
    }
}

/// Asks a process and all it started to end (`TERM`) or ends them (`KILL`): Windows has
/// no signals, and `taskkill /T` walks the tree.
#[cfg(windows)]
pub(crate) fn signal_group(group: u32, signal: &str) {
    let mut cmd = Command::new("taskkill");
    cmd.args(["/PID", &group.to_string(), "/T"]);
    if signal == "KILL" {
        cmd.arg("/F");
    }
    let _ = cmd.stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// A file's permission bits (what a snapshot keeps of it); where there are none, a plain file's.
pub fn mode_of(meta: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o777
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        0o644
    }
}

/// Gives a file the permission bits a snapshot kept of it; nothing where there are none.
pub fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

/// Writes a test's script and makes it runnable. Another process writes it: a file this one had open to write may be
/// held by a process another test starts at that moment, and Linux refuses to run it ("Text file busy").
#[cfg(all(test, unix))]
pub(crate) fn write_script(path: &Path, script: &str) {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"]).arg(path).stdin(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), script.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_keep_scratch_files_in_a_folder_of_this_program_s_own() {
        let root = tempfile::tempdir().unwrap();
        let dir = scratch().unwrap();
        assert!(dir.is_dir() && !dir.starts_with(root.path()));
        assert_eq!(scratch(), Some(dir.clone()), "one folder for the whole run");
        let out = run(shell("echo \"$TMPDIR\"", root.path()), Duration::from_secs(5), &Interrupt::default()).unwrap();
        assert_eq!(out.text.trim(), dir.to_string_lossy());
    }

    #[test]
    fn captures_both_streams_and_the_exit_code() {
        let out =
            run(shell("echo out; echo err >&2; exit 3", Path::new(".")), Duration::from_secs(5), &Interrupt::default())
                .unwrap();
        assert_eq!(out.ended, Ended::Exited(3));
        assert!(out.text.contains("out") && out.text.contains("err"));
    }

    #[test]
    fn a_process_dropped_while_it_runs_is_stopped() {
        // (Asked of its group itself: a search of the processes by their command lines missed it now and then, on a
        // computer at work.)
        let there = |group: u32| {
            let mut kill = Command::new("kill");
            kill.args(["-0", "--", &format!("-{group}")]).stdout(Stdio::null()).stderr(Stdio::null());
            kill.status().is_ok_and(|s| s.success())
        };
        let running = start(shell("sleep 7.33", Path::new("."))).unwrap();
        let group = running.group;
        assert!(there(group));
        drop(running);
        assert!(!there(group));
    }

    #[test]
    fn stops_at_the_timeout() {
        let out = run(shell("sleep 5", Path::new(".")), Duration::from_millis(100), &Interrupt::default()).unwrap();
        assert_eq!(out.ended, Ended::TimedOut);
    }

    fn alive(pattern: &str) -> bool {
        Command::new("pgrep").args(["-f", pattern]).stdout(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    #[test]
    fn a_child_left_holding_the_output_does_not_outlive_the_timeout() {
        let started = Instant::now();
        let out = run(shell("echo hi; sleep 7.31 &", Path::new(".")), Duration::from_millis(50), &Interrupt::default())
            .unwrap();
        assert!(started.elapsed() < Duration::from_millis(600), "took {:?}", started.elapsed());
        assert!(out.text.contains("hi"));
        thread::sleep(Duration::from_millis(100));
        assert!(!alive("sleep 7.31"), "the child left behind was stopped");
    }

    #[test]
    fn a_long_timeout_does_not_wait_for_a_child_left_behind() {
        let started = Instant::now();
        let out = run(shell("sleep 7.32 & echo done", Path::new(".")), Duration::from_secs(30), &Interrupt::default())
            .unwrap();
        assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
        assert_eq!(out.ended, Ended::Exited(0));
        thread::sleep(Duration::from_millis(100));
        assert!(!alive("sleep 7.32"));
    }

    #[test]
    fn an_interrupt_while_output_streams_returns_at_once() {
        let interrupt = Interrupt::default();
        let raiser = interrupt.clone();
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            raiser.raise();
        });
        let started = Instant::now();
        let out =
            run(shell("while true; do echo x; sleep 0.01; done", Path::new(".")), Duration::from_secs(30), &interrupt)
                .unwrap();
        t.join().unwrap();
        assert_eq!(out.ended, Ended::Interrupted);
        assert!(started.elapsed() < Duration::from_secs(1), "took {:?}", started.elapsed());
        assert!(out.text.contains('x'));
    }
}
