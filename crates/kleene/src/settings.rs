//! What kleene is set up with, built from the flags, the environment and the settings files: the chat's
//! [`Setup`](kleene_core::chat::Setup) for the core, with kleene's own MCP servers (the artist's tools, the browser).
//! This is the only place that reads the environment.

use kleene_core::events::Mode;
use kleene_core::model::{Effort, Key};
use kleene_core::tools::web::{Search, SearchService};
use std::path::{Path, PathBuf};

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
    pub context_tokens: usize,
    pub mode: Mode,
    pub sandbox: bool,
    pub web: bool,
}

/// A setting of the settings files, the later over the earlier (objects merged key by key).
fn setting(files: &[PathBuf], key: &str) -> Option<serde_json::Value> {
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

/// The permission mode the person set: `KLEENE_MODE=plan`, or `"mode": "plan"` in a settings file. A name that is
/// none is an error: taken for the default, it would let go ahead what the person meant to be asked about.
pub fn mode(root: &Path) -> Result<Option<Mode>, String> {
    variable("MODE").or_else(|| named(&files(root), "mode")).map(|mode| mode.parse()).transpose()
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
        servers.push(own("browser", &["browser", "mcp"], 120));
    }
    kleene_core::chat::Setup {
        model,
        api_key,
        base_url,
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
        skill_dirs: skill_dirs(&root),
        agent_dirs: agent_dirs(&root),
        flow_dirs: flow_dirs(&root),
        search: search().unwrap_or(None),
        settings_files,
        root,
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

/// The Chrome profile kleene works in when several are connected and none is named: `KLEENE_BROWSER_PROFILE`, else
/// `"browser_profile"` of the person's settings. (Not a project's: each profile is signed in as someone.)
pub fn browser_profile() -> Option<String> {
    let own = [config_dir().join("settings.json")];
    let name = variable("BROWSER_PROFILE").or_else(|| named(&own, "browser_profile"))?;
    Some(name.trim().to_string()).filter(|name| !name.is_empty())
}

/// Where the web is searched: `KLEENE_SEARCH`, else `"search"` of the person's settings: `chrome`, `off`,
/// `brave`, `tavily` (each with its key in `KLEENE_BRAVE_KEY` or `KLEENE_TAVILY_KEY`, else under that name in
/// `keys.json`) or the address of a `SearXNG` instance. A project's settings are not asked: what is searched for
/// goes there. With none named it is their Chrome, once kleene's extension was installed for it.
pub fn search() -> Result<Option<Search>, String> {
    let own = [config_dir().join("settings.json")];
    let named = variable("SEARCH").filter(|s| !s.trim().is_empty()).or_else(|| named(&own, "search"));
    let extension = browser_on().then(|| crate::browser::extension_dir().join("manifest.json").is_file());
    search_by(named.as_deref(), extension, |service| {
        let variable = std::env::var(format!("KLEENE_{}_KEY", service.to_uppercase())).ok();
        variable.as_deref().and_then(Key::of).or_else(|| kept_key(&keys_file(), service))
    })
}

/// `extension`: whether kleene's extension was installed; none when the browser is turned off.
fn search_by(
    named: Option<&str>,
    extension: Option<bool>,
    key: impl Fn(&str) -> Option<Key>,
) -> Result<Option<Search>, String> {
    let Some(named) = named.map(str::trim) else {
        return Ok((extension == Some(true)).then_some(Search::Chrome));
    };
    let keyed = |service: &str, of: fn(Key) -> SearchService| {
        let upper = service.to_uppercase();
        let none =
            format!("Web search is off: no key for {service} (KLEENE_{upper}_KEY, or \"{service}\" in keys.json).");
        key(service).map(of).map(Search::Service).map(Some).ok_or(none)
    };
    match named {
        "off" => Ok(None),
        "chrome" if extension.is_some() => Ok(Some(Search::Chrome)),
        "chrome" => Err("Web search is off: it is to go through Chrome, which KLEENE_NO_BROWSER=1 turns off.".into()),
        "brave" => keyed("brave", SearchService::Brave),
        "tavily" => keyed("tavily", SearchService::Tavily),
        url if url.starts_with("http://") || url.starts_with("https://") => {
            Ok(Some(Search::Service(SearchService::Searxng(url.into()))))
        }
        _ => {
            Err("Web search is off: `search` is `chrome`, `brave`, `tavily`, a SearXNG instance's address or `off`."
                .into())
        }
    }
}

/// The key kept in `keys.json` under `name`: an endpoint's URL, or a search service.
fn kept_key(file: &Path, name: &str) -> Option<Key> {
    let text = std::fs::read_to_string(file).ok()?;
    let all: serde_json::Value = serde_json::from_str(&text).ok()?;
    all[name].as_str().and_then(Key::of)
}

/// The endpoint a model of an API is asked at: `KLEENE_BASE_URL`, else `base_url` of the settings, else the
/// local server's.
pub fn base_url(files: &[PathBuf]) -> String {
    let url = variable("BASE_URL").filter(|u| !u.trim().is_empty()).or_else(|| named(files, "base_url"));
    url.map_or_else(|| DEFAULT_BASE_URL.into(), |u| u.trim().trim_end_matches('/').to_string())
}

/// The key of the endpoint at `base_url`: `KLEENE_API_KEY` for the endpoint it is set beside (`KLEENE_BASE_URL`,
/// else the local server's; never one the settings name, which `/model` changes), else the one kept for that very
/// endpoint, else `OPENAI_API_KEY` for `OpenAI`'s own. A key is never sent to an endpoint it was not given for.
pub fn api_key(base_url: &str) -> Option<Key> {
    let own_url = variable("BASE_URL").filter(|u| !u.trim().is_empty()).unwrap_or_else(|| DEFAULT_BASE_URL.into());
    let own = variable("API_KEY");
    let openai = std::env::var("OPENAI_API_KEY").ok();
    key_for(&keys_file(), base_url, own.as_deref().map(|key| (own_url.as_str(), key)), openai.as_deref())
}

/// `own`: a key given for one endpoint (its URL, the key).
fn key_for(kept: &Path, base_url: &str, own: Option<(&str, &str)>, openai: Option<&str>) -> Option<Key> {
    let kept = || kept_key(kept, same_url(base_url));
    let openai = || openai.filter(|_| same_url(base_url) == OPENAI_URL).and_then(Key::of);
    let own = own.filter(|(url, _)| same_url(url) == same_url(base_url)).and_then(|(_, key)| Key::of(key));
    own.or_else(kept).or_else(openai)
}

/// A URL as keys are kept under: without its trailing `/`.
fn same_url(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

/// The keys of the endpoints, each under its URL: `~/.config/kleene/keys.json`, readable by the person alone.
fn keys_file() -> PathBuf {
    config_dir().join("keys.json")
}

/// Keeps the person's choice of model in their settings (`~/.config/kleene/settings.json`), so the next start
/// begins with it: the model, and for a model of an API its endpoint, with its key in `keys.json`.
/// A project's settings that name a model still win in that project.
pub fn keep_model(model: &str, endpoint: Option<(&str, Option<&Key>)>) -> Result<(), String> {
    keep_model_in(&config_dir(), model, endpoint)
}

/// Keeps the layout switch on or off in the person's settings (`/layout-switch`).
pub fn keep_layout_switch(on: bool) -> Result<(), String> {
    rewrite(&config_dir().join("settings.json"), false, |all| {
        all.insert("layout_switch".into(), on.into());
    })
}

fn keep_model_in(dir: &Path, model: &str, endpoint: Option<(&str, Option<&Key>)>) -> Result<(), String> {
    rewrite(&dir.join("settings.json"), false, |all| {
        all.insert("model".into(), model.into());
        if let Some((url, _)) = endpoint {
            all.insert("base_url".into(), same_url(url).into());
        }
    })?;
    match endpoint {
        Some((url, Some(key))) => rewrite(&dir.join("keys.json"), true, |all| {
            all.insert(same_url(url).into(), key.0.clone().into());
        }),
        Some((url, None)) => rewrite(&dir.join("keys.json"), true, |all| {
            all.remove(same_url(url));
        }),
        None => Ok(()),
    }
}

/// Changes a JSON object file under a lock, two kleene at once each keeping their change; the new file replaces the
/// old whole, never seen half written. A file that is there and is not a JSON object is left as it is: an error.
/// `secret`: readable and writable by its owner alone.
fn rewrite(
    file: &Path,
    secret: bool,
    change: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
) -> Result<(), String> {
    let dir = file.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let name = file.file_name().map_or_else(|| "settings".into(), |n| n.to_string_lossy().into_owned());
    let lock = std::fs::File::create(dir.join(format!("{name}.lock"))).map_err(failed)?;
    lock.lock().map_err(failed)?;
    let mut all = match std::fs::read_to_string(file) {
        Ok(text) if text.trim().is_empty() => serde_json::Map::new(),
        Ok(text) => match serde_json::from_str(&text) {
            Ok(serde_json::Value::Object(all)) => all,
            _ => return Err(format!("{} is not a JSON object: it is left as it is", file.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(e) => return Err(failed(e)),
    };
    change(&mut all);
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())? + "\n";
    let new = dir.join(format!("{name}.new"));
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if secret {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    #[cfg(not(unix))]
    let _ = secret;
    let mut out = options.open(&new).map_err(failed)?;
    std::io::Write::write_all(&mut out, text.as_bytes()).map_err(failed)?;
    drop(out);
    std::fs::rename(&new, file).map_err(failed)
}

/// Where the voice keeps its models and its microphone's app: `~/.cache/kleene/voice`. Who speaks and hears is
/// kleene itself unless `"voice": "system"` in the settings. `KLEENE_VOICE_LEVEL` is the
/// loudness (dB) below which speech is the room's. The person's own voice speaks if its file is there
/// (`~/.config/kleene/voice.json`, or the one `KLEENE_VOICE` names), at `KLEENE_VOICE_SPEED` (0.5 to 2,
/// 1.1 unless said) and as lively as `KLEENE_VOICE_LIVE` (0 to 1). The language spoken and said, `en` unless
/// `"voice_language": "ru"` in the settings (or `KLEENE_VOICE_LANGUAGE=ru`), else Russian where the person's profile
/// (`memory/human.md`) says it: both the recognition and the speech are held to it, never guessed. `"voice_start"` (`KLEENE_VOICE_START`) is the word a request begins with;
/// `"voice_key_send"` and `"voice_key_drop"` (`KLEENE_VOICE_KEY_SEND`, `KLEENE_VOICE_KEY_DROP`) the keys that begin and
/// send a request and drop it (`"ctrl+alt+k"`).
pub fn voice(files: &[PathBuf]) -> crate::voice::Setup {
    let home = kleene_core::home().map_or_else(|| PathBuf::from("."), PathBuf::from);
    let dir = home.join(".cache/kleene/voice");
    let word = |name: &str, key: &str| {
        variable(name).or_else(|| setting(files, key).and_then(|v| v.as_str().map(str::to_string)))
    };
    crate::voice::Setup {
        who: setting(files, "voice").and_then(|v| v.as_str()?.parse().ok()).unwrap_or(crate::voice::Who::Human),
        level: variable("VOICE_LEVEL").and_then(|l| l.trim().parse().ok()),
        print: match variable("VOICE") {
            Some(file) => std::fs::read_to_string(file).ok(),
            // (Written out and then removed: the system's voice speaks.)
            None if removed(&config_dir(), "voice.json") => None,
            None => Some(persons(&config_dir(), "voice.json").unwrap_or_else(|| template("voice.json").into())),
        },
        speech: persons(&config_dir(), "speech.toml").map(|_| speech_file()),
        terms: std::fs::read_to_string(config_dir().join("terms.toml")).ok(),
        speed: variable("VOICE_SPEED").and_then(|s| s.trim().parse().ok()).unwrap_or(1.1),
        live: variable("VOICE_LIVE").and_then(|s| s.trim().parse().ok()).unwrap_or(0.0),
        language: language(word("VOICE_LANGUAGE", "voice_language").or_else(profile_language).as_deref()),
        start: word("VOICE_START", "voice_start"),
        keys: (word("VOICE_KEY_SEND", "voice_key_send"), word("VOICE_KEY_DROP", "voice_key_drop")),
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
    let profile = std::fs::read_to_string(config_dir().join("memory/human.md")).ok()?.to_lowercase();
    (profile.contains("russian") || profile.contains("русск")).then(|| "ru".to_string())
}

/// Keeps who speaks in the person's settings, for the next start.
pub fn keep_voice(who: crate::voice::Who) -> Result<(), String> {
    rewrite(&config_dir().join("settings.json"), false, |all| {
        all.insert("voice".into(), who.name().into());
    })
}

/// Keeps the voice's two keys in the person's settings, for the next start; one that is empty is kleene's own again.
pub fn keep_voice_keys(send: &str, drop: &str) -> Result<(), String> {
    rewrite(&config_dir().join("settings.json"), false, |all| {
        for (name, key) in [("voice_key_send", send), ("voice_key_drop", drop)] {
            all.remove(name);
            if !key.is_empty() {
                all.insert(name.into(), key.into());
            }
        }
    })
}

/// `KLEENE_<name>`, else the name it had before the rename (`SLM_<name>`).
fn variable(name: &str) -> Option<String> {
    std::env::var(format!("KLEENE_{name}")).or_else(|_| std::env::var(format!("SLM_{name}"))).ok()
}

/// Moves what kleene kept under its old name (`~/.config/slm`, `<project>/.slm`)
/// to the new one, where only the old one exists; says what it moved, and
/// what it could not move (from where, to where, and why).
pub fn migrate(root: &Path) -> Vec<String> {
    let home = kleene_core::home().map(PathBuf::from);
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
/// Whether `dir` is in a Git repository.
pub fn in_git(dir: &Path) -> bool {
    git_root(dir).is_some()
}

/// The folder a person's trust is asked for and kept for: the Git repository's root (one answer for all of it),
/// else the folder itself. Either covers the folders inside it.
pub fn trust_key(root: &Path) -> PathBuf {
    let key = git_root(root).unwrap_or_else(|| root.to_path_buf());
    key.canonicalize().unwrap_or(key)
}

/// The folders the person said they trust, kept in `~/.config/kleene/trusted.json`.
fn trusted_file() -> PathBuf {
    config_dir().join("trusted.json")
}

fn trusted_folders(file: &Path) -> Vec<PathBuf> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let found: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    found["folders"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(PathBuf::from).collect()
}

/// Whether the person trusts the folder kleene works in: it, or a folder it is in, is one they said yes to.
pub fn trusted(root: &Path) -> bool {
    covers(&trusted_folders(&trusted_file()), &trust_key(root))
}

fn covers(trusted: &[PathBuf], key: &Path) -> bool {
    trusted.iter().any(|folder| key.starts_with(folder))
}

/// Whether trust in this folder is kept past this run: not for the home folder, which holds everything (as Claude
/// Code, trust there is for the session only).
pub fn keeps_trust(root: &Path) -> bool {
    let home = kleene_core::home().map(PathBuf::from);
    home.is_none_or(|home| trust_key(root) != home.canonicalize().unwrap_or(home))
}

/// Keeps the person's yes for this folder. (Two kleene saying yes at once each keep theirs: the list is read and
/// written again under a lock, and the new file replaces the old whole, never seen half written.)
pub fn trust(root: &Path) -> Result<(), String> {
    let file = trusted_file();
    let dir = file.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let lock = std::fs::File::create(dir.join("trusted.json.lock")).map_err(failed)?;
    lock.lock().map_err(failed)?;
    let mut folders = trusted_folders(&file);
    let key = trust_key(root);
    if covers(&folders, &key) {
        return Ok(());
    }
    folders.push(key);
    let text = serde_json::to_string_pretty(&serde_json::json!({ "folders": folders })).map_err(|e| e.to_string())?;
    // (Under the lock, one writer at a time: the new list goes to a file of its own, then takes the old's name.)
    let new = dir.join("trusted.json.new");
    std::fs::write(&new, text + "\n").map_err(failed)?;
    std::fs::rename(&new, &file).map_err(failed)
}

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
/// not read the person's settings, memory and commands, as the bench's).
pub fn config_dir() -> PathBuf {
    match variable("CONFIG_DIR") {
        Some(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
        _ => kleene_core::home().map_or_else(|| PathBuf::from("."), PathBuf::from).join(".config/kleene"),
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
    fn web_search_is_on_only_with_a_service_it_can_use() {
        let key = |service: &str| (service == "brave").then(|| Key("k".into()));
        let search_service = |named| search_by(named, Some(true), key);
        let service = |service| Ok(Some(Search::Service(service)));
        assert_eq!(search_service(Some(" brave ")), service(SearchService::Brave(Key("k".into()))));
        let url = "http://127.0.0.1:8888";
        assert_eq!(search_service(Some(url)), service(SearchService::Searxng(url.into())));
        assert!(search_service(Some("tavily")).unwrap_err().contains("KLEENE_TAVILY_KEY"));
        assert!(search_service(Some("google")).is_err());
        // (Chrome, when nothing is named and kleene's extension was installed; or by its name.)
        assert_eq!(search_service(None), Ok(Some(Search::Chrome)));
        assert_eq!(search_service(Some("off")), Ok(None));
        assert_eq!((search_by(None, Some(false), key), search_by(None, None, key)), (Ok(None), Ok(None)));
        assert_eq!(search_by(Some("chrome"), Some(false), key), Ok(Some(Search::Chrome)));
        assert!(search_by(Some("chrome"), None, key).unwrap_err().contains("KLEENE_NO_BROWSER"));
    }

    #[test]
    fn a_chosen_model_is_kept_with_its_endpoint_and_its_key_apart() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(dir.join("settings.json"), r#"{"mode": "ask", "model": "old"}"#).unwrap();
        let key = Key("sk-test-0123456789".into());
        keep_model_in(dir, "gpt-5.2", Some(("https://api.openai.com/v1/", Some(&key)))).unwrap();
        let settings: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
        assert_eq!(settings, serde_json::json!({"mode": "ask", "model": "gpt-5.2", "base_url": OPENAI_URL}));
        let keys = dir.join("keys.json");
        assert!(!std::fs::read_to_string(dir.join("settings.json")).unwrap().contains("sk-test"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&keys).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(key_for(&keys, OPENAI_URL, None, None), Some(key.clone()));
        assert_eq!(key_for(&keys, "http://127.0.0.1:18000/v1", None, None), None, "never sent to another endpoint");
        assert_eq!(key_for(&keys, "http://127.0.0.1:18000/v1", None, Some("sk-env")), None);
        assert_eq!(key_for(&keys, OPENAI_URL, Some((OPENAI_URL, "sk-own")), None), Key::of("sk-own"));
        let local = "http://127.0.0.1:18000/v1";
        assert_eq!(key_for(&keys, local, Some((OPENAI_URL, "sk-own")), None), None, "the key set for another endpoint");
        assert_eq!(key_for(&dir.join("none.json"), OPENAI_URL, None, Some("sk-env")), Key::of("sk-env"));
        // Claude or Codex: the model alone; the endpoint and its key stay for when an API's model is chosen again.
        keep_model_in(dir, "claude:opus", None).unwrap();
        assert_eq!(key_for(&keys, OPENAI_URL, None, None), Some(key));
        // A key taken away when the endpoint is chosen with none.
        keep_model_in(dir, "local", Some((OPENAI_URL, None))).unwrap();
        assert_eq!(key_for(&keys, OPENAI_URL, None, None), None);
        std::fs::write(dir.join("settings.json"), "not json").unwrap();
        assert!(keep_model_in(dir, "codex", None).unwrap_err().contains("left as it is"));
        assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), "not json");
    }

    #[test]
    fn a_trusted_folder_covers_the_folders_inside_it_and_no_other() {
        let trusted = [PathBuf::from("/work/repo")];
        assert!(covers(&trusted, Path::new("/work/repo")));
        assert!(covers(&trusted, Path::new("/work/repo/app")));
        assert!(!covers(&trusted, Path::new("/work/repo-other")));
        assert!(!covers(&trusted, Path::new("/work")));
        assert!(!covers(&[], Path::new("/work/repo")));
    }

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
