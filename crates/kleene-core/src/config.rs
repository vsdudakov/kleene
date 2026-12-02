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
    /// Wall-clock allowance for an isolated review, including context and finalization.
    pub review_branch_timeout: Duration,
    /// Files up to this many lines are read whole; longer ones by outline and range.
    pub whole_file_lines: usize,
    /// The most lines one `read` returns.
    pub read_lines: usize,
    /// Files bigger than this are never read.
    pub max_file_bytes: u64,
    /// A run stops after this many state changes, whatever its rules say.
    pub max_transitions: usize,
    /// An audit's model calls over all its parts, at most.
    pub audit_calls: u32,
    /// An audit's tokens (sent and received) over all its parts, at most.
    pub audit_tokens: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            shell_timeout: Duration::from_secs(120),
            check_timeout: Duration::from_mins(15),
            review_branch_timeout: Duration::from_mins(60),
            whole_file_lines: 250,
            read_lines: 200,
            max_file_bytes: 1 << 20,
            max_transitions: 80,
            audit_calls: 40,
            audit_tokens: 600_000,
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
