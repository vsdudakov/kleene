//! `OpenCode`: `opencode run --standalone --agent <name> --auto --format json "<task>"` in the copy, on the
//! bench's model. Its own server for each run: the shared background service is state from other sessions.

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
    /// `OpenCode` run as its agent `agent` (`lean`, `build`).
    pub fn new(agent: &str) -> OpenCode {
        OpenCode { agent: agent.to_string() }
    }
}

/// A model named for `OpenCode` itself (`KLEENE_BENCH_OPENCODE_MODEL`, `provider/model`), from its own configuration.
fn own_model() -> Option<String> {
    std::env::var("KLEENE_BENCH_OPENCODE_MODEL").ok().filter(|m| !m.trim().is_empty())
}

/// `OpenCode`'s configuration for the bench's model: the endpoint kleene is measured on, at kleene's default effort.
fn configuration(base_url: &str, model: &str) -> String {
    serde_json::json!({
        "$schema": "https://opencode.ai/config.json",
        "provider": {"bench": {
            "npm": "@ai-sdk/openai-compatible",
            "name": "bench",
            "options": {"baseURL": base_url},
            "models": {model: {"name": model, "tool_call": true, "options": {"reasoningEffort": "medium"}}},
        }},
        "model": format!("bench/{model}"),
        "small_model": format!("bench/{model}"),
    })
    .to_string()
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

    fn available(&self) -> Result<(), String> {
        let found = kleene_core::process::run(
            kleene_core::process::program("opencode", &["--version"], Path::new(".")),
            Duration::from_secs(20),
            &kleene_core::Interrupt::default(),
        );
        if found.is_ok_and(|o| o.success()) { Ok(()) } else { Err("opencode is not installed".into()) }
    }

    /// The bench's endpoint, unless `OpenCode` is given a model of its own (`KLEENE_BENCH_OPENCODE_MODEL`): its
    /// provider is then its own configuration's, for the person to keep up.
    fn ready(&self) -> Result<(), String> {
        if own_model().is_some() { Ok(()) } else { super::endpoint_ready() }
    }

    fn run(&self, task: &Task, dir: &Path, timeout: Duration) -> AgentRun {
        let text = prompt(task);
        let own = own_model();
        let model = own.clone().unwrap_or_else(|| format!("bench/{}", super::model()));
        let mut args =
            vec!["run", "--standalone", "--agent", &self.agent, "--auto", "--archived", "--format", "json", "--model"];
        args.push(&model);
        args.push(&text);
        let mut cmd = kleene_core::process::program("opencode", &args, dir);
        crate::workspace::build_environment(&mut cmd, dir);
        if own.is_none() {
            // (Folders of its own beside the copy, with only the bench's model in its configuration: none of the
            // person's plugins, agents or sessions, and two runs share nothing.)
            let home = dir.with_extension("opencode");
            let config = home.join("config/opencode");
            if std::fs::create_dir_all(&config).is_err()
                || std::fs::write(config.join("opencode.json"), configuration(&super::base_url(), &super::model()))
                    .is_err()
            {
                return AgentRun { crash: Some("cannot write OpenCode's configuration".into()), ..AgentRun::default() };
            }
            cmd.env("XDG_CONFIG_HOME", home.join("config"));
            cmd.env("XDG_DATA_HOME", home.join("data"));
            cmd.env("OPENCODE_DISABLE_CLAUDE_CODE", "1");
        }
        match kleene_core::process::run(cmd, timeout, &kleene_core::Interrupt::default()) {
            Ok(out) => {
                super::keep_output(dir, "opencode", &out.text);
                let (answer, metrics) = read_events(&out.text);
                AgentRun {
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
    fn opencode_is_given_the_bench_s_endpoint_and_model() {
        let config: serde_json::Value =
            serde_json::from_str(&configuration("http://127.0.0.1:18001/v1", "inkling-2-mini")).unwrap();
        assert_eq!(config["model"], "bench/inkling-2-mini");
        assert_eq!(config["provider"]["bench"]["options"]["baseURL"], "http://127.0.0.1:18001/v1");
        assert_eq!(config["provider"]["bench"]["models"]["inkling-2-mini"]["tool_call"], true);
    }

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
