//! Hooks: the person's commands around tool calls and at the end of their turns, from the `hooks` part of
//! the settings files:
//! `{"hooks": {"before_tool": ["…"], "after_edit": ["cargo fmt"], "turn_end": ["…"]}}`.
//! A hook sees `KLEENE_TOOL` (`turn_end` at a turn's end); around a call, `KLEENE_TITLE`; after an edit,
//! `KLEENE_FILE`. A `before_tool` hook that fails blocks the call, and its output says why. What the other two
//! say is shown to the person (`after_edit`'s to the model too); their failure stops nothing.

use crate::events::{Event, Tone};
use crate::frontend::Frontend;
use crate::interrupt::Interrupt;
use crate::process::{self, Output};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const HOOK_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hooks {
    pub before_tool: Vec<String>,
    pub after_edit: Vec<String>,
    pub turn_end: Vec<String>,
}

impl Hooks {
    pub fn load(files: &[PathBuf]) -> Hooks {
        let mut hooks = Hooks::default();
        for file in files {
            let Some(value) = fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
                continue;
            };
            let list = |key: &str| -> Vec<String> {
                value["hooks"][key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            };
            hooks.before_tool.extend(list("before_tool"));
            hooks.after_edit.extend(list("after_edit"));
            hooks.turn_end.extend(list("turn_end"));
        }
        hooks
    }

    pub fn is_empty(&self) -> bool {
        self.before_tool.is_empty() && self.after_edit.is_empty() && self.turn_end.is_empty()
    }
}

/// Runs `commands` one after another; the first that fails ends it, with its output.
pub fn run(commands: &[String], root: &Path, env: &[(&str, &str)], interrupt: &Interrupt) -> Result<String, String> {
    let mut said = String::new();
    for command in commands {
        let mut cmd = process::shell(command, root);
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out: Output = process::run(cmd, HOOK_TIMEOUT, interrupt).map_err(|e| format!("hook `{command}`: {e}"))?;
        let text = out.text.trim().to_string();
        if !out.success() {
            return Err(format!("hook `{command}` ({}): {text}", out.status()));
        }
        if !text.is_empty() {
            said.push_str(&text);
            said.push('\n');
        }
    }
    Ok(said.trim_end().to_string())
}

/// Runs hooks that follow what was done (`after_edit`, `turn_end`) and shows the person what they said, a failure
/// as a warning. What they said, if anything.
pub fn follow(
    commands: &[String],
    root: &Path,
    env: &[(&str, &str)],
    interrupt: &Interrupt,
    frontend: &dyn Frontend,
) -> Option<String> {
    let (tone, text) = match run(commands, root, env, interrupt) {
        Ok(text) => (Tone::Info, text),
        Err(text) => (Tone::Warning, text),
    };
    if text.is_empty() {
        return None;
    }
    frontend.emit(Event::Note { tone, text: text.clone() });
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_load_and_a_failing_one_blocks() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings.json");
        fs::write(&file, r#"{"hooks": {"before_tool": ["test \"$KLEENE_TOOL\" != Shell || { echo no shell; exit 1; }"], "after_edit": ["echo formatted $KLEENE_FILE"]}}"#).unwrap();
        let hooks = Hooks::load(&[file]);
        assert_eq!(hooks.before_tool.len(), 1);
        let quiet = Interrupt::default();
        assert_eq!(run(&hooks.before_tool, tmp.path(), &[("KLEENE_TOOL", "Read")], &quiet), Ok(String::new()));
        let blocked = run(&hooks.before_tool, tmp.path(), &[("KLEENE_TOOL", "Shell")], &quiet).unwrap_err();
        assert!(blocked.ends_with("no shell"), "{blocked}");
        assert_eq!(run(&hooks.after_edit, tmp.path(), &[("KLEENE_FILE", "a.rs")], &quiet), Ok("formatted a.rs".into()));
        assert!(!hooks.is_empty() && Hooks::default().is_empty());
    }
}
