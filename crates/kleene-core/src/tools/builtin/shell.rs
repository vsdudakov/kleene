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
        let timeout = args
            .get("timeout")
            .and_then(Value::as_u64)
            .map_or(self.limits.shell_timeout, Duration::from_secs)
            .min(LONGEST);
        let cmd = match &self.sandbox {
            Some(sandbox) => sandbox.shell(command, &self.root),
            None => process::shell(command, &self.root),
        };
        let out = match process::run(cmd, timeout, &context.interrupt) {
            Ok(out) => out,
            Err(e) => return Outcome::failed(format!("Could not run it: {e}")),
        };
        let body = self.budget.clip(out.text.trim_end(), "a narrower command (a filter, `| tail`, one test)");
        let for_model = format!("{}\n({})", if body.is_empty() { "(no output)" } else { &body }, out.status());
        let lines = out.text.lines().map(String::from).collect();
        Outcome { ok: out.success(), refused: false, for_model, view: ToolView::Lines(lines) }
    }
}
