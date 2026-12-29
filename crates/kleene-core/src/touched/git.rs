//! What Git says of a project: the files it tracks, the ones it does not, and its filters.

use super::{MOST_WALKED, NOT_WALKED, attended, looked_at};
use crate::process;
use crate::sandbox::Sandbox;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;

/// Git in the project's folder. It runs programs of the repository's settings (filters, `core.fsmonitor`), which a
/// command may have written there: in the sandbox, when the commands are in one.
#[derive(Clone)]
pub(super) struct Git {
    pub(super) root: PathBuf,
    pub(super) sandbox: Option<Sandbox>,
}

/// The paths Git lists, ended by NUL.
pub(super) fn names(out: &[u8]) -> impl Iterator<Item = PathBuf> {
    out.split(|b| *b == 0).filter(|name| !name.is_empty()).map(path_of)
}

/// A path as Git printed it: its bytes as they are on Unix.
fn path_of(name: &[u8]) -> PathBuf {
    #[cfg(unix)]
    let name: OsString = std::os::unix::ffi::OsStringExt::from_vec(name.to_vec());
    #[cfg(not(unix))]
    let name: OsString = String::from_utf8_lossy(name).into_owned().into();
    PathBuf::from(name)
}

/// The files under `root`, with no Git to list them; none when there are too many.
pub(super) fn walk(root: &Path) -> Option<Vec<PathBuf>> {
    let (mut files, mut folders) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(root.join(&folder)) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let path = folder.join(&name);
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let name = name.to_string_lossy();
                if !name.starts_with('.') && !NOT_WALKED.contains(&name.as_ref()) {
                    folders.push(path);
                }
            } else {
                files.push(path);
            }
        }
        if files.len() > MOST_WALKED {
            return None;
        }
    }
    Some(files)
}

impl Git {
    /// A `git` command in the project that writes nothing, asks nobody and prints no errors.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = match &self.sandbox {
            Some(sandbox) => sandbox.program("git", args, &self.root),
            None => process::program("git", args, &self.root),
        };
        command.stderr(Stdio::null());
        process::own_group(&mut command);
        // (Not even the times in the index are written anew, and nobody is asked for a password.)
        command.env("GIT_OPTIONAL_LOCKS", "0").env("GIT_TERMINAL_PROMPT", "0");
        command
    }

    /// The settings that say how Git writes a file: its filters, and the ends of lines.
    pub(super) fn filters(&self) -> Option<Vec<u8>> {
        self.said(&["config", "-z", "--get-regexp", r"^(filter\.|core\.(autocrlf|eol|attributesfile)$)"])
    }

    /// What a Git command that only reads says; none when it fails.
    pub(super) fn said(&self, args: &[&str]) -> Option<Vec<u8>> {
        let mut child = self.command(args).stdin(Stdio::null()).stdout(Stdio::piped()).spawn().ok()?;
        let (mut from, mut out) = (child.stdout.take()?, Vec::new());
        let (status, _) = attended(child.id(), |alive| {
            let mut chunk = vec![0; 64 << 10];
            while let Ok(n) = from.read(&mut chunk)
                && n > 0
            {
                out.extend_from_slice(&chunk[..n]);
                let _ = alive.send(());
            }
            child.wait()
        });
        status.is_ok_and(|status| status.success()).then_some(out)
    }

    /// The files Git tracks or would add, each with its object when Git has it as it is now; none outside Git.
    pub(super) fn files(&self) -> Option<Vec<(PathBuf, Option<Box<str>>)>> {
        let (tracked, others, changed) = std::thread::scope(|scope| {
            let tracked = scope.spawn(|| self.said(&["ls-files", "-z", "--stage", "-v"]));
            let others = scope.spawn(|| self.said(&["ls-files", "-z", "--others", "--exclude-standard"]));
            let changed = self.said(&["diff-files", "-z", "--name-only", "--relative"]);
            (tracked.join().ok().flatten(), others.join().ok().flatten(), changed)
        });
        let (tracked, others, changed) = (tracked?, others?, changed?);
        let changed: HashSet<PathBuf> = names(&changed).collect();
        let mut files = HashMap::new();
        // (`H 100644 <object> 0<tab><path>`. Another letter than H: a file Git was told not to look at, or in conflict.)
        for line in tracked.split(|b| *b == 0) {
            let Some(tab) = line.iter().position(|b| *b == b'\t') else { continue };
            let (path, about) = (path_of(&line[tab + 1..]), String::from_utf8_lossy(&line[..tab]));
            let about: Vec<&str> = about.split(' ').collect();
            let [tag, _, object, stage] = about[..] else { continue };
            let clean = tag == "H" && stage == "0" && !line.contains(&b'\n') && !changed.contains(&path);
            files.insert(path, clean.then(|| object.into()));
        }
        files.extend(names(&others).map(|path| (path, None)));
        Some(files.into_iter().filter(|(path, _)| looked_at(path)).collect())
    }

    /// Gives `each` the bytes of each file (its path, its object, its length in the project), by its place in
    /// `wanted`; none for one Git does not give with that length.
    pub(super) fn objects(&self, wanted: &[(&Path, &str, u64)], mut each: impl FnMut(usize, Option<Vec<u8>>)) {
        if wanted.is_empty() {
            return;
        }
        // (Git finds a path's filters, as for line ends, by its name from the repository's root.)
        let prefix = self.said(&["rev-parse", "--show-prefix"]).unwrap_or_default();
        let prefix = path_of(prefix.strip_suffix(b"\n").unwrap_or(&prefix));
        let mut next = 0;
        while next < wanted.len() {
            let mut command = self.command(&["cat-file", "--batch", "--filters", "--buffer"]);
            let Ok(mut child) = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn() else {
                (next..wanted.len()).for_each(|i| each(i, None));
                return;
            };
            let (mut to, from) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
            let mut from = BufReader::new(from);
            let group = child.id();
            let work = |alive: &mpsc::Sender<()>| {
                std::thread::scope(|scope| {
                    let (rest, prefix) = (&wanted[next..], &prefix);
                    scope.spawn(move || {
                        let mut asked = Vec::new();
                        for (path, object, _) in rest {
                            asked.extend_from_slice(object.as_bytes());
                            asked.push(b' ');
                            asked.extend_from_slice(prefix.join(path).as_os_str().as_encoded_bytes());
                            asked.push(b'\n');
                        }
                        let _ = to.write_all(&asked);
                    });
                    // (The length Git says is that before its filters: the file's own is what is read. When Git
                    // gives another, where the next one begins is not known, and Git is asked again from there.)
                    for (_, object, len) in rest {
                        let mut said = String::new();
                        let there = from.read_line(&mut said).is_ok() && said.starts_with(&format!("{object} blob "));
                        let mut bytes = vec![0; *len as usize + 1];
                        let whole = there && from.read_exact(&mut bytes).is_ok() && bytes.pop() == Some(b'\n');
                        each(next, whole.then_some(bytes));
                        next += 1;
                        let _ = alive.send(());
                        if !whole {
                            break;
                        }
                    }
                    process::kill_group(group, &mut child);
                });
            };
            let ((), silent) = attended(group, work);
            // (Asked again, it would be silent as long for each file left.)
            if silent {
                (next..wanted.len()).for_each(|i| each(i, None));
                return;
            }
        }
    }
}
