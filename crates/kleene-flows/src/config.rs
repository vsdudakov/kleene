//! Everything the core needs from outside, passed in. The core reads no
//! environment variable and no home directory of its own.

use crate::budget::Budget;
use crate::memory::MemoryDirs;
use crate::model::Effort;
pub use crate::split::SplitConfig;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // (independent switches, each read on its own)
pub struct Config {
    /// The project the session works in.
    pub root: PathBuf,
    /// Extensible code-language services, shared across subprocesses and tools.
    pub languages: std::sync::Arc<crate::languages::Registry>,
    pub endpoint: Endpoint,
    /// The effort a model state uses when its flow names none.
    pub effort: Effort,
    pub budget: Budget,
    pub limits: Limits,
    pub memory: MemoryDirs,
    /// Where flows and prompt fragments are looked up, first match wins;
    /// the built-in ones come after these.
    pub flow_dirs: Vec<PathBuf>,
    /// Where each run writes its log (`<id>.jsonl`); `None` writes none.
    pub runs_dir: Option<PathBuf>,
    /// Where chat conversations are kept for resuming; `None` keeps none.
    pub sessions_dir: Option<PathBuf>,
    /// Directories of custom commands (`*.md`), the project's first.
    pub command_dirs: Vec<PathBuf>,
    /// Settings files with permission rules, the user's first; "don't ask
    /// again" writes to the last (the project's).
    pub settings_files: Vec<PathBuf>,
    /// The fix check; `None` detects one from the project's files.
    pub check: Option<String>,
    /// Globs of files no edit may touch, besides the usual test files.
    pub protect: Vec<String>,
    pub mode: Mode,
    /// Instruction files (`CLAUDE.md`, `AGENTS.md`) for the system prompt, in order.
    pub instructions: Vec<PathBuf>,
    /// Where the model's commands run sandboxed (`None`: as they are).
    pub sandbox: Option<crate::sandbox::Sandbox>,
    /// The general agent leads every request no workflow is named for, and carries on a named one that stops for
    /// kleene's own reason (ADR 0012). A test seam, always on outside tests: off, the workflow read or named runs
    /// alone, so its tests can script it call by call.
    #[doc(hidden)]
    pub general_agent: bool,
    /// Workflows left out of the library (`KLEENE_WITHOUT=review,self-review`): the agent without them, for an
    /// A/B of each helper (ADR 0012, stage 6).
    pub without: Vec<String>,
    /// Answers asked at once for each edit call, the first that passes the
    /// check kept; `None` takes each flow state's own `samples`.
    pub samples: Option<u32>,
    /// Where sampled answers are tried, each in a copy of the project of its
    /// own; `None`: samples are not tried, the first that edits is kept.
    pub scratch_dir: Option<PathBuf>,
    /// Whether the `fetch` tool may reach the web.
    pub web: bool,
    /// Send a tool-calling reply's reasoning back with it (measured: see TASKS.md).
    pub replay_reasoning: bool,
    /// How many agents run at once; more wait in a queue.
    pub max_agents: usize,
    /// When a task is split into parallel units.
    pub split: SplitConfig,
    /// The model that reviews a finished change in place of the one that
    /// made it (`codex` for work done by `claude`): another family misses
    /// other things. `None`: the same model reviews its own work.
    pub reviewer: Option<String>,
}

/// The OpenAI-compatible endpoint.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub base_url: String,
    pub model: String,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub shell_timeout: Duration,
    pub check_timeout: Duration,
    /// Files up to this many lines are read whole; longer ones by outline and range.
    pub whole_file_lines: usize,
    /// The most lines one `read` returns.
    pub read_lines: usize,
    /// Files bigger than this are never read.
    pub max_file_bytes: u64,
    /// A run stops after this many state changes, whatever its rules say.
    pub max_transitions: usize,
    /// Shared task budget; subprocess boundaries do not reset it.
    pub model_calls: usize,
    pub no_progress: usize,
    /// Model steps of a repair with no edit before it is given up: finding a
    /// cause far from its failing test takes a few dozen looks.
    pub repair_idle: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            shell_timeout: Duration::from_secs(120),
            check_timeout: Duration::from_mins(15),
            whole_file_lines: 250,
            read_lines: 200,
            max_file_bytes: 1 << 20,
            max_transitions: 256,
            model_calls: 128,
            no_progress: 8,
            repair_idle: 40,
        }
    }
}

/// The classifier's semantic task type; verification text does not change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskIntent {
    Change,
    Operation,
    Read,
}

/// What may happen without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Ask before every edit and every command that may change something.
    #[default]
    Ask,
    /// Edits go ahead; commands that may change something ask.
    AcceptEdits,
    /// Nothing is changed; the model plans.
    Plan,
    /// Edits and commands go ahead.
    Auto,
}

impl Mode {
    /// The next mode on Shift+Tab: ask → accept edits → auto → plan → ask.
    pub fn cycled(self) -> Mode {
        match self {
            Mode::Ask => Mode::AcceptEdits,
            Mode::AcceptEdits => Mode::Auto,
            Mode::Auto => Mode::Plan,
            Mode::Plan => Mode::Ask,
        }
    }
}

/// One key of the settings files, the later file's value over the earlier's;
/// where both hold an object, its keys are merged the same way. A file that
/// is missing or does not parse says nothing.
/// Writes `text` as the whole of `path` at once: another kleene reading it meanwhile reads the old text or the
/// new, never part of one.
///
/// # Errors
/// The folder or the file cannot be written.
pub fn write_whole(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut file, text.as_bytes())?;
    file.persist(path).map(|_| ()).map_err(|e| e.error)
}

pub fn setting(files: &[PathBuf], key: &str) -> Option<serde_json::Value> {
    let mut found: Option<serde_json::Value> = None;
    for file in files {
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        let Ok(serde_json::Value::Object(mut all)) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let Some(value) = all.remove(key) else { continue };
        found = Some(match (found, value) {
            (Some(serde_json::Value::Object(mut earlier)), serde_json::Value::Object(later)) => {
                earlier.extend(later);
                serde_json::Value::Object(earlier)
            }
            (_, value) => value,
        });
    }
    found
}

/// A setting that is a name: text, not empty.
pub fn named(files: &[PathBuf], key: &str) -> Option<String> {
    setting(files, key).and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from))
}

#[cfg(test)]
mod setting_tests {
    use super::*;

    #[test]
    fn the_project_s_settings_are_read_over_the_person_s_key_by_key() {
        let tmp = tempfile::tempdir().unwrap();
        let (mine, project) = (tmp.path().join("mine.json"), tmp.path().join("project.json"));
        std::fs::write(
            &mine,
            r#"{"model": "claude", "reviewer": " ", "flows": {"review": "codex", "texture": "claude:haiku"}}"#,
        )
        .unwrap();
        std::fs::write(&project, r#"{"flows": {"texture": "claude:sonnet"}, "model": "codex"}"#).unwrap();
        let files = [mine, tmp.path().join("none.json"), project];
        assert_eq!(named(&files, "model").as_deref(), Some("codex"));
        assert_eq!(named(&files, "reviewer"), None, "an empty name is none");
        assert_eq!(setting(&files, "flows"), Some(serde_json::json!({"review": "codex", "texture": "claude:sonnet"})));
        assert_eq!(setting(&files, "tools"), None);
    }
}
