//! kleene's browser extension: its files, written to a folder and installed in a browser.

use super::{EXTENSION_ID, HIDDEN};
use serde_json::{Value, json};
use std::io::Write;

/// The browser an extension is written out for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Chrome,
    Firefox,
}

/// The extension's manifest for each browser: Firefox has a background script where Chrome has a service worker,
/// an id of its own, and a content security policy that lets it reach kleene on 127.0.0.1.
const MANIFESTS: [(Kind, &[u8]); 2] = [
    (Kind::Chrome, include_bytes!("../../../../extension/manifest.chrome.json")),
    (Kind::Firefox, include_bytes!("../../../../extension/manifest.firefox.json")),
];

/// The extension bundled with kleene, beside its manifest: the same for every browser.
pub(super) const EXTENSION: &[(&str, &[u8])] = &[
    ("background.js", include_bytes!("../../../../extension/background.js")),
    ("link.js", include_bytes!("../../../../extension/link.js")),
    ("debug.js", include_bytes!("../../../../extension/debug.js")),
    ("page.js", include_bytes!("../../../../extension/page.js")),
    ("search.js", include_bytes!("../../../../extension/search.js")),
    ("popup.html", include_bytes!("../../../../extension/popup.html")),
    ("popup.js", include_bytes!("../../../../extension/popup.js")),
    ("README.md", include_bytes!("../../../../extension/README.md")),
    ("icon-16.png", include_bytes!("../../../../extension/icon-16.png")),
    ("icon-32.png", include_bytes!("../../../../extension/icon-32.png")),
    ("icon-48.png", include_bytes!("../../../../extension/icon-48.png")),
    ("icon-128.png", include_bytes!("../../../../extension/icon-128.png")),
];

/// Where the extension is written out for the browser to load: `~/.config/kleene/extension`, and
/// `extension-firefox` beside it.
pub fn extension_dir(kind: Kind) -> std::path::PathBuf {
    crate::settings::config_dir().join(if kind == Kind::Chrome { "extension" } else { "extension-firefox" })
}

/// Writes the extension for `kind` out to `dir`, with `secret` beside it (`token.json`, the person's alone to
/// read), each file only where it differs: after kleene is updated, the extension the browser loaded from there is
/// this version's at its next reload. Whether a file changed.
pub fn write_extension(dir: &std::path::Path, kind: Kind, secret: &str) -> Result<bool, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(failed)?;
    let manifest = MANIFESTS.iter().find(|(of, _)| *of == kind).map_or(&[][..], |(_, text)| *text);
    let paired = json!({"token": secret}).to_string();
    let build = format!("export const BUILD = \"{}\";\n", crate::update::current());
    let files = EXTENSION.iter().copied().chain([
        ("manifest.json", manifest),
        ("build.js", build.as_bytes()),
        ("token.json", paired.as_bytes()),
    ]);
    let mut changed = false;
    for (name, text) in files {
        let file = dir.join(name);
        if std::fs::read(&file).is_ok_and(|old| old == text) {
            continue;
        }
        if name == "token.json" {
            // (Made anew, so that it is the person's alone from its first byte.)
            let _ = std::fs::remove_file(&file);
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(&file).and_then(|mut made| made.write_all(text)).map_err(failed)?;
        } else {
            std::fs::write(&file, text).map_err(failed)?;
        }
        changed = true;
    }
    Ok(changed)
}

/// The kleene that wrote the extension in `dir` out (`build.js`); none for one written before 1.0.49, or not at all.
pub(super) fn build(dir: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("build.js")).ok()?;
    Some(text.split('"').nth(1)?.to_string())
}

/// Brings each extension written out under `config` up to this kleene: after an update, the browser's copy is
/// this version's without `kleene browser install`. One never installed is not, and one a newer kleene wrote is
/// left as it is (two kleenes of different versions do not write over each other in turns).
pub fn refresh(config: &std::path::Path, secret: &str) {
    for (kind, name) in [(Kind::Chrome, "extension"), (Kind::Firefox, "extension-firefox")] {
        let dir = config.join(name);
        let older = build(&dir).is_none_or(|b| crate::update::newer(crate::update::current(), &b).is_some());
        if older && dir.join("manifest.json").is_file() {
            let _ = write_extension(&dir, kind, secret);
        }
    }
}

/// `kleene browser install`: writes the extension for `kind` out to `dir`, with `secret`, and says how to load it;
/// an `mcp.browser` server an older kleene named in the settings is taken out, the browser being kleene's own now.
/// Says what it did.
pub fn install(
    settings: &std::path::Path,
    dir: &std::path::Path,
    kind: Kind,
    secret: &str,
) -> Result<Vec<String>, String> {
    let mut said = Vec::new();
    if let Ok(text) = std::fs::read_to_string(settings) {
        let mut value: Value =
            serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", settings.display()))?;
        if value["mcp"].as_object_mut().and_then(|servers| servers.remove("browser")).is_some() {
            let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
            std::fs::write(settings, text + "\n").map_err(|e| e.to_string())?;
            said.push(format!(
                "The old `mcp.browser` server is out of {}: the browser is built in.",
                settings.display()
            ));
        }
    }
    let changed = write_extension(dir, kind, secret)?;
    if kind == Kind::Firefox {
        said.extend([
            format!("kleene's extension for Firefox (139 or later) is in {}.", dir.display()),
            String::new(),
            "Load it in Firefox:".into(),
            "  1. Open about:debugging#/runtime/this-firefox".into(),
            format!("  2. Load Temporary Add-on → choose {}", dir.join("manifest.json").display()),
            format!("     {HIDDEN}"),
            String::new(),
            "Firefox keeps an add-on loaded so until it is closed: load it again after a restart. (One that stays \
             is signed by Mozilla; Firefox Developer Edition and Nightly keep an unsigned one with \
             xpinstall.signatures.required off.)"
                .into(),
            if changed {
                "Loaded it before? Press Reload on its card in about:debugging: it is this version now.".into()
            } else {
                "Loaded it before? Nothing to do: it is this version already.".into()
            },
        ]);
        return Ok(said);
    }
    said.extend([
        format!("kleene's extension for Chrome is in {}.", dir.display()),
        String::new(),
        "Load it in Chrome once:".into(),
        "  1. Open chrome://extensions".into(),
        "  2. Turn on Developer mode (top right)".into(),
        format!("  3. Load unpacked → choose {}", dir.display()),
        format!("     {HIDDEN}"),
        String::new(),
        if changed {
            "Loaded it before? Press ↻ on kleene's card in chrome://extensions: it is this version now.".into()
        } else {
            "Loaded it before? Nothing to do: it is this version already.".into()
        },
        format!("(Its id is {EXTENSION_ID}. Any Chromium browser loads it the same way: Edge, Brave, Arc.)"),
    ]);
    Ok(said)
}
