//! kleene, as its binary runs headless: `kleene run --json --auto [--then …] <task>`, each event a JSON line.
//!
//! Options (`kleene:effort=high,publish=ask`): `effort`, `context` (tokens), `temperature` and `structured` (a
//! model profile), `publish` (`allow`, the default, lets the pushes and posts a task asks for go ahead; `ask`
//! leaves them to nobody), `dictated` (the request as the voice sends it), `flows=off` (the agent without its
//! workflows' MCP server, for their A/B), and `binary` (another kleene).

use super::{AgentRun, Runner, prompt};
use crate::record::Metrics;
use crate::suite::Task;
use anyhow::{Result, bail};
use kleene_core::events::{Event, Status, TurnResult};
use kleene_core::model::Effort;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const KNOWN: &[&str] = &["effort", "context", "temperature", "structured", "publish", "dictated", "flows"];

/// The publications a bench task may ask for: Claude Code and Codex are let make them in the bench
/// (`--allowedTools Bash`, a writable sandbox), and kleene with nobody to ask refuses them otherwise.
const PUBLICATIONS: &[&str] =
    &["Shell(git push:*)", "Shell(gh pr comment:*)", "Shell(gh pr create:*)", "Shell(gh pr review:*)"];

/// What a dictated request carries, as kleene's voice sends it.
const SPOKEN: &str = "The user talks to you by voice and does not see the screen.";

pub struct Process {
    binary: PathBuf,
    options: BTreeMap<String, String>,
}

impl Process {
    pub fn new(binary: PathBuf, options: BTreeMap<String, String>) -> Result<Process> {
        let mut ordinary = options.clone();
        let binary = ordinary.remove("binary").map_or(binary, PathBuf::from);
        check_options(&ordinary)?;
        Ok(Process { binary, options })
    }
}

fn check_options(options: &BTreeMap<String, String>) -> Result<()> {
    if let Some(bad) = options.keys().find(|k| !KNOWN.contains(&k.as_str())) {
        bail!("no kleene option `{bad}`: {}", KNOWN.join(", "));
    }
    if let Some(e) = options.get("effort") {
        e.parse::<Effort>().map_err(anyhow::Error::msg)?;
    }
    if options.get("context").is_some_and(|c| c.parse::<usize>().is_err()) {
        bail!("context is a number of tokens");
    }
    if options.get("temperature").is_some_and(|t| t.parse::<f64>().ok().is_none_or(|t| !(0.0..=2.0).contains(&t))) {
        bail!("temperature must be 0..2");
    }
    if options.get("structured").is_some_and(|s| s.parse::<bool>().is_err()) {
        bail!("structured must be true or false");
    }
    if options.get("publish").is_some_and(|p| p != "ask" && p != "allow") {
        bail!("publish must be allow or ask");
    }
    if options.get("flows").is_some_and(|f| f != "on" && f != "off") {
        bail!("flows must be on or off");
    }
    Ok(())
}

/// `KLEENE_<name>`.
pub fn variable(name: &str) -> Option<String> {
    std::env::var(format!("KLEENE_{name}")).ok()
}

fn model() -> String {
    variable("MODEL").unwrap_or_else(|| "inkling-2-mini".into())
}

fn base_url() -> String {
    variable("BASE_URL").unwrap_or_else(|| "http://127.0.0.1:18000/v1".into())
}

/// The run's own settings, beside its copy (never inside it: the copy is the task's project): the model profile
/// the options ask for, the publications allowed, and the task's protected files, which no tool may change.
fn settings_file(options: &BTreeMap<String, String>, protect: &[String], dir: &Path) -> Option<PathBuf> {
    let mut profile = serde_json::Map::new();
    if let Some(t) = options.get("temperature").and_then(|t| t.parse::<f64>().ok()) {
        profile.insert("temperature".into(), serde_json::json!(t));
    }
    if let Some(s) = options.get("structured").and_then(|s| s.parse::<bool>().ok()) {
        profile.insert("structured_output".into(), serde_json::json!(s));
    }
    let publish = options.get("publish").is_none_or(|p| p != "ask");
    let deny: Vec<String> = protect.iter().map(|glob| format!("Edit({glob})")).collect();
    if profile.is_empty() && !publish && deny.is_empty() {
        return None;
    }
    let mut settings = serde_json::json!({});
    if !profile.is_empty() {
        settings["models"] = serde_json::json!({ model(): profile });
    }
    let allow: &[&str] = if publish { PUBLICATIONS } else { &[] };
    settings["permissions"] = serde_json::json!({"allow": allow, "deny": deny});
    let path = dir.with_extension("settings.json");
    std::fs::write(&path, settings.to_string()).ok().map(|()| path)
}

impl Runner for Process {
    fn name(&self) -> String {
        if self.options.is_empty() {
            return "kleene".into();
        }
        let parts: Vec<String> = self.options.iter().map(|(k, v)| format!("{k}={v}")).collect();
        format!("kleene:{}", parts.join(","))
    }

    fn isolated_process(&self) -> bool {
        true
    }

    fn ready(&self) -> Result<(), String> {
        let (base_url, model) = (base_url(), model());
        match kleene_core::model::served(&base_url, &model) {
            Ok((_, models)) if models.contains(&model) => Ok(()),
            Ok((_, models)) => Err(format!("{base_url} does not serve {model} (it serves: {})", models.join(", "))),
            Err(e) => Err(e.to_string()),
        }
    }

    fn follows_up(&self) -> bool {
        true
    }

    fn available(&self) -> Result<(), String> {
        if self.binary.is_file() { Ok(()) } else { Err(format!("no kleene binary at {}", self.binary.display())) }
    }

    fn overrides(&self) -> BTreeMap<String, String> {
        let mut options = self.options.clone();
        if let Ok(bytes) = std::fs::read(&self.binary) {
            use sha2::{Digest, Sha256};
            let digest = Sha256::digest(&bytes).iter().fold(String::new(), |hex, b| format!("{hex}{b:02x}"));
            options.insert("binary_sha256".into(), digest);
        }
        options
    }

    fn run(&self, task: &Task, dir: &Path, timeout: Duration) -> AgentRun {
        // (The model the readiness check asked for and the profile names, whatever the person's settings say.)
        let mut args: Vec<String> = vec!["run".into(), "--json".into(), "--auto".into(), "--model".into(), model()];
        for (k, flag) in [("effort", "--effort"), ("context", "--context-tokens")] {
            if let Some(v) = self.options.get(k) {
                args.extend([flag.to_string(), v.clone()]);
            }
        }
        for message in &task.then {
            args.extend(["--then".into(), message.clone()]);
        }
        let mut text = prompt(task);
        if self.options.get("dictated").is_some_and(|v| v != "0") {
            text = format!("{text}\n\n[{SPOKEN}]");
        }
        args.push(text);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut cmd = kleene_core::process::program(&self.binary.to_string_lossy(), &refs, dir);
        crate::workspace::build_environment(&mut cmd, dir);
        cmd.env("KLEENE_BASE_URL", base_url());
        // (A folder of kleene's own, empty, beside the copy: the run reads none of the person's settings, memory or
        // workflows, and two runs share nothing.)
        let config = dir.with_extension("config");
        let _ = std::fs::create_dir_all(&config);
        cmd.env("KLEENE_CONFIG_DIR", &config);
        if self.options.get("flows").is_some_and(|f| f == "off") {
            cmd.env("KLEENE_NO_FLOWS", "1");
        }
        if let Some(settings) = settings_file(&self.options, &task.protect, dir) {
            cmd.env("KLEENE_SETTINGS", settings);
        }
        let out = match kleene_core::process::run(cmd, timeout, &kleene_core::Interrupt::default()) {
            Ok(out) => out,
            Err(e) => return AgentRun { crash: Some(e.to_string()), ..AgentRun::default() },
        };
        super::keep_output(dir, "process", &out.text);
        let events = events_of(&out.text);
        // One result per turn of the session; the run is judged on the last.
        let results: Vec<&TurnResult> = events
            .iter()
            .filter_map(|e| match e {
                Event::TurnFinished { result } => Some(result),
                _ => None,
            })
            .collect();
        let result = results.last().copied();
        let (crash, infra) = stop_reasons(&results);
        AgentRun {
            answer: result.map(|r| r.answer.clone()).unwrap_or_default(),
            gave_up: result.is_none_or(|r| r.status != Status::Done),
            reported_done: result.map(|r| r.status == Status::Done),
            timed_out: out.ended == kleene_core::process::Ended::TimedOut,
            crash: crash.or_else(|| result.is_none().then(|| format!("no result ({})", out.status()))),
            infra,
            metrics: Metrics::from_events(&events),
        }
    }
}

/// The run's events: the main agent's, and its background agents' usage and tools (their own ends are not the
/// run's).
fn events_of(output: &str) -> Vec<Event> {
    output
        .lines()
        .filter_map(|line| serde_json::from_str::<Event>(line).ok())
        .filter_map(|event| match event {
            Event::Agent { event, .. } => (!matches!(*event, Event::TurnFinished { .. })).then_some(*event),
            event => Some(event),
        })
        .collect()
}

/// Why a session's turns say nothing of the agent's work, if they do not: `(crash, infra)`. The connection to the
/// model failing under any turn is `infra`; a last turn that failed otherwise is a crash.
fn stop_reasons(results: &[&TurnResult]) -> (Option<String>, Option<String>) {
    let reason = |r: &TurnResult| r.reason.clone().unwrap_or_default();
    let infra = results.iter().map(|r| reason(r)).find(|why| kleene_core::model::is_transport_failure(why));
    let crash = results.last().filter(|r| r.status == Status::Failed && infra.is_none()).map(|r| reason(r));
    (crash, infra)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect()
    }

    #[test]
    fn the_runs_settings_allow_the_publications_asked_for_and_protect_the_tasks_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        assert_eq!(settings_file(&options(&[("publish", "ask")]), &[], &dir), None);
        let file = settings_file(&options(&[]), &["tests/*".into()], &dir).unwrap();
        assert!(!file.starts_with(&dir), "the copy is the task's project");
        let rules = kleene_core::gate::rules::Rules::load(std::slice::from_ref(&file));
        assert!(rules.allows_publication("Shell", "git push origin main"));
        let settings: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(settings["permissions"]["deny"], serde_json::json!(["Edit(tests/*)"]));
        assert!(check_options(&options(&[("temperature", "hot")])).is_err());
        assert!(check_options(&options(&[("flow", "fix")])).is_err());
    }

    fn result(status: &str, reason: &str) -> TurnResult {
        serde_json::from_value(serde_json::json!({
            "turn": "1", "status": status, "reason": reason, "answer": "", "files_changed": [],
            "stats": {"elapsed_ms": 1, "model_calls": 1, "tool_calls": 0, "tokens_sent": 0, "tokens_received": 0}
        }))
        .unwrap()
    }

    #[test]
    fn a_failed_connection_is_infra_and_the_agents_own_stops_are_not() {
        let cut = result("failed", "Cannot reach model server: connection refused");
        assert!(stop_reasons(&[&cut]).1.is_some());
        assert_eq!(stop_reasons(&[&cut]).0, None);
        let failed = result("failed", "the model answered 400: context length exceeded");
        assert_eq!(stop_reasons(&[&failed]), (Some("the model answered 400: context length exceeded".into()), None));
        assert_eq!(stop_reasons(&[&result("stopped", "150 model calls")]), (None, None));
    }

    #[test]
    fn a_background_agents_end_is_not_the_runs() {
        let finished = |agent: Option<u32>| {
            let event = Event::TurnFinished { result: result("done", "") };
            let event = match agent {
                Some(agent) => Event::Agent { agent, event: Box::new(event) },
                None => event,
            };
            serde_json::to_string(&event).unwrap()
        };
        let events = events_of(&format!("{}\nnot json\n{}", finished(Some(2)), finished(None)));
        assert_eq!(events.len(), 1);
    }
}
