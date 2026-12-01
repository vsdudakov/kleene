//! The core's configuration, built from the environment and the flags.
//! This is the only place that reads the environment.

use slm_core::budget::Budget;
use slm_core::config::SplitConfig;
use slm_core::memory::MemoryDirs;
use slm_core::model::Effort;
use slm_core::{Config, Endpoint, Limits, Mode};
use std::path::{Path, PathBuf};

pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:18000/v1";
pub const DEFAULT_MODEL: &str = "inkling-2-mini";

#[allow(clippy::struct_excessive_bools)]
pub struct Choices {
    pub root: PathBuf,
    pub effort: Effort,
    pub context_tokens: usize,
    pub check: Option<String>,
    pub protect: Vec<String>,
    pub mode: Mode,
    pub max_agents: usize,
    pub replay_reasoning: bool,
    pub web: bool,
    pub sandbox: bool,
    pub samples: Option<u32>,
    /// Whether tasks may be split into parallel units.
    pub split: bool,
}

pub fn config(choices: Choices) -> Config {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let root = choices.root;
    Config {
        endpoint: Endpoint {
            base_url: std::env::var("SLM_BASE_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.into()),
            model: std::env::var("SLM_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into()),
        },
        effort: choices.effort,
        budget: Budget { context_tokens: choices.context_tokens, ..Budget::default() },
        limits: Limits::default(),
        memory: MemoryDirs::for_project(&home, &root),
        flow_dirs: flow_dirs(&home, &root),
        runs_dir: Some(root.join(".slm/runs")),
        sessions_dir: Some(root.join(".slm/sessions")),
        command_dirs: vec![root.join(".slm/commands"), home.join(".config/slm/commands")],
        settings_files: vec![home.join(".config/slm/settings.json"), root.join(".slm/settings.json")],
        check: choices.check,
        protect: choices.protect,
        mode: choices.mode,
        instructions: slm_core::instructions::candidates(
            &git_root(&root).unwrap_or_else(|| root.clone()),
            &root,
            Some(&home.join(".config/slm/AGENTS.md")),
        ),
        max_agents: choices.max_agents,
        replay_reasoning: choices.replay_reasoning,
        web: choices.web,
        samples: choices.samples,
        sandbox: choices.sandbox.then(|| slm_core::sandbox::Sandbox {
            writable: [
                root.clone(),
                home.join(".cargo"),
                home.join(".npm"),
                home.join("Library/Caches"),
                home.join(".cache"),
            ]
            .into_iter()
            .map(|p| p.canonicalize().unwrap_or(p))
            .collect(),
            network: choices.web,
        }),
        split: SplitConfig { enabled: choices.split, ..SplitConfig::default() },
        root,
    }
}

/// The nearest directory at or above `dir` that holds `.git`.
fn git_root(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

fn flow_dirs(home: &Path, root: &Path) -> Vec<PathBuf> {
    vec![root.join(".slm/flows"), home.join(".config/slm/flows")]
}

/// Whether the terminal shows 24-bit colour, as `COLORTERM` says.
pub fn truecolor() -> bool {
    std::env::var("COLORTERM").is_ok_and(|v| matches!(v.as_str(), "truecolor" | "24bit"))
}

/// Where the bench copies its tasks.
pub fn scratch() -> PathBuf {
    std::env::temp_dir().join(format!("slm-bench-{}", std::process::id()))
}
