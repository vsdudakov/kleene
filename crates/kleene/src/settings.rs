//! What kleene is set up with, built from the flags, the environment and the settings files: the chat's
//! [`Setup`](kleene_core::chat::Setup) for the core, with kleene's own MCP servers (the artist's tools, the browser).
//! This is the only place that reads the environment.

use kleene_core::events::Mode;
use kleene_core::model::{Effort, Key};
use kleene_core::tools::web::Search;
use std::path::{Path, PathBuf};

mod keys;
mod migrate;
mod trust;
mod voice_files;

pub use keys::{api_key, base_url, keep_layout_switch, keep_model};
pub use migrate::migrate;
use trust::git_root;
pub use trust::{in_git, keeps_trust, trust, trust_key, trusted};
pub use voice_files::install_voice;
use voice_files::{persons, speech_file, template};

pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:18000/v1";
/// The API of `OpenAI` itself: the endpoint offered first for a model of an API.
pub const OPENAI_URL: &str = "https://api.openai.com/v1";
/// With no model named: Codex, run headless under the person's own login. A model of an
/// OpenAI-compatible endpoint is named by the person (`KLEENE_MODEL`), never assumed.
pub const DEFAULT_MODEL: &str = "codex";

/// What the person chose on the command line.
pub struct Choices {
    pub root: PathBuf,
    /// The model named on the command line, before the environment's.
    pub model: Option<String>,
    /// The endpoint of a model of an API chosen at this start (its URL and key), before the environment's.
    pub endpoint: Option<(String, Option<Key>)>,
    pub effort: Effort,
    /// The model's context for one request; none: the usual one for the model.
    pub context_tokens: Option<usize>,
    pub mode: Mode,
    pub sandbox: bool,
    pub web: bool,
}

/// A setting of the settings files, the later over the earlier (objects merged key by key).
fn setting(files: &[PathBuf], key: &str) -> Option<serde_json::Value> {
    kleene_core::settings_files::merged(files, key)
}

/// A setting that is a name: text, not empty.
fn named(files: &[PathBuf], key: &str) -> Option<String> {
    setting(files, key).and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from))
}

/// Whether a word typed in the wrong keyboard layout is turned into the right one as it is finished, as Punto
/// Switcher does: `"layout_switch": true` in the settings, or `KLEENE_LAYOUT_SWITCH=1`. Off unless said (Ctrl+T
/// turns a word by hand either way).
pub fn layout_switch(files: &[PathBuf]) -> bool {
    match variable("LAYOUT_SWITCH") {
        Some(v) => matches!(v.trim(), "1" | "true" | "on"),
        None => setting(files, "layout_switch").is_some_and(|v| v == true),
    }
}

/// The settings files, the later over the earlier: the person's, the one
/// `KLEENE_SETTINGS` names, the project's.
pub fn files(root: &Path) -> Vec<PathBuf> {
    [
        Some(config_dir().join("settings.json")),
        variable("SETTINGS").map(PathBuf::from),
        Some(root.join(".kleene/settings.json")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The project `root` is of: itself, or, for a worktree kleene made (`<project>/.kleene/worktrees/<name>`), the
/// project it was made in.
pub fn project_of(root: &Path) -> PathBuf {
    let named = |dir: &Path, name: &str| dir.file_name().is_some_and(|n| n == name);
    let project = root
        .parent()
        .filter(|worktrees| named(worktrees, "worktrees"))
        .and_then(Path::parent)
        .filter(|kleene| named(kleene, ".kleene"))
        .and_then(Path::parent);
    project.unwrap_or(root).to_path_buf()
}

/// Whether every settings file there is can be read as settings; else which cannot, and why. One that cannot is
/// not taken for none: the mode and the sandbox it names would not hold, and nothing would say so.
pub fn sound(root: &Path) -> Result<(), String> {
    for file in files(root) {
        match kleene_core::settings_files::read(&file) {
            None | Some(Ok(serde_json::Value::Object(_))) => {}
            Some(Ok(_)) => {
                return Err(format!("{} is not a JSON object of settings: fix it or remove it.", file.display()));
            }
            Some(Err(e)) => {
                return Err(format!("{} cannot be read as JSON ({e}): fix it or remove it.", file.display()));
            }
        }
    }
    Ok(())
}

/// The permission mode the person set: `KLEENE_MODE=plan`, or `"mode": "plan"` in a settings file. A name that is
/// none is an error: taken for the default, it would let go ahead what the person meant to be asked about.
pub fn mode(root: &Path) -> Result<Option<Mode>, String> {
    variable("MODE").or_else(|| named(&files(root), "mode")).map(|mode| mode.parse()).transpose()
}

/// The limits of `kleene run` the person set, where its options name none: `KLEENE_MAX_TURNS`, else `"max_turns"`
/// of the settings; `KLEENE_MAX_BUDGET_USD`, else `"max_budget_usd"`. A value that is none is an error: taken for
/// no limit, the run would cost what the person meant to bound.
pub fn limits(root: &Path) -> Result<(Option<u32>, Option<f64>), String> {
    limits_in(&files(root), &variable)
}

/// [`limits`] over the given files and environment: a variable wins over a setting.
///
/// # Errors
///
/// When a value set is not a limit.
fn limits_in(
    files: &[PathBuf],
    variable: &dyn Fn(&str) -> Option<String>,
) -> Result<(Option<u32>, Option<f64>), String> {
    let said = |name: &str, key: &str| {
        let set = setting(files, key).filter(|v| !v.is_null());
        variable(name)
            .filter(|v| !v.trim().is_empty())
            .or_else(|| set.map(|v| v.as_str().map_or_else(|| v.to_string(), String::from)))
    };
    let turns = said("MAX_TURNS", "max_turns").map(|v| max_turns(&v)).transpose()?;
    Ok((turns, said("MAX_BUDGET_USD", "max_budget_usd").map(|v| max_budget_usd(&v)).transpose()?))
}

/// `--max-turns`: a whole number of model calls, one at least.
pub fn max_turns(said: &str) -> Result<u32, String> {
    let turns = said.trim().parse().ok().filter(|turns| *turns > 0);
    turns.ok_or_else(|| format!("max_turns is a whole number of model calls, 1 or more: not `{said}`"))
}

/// `--max-budget-usd`: dollars, more than none.
pub fn max_budget_usd(said: &str) -> Result<f64, String> {
    let usd = said.trim().parse::<f64>().ok().filter(|usd| usd.is_finite() && *usd > 0.0);
    usd.ok_or_else(|| format!("max_budget_usd is a number of dollars above 0: not `{said}`"))
}

/// The person's own settings files, not the project's: what a repository holds must not loosen what holds it.
fn person_files(root: &Path) -> Vec<PathBuf> {
    let project = root.join(".kleene/settings.json");
    files(root).into_iter().filter(|file| *file != project).collect()
}

/// The sandbox of the commands: `--sandbox`, or `"sandbox"` of the person's settings — `true`, or
/// `{"read": [...], "write": [...], "network": bool}`, where `read` closes it to the system, the places it writes
/// and those named. A value of another shape closes it with nothing named: taken for none, the commands would run
/// free where the person meant to hold them.
fn sandbox(
    said: Option<&serde_json::Value>,
    choices: &Choices,
    mut writable: Vec<PathBuf>,
) -> Option<kleene_core::sandbox::Sandbox> {
    use serde_json::Value;
    /// Each path as the system names it; one that is not there stays as written.
    fn canonical(paths: Vec<PathBuf>) -> Vec<PathBuf> {
        paths.into_iter().map(|p| p.canonicalize().unwrap_or(p)).collect()
    }
    let paths = |value: Option<&Value>| -> Vec<PathBuf> {
        let listed = value.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        listed.map(PathBuf::from).collect()
    };
    let (on, readable, network) = match said {
        None | Some(Value::Bool(false)) => (choices.sandbox, None, false),
        Some(Value::Bool(true)) => (true, None, false),
        Some(Value::Object(given)) => {
            writable.extend(paths(given.get("write")));
            let network = given.get("network").and_then(Value::as_bool).unwrap_or(false);
            (true, given.contains_key("read").then(|| paths(given.get("read"))), network)
        }
        Some(_) => (true, Some(Vec::new()), false),
    };
    on.then(|| kleene_core::sandbox::Sandbox {
        writable: canonical(writable),
        network: choices.web || network,
        readable: readable.map(canonical),
    })
}

/// The chat's setup for the core: the model and the effort the person chose, for the main agent and every agent;
/// the person's settings and the project's instructions; and kleene's own MCP servers, the artist's tools and
/// the browser, started from this very program.
pub fn setup(choices: &Choices) -> kleene_core::chat::Setup {
    let home = kleene_core::home().map_or_else(|| PathBuf::from("."), PathBuf::from);
    let root = choices.root.clone();
    let settings_files = files(&root);
    let named = |flag: Option<String>, variable_name: &str, key: &str| {
        flag.or_else(|| variable(variable_name))
            .filter(|name| !name.trim().is_empty())
            .or_else(|| named(&settings_files, key))
    };
    let model = named(choices.model.clone(), "MODEL", "model").unwrap_or_else(|| DEFAULT_MODEL.into());
    let (base_url, api_key) = if let Some((url, key)) = &choices.endpoint {
        (url.trim_end_matches('/').to_string(), key.clone())
    } else {
        let url = base_url(&settings_files);
        let key = api_key(&url);
        (url, key)
    };
    let program = std::env::current_exe().map_or_else(|_| "kleene".into(), |p| p.to_string_lossy().into_owned());
    let own = |name: &str, args: &[&str], timeout: u64| kleene_core::mcp::servers::Server {
        name: name.into(),
        command: program.clone(),
        args: args.iter().map(ToString::to_string).collect(),
        timeout: Some(timeout),
        ..Default::default()
    };
    // (Blender bakes and renders in minutes; the browser answers each call in a minute.)
    let mut servers = Vec::new();
    if variable("NO_ART").is_none_or(|v| v != "1") {
        servers.push(own("art", &["art", "mcp"], 3600));
    }
    if browser_on() {
        // (This kleene and its agents work in one tab group of the browser: each starts a server of its own, and
        // all name the same session.)
        static SESSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let session = SESSION.get_or_init(|| crate::browser::session(None)).clone();
        let mut browser = own("browser", &["browser", "mcp"], 120);
        browser.env.push(("KLEENE_BROWSER_SESSION".into(), session));
        servers.push(browser);
    }
    kleene_core::chat::Setup {
        model,
        api_key,
        base_url,
        effort: choices.effort,
        mode: choices.mode,
        budget: budget(&settings_files, choices.context_tokens, kleene_core::budget::Budget::default()),
        roomy: Some(budget(&settings_files, choices.context_tokens, kleene_core::budget::Budget::roomy())),
        instructions: kleene_core::instructions::candidates(
            &git_root(&root).unwrap_or_else(|| root.clone()),
            &root,
            Some(&config_dir().join("AGENTS.md")),
        ),
        sessions: Some(kleene_core::sessions::Kept::of_project(&memory_base(), &root)),
        sandbox: sandbox(
            setting(&person_files(&root), "sandbox").as_ref(),
            choices,
            vec![
                root.clone(),
                home.join(".cargo"),
                home.join(".npm"),
                home.join("Library/Caches"),
                home.join(".cache"),
            ],
        ),
        servers,
        memory: Some(kleene_core::memory::MemoryDirs::new(&memory_base(), &root)),
        alone: false,
        skill_dirs: skill_dirs(&root),
        agent_dirs: agent_dirs(&root),
        flow_dirs: flow_dirs(&root),
        // (`KLEENE_FALLBACK=codex,cursor:auto`, or `"fallback": ["codex", "cursor:auto"]`.)
        fallback: variable("FALLBACK").map_or_else(
            || {
                let listed = setting(&settings_files, "fallback");
                listed
                    .as_ref()
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str())
                    .map(String::from)
                    .collect()
            },
            |v| v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect(),
        ),
        search: search().unwrap_or(None),
        settings_files,
        root,
        // (Of `kleene run` alone, which sets them: [`limits`].)
        max_turns: None,
        max_budget_usd: None,
    }
}

/// The limits of a request, with what one tool result shows the model as `"tool_output"` of the settings sets it:
/// `lines` and `chars` of any result, `shell_chars` of a command's output, `mcp_chars` of an MCP tool's answer.
/// Each unset, or not a number above 0, is `usual`'s: the core's own, or its own for a model of a large context.
fn budget(
    files: &[PathBuf],
    context_tokens: Option<usize>,
    usual: kleene_core::budget::Budget,
) -> kleene_core::budget::Budget {
    let bounds = setting(files, "tool_output").unwrap_or_default();
    let number = |key: &str| {
        bounds.get(key).and_then(serde_json::Value::as_u64).and_then(|n| usize::try_from(n).ok()).filter(|&n| n > 0)
    };
    kleene_core::budget::Budget {
        context_tokens: context_tokens.unwrap_or(usual.context_tokens),
        compact_after_tokens: setting(files, "compact_after_tokens")
            .and_then(|value| value.as_u64())
            .and_then(|number| usize::try_from(number).ok())
            .unwrap_or(usual.compact_after_tokens),
        result_lines: number("lines").unwrap_or(usual.result_lines),
        result_chars: number("chars").unwrap_or(usual.result_chars),
        shell_chars: number("shell_chars").or(usual.shell_chars),
        mcp_chars: number("mcp_chars"),
        ..usual
    }
}

/// Whether the person named a model: on the command line, in the environment or in a settings file. With none,
/// kleene asks at its start which model to work with.
pub fn model_named(choices: &Choices) -> bool {
    let given = |name: Option<String>| name.is_some_and(|n| !n.trim().is_empty());
    given(choices.model.clone()) || given(variable("MODEL")) || named(&files(&choices.root), "model").is_some()
}

/// Whether kleene has the person's Chrome.
fn browser_on() -> bool {
    variable("NO_BROWSER").is_none_or(|v| v != "1")
}

/// Whose tabs this browser server works in: named by the kleene that started it (`KLEENE_BROWSER_SESSION`).
pub fn browser_session() -> Option<String> {
    variable("BROWSER_SESSION")
}

/// The browser profile kleene works in when several are connected and none is named: `KLEENE_BROWSER_PROFILE`, else
/// `"browser_profile"` of the person's settings. (Not a project's: each profile is signed in as someone.)
pub fn browser_profile() -> Option<String> {
    let own = [config_dir().join("settings.json")];
    let name = variable("BROWSER_PROFILE").or_else(|| named(&own, "browser_profile"))?;
    Some(name.trim().to_string()).filter(|name| !name.is_empty())
}

/// Where the web is searched: `KLEENE_SEARCH`, else `"search"` of the person's settings: `chrome`, `model` or `off`.
/// A project's settings are not asked: what is searched for goes there. With none named it is their Chrome, once
/// kleene's extension was installed for it, else the program of the agent's model (a server has no Chrome).
pub fn search() -> Result<Option<Search>, String> {
    let own = [config_dir().join("settings.json")];
    let named = variable("SEARCH").filter(|s| !s.trim().is_empty()).or_else(|| named(&own, "search"));
    let written = |kind| crate::browser::extension_dir(kind).join("manifest.json").is_file();
    let extension =
        browser_on().then(|| written(crate::browser::Kind::Chrome) || written(crate::browser::Kind::Firefox));
    search_by(named.as_deref(), extension)
}

/// `extension`: whether kleene's extension was installed; none when the browser is turned off.
fn search_by(named: Option<&str>, extension: Option<bool>) -> Result<Option<Search>, String> {
    let Some(named) = named.map(str::trim) else {
        return Ok(Some(if extension == Some(true) { Search::Chrome } else { Search::Model }));
    };
    match named {
        "off" => Ok(None),
        "model" => Ok(Some(Search::Model)),
        "chrome" if extension.is_some() => Ok(Some(Search::Chrome)),
        "chrome" => Err("Web search is off: it is to go through Chrome, which KLEENE_NO_BROWSER=1 turns off.".into()),
        _ => Err("Web search is off: `search` is `chrome`, `model` or `off`.".into()),
    }
}

/// Where the voice keeps its models and its microphone's app: `~/.cache/kleene/voice`.
/// `KLEENE_VOICE_LEVEL` is the
/// loudness (dB) below which speech is the room's. The person's own voice speaks if its file is there
/// (`~/.config/kleene/voice.json`, or the one `KLEENE_VOICE` names), at `KLEENE_VOICE_SPEED` (0.5 to 2,
/// 1.1 unless said) and as lively as `KLEENE_VOICE_LIVE` (0 to 1). The language spoken and said, `en` unless
/// `"voice_language": "ru"` in the settings (or `KLEENE_VOICE_LANGUAGE=ru`), else Russian where the person's profile
/// (`memory/human.md`) says it: both the recognition and the speech are held to it, never guessed. `"voice_start"` (`KLEENE_VOICE_START`) is the word a request begins with,
/// `"voice_send"` the one that sends it and `"voice_cancel"` the one that drops it.
pub fn voice(files: &[PathBuf]) -> crate::voice::Setup {
    let home = kleene_core::home().map_or_else(|| PathBuf::from("."), PathBuf::from);
    let dir = home.join(".cache/kleene/voice");
    let word = |name: &str, key: &str| {
        variable(name).or_else(|| setting(files, key).and_then(|v| v.as_str().map(str::to_string)))
    };
    crate::voice::Setup {
        level: variable("VOICE_LEVEL").and_then(|l| l.trim().parse().ok()),
        print: match variable("VOICE") {
            Some(file) => std::fs::read_to_string(&file).map_err(|e| format!("KLEENE_VOICE {file}: {e}")),
            None => Ok(persons(&config_dir(), "voice.json").unwrap_or_else(|| template("voice.json").into())),
        },
        speech: persons(&config_dir(), "speech.toml").map(|_| speech_file()),
        terms: std::fs::read_to_string(config_dir().join("terms.toml")).ok(),
        speed: variable("VOICE_SPEED").and_then(|s| s.trim().parse().ok()).unwrap_or(1.1),
        live: variable("VOICE_LIVE").and_then(|s| s.trim().parse().ok()).unwrap_or(0.0),
        language: language(word("VOICE_LANGUAGE", "voice_language").or_else(profile_language).as_deref()),
        start: word("VOICE_START", "voice_start"),
        stop: word("VOICE_SEND", "voice_send"),
        cancel: word("VOICE_CANCEL", "voice_cancel"),
        dir,
    }
}

/// The voice's language as given: `ru` (`ru`, `russian`, `русский`), else `en`, the two it speaks.
pub fn language(given: Option<&str>) -> &'static str {
    match given.map(|l| l.trim().to_lowercase()) {
        Some(l) if l == "ru" || l.starts_with("rus") || l.starts_with("рус") => "ru",
        _ => "en",
    }
}

/// The language the person's profile (what kleene keeps of who they are) says they speak, where it names Russian.
fn profile_language() -> Option<String> {
    let profile = std::fs::read_to_string(memory_base().join("memory/human.md")).ok()?.to_lowercase();
    (profile.contains("russian") || profile.contains("русск")).then(|| "ru".to_string())
}

/// `KLEENE_<name>`, else the name it had before the rename (`SLM_<name>`).
fn variable(name: &str) -> Option<String> {
    std::env::var(format!("KLEENE_{name}")).or_else(|_| std::env::var(format!("SLM_{name}"))).ok()
}

/// The person's own folder of kleene: `~/.config/kleene`, or the one `KLEENE_CONFIG_DIR` names (a kleene that must
/// not read the person's settings, memory and commands, as the bench's).
pub fn config_dir() -> PathBuf {
    match variable("CONFIG_DIR") {
        Some(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
        _ => kleene_core::home().map_or_else(|| PathBuf::from("."), PathBuf::from).join(".config/kleene"),
    }
}

/// Where all the memory is: `~/.kleene`, or the folder `KLEENE_CONFIG_DIR` names (a kleene that must not read the
/// person's memory, as the bench's).
pub fn memory_base() -> PathBuf {
    match variable("CONFIG_DIR") {
        Some(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
        _ => kleene_core::home().map_or_else(|| PathBuf::from("."), PathBuf::from).join(".kleene"),
    }
}

/// Where custom commands are: the project's, then the person's.
pub fn command_dirs(root: &Path) -> Vec<PathBuf> {
    vec![root.join(".kleene/commands"), config_dir().join("commands")]
}

/// The folders of skills, the first's winning: the project's (`.kleene/skills`, then Claude Code's `.claude/skills`),
/// then the person's (`~/.config/kleene/skills`, then `~/.claude/skills`, which a kleene with its own
/// `KLEENE_CONFIG_DIR`, as the bench's, does not read).
pub fn skill_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.join(".kleene/skills"), root.join(".claude/skills"), config_dir().join("skills")];
    if variable("CONFIG_DIR").is_none()
        && let Some(home) = kleene_core::home()
    {
        dirs.push(PathBuf::from(home).join(".claude/skills"));
    }
    dirs
}

/// The folders of agents of one's own, the first winning: the project's (`.kleene/agents`, then Claude Code's
/// `.claude/agents`), then the person's (`~/.config/kleene/agents`, then `~/.claude/agents`, not read by a kleene
/// with its own `KLEENE_CONFIG_DIR`).
pub fn agent_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.join(".kleene/agents"), root.join(".claude/agents"), config_dir().join("agents")];
    if variable("CONFIG_DIR").is_none()
        && let Some(home) = kleene_core::home()
    {
        dirs.push(PathBuf::from(home).join(".claude/agents"));
    }
    dirs
}

/// The folders of flows of one's own, the first winning: the project's `.kleene/flows`, then the person's
/// `~/.config/kleene/flows`.
pub fn flow_dirs(root: &Path) -> Vec<PathBuf> {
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
    fn the_voice_speaks_english_unless_russian_is_chosen() {
        assert_eq!(language(None), "en");
        assert_eq!(language(Some(" EN ")), "en");
        for russian in ["ru", " RU", "russian", "Русский"] {
            assert_eq!(language(Some(russian)), "ru", "{russian}");
        }
        for other in ["", "auto", "pt", "-l"] {
            assert_eq!(language(Some(other)), "en", "{other}");
        }
    }

    #[test]
    fn the_sandbox_is_the_flag_or_the_person_s_setting_and_a_setting_of_another_shape_closes_it() {
        let choices = |sandbox: bool, web: bool| Choices {
            root: PathBuf::from("/work/p"),
            model: None,
            endpoint: None,
            effort: Effort::Medium,
            context_tokens: None,
            mode: Mode::default(),
            sandbox,
            web,
        };
        let usual = || vec![PathBuf::from("/work/p")];
        let of = |said: Option<serde_json::Value>, on: bool, web: bool| {
            super::sandbox(said.as_ref(), &choices(on, web), usual())
        };
        assert_eq!(of(None, false, false), None);
        assert_eq!(of(Some(serde_json::json!(false)), false, false), None);
        let open = of(None, true, true).unwrap();
        assert_eq!((open.writable, open.network, open.readable), (usual(), true, None));
        assert_eq!(of(Some(serde_json::json!(true)), false, false).unwrap().readable, None);
        let closed = of(
            Some(serde_json::json!({"read": ["/opt/tools"], "write": ["/runs/1/home"], "network": true})),
            false,
            false,
        )
        .unwrap();
        assert_eq!(closed.writable, [PathBuf::from("/work/p"), PathBuf::from("/runs/1/home")]);
        assert_eq!(closed.readable, Some(vec![PathBuf::from("/opt/tools")]));
        assert!(closed.network);
        let open_object = of(Some(serde_json::json!({"write": ["/x"]})), false, false).unwrap();
        assert_eq!(open_object.readable, None, "no `read`: the whole disk is read");
        let odd = of(Some(serde_json::json!("closed")), false, false).unwrap();
        assert_eq!((odd.readable, odd.network), (Some(Vec::new()), false));
    }

    #[test]
    fn the_sandbox_is_read_from_the_person_s_settings_not_the_project_s() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join(".kleene")).unwrap();
        std::fs::write(root.path().join(".kleene/settings.json"), r#"{"sandbox": {"write": ["/"]}}"#).unwrap();
        assert!(!person_files(root.path()).contains(&root.path().join(".kleene/settings.json")));
        assert_eq!(setting(&person_files(root.path()), "sandbox").and_then(|s| s.get("write").cloned()), None);
    }

    #[test]
    fn the_summary_threshold_defaults_to_sixty_thousand_and_can_be_set_or_disabled() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings.json");
        let files = std::slice::from_ref(&file);
        let usual = kleene_core::budget::Budget::default();
        let budget = |files, context| budget(files, Some(context), usual);
        assert_eq!(budget(files, 120_000).compact_after_tokens, 60_000);
        for threshold in [45_000, 0] {
            std::fs::write(&file, serde_json::json!({"compact_after_tokens": threshold}).to_string()).unwrap();
            assert_eq!(budget(files, 120_000).compact_after_tokens, threshold);
        }
    }

    #[test]
    fn the_bounds_of_a_tool_result_are_the_settings_over_the_core_s_own() {
        let tmp = tempfile::tempdir().unwrap();
        let (person, project) = (tmp.path().join("person.json"), tmp.path().join("project.json"));
        let usual = kleene_core::budget::Budget::default();
        let roomy = budget(std::slice::from_ref(&person), None, kleene_core::budget::Budget::roomy());
        assert_eq!(
            (roomy.context_tokens, roomy.compact_after_tokens, roomy.result_lines, roomy.shell_chars),
            (200_000, 150_000, 2_000, Some(30_000)),
            "a model of a large context, nothing set"
        );
        let budget = |files, context| budget(files, Some(context), usual);
        let none = budget(std::slice::from_ref(&person), 50_000);
        assert_eq!(
            (none.context_tokens, none.result_lines, none.result_chars, none.shell_chars, none.mcp_chars),
            (50_000, usual.result_lines, usual.result_chars, None, None),
            "unset: as before"
        );
        std::fs::write(&person, r#"{"tool_output": {"shell_chars": 30000, "mcp_chars": 100000, "lines": 0}}"#).unwrap();
        std::fs::write(&project, r#"{"tool_output": {"chars": 4000, "mcp_chars": "many"}}"#).unwrap();
        let set = budget(&[person.clone(), project], 50_000);
        assert_eq!(
            (set.result_lines, set.result_chars, set.shell_chars, set.mcp_chars),
            (usual.result_lines, 4000, Some(30_000), None),
            "merged key by key; a key that is no number above 0 is unset"
        );
    }

    #[test]
    fn the_limits_of_a_run_are_the_environment_s_then_the_settings_and_a_wrong_one_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings.json");
        let files = [file.clone()];
        let none = |_: &str| None;
        assert_eq!(limits_in(&files, &none), Ok((None, None)));
        std::fs::write(&file, r#"{"max_turns": 40, "max_budget_usd": 2.5}"#).unwrap();
        assert_eq!(limits_in(&files, &none), Ok((Some(40), Some(2.5))));
        let set = |name: &str| (name == "MAX_TURNS").then(|| "7".to_string());
        assert_eq!(limits_in(&files, &set), Ok((Some(7), Some(2.5))));
        // (Taken for no limit, the run would cost what it was to be kept from.)
        std::fs::write(&file, r#"{"max_turns": "many"}"#).unwrap();
        assert!(limits_in(&files, &none).unwrap_err().contains("max_turns is a whole number"));
        std::fs::write(&file, r#"{"max_budget_usd": 0}"#).unwrap();
        assert!(limits_in(&files, &none).unwrap_err().contains("max_budget_usd is a number of dollars above 0"));
        assert_eq!((max_turns(" 3 "), max_budget_usd("0.5")), (Ok(3), Ok(0.5)));
        assert!(max_turns("0").is_err() && max_turns("1.5").is_err() && max_budget_usd("inf").is_err());
    }

    #[test]
    fn web_search_is_in_chrome_by_the_model_s_program_or_off() {
        // (Chrome, when nothing is named and kleene's extension was installed; or by its name.)
        assert_eq!(search_by(None, Some(true)), Ok(Some(Search::Chrome)));
        assert_eq!(search_by(Some(" chrome "), Some(false)), Ok(Some(Search::Chrome)));
        assert_eq!(search_by(Some("off"), Some(true)), Ok(None));
        // (Without Chrome, no extension or the browser turned off, the program of the agent's model; or by its name.)
        let model = Ok(Some(Search::Model));
        assert_eq!((search_by(None, Some(false)), search_by(None, None)), (model.clone(), model.clone()));
        assert_eq!((search_by(Some("model"), Some(true)), search_by(Some(" model "), None)), (model.clone(), model));
        assert_eq!(search_by(Some("off"), None), Ok(None));
        assert!(search_by(Some("chrome"), None).unwrap_err().contains("KLEENE_NO_BROWSER"));
        // (The services of old are named no more: said, not taken for Chrome.)
        for gone in ["brave", "tavily", "http://127.0.0.1:8888"] {
            assert!(search_by(Some(gone), Some(true)).unwrap_err().contains("`chrome`, `model` or `off`"), "{gone}");
        }
    }
}
