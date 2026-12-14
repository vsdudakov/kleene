//! `shell`: one command in the project's folder, with a timeout and the interrupt.

use super::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use crate::frontend::Frontend;
use crate::process;
use crate::sandbox::Sandbox;
use serde_json::{Value, json};
use std::time::Duration;

/// How long a command runs when the call names no time.
const USUAL: Duration = Duration::from_secs(120);
/// The longest a call may ask for.
const LONGEST: Duration = Duration::from_secs(600);

/// The shell, in the OS sandbox when the person asked for one.
pub struct Shell {
    pub sandbox: Option<Sandbox>,
}

impl Tool for Shell {
    fn spec(&self) -> Spec {
        Spec {
            name: "shell".into(),
            label: "Shell".into(),
            description:
                "Run a shell command in the project's folder: git, a build, a test, a program. Not for files: \
                          read one with `read`, change it with `edit`, create it with `write` (a file changed through \
                          the shell is one the person cannot rewind). `timeout` is in seconds (at most 600)."
                    .into(),
            parameters: object(json!({"command": {"type": "string"}, "timeout": {"type": "integer"}}), &["command"]),
            effect: Effect::Execute,
            subject: Some("command".into()),
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let command = text(args, "command").trim();
        if command.is_empty() {
            return Outcome::failed("Give `command`.");
        }
        // (A file read with `cat` is shown as `read` shows it, its lines numbered: a line the model cites is one
        // it saw numbered. A model told so in its prompt still read with `cat` and cited line 14 for line 16.)
        if let Some(paths) = plain_cat(command, &place.root) {
            return read_all(&paths, place);
        }
        let timeout = args.get("timeout").and_then(Value::as_u64).map_or(USUAL, Duration::from_secs).min(LONGEST);
        let cmd = match &self.sandbox {
            Some(sandbox) => sandbox.shell(command, &place.root),
            None => process::shell(command, &place.root),
        };
        let out = match process::run(cmd, timeout, &place.interrupt) {
            Ok(out) => out,
            Err(e) => return Outcome::failed(format!("Could not run it: {e}")),
        };
        let body = out.text.trim_end();
        let for_model = format!("{}\n({})", if body.is_empty() { "(no output)" } else { body }, out.status());
        let view = View::Lines(out.text.lines().map(String::from).collect());
        Outcome { ok: out.success(), refused: false, for_model, view }
    }
}

/// The files of a command that is only `cat` of files in the project, with no option, pipe or redirection.
fn plain_cat(command: &str, root: &std::path::Path) -> Option<Vec<String>> {
    let mut words = command.split_whitespace();
    if words.next() != Some("cat") {
        return None;
    }
    let plain = |w: &str| !w.starts_with('-') && w.chars().all(|c| c.is_alphanumeric() || "._/-".contains(c));
    let paths: Vec<String> = words.map(String::from).collect();
    let files = !paths.is_empty()
        && paths.iter().all(|p| plain(p) && super::files::writable(root, p).is_ok_and(|(_, full)| full.is_file()));
    files.then_some(paths)
}

/// Each file as `read` gives it.
fn read_all(paths: &[String], place: &Place) -> Outcome {
    let (mut for_model, mut lines, mut ok) = (String::new(), Vec::new(), true);
    for path in paths {
        let read = super::files::Read.call(&json!({"path": path}), place, &crate::frontend::Nobody);
        ok &= read.ok;
        if paths.len() > 1 {
            for_model.push_str(&format!("==> {path} <==\n"));
        }
        for_model.push_str(read.for_model.trim_end());
        for_model.push('\n');
        lines.push(path.clone());
    }
    Outcome { ok, refused: false, for_model, view: View::Lines(lines) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{budget::Budget, interrupt::Interrupt};

    #[test]
    fn a_command_runs_in_the_project_and_its_status_is_said() {
        let tmp = tempfile::tempdir().unwrap();
        let place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
        };
        let mut shell = Shell { sandbox: None };
        let ok = shell.call(&json!({"command": "echo hi > a.txt && cat a.txt"}), &place, &crate::frontend::Nobody);
        assert!(ok.ok && ok.for_model.starts_with("hi\n"), "{}", ok.for_model);
        assert!(!shell.call(&json!({"command": "exit 3"}), &place, &crate::frontend::Nobody).ok);
        // (A file read with `cat` comes numbered, as `read` gives it.)
        std::fs::write(tmp.path().join("b.txt"), "one\ntwo\n").unwrap();
        let cat = shell.call(&json!({"command": "cat a.txt b.txt"}), &place, &crate::frontend::Nobody);
        assert!(
            cat.ok && cat.for_model.contains("==> b.txt <==") && cat.for_model.contains("2 | two"),
            "{}",
            cat.for_model
        );
        let piped = shell.call(&json!({"command": "cat b.txt | wc -l"}), &place, &crate::frontend::Nobody);
        assert!(piped.for_model.trim_start().starts_with('2'), "{}", piped.for_model);
    }
}
