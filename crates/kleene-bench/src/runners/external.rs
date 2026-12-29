//! Claude Code and Codex, when their CLI is installed and the person allows
//! external agents (`KLEENE_BENCH_EXTERNAL=1`): they use the person's own
//! account, which the bench never signs in or spends without being told.

use super::{AgentRun, Runner, prompt};
use crate::record::Metrics;
use crate::suite::Task;
use std::path::Path;
use std::time::Duration;

pub struct External {
    name: &'static str,
    program: &'static str,
    args: &'static [&'static str],
}

impl External {
    /// Claude Code: `claude -p`, its edits accepted and Bash allowed.
    pub fn claude() -> External {
        External {
            name: "claude",
            program: "claude",
            args: &["-p", "--permission-mode", "acceptEdits", "--allowedTools", "Bash", "--output-format", "json"],
        }
    }

    /// Codex: `codex exec` in a sandbox that writes its workspace.
    pub fn codex() -> External {
        External {
            name: "codex",
            program: "codex",
            args: &["exec", "--json", "--sandbox", "workspace-write", "--skip-git-repo-check"],
        }
    }
}

impl Runner for External {
    fn name(&self) -> String {
        self.name.into()
    }

    /// (They use the person's own account, not the bench's endpoint.)
    fn ready(&self) -> Result<(), String> {
        Ok(())
    }

    fn available(&self) -> Result<(), String> {
        if std::env::var("KLEENE_BENCH_EXTERNAL").as_deref() != Ok("1") {
            return Err(format!("{} uses your own account: set KLEENE_BENCH_EXTERNAL=1 to allow it", self.name));
        }
        let found = kleene_core::process::run(
            kleene_core::process::program(self.program, &["--version"], Path::new(".")),
            Duration::from_secs(20),
            &kleene_core::Interrupt::default(),
        );
        if found.is_ok_and(|o| o.success()) { Ok(()) } else { Err(format!("{} is not installed", self.program)) }
    }

    fn run(&self, task: &Task, dir: &Path, timeout: Duration) -> AgentRun {
        let text = prompt(task);
        let mut args: Vec<&str> = self.args.to_vec();
        // (The model of a comparison: `KLEENE_BENCH_EXTERNAL_MODEL=haiku`. Left out, the program's own.)
        let model = std::env::var("KLEENE_BENCH_EXTERNAL_MODEL").ok().filter(|m| !m.trim().is_empty());
        if let Some(model) = &model {
            args.extend(["--model", model]);
        }
        args.push(&text);
        // (The task's stand-ins for services — gh, a Rollbar API — come first on PATH, as they do for kleene.)
        let mut command = kleene_core::process::program(self.program, &args, dir);
        crate::workspace::build_environment(&mut command, dir);
        match kleene_core::process::run(command, timeout, &kleene_core::Interrupt::default()) {
            Ok(out) => AgentRun {
                answer: told(&out.text).map_or_else(|| out.text.clone(), |(answer, _)| answer),
                metrics: told(&out.text).map(|(_, metrics)| metrics).unwrap_or_default(),
                gave_up: !out.success(),
                timed_out: out.ended == kleene_core::process::Ended::TimedOut,
                ..AgentRun::default()
            },
            Err(e) => AgentRun { crash: Some(e.to_string()), ..AgentRun::default() },
        }
    }
}

/// Claude Code's own account of a run (`--output-format json`): its answer and what it spent, counted
/// as kleene counts its own (what was sent is the new, the written and the read of the cache together).
/// Without it a run beside kleene's had no tokens to compare.
/// What Codex's `exec --json` says of its run: its last message, its turns and its tokens, summed.
fn codex_told(output: &str) -> Option<(String, Metrics)> {
    let mut answer = None;
    let mut metrics = Metrics::default();
    let mut turns = 0;
    for line in output.lines() {
        let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        match event["type"].as_str() {
            Some("item.completed") if event["item"]["type"] == "agent_message" => {
                answer = event["item"]["text"].as_str().map(String::from);
            }
            Some("turn.completed") => {
                turns += 1;
                let count = |key: &str| event["usage"][key].as_u64().unwrap_or(0);
                metrics.prompt_tokens += count("input_tokens");
                metrics.cached_tokens += count("cached_input_tokens");
                metrics.completion_tokens += count("output_tokens");
            }
            Some("item.completed")
                if matches!(event["item"]["type"].as_str(), Some("command_execution" | "file_change")) =>
            {
                let kind = event["item"]["type"].as_str().unwrap_or_default().to_string();
                *metrics.tool_calls.entry(kind).or_default() += 1;
            }
            _ => {}
        }
    }
    metrics.model_calls = turns;
    (turns > 0).then(|| (answer.unwrap_or_default(), metrics))
}

/// The agent's answer and its metrics, from what it printed; `None` when no result is there.
fn told(output: &str) -> Option<(String, Metrics)> {
    if let Some(told) = codex_told(output) {
        return Some(told);
    }
    let said: serde_json::Value = output.lines().rev().find_map(|l| serde_json::from_str(l.trim()).ok())?;
    let said = said.as_array().and_then(|all| all.iter().rev().find(|m| m["type"] == "result")).unwrap_or(&said);
    if said["type"] != "result" {
        return None;
    }
    let count = |key: &str| said["usage"][key].as_u64().unwrap_or(0);
    let cached = count("cache_read_input_tokens");
    let metrics = Metrics {
        model_calls: u32::try_from(said["num_turns"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX),
        prompt_tokens: count("input_tokens") + count("cache_creation_input_tokens") + cached,
        completion_tokens: count("output_tokens"),
        cached_tokens: cached,
        model_ms: said["duration_api_ms"].as_u64().unwrap_or(0),
        ..Metrics::default()
    };
    Some((said["result"].as_str().unwrap_or_default().to_string(), metrics))
}

#[cfg(test)]
mod tests {
    #[test]
    fn claude_code_s_account_of_a_run_is_its_answer_and_its_tokens() {
        let output = r#"{"type":"result","subtype":"success","num_turns":4,"duration_api_ms":9000,"result":"Fixed.","usage":{"input_tokens":20,"cache_creation_input_tokens":300,"cache_read_input_tokens":5000,"output_tokens":70}}"#;
        let (answer, metrics) = super::told(output).unwrap();
        assert_eq!(answer, "Fixed.");
        assert_eq!((metrics.model_calls, metrics.prompt_tokens, metrics.cached_tokens), (4, 5320, 5000));
        assert_eq!(metrics.completion_tokens, 70);
        assert!(super::told("Fixed the price.").is_none());
    }

    #[test]
    fn codex_s_account_of_a_run_is_its_last_message_and_its_tokens_summed() {
        let output = [
            r#"{"type":"thread.started"}"#,
            r#"{"type":"item.completed","item":{"type":"command_execution","command":"ls"}}"#,
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"Fixed."}}"#,
            r#"{"type":"turn.completed","usage":{"input_tokens":12128,"cached_input_tokens":9472,"output_tokens":5}}"#,
        ]
        .join("\n");
        let (answer, metrics) = super::told(&output).unwrap();
        assert_eq!(answer, "Fixed.");
        assert_eq!(
            (metrics.model_calls, metrics.prompt_tokens, metrics.cached_tokens, metrics.completion_tokens),
            (1, 12128, 9472, 5)
        );
        assert_eq!(metrics.tool_calls["command_execution"], 1);
    }
}
