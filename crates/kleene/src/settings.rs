//! The core's configuration, built from the environment and the flags.
//! This is the only place that reads the environment.

use kleene_core::budget::Budget;
use kleene_core::config::SplitConfig;
use kleene_core::memory::MemoryDirs;
use kleene_core::model::Effort;
use kleene_core::{Config, Endpoint, Limits, Mode};
use std::path::{Path, PathBuf};

pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:18000/v1";
pub const DEFAULT_MODEL: &str = "inkling-2-mini";

#[allow(clippy::struct_excessive_bools)]
pub struct Choices {
    pub limits: Limits,
    pub root: PathBuf,
    /// The model named on the command line, before the environment's.
    pub model: Option<String>,
    /// The model that reviews a finished change, named on the command line; else `KLEENE_REVIEWER`.
    pub reviewer: Option<String>,
    pub effort: Effort,
    pub context_tokens: usize,
    pub check: Option<String>,
    pub protect: Vec<String>,
    pub mode: Mode,
    pub max_agents: usize,
    pub write_branches: usize,
    pub replay_reasoning: bool,
    pub web: bool,
    pub sandbox: bool,
    pub samples: Option<u32>,
    /// Whether tasks may be split into parallel units.
    pub split: bool,
}

/// The settings files, the later over the earlier: the person's, the one
/// `KLEENE_SETTINGS` names, the project's.
fn files(home: &Path, root: &Path) -> Vec<PathBuf> {
    [
        Some(home.join(".config/kleene/settings.json")),
        variable("SETTINGS").map(PathBuf::from),
        Some(root.join(".kleene/settings.json")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Whether changes and commands are asked about before they are made:
/// `KLEENE_MODE=ask`, or `"mode": "ask"` in a settings file. Otherwise they go ahead.
pub fn asks(root: &Path) -> bool {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let named = variable("MODE").or_else(|| kleene_core::config::named(&files(&home, root), "mode"));
    named.is_some_and(|mode| mode.trim().eq_ignore_ascii_case("ask"))
}

pub fn config(choices: Choices) -> Config {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let root = choices.root;
    // `KLEENE_SETTINGS` names one more settings file, read after the user's
    // and before the project's (which stays the one "don't ask again" writes to).
    let settings_files = files(&home, &root);
    // The command line, then the environment, then the settings files, then the default.
    let named = |flag: Option<String>, variable_name: &str, key: &str| {
        flag.or_else(|| variable(variable_name))
            .filter(|name| !name.trim().is_empty())
            .or_else(|| kleene_core::config::named(&settings_files, key))
    };
    let model = named(choices.model, "MODEL", "model").unwrap_or_else(|| DEFAULT_MODEL.into());
    let reviewer = named(choices.reviewer, "REVIEWER", "reviewer");
    Config {
        languages: std::sync::Arc::new(kleene_core::languages::Registry::default()),
        endpoint: Endpoint { base_url: variable("BASE_URL").unwrap_or_else(|| DEFAULT_BASE_URL.into()), model },
        effort: choices.effort,
        budget: Budget { context_tokens: choices.context_tokens, ..Budget::default() },
        limits: choices.limits,
        memory: MemoryDirs::for_project(&home, &root),
        flow_dirs: flow_dirs(&home, &root),
        runs_dir: Some(root.join(".kleene/runs")),
        sessions_dir: Some(root.join(".kleene/sessions")),
        command_dirs: vec![root.join(".kleene/commands"), home.join(".config/kleene/commands")],
        settings_files,
        check: choices.check,
        protect: choices.protect,
        mode: choices.mode,
        instructions: kleene_core::instructions::candidates(
            &git_root(&root).unwrap_or_else(|| root.clone()),
            &root,
            Some(&home.join(".config/kleene/AGENTS.md")),
        ),
        max_agents: choices.max_agents,
        reviewer,
        scratch_dir: Some(std::env::temp_dir().join(format!("kleene-samples-{}", std::process::id()))),
        replay_reasoning: choices.replay_reasoning,
        web: choices.web,
        samples: choices.samples,
        sandbox: choices.sandbox.then(|| kleene_core::sandbox::Sandbox {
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
        split: SplitConfig {
            write_branches: choices.write_branches.max(1),
            enabled: choices.split,
            ..SplitConfig::default()
        },
        root,
    }
}

/// Where the voice keeps its model and its microphone's app: `~/.cache/kleene/voice`;
/// `KLEENE_WHISPER_MODEL` names another model file, `KLEENE_VOICE_LEVEL` the
/// loudness (dB) below which speech is the room's.
pub fn voice() -> crate::voice::Setup {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let dir = home.join(".cache/kleene/voice");
    crate::voice::Setup {
        model: variable("WHISPER_MODEL").map_or_else(|| dir.join("ggml-large-v3-turbo.bin"), PathBuf::from),
        level: variable("VOICE_LEVEL").and_then(|l| l.trim().parse().ok()),
        dir,
    }
}

/// `KLEENE_<name>`, else the name it had before the rename (`SLM_<name>`).
fn variable(name: &str) -> Option<String> {
    std::env::var(format!("KLEENE_{name}")).or_else(|_| std::env::var(format!("SLM_{name}"))).ok()
}

/// Moves what kleene kept under its old name (`~/.config/slm`, `<project>/.slm`)
/// to the new one, where only the old one exists; says what it moved.
pub fn migrate(root: &Path) -> Vec<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    migrate_in(home.as_deref(), root)
}

fn migrate_in(home: Option<&Path>, root: &Path) -> Vec<String> {
    let mut pairs = vec![(root.join(".slm"), root.join(".kleene"))];
    if let Some(home) = home {
        pairs.push((home.join(".config/slm"), home.join(".config/kleene")));
    }
    let mut said = Vec::new();
    for (old, new) in pairs {
        if old.is_dir() && !new.exists() && std::fs::rename(&old, &new).is_ok() {
            said.push(format!("Moved {} to {} (slm is now kleene).", old.display(), new.display()));
        }
    }
    said
}

/// The nearest directory at or above `dir` that holds `.git`.
fn git_root(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

fn flow_dirs(home: &Path, root: &Path) -> Vec<PathBuf> {
    vec![root.join(".kleene/flows"), home.join(".config/kleene/flows")]
}

/// Whether the terminal shows 24-bit colour, as `COLORTERM` says.
pub fn truecolor() -> bool {
    std::env::var("COLORTERM").is_ok_and(|v| matches!(v.as_str(), "truecolor" | "24bit"))
}

/// Where the bench copies its tasks.
pub fn scratch() -> PathBuf {
    std::env::temp_dir().join(format!("kleene-bench-{}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_folders_move_once_and_a_new_one_is_never_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, root) = (tmp.path().join("home"), tmp.path().join("p"));
        std::fs::create_dir_all(home.join(".config/slm")).unwrap();
        std::fs::create_dir_all(root.join(".slm/memory")).unwrap();
        assert_eq!(migrate_in(Some(&home), &root).len(), 2);
        assert!(root.join(".kleene/memory").is_dir() && home.join(".config/kleene").is_dir());
        assert!(migrate_in(Some(&home), &root).is_empty());
        std::fs::create_dir_all(root.join(".slm")).unwrap();
        assert!(migrate_in(None, &root).is_empty());
        assert!(root.join(".slm").is_dir());
    }
}
