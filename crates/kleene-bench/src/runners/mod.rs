//! Agents behind one interface, so a suite can run kleene, `OpenCode`, Claude Code or Codex on the same tasks.

mod external;
mod kleene;
mod opencode;

use crate::record::Metrics;
use crate::suite::{Kind, Task};
use anyhow::{Result, bail};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

/// What an agent's run came to, before the harness judges the copy.
#[derive(Clone, Debug, Default)]
pub struct AgentRun {
    pub answer: String,
    /// The agent stopped without finishing (stuck, refused, failed).
    pub gave_up: bool,
    pub timed_out: bool,
    /// The agent could not run at all.
    pub crash: Option<String>,
    /// The connection to the model failed under the run: the run says nothing
    /// about the agent and is started again.
    pub infra: Option<String>,
    pub metrics: Metrics,
}

pub trait Runner: Send + Sync {
    /// `kleene`, `kleene:effort=low`, `opencode:lean`.
    fn name(&self) -> String;
    /// Whether it can run here; why not, otherwise.
    fn available(&self) -> Result<(), String>;
    /// Whether its model endpoint answers; why not, otherwise. Asked before and after every attempt, so a run
    /// never starts into a dead tunnel and one the tunnel died under is not taken for the agent's failure.
    fn ready(&self) -> Result<(), String> {
        endpoint_ready()
    }
    /// Whether it can continue one session over a task's further messages.
    fn follows_up(&self) -> bool {
        false
    }
    /// One run: the task's message and its `then` messages in one session.
    fn run(&self, task: &Task, dir: &Path, timeout: Duration) -> AgentRun;
}

/// The model the bench measures: `KLEENE_MODEL`.
pub fn model() -> String {
    std::env::var("KLEENE_MODEL").unwrap_or_else(|_| "inkling-2-mini".into())
}

/// Where it is served: `KLEENE_BASE_URL`.
pub fn base_url() -> String {
    std::env::var("KLEENE_BASE_URL").unwrap_or_else(|_| "http://127.0.0.1:18000/v1".into())
}

/// Whether `KLEENE_BASE_URL` serves `KLEENE_MODEL`; why not, otherwise.
pub fn endpoint_ready() -> Result<(), String> {
    serves(&model())
}

/// Whether `KLEENE_BASE_URL` serves `model`; why not, otherwise.
pub fn serves(model: &str) -> Result<(), String> {
    let (base_url, model) = (base_url(), model.to_string());
    let key = std::env::var("KLEENE_API_KEY").ok().and_then(|k| kleene_core::model::Key::of(&k));
    match kleene_core::model::served(&base_url, key.as_ref(), &model) {
        Ok((_, models)) if models.contains(&model) => Ok(()),
        Ok((_, models)) => Err(format!("{base_url} does not serve {model} (it serves: {})", models.join(", "))),
        Err(e) => Err(e.to_string()),
    }
}

/// The same words for every agent: the task, and for a fix the check to make pass.
pub fn prompt(task: &Task) -> String {
    match (task.kind, &task.check) {
        (Kind::Fix, Some(check)) => format!("{}\nThe check to make pass: `{check}`. Do not change tests.", task.text),
        (Kind::Chat, Some(check)) => format!("{}\nThe tests run with `{check}`.", task.text),
        _ => task.text.clone(),
    }
}

/// Preserve CLI diagnostics, including failures before an engine creates a log.
fn keep_output(dir: &Path, name: &str, output: &str) {
    let logs = dir.join(".kleene/runs");
    if std::fs::create_dir_all(&logs).is_ok() {
        let _ = std::fs::write(logs.join(format!("{name}-events.jsonl")), output);
    }
}

/// `kleene[:k=v,…]`, `opencode:<agent>`, `claude`, `codex`.
pub fn parse(spec: &str, kleene_binary: &Path) -> Result<Box<dyn Runner>> {
    let (kind, rest) = spec.split_once(':').unwrap_or((spec, ""));
    let options: BTreeMap<String, String> = rest
        .split(',')
        .filter(|p| !p.is_empty())
        .map(|p| p.split_once('=').map_or((p.to_string(), String::new()), |(k, v)| (k.to_string(), v.to_string())))
        .collect();
    Ok(match kind {
        "kleene" => Box::new(kleene::Process::new(kleene_binary.to_path_buf(), options)?),
        "opencode" if !rest.is_empty() => Box::new(opencode::OpenCode::new(rest)),
        "opencode" => bail!("name the OpenCode agent: opencode:lean, opencode:build"),
        "claude" => Box::new(external::External::claude()),
        "codex" => Box::new(external::External::codex()),
        other => bail!("no agent `{other}`: kleene, opencode:<agent>, claude, codex"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_parse_with_their_options() {
        let bin = Path::new("/x/kleene");
        assert_eq!(parse("kleene:publish=ask,effort=high", bin).unwrap().name(), "kleene:effort=high,publish=ask");
        assert_eq!(parse("kleene", bin).unwrap().name(), "kleene");
        assert_eq!(parse("opencode:lean", bin).unwrap().name(), "opencode:lean");
        assert!(parse("opencode", bin).is_err());
        assert!(parse("kleene:color=red", bin).is_err());
        assert_eq!(parse("kleene:binary=/tmp/old", bin).unwrap().name(), "kleene:binary=/tmp/old");
        assert!(parse("kleene:flow=fix", bin).is_err());
        assert!(parse("gpt", bin).is_err());
    }
}
