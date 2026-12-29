//! A Unity project read as files, without Unity: every asset has a `.meta`
//! with its GUID, and scenes, prefabs and materials name each other by
//! GUID. What an import or a move breaks (a pink material, a missing
//! prefab, a script that is not there) is a GUID nothing has. And Unity
//! itself run without its window, where it is installed.

pub mod live;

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

const ABOUT_CHECK: &str = "Read a Unity project as files, without running Unity: assets with no .meta, .meta files of assets that are gone, a GUID two assets have, and scenes, prefabs and materials that name an asset nothing has (with what it was for and what is seen of it: a missing material or shader shows pink, a missing texture untextured, a missing mesh not at all) or by an object it cannot have. `project`: its folder (the one holding Assets), `.` by default.";
const ABOUT_RUN: &str = "Run Unity on the project without its window: it imports and compiles, calls `method` when one is given (a static C# method `Class.Method` of an editor script, e.g. a build or an import you wrote), and quits. Its error lines fail the call. `args`: more arguments for Unity's command line. Needs Unity installed; minutes on a large project.";

/// Unity as an engine kleene knows: its project read as files, and Unity run on it without its window.
pub struct Unity;

impl crate::product::Engine for Unity {
    fn name(&self) -> &'static str {
        "unity"
    }

    fn title(&self) -> &'static str {
        "Unity"
    }

    fn locate(&self, program: Option<PathBuf>) {
        configure(program);
    }

    fn is_project(&self, dir: &Path) -> bool {
        is_project(dir)
    }

    fn check(&self, project: &Path) -> Result<crate::product::Checked, String> {
        let found = check(project)?;
        Ok(crate::product::Checked { passes: found.passes(), told: found.told() })
    }

    fn entry(&self) -> &'static str {
        "method"
    }

    fn run(
        &self,
        project: &Path,
        entry: Option<&str>,
        args: &[String],
        timeout: Duration,
        interrupt: &Interrupt,
    ) -> Result<String, String> {
        run(project, entry, args, timeout, interrupt)
    }

    fn about_check(&self) -> &'static str {
        ABOUT_CHECK
    }

    fn about_run(&self) -> &'static str {
        ABOUT_RUN
    }

    fn guide(&self) -> &'static str {
        include_str!("../../guides/unity.md")
    }

    fn guide_is_of(&self) -> &'static str {
        "a Unity project: materials, a texture's import, prefabs, scenes"
    }

    fn also(&self) -> &'static str {
        "\n\nThis is a Unity project: before you change a file under `Assets/`, read the guide `unity` too. It gives \
         what a `.meta` and a `.mat` hold (a normal map's import type among it)."
    }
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
    /// `<file>: <guid>, <what it was for>: <what is seen>`: a scene, prefab or material naming an asset nothing has.
    pub broken: Vec<String>,
    /// `<file>: <reference>, <asset>: <why>`: a reference Unity reads as nothing, though its GUID names an asset:
    /// `fileID: 0`, an imported asset (a texture, a model) named without `type: 3`, or an object of another kind than
    /// the field asks for.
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

/// Everything under `dir` that Unity imports, folders too, into `found`.
fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
    walk_once(dir, found, &mut std::collections::BTreeSet::new());
}

/// (Each folder once, by where its links lead: a link to a folder above it would be walked without end.)
fn walk_once(dir: &Path, found: &mut Vec<PathBuf>, seen: &mut std::collections::BTreeSet<PathBuf>) {
    if !dir.canonicalize().is_ok_and(|real| seen.insert(real)) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
        // (Unity itself does not import what begins with a dot or ends with `~`.)
        if name.starts_with('.') || name.ends_with('~') || name == "cvs" {
            continue;
        }
        found.push(path.clone());
        if path.is_dir() {
            walk_once(&path, found, seen);
        }
    }
}

/// The GUID a `.meta` gives its asset.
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

/// Where a reference stands.
#[derive(Clone, Copy)]
struct Place<'a> {
    /// The kind of object that holds it (`MeshRenderer`); empty for what a scene changes on a prefab, which does not
    /// say.
    class: &'a str,
    field: &'a str,
    /// The line it is listed under: a material's texture slot (`_MainTex`).
    under: &'a str,
}

/// What a reference is for.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Purpose<'a> {
    Material,
    Shader,
    /// The slot, where it is known.
    Texture(&'a str),
    Mesh,
    ColliderMesh,
    Script,
    Prefab,
    /// An object inside a prefab or model, named by what a scene changes on it.
    InPrefab,
    /// The kind of object that holds it, and its field.
    Other(&'a str, &'a str),
}

impl<'a> Place<'a> {
    /// What the reference is for, by its field and the class of the object that holds it.
    fn purpose(&self) -> Purpose<'a> {
        // (A script's fields may have any name: only the fields of Unity's own objects are known by theirs.)
        let of = |class: &str| self.class.is_empty() || self.class == class;
        let of_renderer = self.class.is_empty() || self.class.ends_with("Renderer");
        match self.field {
            "m_Materials" if of_renderer => Purpose::Material,
            "m_Shader" if of("Material") => Purpose::Shader,
            "m_Texture" if of("Material") => {
                Purpose::Texture(if self.under.starts_with('_') { self.under } else { "" })
            }
            "m_Mesh" if self.class == "MeshCollider" => Purpose::ColliderMesh,
            "m_Mesh" if of_renderer || of("MeshFilter") => Purpose::Mesh,
            "m_Script" => Purpose::Script,
            "m_SourcePrefab" => Purpose::Prefab,
            "target" | "m_CorrespondingSourceObject" if self.class != "MonoBehaviour" => Purpose::InPrefab,
            field => Purpose::Other(self.class, field),
        }
    }
}

impl Purpose<'_> {
    /// What is missing when nothing has the GUID, and what the person sees of it.
    fn missing(&self) -> String {
        match self {
            Purpose::Material => "a renderer's material: it shows pink".into(),
            Purpose::Shader => "a material's shader: what wears it shows pink".into(),
            Purpose::Texture("") => "a material's texture: it shows untextured, not pink".into(),
            Purpose::Texture(slot) => format!("a material's texture ({slot}): it shows untextured, not pink"),
            Purpose::Mesh => "a mesh: nothing is drawn".into(),
            Purpose::ColliderMesh => "a collider's mesh: nothing collides with it".into(),
            Purpose::Script => "a script: it does not run".into(),
            Purpose::Prefab => "a prefab or model placed here: none of it is there".into(),
            Purpose::InPrefab => "an object of a prefab or model: what was changed on it is lost".into(),
            Purpose::Other(_, "") => "an asset: Unity reads nothing there".into(),
            Purpose::Other("", field) => format!("{field}: Unity reads nothing there"),
            Purpose::Other(class, field) => format!("{field} of {class}: Unity reads nothing there"),
        }
    }

    /// What the field asks for, and the kinds of object that are it (see [`KINDS`]), where that is known.
    fn wants(&self) -> Option<(&'static str, &'static [i64])> {
        match self {
            Purpose::Material => Some(("material", &[21])),
            Purpose::Shader => Some(("shader", &[48])),
            Purpose::Texture(_) => Some(("texture", &[28, 89, 213])),
            Purpose::Mesh | Purpose::ColliderMesh => Some(("mesh", &[43])),
            Purpose::Script => Some(("script", &[115])),
            Purpose::Prefab => Some(("prefab", &[1, 1001])),
            Purpose::InPrefab | Purpose::Other(..) => None,
        }
    }
}

/// A reference `{fileID: N, guid: G, type: T}`.
struct Reference<'a> {
    written: &'a str,
    id: i64,
    guid: &'a str,
    kind: Option<u8>,
    place: Place<'a>,
}

/// The references in `text`, each with where it stands.
fn references(text: &str) -> Vec<Reference<'_>> {
    let mut found = Vec::new();
    let (mut class, mut under, mut changed) = ("", "", "");
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        for (at, _) in line.match_indices("{fileID: ") {
            // (Unity breaks a long line inside a reference: its end may be on the next one.)
            let tail = &text[start + at..];
            let Some(end) = tail.find('}') else { break };
            let written = &tail[..=end];
            let part =
                |name: &str| written.split(name).nth(1).map(|v| v.split([',', '}']).next().unwrap_or_default().trim());
            let (Some(id), Some(guid)) = (part("fileID: ").and_then(|v| v.parse().ok()), part("guid: ")) else {
                continue;
            };
            let place = match line[..at].trim().trim_start_matches("- ").trim_end_matches([':', '-']) {
                "objectReference" => Place { class: "", field: changed, under: "" },
                // (An item of a list: its field is the line the list is under.)
                "" => Place { class, field: under, under: "" },
                field => Place { class, field, under },
            };
            found.push(Reference { written, id, guid, kind: part("type: ").and_then(|v| v.parse().ok()), place });
        }
        start += line.len();
        let said = line.trim();
        if line.starts_with("---") {
            (class, under, changed) = ("", "", "");
        } else if let Some(path) = said.strip_prefix("propertyPath: ") {
            changed = path.trim_matches('\'').split('.').next().unwrap_or_default();
        } else if let Some(key) = said.strip_suffix(':') {
            if class.is_empty() && !line.starts_with(' ') {
                class = key;
            }
            under = key.trim_start_matches("- ");
        }
    }
    found
}

/// The kinds of object, by Unity's number for each: an object's `fileID` in an imported asset is that number times
/// 100000 and a little more. (Newer versions name many by a hash instead, which says nothing of the kind.)
const KINDS: &[(i64, &str)] = &[
    (1, "a GameObject"),
    (4, "a Transform"),
    (21, "a material"),
    (23, "a MeshRenderer"),
    (28, "a texture"),
    (33, "a MeshFilter"),
    (43, "a mesh"),
    (48, "a shader"),
    (74, "an animation clip"),
    (83, "a sound"),
    (89, "a cubemap"),
    (90, "an avatar"),
    (115, "a script"),
    (137, "a SkinnedMeshRenderer"),
    (213, "a sprite"),
    (1001, "a prefab"),
];

/// What imports an asset, from its `.meta`: those whose objects are all named with `type: 3`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Importer {
    Texture,
    Audio,
    Model {
        materials: bool,
    },
    /// A package's or the project's own (a .glb's): what it makes of a file only it knows.
    Scripted,
}

impl Importer {
    /// The importer the text of a `.meta` names; `None` for any other than these.
    fn of(meta: &str) -> Option<Importer> {
        let importer = meta.lines().find(|l| l.ends_with("Importer:") && !l.starts_with(' '))?;
        match importer.trim_end_matches(':') {
            "TextureImporter" => Some(Importer::Texture),
            "AudioImporter" => Some(Importer::Audio),
            "ModelImporter" => {
                let off = |l: &str| matches!(l.trim(), "materialImportMode: 0" | "importMaterials: 0");
                Some(Importer::Model { materials: !meta.lines().any(off) })
            }
            "ScriptedImporter" => Some(Importer::Scripted),
            _ => None,
        }
    }

    /// The `fileID` of the asset's own object, where it is always the same.
    fn object(self) -> Option<i64> {
        match self {
            Importer::Texture => Some(2_800_000),
            Importer::Audio => Some(8_300_000),
            Importer::Model { .. } | Importer::Scripted => None,
        }
    }

    /// Whether it surely makes no object of this kind.
    fn lacks(self, kind: i64) -> bool {
        match self {
            Importer::Texture => ![28, 89, 213].contains(&kind),
            Importer::Audio => kind != 83,
            Importer::Model { materials } => [48, 83, 115].contains(&kind) || (kind == 21 && !materials),
            Importer::Scripted => false,
        }
    }
}

/// Why Unity reads `reference` as nothing, though its GUID names an asset: only what is certain.
fn unread(reference: &Reference, importer: Option<Importer>) -> Option<String> {
    if reference.id == 0 {
        return Some("fileID: 0 is nothing".into());
    }
    let importer = importer?;
    // (1 is what very old projects have for an imported asset.)
    if !matches!(reference.kind, Some(1 | 3)) {
        return Some("an imported asset is named with type: 3".into());
    }
    if importer == Importer::Scripted || reference.place.class.is_empty() {
        return None;
    }
    let (wanted, kinds) = reference.place.purpose().wants()?;
    let (kind, named) = KINDS.iter().find(|(kind, _)| *kind == reference.id / 100_000)?;
    if !kinds.contains(kind) {
        Some(format!("a {wanted} is asked for and this names {named}"))
    } else if importer.lacks(*kind) {
        Some(format!("the asset has no {wanted}"))
    } else {
        None
    }
}

/// Unity's own built-in assets: nothing in the project has them.
fn built_in(guid: &str) -> bool {
    guid.starts_with("0000000000000000") && guid.ends_with("000000000000000")
}

/// Reads a Unity project's `Assets`: each asset and its `.meta`, the GUIDs, and what every reference names.
///
/// # Errors
///
/// When `project` is not a Unity project.
pub fn check(project: &Path) -> Result<Report, String> {
    if !is_project(project) {
        return Err("not a Unity project: no Assets and ProjectSettings folders here".into());
    }
    let relative = |path: &Path| path.strip_prefix(project).unwrap_or(path).to_string_lossy().into_owned();
    let mut report = Report { packages_known: project.join("Library/PackageCache").is_dir(), ..Report::default() };
    let mut all = Vec::new();
    walk(&project.join("Assets"), &mut all);
    let mut known: BTreeMap<String, String> = BTreeMap::new();
    let mut importers: BTreeMap<String, Importer> = BTreeMap::new();
    for path in &all {
        let is_meta = path.extension().is_some_and(|e| e == "meta");
        if is_meta {
            if !path.with_extension("").exists() {
                report.orphan_meta.push(relative(path));
            }
            if let (Some(guid), Some(importer)) =
                (guid_of(path), std::fs::read_to_string(path).ok().as_deref().and_then(Importer::of))
            {
                importers.insert(guid, importer);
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
        let references = references(&text);
        let missing = named(&text).into_iter().filter(|guid| !built_in(guid) && !known.contains_key(*guid));
        let mut gone: BTreeMap<&str, BTreeSet<Purpose>> = missing.map(|guid| (guid, BTreeSet::new())).collect();
        for reference in &references {
            if let Some(purposes) = gone.get_mut(reference.guid) {
                purposes.insert(reference.place.purpose());
            }
        }
        for (guid, purposes) in &mut gone {
            // (A GUID written some other way than as a reference.)
            if purposes.is_empty() {
                purposes.insert(Purpose::Other("", ""));
            }
            // (What was changed on a prefab that is itself gone is the same loss.)
            if purposes.contains(&Purpose::Prefab) {
                purposes.remove(&Purpose::InPrefab);
            }
            for purpose in purposes.iter() {
                report.broken.push(format!("{}: {guid}, {}", relative(path), purpose.missing()));
            }
        }
        for reference in references.iter().filter(|r| !built_in(r.guid)) {
            let (guid, importer) = (reference.guid, importers.get(reference.guid).copied());
            let Some(asset) = known.get(guid) else { continue };
            if let Some(why) = unread(reference, importer) {
                let should = importer.and_then(Importer::object).map_or(String::new(), |object| {
                    format!(" (its own object is {{fileID: {object}, guid: {guid}, type: 3}})")
                });
                // (On one line, where Unity broke it.)
                let written = reference.written.split_whitespace().collect::<Vec<_>>().join(" ");
                report.unread.push(format!("{}: {written}, {asset}: {why}{should}", relative(path)));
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

    /// The report for the model: its counts, then each list, thirty items of it at most.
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
        list("Names an asset nothing has", &self.broken);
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
    // (Unity opens a project once: a second one, without a window, ends at once, and said only "fatal error".)
    if out.text.contains("another Unity instance is running with this project open") {
        return Err("The project is open in a Unity editor, and Unity opens a project once: nothing was run. Work in the open editor with `unity_live` (kleene's bridge installs itself there at its first use), where a static method is called as `Class.Method();`, or ask the person to close the editor and run this again.".into());
    }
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
        assert_eq!(
            found.broken,
            [format!("Assets/wood.mat: {GONE}, a material's texture: it shows untextured, not pink")]
        );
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
    fn a_missing_asset_is_said_with_what_it_was_for_and_what_is_seen() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("ProjectSettings")).unwrap();
        put(root, "Assets/a.unity.meta", &format!("guid: {A}\n"));
        let said = |text: &str| {
            put(root, "Assets/a.unity", text);
            let found = check(root).unwrap();
            assert!(!found.told().contains("a pink material, "), "{}", found.told());
            found.broken
        };
        let gone = format!("guid: {GONE}");
        for (text, purpose) in [
            (
                format!(
                    "--- !u!23 &1\nMeshRenderer:\n  m_Materials:\n  - {{fileID: 2100000, guid: {B}, type: 2}}\n  - {{fileID: 2100000, {gone},\n    type: 2}}\n"
                ),
                "a renderer's material: it shows pink",
            ),
            (
                format!("--- !u!21 &1\nMaterial:\n  m_Shader: {{fileID: 4800000, {gone}, type: 3}}\n"),
                "a material's shader: what wears it shows pink",
            ),
            (
                format!(
                    "--- !u!21 &1\nMaterial:\n  m_SavedProperties:\n    m_TexEnvs:\n    - _BumpMap:\n        m_Texture: {{fileID: 2800000, {gone}, type: 3}}\n"
                ),
                "a material's texture (_BumpMap): it shows untextured, not pink",
            ),
            (
                format!("--- !u!33 &1\nMeshFilter:\n  m_Mesh: {{fileID: 4300000, {gone}, type: 3}}\n"),
                "a mesh: nothing is drawn",
            ),
            (
                format!("--- !u!64 &1\nMeshCollider:\n  m_Mesh: {{fileID: 4300000, {gone}, type: 3}}\n"),
                "a collider's mesh: nothing collides with it",
            ),
            (
                format!("--- !u!114 &1\nMonoBehaviour:\n  m_Script: {{fileID: 11500000, {gone}, type: 3}}\n"),
                "a script: it does not run",
            ),
            // (A placed prefab names its GUID again for each thing changed on it: one loss, said once.)
            (
                format!(
                    "--- !u!1001 &1\nPrefabInstance:\n  m_Modification:\n    m_Modifications:\n    - target: {{fileID: 4, {gone},\n        type: 3}}\n      propertyPath: m_Name\n      objectReference: {{fileID: 0}}\n  m_SourcePrefab: {{fileID: 100100000, {gone}, type: 3}}\n"
                ),
                "a prefab or model placed here: none of it is there",
            ),
            // What a scene changes on a prefab is named by its path.
            (
                format!(
                    "--- !u!1001 &1\nPrefabInstance:\n  m_Modification:\n    m_Modifications:\n    - target: {{fileID: 4, guid: {A}, type: 3}}\n      propertyPath: 'm_Materials.Array.data[0]'\n      objectReference: {{fileID: 2100000, {gone}, type: 2}}\n"
                ),
                "a renderer's material: it shows pink",
            ),
            (
                format!("--- !u!95 &1\nAnimator:\n  m_Controller: {{fileID: 9100000, {gone}, type: 2}}\n"),
                "m_Controller of Animator: Unity reads nothing there",
            ),
            // (A script's own field may be called anything.)
            (
                format!("--- !u!114 &1\nMonoBehaviour:\n  m_Texture: {{fileID: 2800000, {gone}, type: 3}}\n"),
                "m_Texture of MonoBehaviour: Unity reads nothing there",
            ),
        ] {
            let found: Vec<String> = said(&text).into_iter().filter(|b| b.contains(GONE)).collect();
            assert_eq!(found, [format!("Assets/a.unity: {GONE}, {purpose}")]);
        }
        // Unity's own assets are in no project, and never missing.
        for own in ["0000000000000000e000000000000000", "0000000000000000f000000000000000"] {
            let cube = format!("--- !u!33 &1\nMeshFilter:\n  m_Mesh: {{fileID: 10202, guid: {own}, type: 0}}\n");
            assert!(said(&cube).is_empty());
        }
    }

    #[test]
    fn a_reference_to_an_object_its_asset_cannot_have_is_said_and_one_it_may_have_is_not() {
        const MATERIAL: (&str, &str) = ("MeshRenderer", "m_Materials:\n  -");
        const MESH: (&str, &str) = ("MeshFilter", "m_Mesh:");
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("ProjectSettings")).unwrap();
        let imported = |importer: &str| {
            put(root, "Assets/x.fbx", "");
            put(root, "Assets/x.fbx.meta", &format!("fileFormatVersion: 2\nguid: {A}\n{importer}\n"));
        };
        put(root, "Assets/a.prefab.meta", &format!("guid: {B}\n"));
        let unread = |class: &str, field: &str, id: i64, kind: u8| {
            put(
                root,
                "Assets/a.prefab",
                &format!("--- !u!1 &1\n{class}:\n  {field} {{fileID: {id}, guid: {A}, type: {kind}}}\n"),
            );
            check(root).unwrap().unread
        };
        let model = "ModelImporter:\n  materials:\n    materialImportMode: 2";
        let model_without = "ModelImporter:\n  materials:\n    materialImportMode: 0";
        for (importer, (class, field), id, kind, why) in [
            (model, MESH, 4_300_000, 3, None),
            // (Newer versions of Unity name a model's objects by a hash, which says nothing of what it is.)
            (model, MESH, -5_495_902_117_074_765_545, 3, None),
            (model, MATERIAL, -5_495_902_117_074_765_545, 3, None),
            (model, MATERIAL, 2_100_000, 3, None),
            // (The type very old files have for an imported asset: not judged.)
            (model, MESH, 4_300_000, 1, None),
            (model, MESH, 4_300_000, 2, Some("type: 3")),
            (model, MESH, 100_100_000, 3, Some("a mesh is asked for and this names a prefab")),
            (model, MATERIAL, 4_300_000, 3, Some("a material is asked for and this names a mesh")),
            (model_without, MATERIAL, 2_100_002, 3, Some("the asset has no material")),
            (model, ("PrefabInstance", "m_SourcePrefab:"), 100_100_000, 3, None),
            (model, ("MonoBehaviour", "m_Mesh:"), 100_000, 3, None),
            ("ScriptedImporter:", MESH, 4_300_000, 2, Some("type: 3")),
            ("ScriptedImporter:", MATERIAL, 4_300_000, 3, None),
            ("TextureImporter:", MATERIAL, 2_800_000, 3, Some("a material is asked for and this names a texture")),
            ("TextureImporter:", MATERIAL, 2_100_000, 3, Some("the asset has no material")),
            ("TextureImporter:", ("SpriteRenderer", "m_Sprite:"), 21_300_000, 3, None),
            // (A file with no importer said, or one Unity writes itself, is not judged.)
            ("", MATERIAL, 4_300_000, 2, None),
            ("NativeFormatImporter:", MATERIAL, 2_100_000, 2, None),
        ] {
            imported(importer);
            let found = unread(class, field, id, kind);
            match why {
                None => assert!(found.is_empty(), "{importer} {class} {id}: {found:?}"),
                Some(why) => assert!(
                    found.len() == 1 && found[0].contains("Assets/x.fbx") && found[0].contains(why),
                    "{importer} {class} {id}: {found:?}"
                ),
            }
        }
        // What a scene changes on a prefab does not say whose field it is: it is not judged by its name.
        imported(model);
        put(
            root,
            "Assets/a.prefab",
            &format!(
                "--- !u!1001 &1\nPrefabInstance:\n    - target: {{fileID: 1, guid: {A}, type: 3}}\n      propertyPath: m_Mesh\n      objectReference: {{fileID: 100000, guid: {A}, type: 3}}\n"
            ),
        );
        assert!(check(root).unwrap().passes(), "{}", check(root).unwrap().told());
    }

    #[test]
    fn unity_s_log_is_read_for_its_errors() {
        let log = "Importing\nAssets/Scripts/Spin.cs(12,5): error CS0103: The name 'x' does not exist\nNullReferenceException: Object reference\nDone\n";
        assert_eq!(errors(log).len(), 2);
        assert!(errors("Refresh completed\nExiting batchmode successfully now!").is_empty());
    }
}
