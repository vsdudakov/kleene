//! `OpenCode`: `opencode run --standalone --agent <name> --auto --format json "<task>"` in the copy.
//! Its own server for each run: the shared background service is state from other sessions.

use super::{AgentRun, Runner, prompt};
use crate::record::Metrics;
use crate::suite::Task;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

pub struct OpenCode {
    agent: String,
}

impl OpenCode {
    pub fn new(agent: &str) -> OpenCode {
        OpenCode { agent: agent.to_string() }
    }
}

/// The answer text and what the JSON events tell of the cost.
pub fn read_events(output: &str) -> (String, Metrics) {
    let mut text = Vec::new();
    let mut m = Metrics::default();
    for line in output.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else { continue };
        let kind = event["type"].as_str().unwrap_or_default();
        let part = &event["part"];
        match kind {
            "text" => text.extend(part["text"].as_str().map(String::from)),
            "tool_use" => *m.tool_calls.entry(part["tool"].as_str().unwrap_or("tool").to_string()).or_default() += 1,
            "step_finish" => {
                m.model_calls += 1;
                let tokens = &part["tokens"];
                // `input` leaves out what the cache served: the prompt is both.
                let cached = tokens["cache"]["read"].as_u64().unwrap_or(0);
                m.prompt_tokens += tokens["input"].as_u64().unwrap_or(0) + cached;
                m.completion_tokens +=
                    tokens["output"].as_u64().unwrap_or(0) + tokens["reasoning"].as_u64().unwrap_or(0);
                m.cached_tokens += cached;
            }
            _ => {}
        }
    }
    (text.join("\n"), m)
}

impl Runner for OpenCode {
    fn name(&self) -> String {
        format!("opencode:{}", self.agent)
    }

    fn isolated_process(&self) -> bool {
        true
    }

    fn available(&self) -> Result<(), String> {
        let found = kleene_core::process::run(
            kleene_core::process::program("opencode", &["--version"], Path::new(".")),
            Duration::from_secs(20),
            &kleene_core::Interrupt::default(),
        );
        if found.is_ok_and(|o| o.success()) { Ok(()) } else { Err("opencode is not installed".into()) }
    }

    fn overrides(&self) -> std::collections::BTreeMap<String, String> {
        std::env::var("KLEENE_BENCH_OPENCODE_MODEL")
            .ok()
            .map(|model| std::collections::BTreeMap::from([("model".into(), model)]))
            .unwrap_or_default()
    }

    fn run(&self, task: &Task, dir: &Path, timeout: Duration) -> AgentRun {
        let text = prompt(task);
        let model = std::env::var("KLEENE_BENCH_OPENCODE_MODEL").ok();
        let mut args = vec!["run", "--standalone", "--agent", &self.agent, "--auto", "--archived", "--format", "json"];
        if let Some(model) = &model {
            args.extend(["--model", model]);
        }
        args.push(&text);
        let mut cmd = kleene_core::process::program("opencode", &args, dir);
        crate::workspace::build_environment(&mut cmd, dir);
        match kleene_core::process::run(cmd, timeout, &kleene_core::Interrupt::default()) {
            Ok(out) => {
                super::keep_output(dir, "opencode", &out.text);
                let (answer, metrics) = read_events(&out.text);
                AgentRun {
                    reported_done: None,
                    answer,
                    gave_up: !out.success(),
                    timed_out: out.ended == kleene_core::process::Ended::TimedOut,
                    crash: None,
                    infra: None,
                    metrics,
                }
            }
            Err(e) => AgentRun { crash: Some(e.to_string()), ..AgentRun::default() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_events_give_the_answer_and_the_cost() {
        let out = [
            r#"{"type":"step_start","part":{}}"#,
            r#"{"type":"tool_use","part":{"tool":"read"}}"#,
            r#"{"type":"step_finish","part":{"tokens":{"input":1200,"output":40,"reasoning":10,"cache":{"read":1000}}}}"#,
            r#"{"type":"text","part":{"text":"bug at src/a.rs:7"}}"#,
            "not json",
        ]
        .join("\n");
        let (answer, m) = read_events(&out);
        assert_eq!(answer, "bug at src/a.rs:7");
        assert_eq!((m.model_calls, m.prompt_tokens, m.completion_tokens, m.cached_tokens), (1, 2200, 50, 1000));
        assert_eq!(m.tool_calls["read"], 1);
    }
}
