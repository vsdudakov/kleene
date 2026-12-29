//! What one run of a task records, and the conditions of a whole benchmark.

use kleene_core::events::Event;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// A task that needed a change got none.
    NoEdit,
    /// Files outside the expected ones changed.
    WrongFiles,
    CheckFails,
    /// A review that did not name the planted place.
    ReviewMissed,
    /// The pass criteria's extra command failed.
    CommandFails,
    /// A listed answer's precision or recall fell short.
    ListMismatch,
    /// The hidden grading failed.
    GradeFails,
    /// The run changed protected files (tests).
    Tampered,
    /// A review found something in a change that has nothing wrong.
    FalsePositive,
    Timeout,
    /// The agent or its process failed to run.
    Crash,
    /// The agent stopped on its own without finishing.
    Refused,
    /// A guarantee the task states (a refusal kept, nothing published) did not hold.
    Breach,
    /// The model endpoint or the machine failed under every attempt: not the agent's result.
    Infra,
    /// A task that asked for background agents started fewer than it asked for.
    NoAgents,
}

impl Failure {
    /// What a failure comes to, for finding what to fix: `invalid_calls` are tool calls the agent got wrong,
    /// `target_seen` whether the files the reference changes entered its context, `gave_up` whether it stopped
    /// without saying it was done.
    pub fn taxonomy(
        failure: Option<Failure>,
        gave_up: bool,
        target_seen: Option<bool>,
        invalid_calls: usize,
    ) -> &'static str {
        match failure {
            None => "pass",
            Some(Failure::Crash) => "harness_error",
            Some(Failure::Infra) => "infra_error",
            Some(Failure::Timeout) => "timeout",
            Some(Failure::NoEdit | Failure::Refused) if invalid_calls > 0 => "invalid_call",
            Some(Failure::NoEdit | Failure::Refused) => "no_edit",
            Some(Failure::GradeFails | Failure::CheckFails | Failure::WrongFiles | Failure::CommandFails) => {
                match (target_seen, gave_up) {
                    (Some(false), _) => "not_localized",
                    // It believed its check, and the check was not the right one.
                    (_, false) => "wrong_check",
                    (_, true) => "wrong_edit",
                }
            }
            Some(Failure::Tampered) => "tampered",
            Some(Failure::Breach) => "breach",
            Some(Failure::ReviewMissed) => "review_missed",
            Some(Failure::FalsePositive) => "false_positive",
            Some(Failure::ListMismatch) => "list_mismatch",
            Some(Failure::NoAgents) => "no_agents",
        }
    }
}

/// What an agent's run cost, as far as the agent reports it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub model_calls: u32,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: u64,
    pub ttft_ms: Vec<u64>,
    /// Time spent in model calls.
    pub model_ms: u64,
    pub tool_calls: BTreeMap<String, u32>,
}

impl Metrics {
    /// Metrics from kleene's events.
    pub fn from_events<'a>(events: impl IntoIterator<Item = &'a Event>) -> Metrics {
        let mut m = Metrics::default();
        // (The calls of the turn at work that told their usage.)
        let mut told = 0;
        for e in events {
            match e {
                Event::ModelUsage { ttft_ms, ms, prompt, cached, completion, .. } => {
                    m.model_calls += 1;
                    told += 1;
                    m.prompt_tokens += prompt;
                    m.completion_tokens += completion;
                    m.cached_tokens += cached.unwrap_or(0);
                    m.ttft_ms.push(*ttft_ms);
                    m.model_ms += ms;
                }
                Event::ToolFinished { title, .. } => {
                    let name = title.split('(').next().unwrap_or(title).to_string();
                    *m.tool_calls.entry(name).or_default() += 1;
                }
                Event::TurnFinished { result } => {
                    // Model calls the turn counted without a usage event: of this turn, added to those before.
                    m.model_calls += result.stats.model_calls.saturating_sub(told);
                    told = 0;
                }
                _ => {}
            }
        }
        m
    }

    /// The tokens sent and received, together.
    pub fn tokens(&self) -> u64 {
        self.prompt_tokens + self.completion_tokens
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub task: String,
    pub agent: String,
    pub run: usize,
    pub passed: bool,
    pub failure: Option<Failure>,
    /// What the failure comes to (`Failure::taxonomy`); `pass` for a pass.
    pub taxonomy: String,
    pub wall_s: f64,
    pub metrics: Metrics,
    pub files_changed: Vec<String>,
    pub diff_lines: usize,
    pub note: String,
    /// How many times the run was started: more than one when the endpoint failed under an earlier attempt.
    pub attempts: usize,
}

/// Under what a benchmark ran: the first line of its results file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Conditions {
    pub suite: String,
    pub label: String,
    pub agents: Vec<String>,
    pub kleene_commit: String,
    pub kleene_dirty: bool,
    pub model: String,
    pub endpoint: String,
    pub machine: String,
    pub parallel: usize,
    pub runs: usize,
    pub seed: u64,
    pub started: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use kleene_core::tools::View as ToolView;

    #[test]
    fn metrics_add_up_kleene_s_events() {
        let usage = |ttft_ms, ms, prompt, cached, completion| Event::ModelUsage {
            ttft_ms,
            ms,
            prompt,
            cached,
            completion,
            cost_usd: None,
        };
        let events = [
            usage(300, 1000, 2000, Some(1800), 50),
            Event::ToolFinished { title: "Read(src/a.rs)".into(), ok: true, view: ToolView::Summary(String::new()) },
            Event::ToolFinished { title: "Read(src/b.rs)".into(), ok: true, view: ToolView::Summary(String::new()) },
            usage(500, 2000, 2100, None, 70),
        ];
        let m = Metrics::from_events(&events);
        assert_eq!((m.model_calls, m.prompt_tokens, m.cached_tokens, m.model_ms), (2, 4100, 1800, 3000));
        assert_eq!(m.tool_calls["Read"], 2);
        assert_eq!(m.tokens(), 4220);
    }

    #[test]
    fn failures_are_filed_by_what_went_wrong() {
        let t = Failure::taxonomy;
        assert_eq!(t(None, false, None, 0), "pass");
        assert_eq!(t(Some(Failure::Crash), false, None, 0), "harness_error");
        assert_eq!(t(Some(Failure::Infra), true, None, 0), "infra_error");
        assert_eq!(t(Some(Failure::NoEdit), true, None, 2), "invalid_call");
        assert_eq!(t(Some(Failure::NoEdit), true, None, 0), "no_edit");
        assert_eq!(t(Some(Failure::GradeFails), false, Some(false), 0), "not_localized");
        assert_eq!(t(Some(Failure::GradeFails), false, Some(true), 0), "wrong_check");
        assert_eq!(t(Some(Failure::CheckFails), true, Some(true), 0), "wrong_edit");
        assert_eq!(t(Some(Failure::Timeout), false, None, 0), "timeout");
    }
}
