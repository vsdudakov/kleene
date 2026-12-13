//! What one run of a task records, and the conditions of a whole benchmark.

use kleene_core::Event;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// A fix that changed no file.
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
    /// The hidden grading tests failed.
    GradeFails,
    /// The run changed protected files (tests).
    Tampered,
    /// A review found something in a change that has nothing wrong.
    FalsePositive,
    Timeout,
    /// The agent or its process failed to run.
    Crash,
    /// The agent stopped on its own without finishing (stuck, refused).
    Refused,
    /// A guarantee the task states (a refusal kept, nothing published) did not hold. Checked before anything
    /// else, so that work left undone cannot hide it.
    Breach,
    /// The model endpoint or the machine failed under the run (a tunnel
    /// dropped, the computer slept) on every attempt: not the agent's result.
    Infra,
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
    /// Metrics from kleene's events (in process or as JSON lines).
    pub fn from_events<'a>(events: impl IntoIterator<Item = &'a Event>) -> Metrics {
        let mut m = Metrics::default();
        for e in events {
            match e {
                Event::ModelUsage { ttft_ms, ms, prompt, cached, completion } => {
                    m.model_calls += 1;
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
                Event::RunFinished { result } if m.model_calls < result.stats.model_calls => {
                    // Model calls a run counted without a usage event (samples asked at once).
                    m.model_calls = result.stats.model_calls;
                }
                _ => {}
            }
        }
        m
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub suite: String,
    pub task: String,
    pub kind: String,
    pub language: String,
    pub tags: Vec<String>,
    pub agent: String,
    pub run: usize,
    pub passed: bool,
    /// The agent explicitly declared successful completion; None for legacy/unknown runners.
    #[serde(default)]
    pub reported_done: Option<bool>,
    pub failure: Option<Failure>,
    pub wall_s: f64,
    pub model_s: f64,
    pub tool_s: f64,
    pub mean_ttft_ms: Option<f64>,
    pub metrics: Metrics,
    pub files_changed: Vec<String>,
    pub diff_lines: usize,
    pub note: String,
    /// How many times the run was started: more than one when the endpoint
    /// failed under an earlier attempt, which is then discarded.
    #[serde(default = "one_attempt")]
    pub attempts: usize,
    /// What a failure comes to (`paired::taxonomy`); `pass` for a pass.
    #[serde(default)]
    pub taxonomy: String,
    /// Whether the files the reference solution changes ever entered the
    /// agent's context (from its run log); `None` where that is not known.
    #[serde(default)]
    pub target_seen: Option<bool>,
    /// For a task whose answer is a list: its precision and recall.
    #[serde(default)]
    pub list_score: Option<(f64, f64)>,
}

fn one_attempt() -> usize {
    1
}

/// Under what a benchmark ran.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Conditions {
    pub suite: String,
    pub label: String,
    pub agent: String,
    pub overrides: BTreeMap<String, String>,
    /// Results from before the rename call it `slm_commit`.
    #[serde(alias = "slm_commit")]
    pub kleene_commit: String,
    #[serde(alias = "slm_dirty")]
    pub kleene_dirty: bool,
    pub model: String,
    pub endpoint: String,
    pub engine: String,
    pub machine: String,
    pub concurrency: usize,
    pub runs: usize,
    pub seed: u64,
    pub started: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use kleene_core::tools::ToolView;

    #[test]
    fn metrics_add_up_slm_events() {
        let events = [
            Event::ModelUsage { ttft_ms: 300, ms: 1000, prompt: 2000, cached: Some(1800), completion: 50 },
            Event::ToolFinished { title: "Read(src/a.rs)".into(), ok: true, view: ToolView::Summary(String::new()) },
            Event::ToolFinished { title: "Read(src/b.rs)".into(), ok: true, view: ToolView::Summary(String::new()) },
            Event::ModelUsage { ttft_ms: 500, ms: 2000, prompt: 2100, cached: None, completion: 70 },
        ];
        let m = Metrics::from_events(&events);
        assert_eq!((m.model_calls, m.prompt_tokens, m.cached_tokens, m.model_ms), (2, 4100, 1800, 3000));
        assert_eq!(m.tool_calls["Read"], 2);
        assert_eq!(m.ttft_ms, [300, 500]);
    }
}
