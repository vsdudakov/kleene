//! What kleene is set up with, built from the flags, the environment and the settings files: the chat's
//! [`Setup`] for the core, and the workflows' configuration for their MCP server (`kleene flows mcp`).
//! This is the only place that reads the environment.

use kleene_core::events::Mode;
use kleene_core::model::Effort;
use kleene_flows::budget::Budget;
use kleene_flows::config::SplitConfig;
use kleene_flows::memory::MemoryDirs;
use kleene_flows::{Config, Endpoint, Limits};
use std::path::{Path, PathBuf};

pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:18000/v1";
/// With no model named: Codex, run headless under the person's own login. A model of an
/// OpenAI-compatible endpoint is named by the person (`KLEENE_MODEL`), never assumed.
pub const DEFAULT_MODEL: &str = "codex";

/// What the person chose on the command line.
pub struct Choices {
    pub root: PathBuf,
    /// The model named on the command line, before the environment's.
    pub model: Option<String>,
    pub effort: Effort,
    pub context_tokens: usize,
    pub mode: Mode,
    pub sandbox: bool,
    pub web: bool,
}

/// The settings files, the later over the earlier: the person's, the one
/// `KLEENE_SETTINGS` names, the project's.
fn files(root: &Path) -> Vec<PathBuf> {
    [
        Some(config_dir().join("settings.json")),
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
    let named = variable("MODE").or_else(|| kleene_flows::config::named(&files(root), "mode"));
    named.is_some_and(|mode| mode.trim().eq_ignore_ascii_case("ask"))
}

/// The configuration the workflows' MCP server starts each call from: the person's settings and the project's,
/// the model and the effort chosen (each call names the main agent's, which come first).
pub fn flows_config(choices: &Choices) -> Config {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let root = choices.root.clone();
    // `KLEENE_SETTINGS` names one more settings file, read after the user's
    // and before the project's (which stays the one "don't ask again" writes to).
    let settings_files = files(&root);
    // The command line, then the environment, then the settings files, then the default.
    let named = |flag: Option<String>, variable_name: &str, key: &str| {
        flag.or_else(|| variable(variable_name))
            .filter(|name| !name.trim().is_empty())
            .or_else(|| kleene_flows::config::named(&settings_files, key))
    };
    let model = named(choices.model.clone(), "MODEL", "model").unwrap_or_else(|| DEFAULT_MODEL.into());
    let reviewer = named(None, "REVIEWER", "reviewer");
    Config {
        general_agent: true,
        without: Vec::new(),
        languages: std::sync::Arc::new(kleene_flows::languages::Registry::default()),
        endpoint: Endpoint { base_url: variable("BASE_URL").unwrap_or_else(|| DEFAULT_BASE_URL.into()), model },
        effort: choices.effort.to_string().parse().unwrap_or(kleene_flows::model::Effort::Medium),
        budget: Budget { context_tokens: choices.context_tokens, ..Budget::default() },
        limits: Limits::default(),
        memory: MemoryDirs { global: config_dir().join("memory"), project: root.join(".kleene/memory") },
        flow_dirs: flow_dirs(&root),
        runs_dir: Some(root.join(".kleene/runs")),
        sessions_dir: Some(root.join(".kleene/sessions")),
        command_dirs: command_dirs(&root),
        settings_files,
        check: None,
        protect: Vec::new(),
        mode: serde_json::from_value(serde_json::to_value(choices.mode).unwrap_or_default()).unwrap_or_default(),
        instructions: kleene_flows::instructions::candidates(
            &git_root(&root).unwrap_or_else(|| root.clone()),
            &root,
            Some(&config_dir().join("AGENTS.md")),
        ),
        max_agents: 4,
        reviewer,
        scratch_dir: Some(std::env::temp_dir().join(format!("kleene-samples-{}", std::process::id()))),
        replay_reasoning: false,
        web: choices.web,
        samples: None,
        sandbox: choices.sandbox.then(|| kleene_flows::sandbox::Sandbox {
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
        split: SplitConfig { enabled: false, ..SplitConfig::default() },
        root,
    }
}

/// The chat's setup for the core: the model and the effort the person chose, for the main agent and every agent;
/// the person's settings and the project's instructions; and kleene's own MCP servers, the browser and the
/// workflows, started from this very program.
pub fn setup(choices: &Choices) -> kleene_core::chat::Setup {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let root = choices.root.clone();
    let settings_files = files(&root);
    let named = |flag: Option<String>, variable_name: &str, key: &str| {
        flag.or_else(|| variable(variable_name))
            .filter(|name| !name.trim().is_empty())
            .or_else(|| kleene_flows::config::named(&settings_files, key))
    };
    let model = named(choices.model.clone(), "MODEL", "model").unwrap_or_else(|| DEFAULT_MODEL.into());
    let program = std::env::current_exe().map_or_else(|_| "kleene".into(), |p| p.to_string_lossy().into_owned());
    let own = |name: &str, args: &[&str], timeout: u64| kleene_core::mcp::servers::Server {
        name: name.into(),
        command: program.clone(),
        args: args.iter().map(ToString::to_string).collect(),
        timeout: Some(timeout),
        ..Default::default()
    };
    // (A workflow may work for hours; the browser answers each call in a minute. `KLEENE_NO_FLOWS=1`: the agent
    // without its workflows, as the bench measures them.)
    let mut servers = Vec::new();
    if variable("NO_FLOWS").is_none_or(|v| v != "1") {
        // (A workflow's commands are as fenced in as the agent's own: the same sandbox, the same network.)
        let mut args = vec!["flows", "mcp"];
        if choices.sandbox {
            args.push("--sandbox");
        }
        if choices.web {
            args.push("--web");
        }
        servers.push(own("flows", &args, 6 * 3600));
    }
    if variable("NO_BROWSER").is_none_or(|v| v != "1") {
        servers.push(own("browser", &["browser", "mcp"], 120));
    }
    kleene_core::chat::Setup {
        model,
        base_url: variable("BASE_URL").unwrap_or_else(|| DEFAULT_BASE_URL.into()),
        effort: choices.effort,
        mode: choices.mode,
        budget: kleene_core::budget::Budget { context_tokens: choices.context_tokens, ..Default::default() },
        instructions: kleene_core::instructions::candidates(
            &git_root(&root).unwrap_or_else(|| root.clone()),
            &root,
            Some(&config_dir().join("AGENTS.md")),
        ),
        sessions_dir: Some(root.join(".kleene/sessions")),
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
        servers,
        memory: Some(kleene_core::memory::MemoryDirs::new(&config_dir(), &root)),
        alone: false,
        settings_files,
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

/// The person's own folder of kleene: `~/.config/kleene`, or the one `KLEENE_CONFIG_DIR` names (a kleene that must
/// not read the person's settings, memory and workflows, as the bench's).
pub fn config_dir() -> PathBuf {
    match variable("CONFIG_DIR") {
        Some(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
        _ => std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from).join(".config/kleene"),
    }
}

/// Where custom commands are: the project's, then the person's.
pub fn command_dirs(root: &Path) -> Vec<PathBuf> {
    vec![root.join(".kleene/commands"), config_dir().join("commands")]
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
    config_dir().join("flows")
}

fn flow_dirs(root: &Path) -> Vec<PathBuf> {
    vec![root.join(".kleene/flows"), config_dir().join("flows")]
}

/// Whether the terminal shows 24-bit colour, as `COLORTERM` says.
pub fn truecolor() -> bool {
    std::env::var("COLORTERM").is_ok_and(|v| matches!(v.as_str(), "truecolor" | "24bit"))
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
}
