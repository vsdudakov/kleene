//! `read`, `edit` and `write`: the file tools.
//!
//! A change is written whole or not at all: beside the file first, then renamed over it. A new file never
//! replaces one that took its name meanwhile.

use super::edit::{Applied, apply_edit, apply_loosely, nearest_excerpt};
use super::{Diff, Effect, Outcome, Place, Spec, Tool, View, object, text};
use crate::frontend::Frontend;
use crate::model::images;
use crate::paths::{contained, controlled};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;

/// The largest file `read` shows; a bigger one is read in ranges.
const LARGEST: u64 = 2 * 1024 * 1024;

/// The most lines one `read` shows.
const MOST_LINES: usize = 2000;

pub struct Read;
pub struct Edit;
pub struct Write;

impl Tool for Read {
    fn fork(&self) -> Option<Box<dyn Tool>> {
        Some(Box::new(Read))
    }

    fn spec(&self) -> Spec {
        Spec {
            name: "read".into(),
            label: "Read".into(),
            description: "Read a file, its lines numbered. A picture (PNG, JPEG, GIF, WebP) is shown to you. \
                For a part of a long file give `start` (the first line, from 1) and `count`."
                .into(),
            parameters: object(
                json!({"path": {"type": "string"}, "start": {"type": "integer", "minimum": 1},
                       "count": {"type": "integer", "minimum": 1}}),
                &["path"],
            ),
            effect: Effect::Observe,
            subject: Some("path".into()),
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let (path, full) = match contained(&place.root, text(args, "path")) {
            Ok(found) => found,
            Err(why) => return Outcome::failed(why),
        };
        let Ok(meta) = fs::metadata(&full) else { return Outcome::failed(format!("No file {path}.")) };
        if !meta.is_file() {
            return Outcome::failed(format!("{path} is not a file."));
        }
        if images::named(&path) {
            return look(&place.root, &path, &full);
        }
        let number = |key: &str| args.get(key).and_then(Value::as_u64).map(|n| n as usize);
        let part = number("start").is_some() || number("count").is_some();
        if meta.len() > LARGEST && !part {
            return Outcome::failed(format!(
                "{path} is {} bytes: read it with `grep`, or in parts with `start` and `count`.",
                meta.len()
            ));
        }
        let start = number("start").unwrap_or(1).max(1);
        let count = number("count").unwrap_or(MOST_LINES).min(MOST_LINES);
        // (Line by line, only the part asked for kept: a large file is read in parts.)
        let (mut wanted, mut all, mut kept, mut uncounted) = (Vec::new(), 0usize, 0u64, false);
        let file = match fs::File::open(&full) {
            Ok(file) => file,
            Err(e) => return Outcome::failed(format!("{path}: {e}")),
        };
        let mut file = io::BufReader::new(file);
        let mut line = Vec::new();
        loop {
            // (No more of a line is held than may be shown: one of a gigabyte is passed over piece by piece.)
            line.clear();
            match io::BufRead::read_until(&mut io::Read::take(&mut file, LARGEST + 1), b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => return Outcome::failed(format!("{path}: {e}")),
            }
            let mut ended = line.last() == Some(&b'\n');
            if ended {
                line.pop();
            }
            all += 1;
            if all % 4096 == 0 && place.interrupt.is_raised() {
                return Outcome::failed("Stopped.");
            }
            // (Of a large file the lines after those asked for are not counted: it is read no further.)
            if all >= start.saturating_add(count) && meta.len() > LARGEST {
                uncounted = true;
                all -= 1;
                break;
            }
            let asked = all >= start && all < start.saturating_add(count);
            kept += if asked { line.len() as u64 } else { 0 };
            if asked && kept > LARGEST {
                return Outcome::failed(format!("{path}: these lines are over {LARGEST} bytes: read fewer."));
            }
            if asked {
                let line = String::from_utf8_lossy(&line);
                wanted.push(line.strip_suffix('\r').unwrap_or(&line).to_string());
            }
            // (The rest of a line longer than that, to its end.)
            ended |= (line.len() as u64) <= LARGEST;
            while !ended {
                if place.interrupt.is_raised() {
                    return Outcome::failed("Stopped.");
                }
                line.clear();
                match io::BufRead::read_until(&mut io::Read::take(&mut file, LARGEST), b'\n', &mut line) {
                    Ok(0) => break,
                    Ok(_) => ended = line.last() == Some(&b'\n'),
                    Err(e) => return Outcome::failed(format!("{path}: {e}")),
                }
            }
        }
        if start > all.max(1) {
            return Outcome::failed(format!("{path} has {all} lines."));
        }
        let end = (start - 1 + count).min(all);
        let width = end.to_string().len();
        let mut shown = String::new();
        for (i, line) in wanted.iter().enumerate() {
            let _ = writeln!(shown, "{:>width$} | {line}", start + i);
        }
        if uncounted {
            shown.push_str(&format!("… more lines: read on with start={}\n", end + 1));
        } else if end < all {
            shown.push_str(&format!("… {} more lines: read on with start={}\n", all - end, end + 1));
        }
        let summary = format!("Read {} lines", end + 1 - start);
        Outcome::done(if shown.is_empty() { "(empty file)".into() } else { shown }, View::Summary(summary))
    }
}

/// A picture, shown to the model: the result names a copy the model's provider takes.
fn look(root: &Path, path: &str, full: &Path) -> Outcome {
    match images::keep(root, full) {
        Ok(picture) => Outcome::done(
            format!(
                "{path}: a {} picture, {}x{} px.\n{}",
                picture.format,
                picture.width,
                picture.height,
                picture.marker()
            ),
            View::Summary(format!("Looked at {path}")),
        ),
        Err(why) => Outcome::failed(format!("{path}: {why}")),
    }
}

impl Tool for Edit {
    fn spec(&self) -> Spec {
        Spec {
            name: "edit".into(),
            label: "Update".into(),
            description: "Replace text in a file. `old` is copied exactly from the file and occurs in it once; \
                `new` takes its place."
                .into(),
            parameters: object(
                json!({"path": {"type": "string"}, "old": {"type": "string"}, "new": {"type": "string"}}),
                &["path", "old", "new"],
            ),
            effect: Effect::Change,
            subject: Some("path".into()),
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let (path, full) = match writable(&place.root, text(args, "path")) {
            Ok(found) => found,
            Err(why) => return Outcome::refused(why),
        };
        let (old, new) = (text(args, "old"), text(args, "new"));
        // (A pipe or a device is no file: reading one waits for whoever writes it, for ever.)
        if fs::metadata(&full).is_ok_and(|meta| !meta.is_file()) {
            return Outcome::failed(format!("{path} is not a file."));
        }
        let Ok(mut before) = fs::read_to_string(&full) else { return Outcome::failed(format!("No file {path}.")) };
        let applied = loop {
            let applied = match edited(&path, &before, old, new) {
                Ok(applied) => applied,
                Err(why) => return Outcome::failed(why),
            };
            // (Saved by an editor or another agent since it was read: the edit is made anew in what is there now,
            // so that theirs is not written over.)
            match fs::read_to_string(&full) {
                Ok(now) if now != before => before = now,
                _ => break applied,
            }
        };
        if let Err(e) = replace_whole(&full, &applied.text) {
            return Outcome::failed(format!("{path} could not be written: {e}"));
        }
        let diff = Diff { path: path.clone(), first_line: applied.line, removed: lines(old), added: lines(new) };
        Outcome::done(format!("Edited {path} at line {}.", applied.line), View::Diff(diff))
    }
}

/// `before`, the text of `path`, with `old` replaced by `new`; else why it is not, for the model.
fn edited(path: &str, before: &str, old: &str, new: &str) -> Result<Applied, String> {
    match apply_edit(before, old, new) {
        Ok(applied) => Ok(applied),
        Err(0) => apply_loosely(before, old, new).ok_or_else(|| {
            let near = nearest_excerpt(before, old).map(|e| format!(" The closest lines:\n{e}"));
            format!("`old` is not in {path}.{}", near.unwrap_or_default())
        }),
        Err(n) => Err(format!("`old` occurs {n} times in {path}: give more of the text around it.")),
    }
}

impl Tool for Write {
    fn spec(&self) -> Spec {
        Spec {
            name: "write".into(),
            label: "Write".into(),
            description: "Create a new file with this content. An existing file is changed with `edit`.".into(),
            parameters: object(
                json!({"path": {"type": "string"}, "content": {"type": "string"}}),
                &["path", "content"],
            ),
            effect: Effect::Change,
            subject: Some("path".into()),
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let (path, full) = match writable(&place.root, text(args, "path")) {
            Ok(found) => found,
            Err(why) => return Outcome::refused(why),
        };
        let content = text(args, "content");
        if let Some(dir) = full.parent()
            && let Err(e) = fs::create_dir_all(dir)
        {
            return Outcome::failed(format!("{path}: {e}"));
        }
        match publish_new(&full, content) {
            Ok(()) => {
                let diff = Diff { path: path.clone(), first_line: 1, removed: Vec::new(), added: lines(content) };
                Outcome::done(format!("Wrote {path}."), View::Diff(diff))
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                Outcome::failed(format!("{path} already exists: change it with `edit`."))
            }
            Err(e) => Outcome::failed(format!("{path} could not be written: {e}")),
        }
    }
}

/// `path` inside the project and outside the agent's control folders.
pub(crate) fn writable(root: &Path, path: &str) -> Result<(String, std::path::PathBuf), String> {
    let (path, full) = contained(root, path)?;
    if controlled(root, &path) {
        return Err(format!("{path} is in a folder no tool writes (.git, .kleene)."));
    }
    Ok((path, full))
}

/// A text as its lines.
fn lines(text: &str) -> Vec<String> {
    text.lines().map(String::from).collect()
}

/// An empty file beside `target`, with the mode a plain create gives; removed when dropped unless published.
fn beside(target: &Path) -> io::Result<tempfile::NamedTempFile> {
    let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let mut builder = tempfile::Builder::new();
    builder.prefix(".kleene-").suffix(".tmp");
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    builder.tempfile_in(dir)
}

/// A new file at `full`: written beside it, then given its name by a hard link, which refuses a name taken.
fn publish_new(full: &Path, content: &str) -> io::Result<()> {
    let mut staged = beside(full)?;
    staged.write_all(content.as_bytes())?;
    staged.flush()?;
    match fs::hard_link(staged.path(), full) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        // A file system with no hard links: create the file itself, still refusing a taken name.
        Err(_) => {
            let mut file = fs::OpenOptions::new().write(true).create_new(true).open(full)?;
            file.write_all(content.as_bytes()).and_then(|()| file.flush()).inspect_err(|_| {
                let _ = fs::remove_file(full);
            })
        }
    }
}

/// `content` in place of the file at `full` (the file a link leads to), with its permissions: all or nothing.
fn replace_whole(full: &Path, content: &str) -> io::Result<()> {
    let real = full.canonicalize()?;
    let permissions = fs::metadata(&real)?.permissions();
    // A file this process may not write is refused, as a write in place would be.
    drop(fs::OpenOptions::new().write(true).open(&real)?);
    let mut staged = beside(&real)?;
    staged.write_all(content.as_bytes())?;
    staged.flush()?;
    fs::set_permissions(staged.path(), permissions)?;
    staged.persist(&real).map(drop).map_err(|e| e.error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{budget::Budget, interrupt::Interrupt};

    fn place(root: &Path) -> Place {
        Place {
            root: root.to_path_buf(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        }
    }

    #[test]
    fn a_file_is_read_numbered_and_in_parts() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), "one\ntwo\nthree\n").unwrap();
        let all = Read.call(&json!({"path": "a.txt"}), &place(tmp.path()), &crate::frontend::Nobody);
        assert_eq!(all.for_model, "1 | one\n2 | two\n3 | three\n");
        let part =
            Read.call(&json!({"path": "a.txt", "start": 2, "count": 1}), &place(tmp.path()), &crate::frontend::Nobody);
        assert_eq!(part.for_model, "2 | two\n… 1 more lines: read on with start=3\n");
        assert!(!Read.call(&json!({"path": "../x"}), &place(tmp.path()), &crate::frontend::Nobody).ok);
    }

    #[test]
    fn a_large_file_is_read_in_parts() {
        let tmp = tempfile::tempdir().unwrap();
        let line = "x".repeat(99);
        let text = format!("{line}\n").repeat(30_000);
        fs::write(tmp.path().join("big.log"), text).unwrap();
        let at = place(tmp.path());
        assert!(!Read.call(&json!({"path": "big.log"}), &at, &crate::frontend::Nobody).ok);
        let part = Read.call(&json!({"path": "big.log", "start": 29_999, "count": 1}), &at, &crate::frontend::Nobody);
        assert_eq!(part.for_model, format!("29999 | {line}\n… more lines: read on with start=30000\n"));
    }

    #[test]
    fn an_edit_changes_the_one_place_and_a_write_never_replaces_a_file() {
        let tmp = tempfile::tempdir().unwrap();
        let at = place(tmp.path());
        assert!(Write.call(&json!({"path": "src/a.rs", "content": "let x = 1;\n"}), &at, &crate::frontend::Nobody).ok);
        assert!(
            !Write.call(&json!({"path": "src/a.rs", "content": "other"}), &at, &crate::frontend::Nobody).ok,
            "it is there now"
        );
        assert!(Edit.call(&json!({"path": "src/a.rs", "old": "1", "new": "2"}), &at, &crate::frontend::Nobody).ok);
        assert_eq!(fs::read_to_string(tmp.path().join("src/a.rs")).unwrap(), "let x = 2;\n");
        let missed = Edit.call(&json!({"path": "src/a.rs", "old": "let y", "new": ""}), &at, &crate::frontend::Nobody);
        assert!(!missed.ok && missed.for_model.contains("not in src/a.rs"));
    }

    #[test]
    fn the_control_folders_are_never_written() {
        let tmp = tempfile::tempdir().unwrap();
        let outcome = Write.call(
            &json!({"path": ".git/hooks/pre-commit", "content": "x"}),
            &place(tmp.path()),
            &crate::frontend::Nobody,
        );
        assert!(outcome.refused);
        assert!(!tmp.path().join(".git").exists());
    }

    #[cfg(unix)]
    #[test]
    fn an_edited_file_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("run.sh");
        fs::write(&file, "echo 1\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            Edit.call(&json!({"path": "run.sh", "old": "1", "new": "2"}), &place(tmp.path()), &crate::frontend::Nobody)
                .ok
        );
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o755);
    }
}
