//! The core's configuration, built from the environment and the flags.
//! This is the only place that reads the environment.

use kleene_core::budget::Budget;
use kleene_core::config::SplitConfig;
use kleene_core::memory::MemoryDirs;
use kleene_core::model::Effort;
use kleene_core::{Config, Endpoint, Limits, Mode};
use std::path::{Path, PathBuf};

pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:18000/v1";
/// With no model named: Codex, run headless under the person's own login. A model of an
/// OpenAI-compatible endpoint is named by the person (`KLEENE_MODEL`), never assumed.
pub const DEFAULT_MODEL: &str = "codex";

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
        general_agent: true,
        without: variable("WITHOUT")
            .map(|v| v.split(',').map(str::trim).filter(|n| !n.is_empty()).map(String::from).collect())
            .unwrap_or_default(),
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
        print: match variable("VOICE") {
            Some(file) => std::fs::read_to_string(file).ok(),
            // (Written out and then removed: the system's voice speaks.)
            None if removed(&config_dir(), "voice.json") => None,
            None => Some(persons(&config_dir(), "voice.json").unwrap_or_else(|| template("voice.json").into())),
        },
        speech: persons(&config_dir(), "speech.toml").map(|_| speech_file()),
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
/// to the new one, where only the old one exists; says what it moved, and
/// what it could not move (from where, to where, and why).
pub fn migrate(root: &Path) -> Vec<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let (mut said, failed) = migrate_in(home.as_deref(), root);
    said.extend(failed);
    said
}

/// What was moved, and the moves that failed.
fn migrate_in(home: Option<&Path>, root: &Path) -> (Vec<String>, Vec<String>) {
    let mut pairs = vec![(root.join(".slm"), root.join(".kleene"))];
    if let Some(home) = home {
        pairs.push((home.join(".config/slm"), home.join(".config/kleene")));
    }
    let (mut said, mut failed) = (Vec::new(), Vec::new());
    for (old, new) in pairs {
        if !old.is_dir() || new.exists() {
            continue;
        }
        match std::fs::rename(&old, &new) {
            Ok(()) => said.push(format!("Moved {} to {} (slm is now kleene).", old.display(), new.display())),
            Err(e) => failed.push(format!(
                "Could not move {} to {} ({e}): what it holds is not read until it is moved.",
                old.display(),
                new.display()
            )),
        }
    }
    (said, failed)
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

/// Their rules of how words are said: `~/.config/kleene/speech.toml`.
pub fn speech_file() -> PathBuf {
    config_dir().join("speech.toml")
}

/// Writes the voice's templates out as this program has them (`kleene voice reset`), and records what it wrote:
/// a file left as written stays this program's own (each version speaks with its own), one the person changes is
/// theirs. Nothing writes there otherwise: kleene running does not. What to say of it.
pub fn install_voice() -> Result<Vec<String>, String> {
    install_voice_in(&config_dir())
}

fn install_voice_in(dir: &Path) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut written = std::collections::BTreeMap::new();
    for (name, text) in VOICE_TEMPLATES {
        let file = dir.join(name);
        std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
        written.insert((*name).to_string(), sum(text.as_bytes()));
    }
    let marks = dir.join(VOICE_MARKS);
    let json = serde_json::to_string_pretty(&written).map_err(|e| e.to_string())?;
    std::fs::write(&marks, json).map_err(|e| format!("{}: {e}", marks.display()))?;
    Ok(vec![format!("The voice and its rules are in {}, as they came: yours to change.", dir.display())])
}

/// What was written out, and from which template.
const VOICE_MARKS: &str = ".voice-templates.json";

fn sum(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().fold(String::new(), |hex, b| format!("{hex}{b:02x}"))
}

/// The template this program carries for `name`.
fn template(name: &str) -> &'static str {
    VOICE_TEMPLATES.iter().find(|(n, _)| *n == name).map_or("", |(_, t)| t)
}

/// A file of `dir` that is the person's own: there, and not a template left as it was written out.
fn persons(dir: &Path, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(name)).ok()?;
    (marks(dir).get(name) != Some(&sum(text.as_bytes()))).then_some(text)
}

/// A template that was written out to `dir` and that the person removed.
fn removed(dir: &Path, name: &str) -> bool {
    marks(dir).contains_key(name) && !dir.join(name).exists()
}

/// What `kleene voice reset` wrote, file by file.
fn marks(dir: &Path) -> std::collections::BTreeMap<String, String> {
    std::fs::read_to_string(dir.join(VOICE_MARKS)).ok().and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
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

/// Where the bench copies its tasks: a folder made new for this run, which is its alone to remove.
pub fn scratch() -> std::io::Result<PathBuf> {
    scratch_in(&std::env::temp_dir())
}

/// A new folder in `base` that nothing made before: one that is there
/// already (an interrupted run's, of the same process number) is never taken.
pub fn scratch_in(base: &Path) -> std::io::Result<PathBuf> {
    let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut last = None;
    for attempt in 0..100 {
        let dir = base.join(format!("kleene-bench-{}-{started:x}-{attempt}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no free name")))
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
        let (moved, failed) = migrate_in(Some(&home), &root);
        assert_eq!((moved.len(), failed.len()), (2, 0));
        assert!(root.join(".kleene/memory").is_dir() && home.join(".config/kleene").is_dir());
        assert_eq!(migrate_in(Some(&home), &root), (Vec::new(), Vec::new()));
        std::fs::create_dir_all(root.join(".slm")).unwrap();
        assert_eq!(migrate_in(None, &root), (Vec::new(), Vec::new()));
        assert!(root.join(".slm").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_could_not_be_moved_is_said_with_its_source_and_target_beside_the_one_that_was() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, root) = (tmp.path().join("home"), tmp.path().join("p"));
        std::fs::create_dir_all(home.join(".config/slm")).unwrap();
        std::fs::create_dir_all(root.join(".slm")).unwrap();
        // A link to nothing is not there to `exists`, and a folder cannot be moved onto it.
        std::os::unix::fs::symlink(tmp.path().join("nowhere"), root.join(".kleene")).unwrap();
        let (moved, failed) = migrate_in(Some(&home), &root);
        assert_eq!((moved.len(), failed.len()), (1, 1), "{moved:?} {failed:?}");
        assert!(moved[0].contains(&home.join(".config/kleene").display().to_string()));
        let (old, new) = (root.join(".slm"), root.join(".kleene"));
        assert!(failed[0].starts_with("Could not move "), "{failed:?}");
        assert!(failed[0].contains(&old.display().to_string()) && failed[0].contains(&new.display().to_string()));
        assert!(old.is_dir(), "the folder that could not be moved is where it was");
    }

    #[test]
    fn the_voices_templates_written_out_are_this_programs_own_until_the_person_changes_them() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("kleene");
        assert_eq!(persons(&dir, "voice.json"), None, "nothing there: this program's own");
        install_voice_in(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("voice.json")).unwrap(), template("voice.json"));
        assert_eq!(persons(&dir, "voice.json"), None, "left as written: still this program's own");
        // Another version's template, recorded as it wrote it: not the person's either.
        let mut marks: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&std::fs::read_to_string(dir.join(VOICE_MARKS)).unwrap()).unwrap();
        std::fs::write(dir.join("voice.json"), "{\"older\": 1}").unwrap();
        marks.insert("voice.json".into(), sum(b"{\"older\": 1}"));
        std::fs::write(dir.join(VOICE_MARKS), serde_json::to_string(&marks).unwrap()).unwrap();
        assert_eq!(persons(&dir, "voice.json"), None);
        std::fs::write(dir.join("speech.toml"), "# mine\n").unwrap();
        assert_eq!(persons(&dir, "speech.toml").as_deref(), Some("# mine\n"));
        std::fs::remove_file(dir.join("voice.json")).unwrap();
        assert!(removed(&dir, "voice.json") && !removed(&dir, "speech.toml"));
        install_voice_in(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("speech.toml")).unwrap(), template("speech.toml"));
        assert!(!removed(&dir, "voice.json"));
    }

    #[test]
    fn the_benchs_folder_is_new_each_time_and_one_that_is_there_is_never_taken() {
        let tmp = tempfile::tempdir().unwrap();
        let (first, second) = (scratch_in(tmp.path()).unwrap(), scratch_in(tmp.path()).unwrap());
        assert!(first != second && first.is_dir() && second.is_dir());
        assert!(scratch_in(&tmp.path().join("absent")).is_err());
    }
}
