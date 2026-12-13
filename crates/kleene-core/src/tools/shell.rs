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
            description: "Run a shell command in the project's folder. `timeout` is in seconds (at most 600).".into(),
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
        };
        let mut shell = Shell { sandbox: None };
        let ok = shell.call(&json!({"command": "echo hi > a.txt && cat a.txt"}), &place, &crate::frontend::Nobody);
        assert!(ok.ok && ok.for_model.starts_with("hi\n"), "{}", ok.for_model);
        assert!(!shell.call(&json!({"command": "exit 3"}), &place, &crate::frontend::Nobody).ok);
    }
}
