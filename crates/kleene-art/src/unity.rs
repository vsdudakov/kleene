//! A Unity project read as files, without Unity: every asset has a `.meta`
//! with its GUID, and scenes, prefabs and materials name each other by
//! GUID. What an import or a move breaks (a pink material, a missing
//! prefab, a script that is not there) is a GUID nothing has. And Unity
//! itself run without its window, where it is installed.

use kleene_core::Interrupt;
use kleene_core::process;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

static NAMED: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Names Unity's program from the settings (`tools.unity`).
pub fn configure(program: Option<PathBuf>) {
    if let Ok(mut named) = NAMED.write() {
        *named = program;
    }
}

/// Where Unity is: `KLEENE_UNITY`, else the settings' `tools.unity`, else
/// the newest editor Unity Hub installed on macOS.
pub fn program() -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os("KLEENE_UNITY").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(named));
    }
    if let Some(named) = NAMED.read().ok().and_then(|named| named.clone()) {
        return Ok(named);
    }
    let mut editors: Vec<PathBuf> = std::fs::read_dir("/Applications/Unity/Hub/Editor")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("Unity.app/Contents/MacOS/Unity"))
        .filter(|p| p.is_file())
        .collect();
    editors.sort();
    editors.pop().ok_or_else(|| {
        "Unity was not found: install an editor with Unity Hub, or name its program in settings.json (`tools.unity`) or KLEENE_UNITY.".to_string()
    })
}

/// Whether `dir` is a Unity project.
pub fn is_project(dir: &Path) -> bool {
    dir.join("Assets").is_dir() && dir.join("ProjectSettings").is_dir()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Files and folders under `Assets`.
    pub assets: usize,
    /// Assets with no `.meta` beside them (Unity gives them a new GUID, and what named them loses them).
    pub missing_meta: Vec<String>,
    /// `.meta` files of assets that are gone.
    pub orphan_meta: Vec<String>,
    /// A GUID two assets have.
    pub duplicates: Vec<String>,
    /// `<file>: <guid>`: a scene, prefab or material naming an asset nothing has.
    pub broken: Vec<String>,
    /// `<file>: <reference>, …`: a reference Unity reads as nothing, though its GUID names an asset: `fileID: 0`,
    /// or an imported asset (a texture, a sound) named without `type: 3`.
    pub unread: Vec<String>,
    /// Whether the packages' own assets could be read (`Library/PackageCache`).
    pub packages_known: bool,
}

/// Files that name other assets by GUID, as text.
const NAMING: &[&str] = &[
    "unity",
    "prefab",
    "mat",
    "asset",
    "controller",
    "overrideController",
    "anim",
    "playable",
    "mixer",
    "spriteatlas",
    "physicMaterial",
    "terrainlayer",
    "lighting",
    "preset",
    "asmdef",
];

fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
        // (Unity itself does not import what begins with a dot or ends with `~`.)
        if name.starts_with('.') || name.ends_with('~') || name == "cvs" {
            continue;
        }
        found.push(path.clone());
        if path.is_dir() {
            walk(&path, found);
        }
    }
}

fn guid_of(meta: &Path) -> Option<String> {
    let text = std::fs::read_to_string(meta).ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix("guid: "))?;
    Some(line.trim().to_string())
}

/// The GUIDs `text` names: `guid: <32 hex>`.
fn named(text: &str) -> BTreeSet<&str> {
    let mut found = BTreeSet::new();
    for (at, _) in text.match_indices("guid: ") {
        if let Some(guid) = text.get(at + 6..at + 38).filter(|g| g.bytes().all(|b| b.is_ascii_hexdigit())) {
            found.insert(guid);
        }
    }
    found
}

/// The references `{fileID: N, guid: G, type: T}` in `text`: (the reference as written, N, G, T).
fn references(text: &str) -> Vec<(&str, i64, &str, Option<u8>)> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("{fileID: ") {
        let tail = &rest[at..];
        let Some(end) = tail.find('}') else { break };
        let reference = &tail[..=end];
        let field =
            |name: &str| reference.split(name).nth(1).map(|v| v.split([',', '}']).next().unwrap_or_default().trim());
        if let (Some(id), Some(guid)) = (field("fileID: ").and_then(|v| v.parse::<i64>().ok()), field("guid: ")) {
            found.push((reference, id, guid, field("type: ").and_then(|v| v.parse::<u8>().ok())));
        }
        rest = &tail[end..];
    }
    found
}

/// The reference an imported asset's own object is named by, from its `.meta`: a texture's, a model's, a sound's.
fn imported_object(meta: &str) -> Option<i64> {
    let importer = meta.lines().find(|l| l.ends_with("Importer:") && !l.starts_with(' '))?;
    match importer.trim_end_matches(':') {
        "TextureImporter" => Some(2_800_000),
        "AudioImporter" => Some(8_300_000),
        _ => None,
    }
}

/// Unity's own built-in assets: nothing in the project has them.
fn built_in(guid: &str) -> bool {
    guid.starts_with("0000000000000000") && guid.ends_with("000000000000000")
}

pub fn check(project: &Path) -> Result<Report, String> {
    if !is_project(project) {
        return Err("not a Unity project: no Assets and ProjectSettings folders here".into());
    }
    let relative = |path: &Path| path.strip_prefix(project).unwrap_or(path).to_string_lossy().into_owned();
    let mut report = Report { packages_known: project.join("Library/PackageCache").is_dir(), ..Report::default() };
    let mut all = Vec::new();
    walk(&project.join("Assets"), &mut all);
    let mut known: BTreeMap<String, String> = BTreeMap::new();
    // (The object an imported asset is named by, where its kind tells it.)
    let mut objects: BTreeMap<String, i64> = BTreeMap::new();
    for path in &all {
        let is_meta = path.extension().is_some_and(|e| e == "meta");
        if is_meta {
            if !path.with_extension("").exists() {
                report.orphan_meta.push(relative(path));
            }
            if let (Some(guid), Some(object)) =
                (guid_of(path), std::fs::read_to_string(path).ok().as_deref().and_then(imported_object))
            {
                objects.insert(guid, object);
            }
            let other = guid_of(path).and_then(|guid| Some((known.insert(guid.clone(), relative(path))?, guid)));
            if let Some((other, guid)) = other {
                report.duplicates.push(format!("{guid}: {other} and {}", relative(path)));
            }
        } else {
            report.assets += 1;
            let mut meta = path.clone().into_os_string();
            meta.push(".meta");
            if !Path::new(&meta).is_file() {
                report.missing_meta.push(relative(path));
            }
        }
    }
    let mut elsewhere = Vec::new();
    walk(&project.join("Packages"), &mut elsewhere);
    walk(&project.join("Library/PackageCache"), &mut elsewhere);
    for meta in elsewhere.iter().filter(|p| p.extension().is_some_and(|e| e == "meta")) {
        if let Some(guid) = guid_of(meta) {
            known.entry(guid).or_insert_with(|| relative(meta));
        }
    }
    for path in &all {
        let naming = path.extension().and_then(|e| e.to_str()).is_some_and(|e| NAMING.contains(&e));
        if !naming || std::fs::metadata(path).map_or(true, |m| m.len() > 64 * 1024 * 1024) {
            continue;
        }
        // (A binary scene is not text; it is skipped, not judged.)
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        for guid in named(&text) {
            if !built_in(guid) && !known.contains_key(guid) {
                report.broken.push(format!("{}: {guid}", relative(path)));
            }
        }
        for (reference, id, guid, kind) in references(&text) {
            if built_in(guid) || !known.contains_key(guid) || guid.trim_start_matches('0').is_empty() {
                continue;
            }
            // (A texture's own object is 2800000, but a sprite of it is another: only what is surely wrong is said.)
            let wrong = id == 0 || (objects.contains_key(guid) && kind != Some(3));
            if wrong {
                let should = objects.get(guid).map_or(String::new(), |object| {
                    format!(" (its own object is {{fileID: {object}, guid: {guid}, type: 3}})")
                });
                report.unread.push(format!("{}: {reference}, {}{should}", relative(path), known[guid]));
            }
        }
    }
    Ok(report)
}

impl Report {
    /// Whether the project's files hold together. Without the packages' own
    /// assets a name into a package cannot be told from a broken one, so
    /// broken names fail only where the packages are known.
    pub fn passes(&self) -> bool {
        self.missing_meta.is_empty()
            && self.duplicates.is_empty()
            && self.unread.is_empty()
            && (self.broken.is_empty() || !self.packages_known)
    }

    pub fn told(&self) -> String {
        let mut lines = vec![format!(
            "{} assets; {} without a .meta, {} .meta of assets that are gone, {} GUID(s) two assets have, {} name(s) of an asset nothing has.",
            self.assets,
            self.missing_meta.len(),
            self.orphan_meta.len(),
            self.duplicates.len(),
            self.broken.len()
        )];
        let mut list = |title: &str, items: &[String]| {
            if !items.is_empty() {
                lines.push(format!("{title}:"));
                lines.extend(items.iter().take(30).map(|i| format!("- {i}")));
                if items.len() > 30 {
                    lines.push(format!("- and {} more", items.len() - 30));
                }
            }
        };
        list("No .meta (Unity will give a new GUID; what named the asset loses it)", &self.missing_meta);
        list("A .meta whose asset is gone", &self.orphan_meta);
        list("The same GUID twice", &self.duplicates);
        list("Names an asset nothing has (a pink material, a missing prefab or script)", &self.broken);
        list("Names an asset by an object Unity reads as nothing", &self.unread);
        if !self.broken.is_empty() && !self.packages_known {
            lines.push("The packages were never resolved here (no Library/PackageCache), so some of these names may be of a package's assets: open the project in Unity once to tell.".into());
        }
        lines.join("\n")
    }
}

/// The lines of Unity's log that are errors: a compiler's, an exception, a failed import.
fn errors(log: &str) -> Vec<&str> {
    let is_error = |line: &&str| {
        line.contains("error CS")
            || line.contains("Exception:")
            || line.starts_with("Error")
            || line.contains("Failed to import")
            || line.contains("Aborting batchmode")
            || line.contains("executeMethod class")
    };
    let mut found: Vec<&str> = log.lines().map(str::trim).filter(is_error).collect();
    found.dedup();
    found
}

/// Unity run on the project without its window: it imports and compiles, calls
/// `method` (a static `Class.Method`) when one is given, and quits. What it
/// logged as errors is the failure.
pub fn run(
    project: &Path,
    method: Option<&str>,
    args: &[String],
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<String, String> {
    if !is_project(project) {
        return Err("not a Unity project: no Assets and ProjectSettings folders here".into());
    }
    let mut cmd = std::process::Command::new(program()?);
    cmd.args(["-batchmode", "-nographics", "-quit", "-logFile", "-", "-projectPath"]).arg(project);
    if let Some(method) = method {
        cmd.args(["-executeMethod", method]);
    }
    cmd.args(args);
    let out = process::run(cmd, timeout, interrupt).map_err(|e| format!("Unity did not start: {e}"))?;
    let found = errors(&out.text);
    let tail = |n: usize| {
        let lines: Vec<&str> = out.text.lines().filter(|l| !l.trim().is_empty()).collect();
        lines[lines.len().saturating_sub(n)..].join("\n")
    };
    match out.ended {
        process::Ended::TimedOut => Err(format!("Unity did not finish in {} s.\n{}", timeout.as_secs(), tail(8))),
        process::Ended::Exited(0) if found.is_empty() => Ok(format!("Unity finished with no errors.\n{}", tail(6))),
        _ => Err(format!(
            "Unity ended with {} ({} error line(s)):\n{}",
            out.status(),
            found.len(),
            if found.is_empty() { tail(12) } else { found.iter().take(40).copied().collect::<Vec<_>>().join("\n") }
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, path: &str, text: &str) {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    const A: &str = "0123456789abcdef0123456789abcdef";
    const B: &str = "fedcba9876543210fedcba9876543210";
    const GONE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn a_unity_project_s_files_are_checked_without_unity() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(check(root).is_err());
        std::fs::create_dir_all(root.join("ProjectSettings")).unwrap();
        put(root, "Assets/Models.meta", "guid: 11111111111111111111111111111111\n");
        put(root, "Assets/Models/crate.fbx", "");
        put(root, "Assets/Models/crate.fbx.meta", &format!("fileFormatVersion: 2\nguid: {A}\n"));
        put(root, "Assets/wood.mat.meta", &format!("fileFormatVersion: 2\nguid: {B}\n"));
        // A material naming Unity's own shader and a texture that is not there.
        let built_in = "0000000000000000f000000000000000";
        put(
            root,
            "Assets/wood.mat",
            &format!(
                "m_Shader: {{fileID: 46, guid: {built_in}, type: 0}}\n  m_Texture: {{fileID: 2800000, guid: {GONE}, type: 3}}\n"
            ),
        );
        put(
            root,
            "Assets/room.unity",
            &format!(
                "m_Mesh: {{fileID: 4300000, guid: {A}, type: 3}}\nm_Materials:\n- {{fileID: 2100000, guid: {B}, type: 2}}\n"
            ),
        );
        put(root, "Assets/room.unity.meta", "guid: 22222222222222222222222222222222\n");
        put(root, "Assets/new.png", "");
        put(root, "Assets/old.png.meta", &format!("guid: {A}\n"));
        put(root, "Assets/.hidden/x.png", "");
        let found = check(root).unwrap();
        assert_eq!(found.missing_meta, ["Assets/new.png"]);
        assert_eq!(found.orphan_meta, ["Assets/old.png.meta"]);
        assert_eq!(found.duplicates.len(), 1, "{:?}", found.duplicates);
        assert_eq!(found.broken, [format!("Assets/wood.mat: {GONE}")]);
        assert!(!found.passes() && !found.packages_known);
        assert!(found.told().contains("never resolved"), "{}", found.told());
        // Put right, and with the packages known: a package's asset is not a broken name.
        std::fs::remove_file(root.join("Assets/old.png.meta")).unwrap();
        put(root, "Assets/new.png.meta", "guid: 33333333333333333333333333333333\n");
        put(root, "Library/PackageCache/com.unity.x/Shaders/lit.shader.meta", &format!("guid: {GONE}\n"));
        let found = check(root).unwrap();
        assert!(found.passes() && found.packages_known && found.broken.is_empty(), "{}", found.told());
    }

    #[test]
    fn a_texture_named_by_an_object_it_does_not_have_is_said_with_the_one_it_has() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("ProjectSettings")).unwrap();
        put(root, "Assets/rock.png", "");
        put(
            root,
            "Assets/rock.png.meta",
            &format!("fileFormatVersion: 2\nguid: {A}\nTextureImporter:\n  serializedVersion: 12\n"),
        );
        put(root, "Assets/rock.mat.meta", &format!("fileFormatVersion: 2\nguid: {B}\nNativeFormatImporter:\n"));
        let material = |texture: &str| format!("    - _MainTex:\n        m_Texture: {texture}\n");
        put(root, "Assets/rock.mat", &material(&format!("{{fileID: 0, guid: {A}, type: 2}}")));
        let found = check(root).unwrap();
        assert_eq!(found.unread.len(), 1, "{}", found.told());
        assert!(found.unread[0].contains("Assets/rock.png") && found.unread[0].contains("{fileID: 2800000, guid: "));
        assert!(!found.passes());
        put(root, "Assets/rock.mat", &material(&format!("{{fileID: 2800000, guid: {A}, type: 3}}")));
        let found = check(root).unwrap();
        assert!(found.unread.is_empty() && found.passes(), "{}", found.told());
        // A sprite of the texture is another object of it, and is read.
        put(root, "Assets/rock.mat", &material(&format!("{{fileID: 21300000, guid: {A}, type: 3}}")));
        assert!(check(root).unwrap().passes(), "{}", check(root).unwrap().told());
        put(root, "Assets/rock.mat", &material(&format!("{{fileID: 2800000, guid: {A}, type: 2}}")));
        assert_eq!(check(root).unwrap().unread.len(), 1, "an imported asset is named with type 3");
        put(root, "Assets/rock.mat", &material("{fileID: 0}"));
        assert!(check(root).unwrap().unread.is_empty(), "no texture named is no reference to judge");
    }

    #[test]
    fn unity_s_log_is_read_for_its_errors() {
        let log = "Importing\nAssets/Scripts/Spin.cs(12,5): error CS0103: The name 'x' does not exist\nNullReferenceException: Object reference\nDone\n";
        assert_eq!(errors(log).len(), 2);
        assert!(errors("Refresh completed\nExiting batchmode successfully now!").is_empty());
    }
}
