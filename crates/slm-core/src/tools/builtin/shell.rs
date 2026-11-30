//! `shell`: one command in the project root, with a timeout and the interrupt.

use super::Builtin;
use crate::process;
use crate::tools::{CallContext, Outcome, ToolView};
use serde_json::Value;
use std::time::Duration;

const LONGEST: Duration = Duration::from_secs(600);

impl Builtin {
    pub(super) fn shell(&self, args: &Value, context: &CallContext) -> Outcome {
        let command = args.get("command").and_then(Value::as_str).unwrap_or_default().trim();
        if command.is_empty() {
            return Outcome::failed("Give `command`.");
        }
        if let Some(instead) = better_tool(command) {
            return Outcome::refused(instead);
        }
        let timeout = args
            .get("timeout")
            .and_then(Value::as_u64)
            .map_or(self.limits.shell_timeout, Duration::from_secs)
            .min(LONGEST);
        let out = match process::run(process::shell(command, &self.root), timeout, &context.interrupt) {
            Ok(out) => out,
            Err(e) => return Outcome::failed(format!("Could not run it: {e}")),
        };
        let body = self.budget.clip(out.text.trim_end(), "a narrower command (a filter, `| tail`, one test)");
        let for_model = format!("{}\n({})", if body.is_empty() { "(no output)" } else { &body }, out.status());
        let lines = out.text.lines().map(String::from).collect();
        Outcome { ok: out.success(), refused: false, for_model, view: ToolView::Lines(lines) }
    }
}

/// Reading and finding go through the tools made for them: they need no
/// permission, cost less context and say where things are.
fn better_tool(command: &str) -> Option<String> {
    let simple = !command.contains(['>', ';', '&', '`', '$']);
    let first = command.split_whitespace().next().unwrap_or_default();
    let instead = match first {
        "cat" | "head" | "tail" | "less" | "more" | "sed" if simple && !command.contains('|') => {
            "`read` (with start and end for a part)"
        }
        "grep" | "rg" | "ag" | "find" | "fd" if simple => "`symbol`, `usages` or `outline` for code, `search` for text",
        "ls" | "tree" if simple => "the repository map in your instructions, `outline` or `search`",
        _ => return None,
    };
    Some(format!("Not run: use {instead} instead of `{first}` through the shell."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_and_finding_are_sent_to_their_tools() {
        assert!(better_tool("cat src/a.rs").unwrap().contains("`read`"));
        assert!(better_tool("grep -rn foo src").unwrap().contains("`symbol`"));
        assert!(better_tool("ls src").is_some());
        assert_eq!(better_tool("cargo test -q"), None);
        assert_eq!(better_tool("cat a | wc -l"), None);
        assert_eq!(better_tool("grep x a > out"), None);
    }
}
