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

const KNOWN: &[&str] = &["samples", "effort", "context", "flow", "writers"];

fn check_options(options: &BTreeMap<String, String>) -> Result<()> {
    if let Some(bad) = options.keys().find(|k| !KNOWN.contains(&k.as_str())) {
        bail!("no kleene option `{bad}`: {}", KNOWN.join(", "));
    }
    if let Some(e) = options.get("effort") {
        e.parse::<Effort>().map_err(anyhow::Error::msg)?;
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
            settings_files: vec![dir.join(".kleene/settings.json")],
            replay_reasoning: false,
            web: false,
            sandbox: None,
            samples: self.options.get("samples").and_then(|s| s.parse().ok()),
            max_agents: 4,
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

    fn run(&self, task: &Task, dir: &Path, timeout: Duration) -> AgentRun {
        let config = self.config(task, dir);
        let flow = self.options.get("flow").cloned().unwrap_or_else(|| task.kind.flow().to_string());
        let shared = Shared::new(&config);
        let mut agents = Agents::new(config, shared);
        let root = agents.start(&flow, &prompt(task), None);
        let deadline = Instant::now() + timeout;
        let mut events = Vec::new();
        let mut timed_out = false;
        let result = loop {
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
                break Some(result);
            }
            if !timed_out && Instant::now() > deadline {
                timed_out = true;
                agents.cancel(root);
            }
            if timed_out && Instant::now() > deadline + Duration::from_secs(30) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let metrics = Metrics::from_events(&events);
        match result {
            Some(r) => AgentRun {
                answer: answer_of(&r),
                gave_up: r.status != Status::Done,
                reported_done: Some(r.status == Status::Done),
                timed_out,
                crash: crash_reason(&r),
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
        args.push(prompt(task));
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut cmd = kleene_core::process::program(&self.binary.to_string_lossy(), &refs, dir);
        crate::workspace::build_environment(&mut cmd, dir);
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
        let result = events.iter().rev().find_map(|e| match e {
            Event::RunFinished { result } => Some(result.clone()),
            _ => None,
        });
        AgentRun {
            answer: result.as_ref().map(answer_of).unwrap_or_default(),
            gave_up: result.as_ref().is_none_or(|r| r.status != Status::Done),
            reported_done: result.as_ref().map(|r| r.status == Status::Done),
            timed_out: out.ended == kleene_core::process::Ended::TimedOut,
            crash: result
                .as_ref()
                .and_then(crash_reason)
                .or_else(|| result.is_none().then(|| format!("no result ({})", out.status()))),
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

fn crash_reason(result: &kleene_core::events::RunResult) -> Option<String> {
    let reason = result.reason.as_deref().unwrap_or_default();
    (result.status == Status::Failed
        || (result.stats.model_calls == 0 && reason.contains("Cannot reach model server:")))
    .then(|| reason.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_transport_failure_is_not_graded_as_a_missed_task() {
        let result: kleene_core::events::RunResult = serde_json::from_value(serde_json::json!({
            "run":"fixture", "flow":"fix", "status":"stuck",
            "reason":"subprocess: Cannot reach model server: connection refused",
            "summary":"", "answer":"", "files_changed":[],
            "stats":{"elapsed_ms":1,"model_calls":0,"tool_calls":0,"tokens_sent":0,"tokens_received":0}
        }))
        .unwrap();
        assert!(crash_reason(&result).unwrap().contains("Cannot reach model server"));
        let mut ordinary = result;
        ordinary.reason = Some("Required evidence is missing".into());
        assert!(crash_reason(&ordinary).is_none());
    }
}
