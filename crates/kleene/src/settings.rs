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
/// loudness (dB) below which speech is the room's. The person's own voice speaks if its file is there
/// (`~/.config/kleene/voice.json`, or the one `KLEENE_VOICE` names), at `KLEENE_VOICE_SPEED` (0.5 to 2,
/// 1.1 unless said) and as lively as `KLEENE_VOICE_LIVE` (0 to 1).
pub fn voice() -> crate::voice::Setup {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let dir = home.join(".cache/kleene/voice");
    crate::voice::Setup {
        model: variable("WHISPER_MODEL").map_or_else(|| dir.join("ggml-large-v3-turbo.bin"), PathBuf::from),
        level: variable("VOICE_LEVEL").and_then(|l| l.trim().parse().ok()),
        print: variable("VOICE").map(PathBuf::from).or_else(|| Some(voice_file())).filter(|file| file.is_file()),
        speech: speech_file(),
        speed: variable("VOICE_SPEED").and_then(|s| s.trim().parse().ok()).unwrap_or(1.1),
        live: variable("VOICE_LIVE").and_then(|s| s.trim().parse().ok()).unwrap_or(0.0),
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

/// The voice this program carries, and its rules of how words are said, are templates: written out once to
/// `~/.config/kleene/voice.json` and `~/.config/kleene/speech.toml`, which are the voice and the rules from then
/// on. A newer program's template replaces a file its person has not changed; one they changed, put there
/// themselves or removed is left as it is (`kleene voice reset` puts both templates back).
const VOICE_TEMPLATES: &[(&str, &str)] =
    &[("voice.json", include_str!("../voices/default.json")), ("speech.toml", include_str!("../voices/speech.toml"))];

fn config_dir() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from).join(".config/kleene")
}

/// Where a person's own voice is: `~/.config/kleene/voice.json`.
pub fn voice_file() -> PathBuf {
    config_dir().join("voice.json")
}

/// Their rules of how words are said: `~/.config/kleene/speech.toml`.
pub fn speech_file() -> PathBuf {
    config_dir().join("speech.toml")
}

/// Writes the voice's templates out (`fresh`: over what is there). What to say of it.
pub fn install_voice(fresh: bool) -> Result<Vec<String>, String> {
    install_voice_in(&config_dir(), fresh)
}

fn install_voice_in(dir: &Path, fresh: bool) -> Result<Vec<String>, String> {
    use sha2::{Digest, Sha256};
    let sum = |text: &str| Sha256::digest(text.as_bytes()).iter().fold(String::new(), |hex, b| format!("{hex}{b:02x}"));
    // (What each file was when this program wrote it: a file that is still that is not its person's yet.)
    let marks = dir.join(".voice-templates.json");
    let mut written: std::collections::BTreeMap<String, String> =
        std::fs::read_to_string(&marks).ok().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default();
    let before = written.clone();
    let mut said = Vec::new();
    for (name, template) in VOICE_TEMPLATES {
        let file = dir.join(name);
        let failed = |e: std::io::Error| format!("{}: {e}", file.display());
        let now = std::fs::read_to_string(&file).ok().map(|text| sum(&text));
        let theirs = match (&now, written.get(*name)) {
            (None, None) => false,
            (Some(now), Some(was)) => now != was,
            // Theirs from before, or removed: left so.
            (Some(_), None) | (None, Some(_)) => true,
        };
        if (theirs && !fresh) || now.as_deref() == Some(&sum(template)) {
            continue;
        }
        std::fs::create_dir_all(dir).map_err(failed)?;
        std::fs::write(&file, template).map_err(failed)?;
        written.insert((*name).to_string(), sum(template));
        said.push(format!("{} is now in {}: it is yours to change.", name, dir.display()));
    }
    if written != before {
        let json = serde_json::to_string_pretty(&written).map_err(|e| e.to_string())?;
        std::fs::write(&marks, json).map_err(|e| format!("{}: {e}", marks.display()))?;
    }
    Ok(said)
}

/// A person's own workflows: `~/.config/kleene/flows`.
pub fn flows_dir() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from).join(".config/kleene/flows")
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
