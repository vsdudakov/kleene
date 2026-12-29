//! The endpoint of a model of an API and its key, and what the person chose, kept in their own files:
//! `~/.config/kleene/settings.json` (the model, the endpoint, the layout switch) and `keys.json` (the keys, each
//! under its endpoint's URL, readable by the person alone). A key is never sent to an endpoint it was not given for.

use super::{DEFAULT_BASE_URL, OPENAI_URL, config_dir, named, variable};
use kleene_core::model::Key;
use std::path::{Path, PathBuf};

/// The key kept in `keys.json` under `name`, an endpoint's URL.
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

/// Keeps the layout switch on or off in the person's settings (`/settings layout`).
pub fn keep_layout_switch(on: bool) -> Result<(), String> {
    rewrite(&config_dir().join("settings.json"), false, |all| {
        all.insert("layout_switch".into(), on.into());
    })
}

/// [`keep_model`] in the settings and keys of `dir`.
///
/// # Errors
///
/// When a file there cannot be rewritten.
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
