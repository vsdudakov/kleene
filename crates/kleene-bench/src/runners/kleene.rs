//! kleene, in this process (any flow and config overrides) or as its release binary.

use super::{AgentRun, Runner, prompt};
use crate::record::Metrics;
use crate::suite::Task;
use anyhow::{Result, bail};
use kleene_core::agents::{Agents, headless_answer};
use kleene_core::budget::Budget;
use kleene_core::memory::MemoryDirs;
use kleene_core::model::Effort;
use kleene_core::{Config, Endpoint, Event, Limits, Mode, Shared, Status};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const KNOWN: &[&str] = &[
    "samples",
    "effort",
    "context",
    "flow",
    "writers",
    "temperature",
    "structured",
    "reviewer",
    "publish",
    "without",
    "dictated",
];

fn check_options(options: &BTreeMap<String, String>) -> Result<()> {
    if let Some(bad) = options.keys().find(|k| !KNOWN.contains(&k.as_str())) {
        bail!("no kleene option `{bad}`: {}", KNOWN.join(", "));
    }
    if let Some(e) = options.get("effort") {
        e.parse::<Effort>().map_err(anyhow::Error::msg)?;
    }
    if let Some(t) = options.get("temperature")
        && t.parse::<f64>().ok().is_none_or(|t| !(0.0..=2.0).contains(&t))
    {
        bail!("temperature must be 0..2");
    }
    if let Some(s) = options.get("structured")
        && s.parse::<bool>().is_err()
    {
        bail!("structured must be true or false");
    }
    if options.get("publish").is_some_and(|p| p != "ask" && p != "allow") {
        bail!("publish must be allow or ask");
    }
    if let Some(value) = options.get("writers")
        && value.parse::<usize>().ok().is_none_or(|v| !(1..=24).contains(&v))
    {
        bail!("writers must be 1..24");
    }
    Ok(())
}

fn named(base: &str, options: &BTreeMap<String, String>) -> String {
    if options.is_empty() {
        return base.into();
    }
    let parts: Vec<String> = options.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{base}:{}", parts.join(","))
}

/// `KLEENE_<name>`, else its name before the rename, `SLM_<name>`.
pub fn variable(name: &str) -> Option<String> {
    std::env::var(format!("KLEENE_{name}")).or_else(|_| std::env::var(format!("SLM_{name}"))).ok()
}

/// The model profile the `temperature` and `structured` options ask for, as
/// a settings file beside the run's copy (never inside it: the copy is the
/// task's project). `None` when neither is given.
/// The publications a bench task may ask for.
const PUBLICATIONS: &[&str] =
    &["Shell(git push:*)", "Shell(gh pr comment:*)", "Shell(gh pr create:*)", "Shell(gh pr review:*)"];

fn profile_file(options: &BTreeMap<String, String>, dir: &Path) -> Option<PathBuf> {
    let mut profile = serde_json::Map::new();
    if let Some(t) = options.get("temperature").and_then(|t| t.parse::<f64>().ok()) {
        profile.insert("temperature".into(), serde_json::json!(t));
    }
    if let Some(s) = options.get("structured").and_then(|s| s.parse::<bool>().ok()) {
        profile.insert("structured_output".into(), serde_json::json!(s));
    }
    // (Pushes and posts the request asks for go ahead, as Claude Code and Codex are let do them in the bench —
    // `--allowedTools Bash`, a writable sandbox: a run with nobody to ask refuses them otherwise. `publish=ask`
    // keeps the refusal.)
    let publish = options.get("publish").is_none_or(|p| p != "ask");
    if profile.is_empty() && !publish {
        return None;
    }
    let path = dir.with_extension("profile.json");
    let mut settings = serde_json::json!({});
    if !profile.is_empty() {
        settings["models"] = serde_json::json!({endpoint().model: profile});
    }
    if publish {
        settings["permissions"] = serde_json::json!({"allow": PUBLICATIONS});
    }
    std::fs::write(&path, settings.to_string()).ok().map(|()| path)
}

fn endpoint() -> Endpoint {
    Endpoint {
        base_url: variable("BASE_URL").unwrap_or_else(|| "http://127.0.0.1:18000/v1".into()),
        model: variable("MODEL").unwrap_or_else(|| "inkling-2-mini".into()),
    }
}

pub struct InProcess {
    options: BTreeMap<String, String>,
}

impl InProcess {
    pub fn new(options: BTreeMap<String, String>) -> Result<InProcess> {
        check_options(&options)?;
        Ok(InProcess { options })
    }

    /// A clean configuration: no user memory, rules, hooks or kept sessions.
    fn config(&self, task: &Task, dir: &Path) -> Config {
        let home = dir.join(".kleene/bench-home");
        let mut budget = Budget::default();
        if let Some(c) = self.options.get("context").and_then(|c| c.parse().ok()) {
            budget.context_tokens = c;
        }
        Config {
            general_agent: true,
            without: Vec::new(),
            root: dir.to_path_buf(),
            languages: std::sync::Arc::new(kleene_core::languages::Registry::default()),
            endpoint: endpoint(),
            effort: self.options.get("effort").and_then(|e| e.parse().ok()).unwrap_or(Effort::Medium),
            budget,
            limits: Limits::default(),
            memory: MemoryDirs::for_project(&home, dir),
            flow_dirs: Vec::new(),
            runs_dir: Some(dir.join(".kleene/runs")),
            sessions_dir: None,
            check: task.check.clone(),
            protect: task.protect.clone(),
            mode: Mode::Auto,
            instructions: Vec::new(),
            command_dirs: Vec::new(),
            settings_files: profile_file(&self.options, dir)
                .into_iter()
                .chain([dir.join(".kleene/settings.json")])
                .collect(),
            replay_reasoning: false,
            web: false,
            sandbox: None,
            samples: self.options.get("samples").and_then(|s| s.parse().ok()),
            max_agents: 4,
            reviewer: self.options.get("reviewer").cloned(),
            scratch_dir: Some(dir.with_extension("samples")),
            split: kleene_core::config::SplitConfig {
                write_branches: self.options.get("writers").and_then(|s| s.parse().ok()).unwrap_or(1),
                ..kleene_core::config::SplitConfig::default()
            },
        }
    }
}

impl Runner for InProcess {
    fn name(&self) -> String {
        named("kleene", &self.options)
    }

    fn available(&self) -> Result<(), String> {
        Ok(())
    }

    fn overrides(&self) -> BTreeMap<String, String> {
        self.options.clone()
    }

    fn ready(&self) -> Result<(), String> {
        endpoint_ready()
    }

    fn follows_up(&self) -> bool {
        true
    }

    fn run(&self, task: &Task, dir: &Path, timeout: Duration) -> AgentRun {
        let config = self.config(task, dir);
        let flow = self.options.get("flow").cloned().unwrap_or_else(|| task.kind.flow().to_string());
        let shared = Shared::new(&config);
        let mut agents = Agents::new(config, shared);
        let root = agents.start(&flow, &prompt(task), None);
        let mut then = task.then.iter();
        let deadline = Instant::now() + timeout;
        let mut events = Vec::new();
        let mut results = Vec::new();
        let mut timed_out = false;
        loop {
            for (from, event) in agents.poll() {
                if let Event::PermissionAsked { id, .. } | Event::PersonAsked { id, .. } = &event {
                    agents.send(
                        from,
                        kleene_core::Command::Answer { id: *id, answer: headless_answer(Mode::Auto, &event) },
                    );
                }
                // Child usage is part of task cost; root status is read separately.
                events.push(event);
            }
            if let Some(result) = agents.last_result(root) {
                let goes_on = !timed_out && !matches!(result.status, Status::Failed | Status::Cancelled);
                results.push(result);
                // The next message of the same session, as a person would send it.
                match then.next().filter(|_| goes_on) {
                    Some(next) => agents.run(root, &flow, next),
                    None => break,
                }
            }
            if !timed_out && Instant::now() > deadline {
                timed_out = true;
                agents.cancel(root);
            }
            if timed_out && Instant::now() > deadline + Duration::from_secs(30) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let metrics = Metrics::from_events(&events);
        let (crash, infra) = stop_reasons(&results);
        match results.last() {
            Some(r) => AgentRun {
                answer: answer_of(r),
                gave_up: r.status != Status::Done,
                reported_done: Some(r.status == Status::Done),
                timed_out,
                crash,
                infra,
                metrics,
            },
            None => AgentRun { timed_out: true, metrics, ..AgentRun::default() },
        }
    }
}

/// The release binary, headless: `kleene run --flow … --json --auto`.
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

impl Runner for Process {
    fn name(&self) -> String {
        named("kleene-process", &self.options)
    }

    fn isolated_process(&self) -> bool {
        true
    }

    fn ready(&self) -> Result<(), String> {
        endpoint_ready()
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
            options.insert("binary_sha256".into(), kleene_core::artifacts::snapshot::digest(&bytes));
        }
        options
    }

    fn run(&self, task: &Task, dir: &Path, timeout: Duration) -> AgentRun {
        let flow = self.options.get("flow").cloned().unwrap_or_else(|| task.kind.flow().to_string());
        let mut args: Vec<String> = vec!["run".into(), "--flow".into(), flow, "--json".into(), "--auto".into()];
        for (k, flag) in [
            ("samples", "--samples"),
            ("effort", "--effort"),
            ("context", "--context-tokens"),
            ("writers", "--write-branches"),
        ] {
            if let Some(v) = self.options.get(k) {
                args.extend([flag.to_string(), v.clone()]);
            }
        }
        if let Some(check) = &task.check {
            args.extend(["--check".into(), check.clone()]);
        }
        for glob in &task.protect {
            args.extend(["--protect".into(), glob.clone()]);
        }
        for message in &task.then {
            args.extend(["--then".into(), message.clone()]);
        }
        // (`dictated=1`: the request as the voice sends it, with its note: a dictated request is a typed one.)
        let mut text = prompt(task);
        if self.options.get("dictated").is_some_and(|v| v != "0") {
            text = format!("{text}\n\n[{}]", kleene_core::session::SPOKEN);
        }
        args.push(text);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut cmd = kleene_core::process::program(&self.binary.to_string_lossy(), &refs, dir);
        crate::workspace::build_environment(&mut cmd, dir);
        if let Some(profile) = profile_file(&self.options, dir) {
            cmd.env("KLEENE_SETTINGS", profile);
        }
        // (`without=review+self-review`: the agent with those workflows left out, for a helper's A/B.)
        if let Some(without) = self.options.get("without") {
            cmd.env("KLEENE_WITHOUT", without.replace('+', ","));
        }
        let out = match kleene_core::process::run(cmd, timeout, &kleene_core::Interrupt::default()) {
            Ok(out) => out,
            Err(e) => return AgentRun { crash: Some(e.to_string()), ..AgentRun::default() },
        };
        // Retain the root task's planning/acceptance failures as well as child logs.
        // A task can stop before any legacy engine run creates its own journal.
        super::keep_output(dir, "process", &out.text);
        let events: Vec<Event> = out
            .text
            .lines()
            .filter_map(|line| {
                let value: serde_json::Value = serde_json::from_str(line).ok()?;
                if value["type"] == "agent_event" {
                    let event: Event = serde_json::from_value(value["event"].clone()).ok()?;
                    // Child usage counts; only the root can finish the task.
                    (!matches!(event, Event::RunFinished { .. })).then_some(event)
                } else {
                    serde_json::from_value(value).ok()
                }
            })
            .collect();
        // One result per turn of the session; the run is judged on the last.
        let results: Vec<&kleene_core::events::RunResult> = events
            .iter()
            .filter_map(|e| match e {
                Event::RunFinished { result } => Some(result),
                _ => None,
            })
            .collect();
        let result = results.last().copied();
        let (crash, infra) = stop_reasons(&results);
        AgentRun {
            answer: result.map(answer_of).unwrap_or_default(),
            gave_up: result.is_none_or(|r| r.status != Status::Done),
            reported_done: result.map(|r| r.status == Status::Done),
            timed_out: out.ended == kleene_core::process::Ended::TimedOut,
            crash: crash.or_else(|| result.is_none().then(|| format!("no result ({})", out.status()))),
            infra,
            metrics: Metrics::from_events(&events),
        }
    }
}

fn answer_of(result: &kleene_core::events::RunResult) -> String {
    let findings = result.findings.as_ref().map_or_else(String::new, |findings| {
        findings
            .entries
            .iter()
            .map(|f| {
                format!("{}:{} {:?}: {}", f.proposal.path, f.proposal.line, f.proposal.severity, f.proposal.message)
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    format!("{}\n{}\n{}", result.answer, result.summary, findings)
}

/// Why a session's turns say nothing of the agent's work, if they do not:
/// `(crash, infra)`. The connection to the model failing under any turn is
/// `infra`, however far the turn got and however its flow reported it (a
/// nested run's failure reaches its parent as a `stuck` reason); a last turn
/// that failed otherwise is a crash.
fn stop_reasons<R: std::borrow::Borrow<kleene_core::events::RunResult>>(
    results: &[R],
) -> (Option<String>, Option<String>) {
    let reason = |r: &kleene_core::events::RunResult| r.reason.clone().unwrap_or_default();
    let infra = results.iter().map(|r| reason(r.borrow())).find(|why| kleene_core::model::is_transport_failure(why));
    let crash = results
        .last()
        .map(std::borrow::Borrow::borrow)
        .filter(|r| r.status == Status::Failed && infra.is_none())
        .map(reason);
    (crash, infra)
}

/// The configured endpoint serves the configured model right now.
fn endpoint_ready() -> Result<(), String> {
    let Endpoint { base_url, model } = endpoint();
    match kleene_core::model::served(&base_url, &model) {
        Ok((_, models)) if models.contains(&model) => Ok(()),
        Ok((_, models)) => Err(format!("{base_url} does not serve {model} (it serves: {})", models.join(", "))),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_and_decoding_options_become_a_model_profile_beside_the_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        let options =
            |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
        assert_eq!(profile_file(&options(&[("effort", "high"), ("publish", "ask")]), &dir), None);
        // (Pushes and posts a task asks for are allowed, as the other agents may: a permission rule.)
        let allowed = profile_file(&options(&[("effort", "high")]), &dir).unwrap();
        let rules = kleene_core::rules::Rules::load(&[allowed]);
        assert!(rules.allows_publication("Shell", "git push origin main"));
        assert!(rules.allows_publication("Shell", "gh pr comment 12 --body-file r.md"));
        let path = profile_file(&options(&[("temperature", "0.3"), ("structured", "false")]), &dir).unwrap();
        assert!(!path.starts_with(&dir), "the copy is the task's project");
        let profile = kleene_core::model::profile::Profile::load(&[path], &endpoint().model);
        assert_eq!((profile.temperature, profile.structured_output), (Some(0.3), false));
        assert!(check_options(&options(&[("temperature", "hot")])).is_err());
        assert!(check_options(&options(&[("structured", "maybe")])).is_err());
        assert!(check_options(&options(&[("publish", "sometimes")])).is_err());
    }

    fn result(status: &str, calls: u32, reason: &str) -> kleene_core::events::RunResult {
        serde_json::from_value(serde_json::json!({
            "run":"fixture", "flow":"fix", "status":status, "reason":reason,
            "summary":"", "answer":"", "files_changed":[],
            "stats":{"elapsed_ms":1,"model_calls":calls,"tool_calls":0,"tokens_sent":0,"tokens_received":0}
        }))
        .unwrap()
    }

    #[test]
    fn a_failed_connection_is_infra_however_far_the_run_got() {
        // Before the first call, and nested under a subprocess that reports `stuck`.
        let refused = result("stuck", 0, "subprocess: Cannot reach model server: connection refused");
        assert!(stop_reasons(&[refused]).1.unwrap().contains("Cannot reach model server"));
        // Mid-run, after model calls that worked: once graded as a missing edit.
        let cut = result("stuck", 4, "subprocess: Cannot reach model server: Network Error: Unexpected EOF");
        assert_eq!(stop_reasons(std::slice::from_ref(&cut)).0, None);
        assert!(stop_reasons(std::slice::from_ref(&cut)).1.is_some());
        let broke = result("failed", 3, "the model's stream broke: Error while decoding chunks");
        assert_eq!(
            stop_reasons(&[broke]),
            (None, Some("the model's stream broke: Error while decoding chunks".into()))
        );
        // In an earlier turn of a session whose last turn then ran.
        assert!(stop_reasons(&[cut, result("done", 2, "")]).1.is_some());
    }

    #[test]
    fn the_agent_s_own_stops_are_not_infra() {
        assert_eq!(stop_reasons(&[result("stuck", 5, "Required evidence is missing")]), (None, None));
        assert_eq!(stop_reasons(&[result("stuck", 128, "subprocess: task model call limit reached")]), (None, None));
        let failed = result("failed", 1, "the model answered 400: context length exceeded");
        assert_eq!(stop_reasons(&[failed]), (Some("the model answered 400: context length exceeded".into()), None));
        assert_eq!(stop_reasons::<kleene_core::events::RunResult>(&[]), (None, None));
    }
}
