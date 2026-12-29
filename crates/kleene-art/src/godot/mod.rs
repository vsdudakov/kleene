//! A Godot project read as files, without Godot: scenes, resources and scripts name each other by path
//! (`res://…`), and what a move or a rename breaks is a path nothing is at. And Godot itself run without its
//! window, where it is installed: it is free and runs headless, so a check by the engine costs no licence.

pub mod live;

use kleene_core::Interrupt;
use kleene_core::process;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

static NAMED: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Names Godot's program from the settings (`tools.godot`).
pub fn configure(program: Option<PathBuf>) {
    if let Ok(mut named) = NAMED.write() {
        *named = program;
    }
}

/// Where Godot is: `KLEENE_GODOT`, else the settings' `tools.godot`, else `godot` or `godot4` on the path, else
/// the application on macOS.
pub fn program() -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os("KLEENE_GODOT").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(named));
    }
    if let Some(named) = NAMED.read().ok().and_then(|named| named.clone()) {
        return Ok(named);
    }
    let on_path =
        std::env::var_os("PATH").into_iter().flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>());
    for dir in on_path {
        for name in ["godot", "godot4"] {
            let program = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            if program.is_file() {
                return Ok(program);
            }
        }
    }
    ["/Applications/Godot.app/Contents/MacOS/Godot", "/Applications/Godot_mono.app/Contents/MacOS/Godot"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .ok_or_else(|| {
            "Godot was not found: install it (godotengine.org, or `brew install --cask godot`), or name its program in settings.json (`tools.godot`) or KLEENE_GODOT.".to_string()
        })
}

/// Godot as an engine kleene knows: its project read as files, and Godot run on it without its window.
pub struct Godot;

impl crate::product::Engine for Godot {
    fn name(&self) -> &'static str {
        "godot"
    }

    fn title(&self) -> &'static str {
        "Godot"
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
        "script"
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
        "Read a Godot project as files, without running Godot: scenes, resources and scripts that name a path (res://…) nothing is at, with the file that names it; .import files of assets that are gone; assets not imported yet; and whether the scene the game starts in is there. `project`: its folder (with project.godot), the project's root when left out."
    }

    fn about_run(&self) -> &'static str {
        "Run Godot on the project without its window. With no `script` it imports every asset and quits; with one (a script of the project that extends SceneTree, does its work in _init() and calls quit()) it runs that. Its error lines are the failure. Godot must be installed (`tools.godot` names it)."
    }

    fn guide(&self) -> &'static str {
        include_str!("../../guides/godot.md")
    }

    fn guide_is_of(&self) -> &'static str {
        "a Godot project: scenes, resources, imports"
    }

    fn also(&self) -> &'static str {
        "\n\nThis is a Godot project: before you change a scene, a resource or a script of it, read the guide \
         `godot` too. It gives how its files name each other and how an asset is imported."
    }
}

/// Whether `dir` is a Godot project.
pub fn is_project(dir: &Path) -> bool {
    dir.join("project.godot").is_file()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Scenes, resources and scripts read.
    pub read: usize,
    /// `<file>: res://… (<how it is named>)`: a path nothing is at.
    pub broken: Vec<String>,
    /// `.import` files whose asset is gone.
    pub orphan_import: Vec<String>,
    /// Assets Godot imports that have no `.import` yet: the project was not opened since they came.
    pub not_imported: Vec<String>,
    /// The scene the game starts in, when the project names one that is not there, or names none.
    pub main_scene: Option<String>,
}

impl Report {
    /// Whether no path is broken and nothing is wrong with the main scene.
    pub fn passes(&self) -> bool {
        self.broken.is_empty() && self.main_scene.is_none()
    }

    /// The report for the model: its counts, then each list.
    pub fn told(&self) -> String {
        let mut lines = vec![format!(
            "{} scenes, resources and scripts read; {} path(s) nothing is at, {} .import of assets that are gone, {} asset(s) not imported yet.",
            self.read,
            self.broken.len(),
            self.orphan_import.len(),
            self.not_imported.len()
        )];
        if let Some(scene) = &self.main_scene {
            lines.push(scene.clone());
        }
        let mut list = |title: &str, items: &[String]| {
            if !items.is_empty() {
                lines.push(format!("{title}:"));
                lines.extend(items.iter().take(30).map(|i| format!("- {i}")));
                if items.len() > 30 {
                    lines.push(format!("- and {} more", items.len() - 30));
                }
            }
        };
        list("Names a path nothing is at", &self.broken);
        list("An .import whose asset is gone", &self.orphan_import);
        list(
            "Not imported yet (Godot imports them when it next opens the project, or with godot_run)",
            &self.not_imported,
        );
        lines.join("\n")
    }
}

/// What Godot keeps an `.import` beside.
const IMPORTED: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "svg", "tga", "bmp", "exr", "hdr", "glb", "gltf", "fbx", "obj", "dae", "blend",
    "wav", "ogg", "mp3", "ttf", "otf",
];

/// The files under `dir` as paths from `root`, with `/`; not hidden folders, links, or folders with a `.gdignore`.
fn walk(dir: &Path, root: &Path, into: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if path.is_dir() {
            // (A folder with a `.gdignore` is none of the project's; `.godot` is the engine's own.)
            if !name.starts_with('.') && !path.is_symlink() && !path.join(".gdignore").is_file() {
                walk(&path, root, into);
            }
        } else if let Ok(rel) = path.strip_prefix(root) {
            into.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// The `res://` paths a file's text names, each with the line's first word (how it is named).
fn named(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        // (A comment of a script names nothing.)
        if trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        let mut rest = trimmed;
        while let Some(at) = rest.find("res://") {
            let from = &rest[at..];
            // (In quotes it ends at the quote, spaces and all; one a script goes on to add to
            // (`"res://levels/level_" + str(n)`) is the beginning of a path and names no file.)
            let quote = rest[..at].chars().next_back().filter(|c| *c == '"' || *c == '\'');
            let end = match quote.and_then(|quote| from.find(quote)) {
                Some(end) => {
                    let after = from[end + 1..].trim_start();
                    if after.starts_with('+') || after.starts_with('%') || from[..end].contains('%') {
                        rest = &from[end..];
                        continue;
                    }
                    end
                }
                None => from
                    .find(|c: char| c == '"' || c == '\'' || c == ')' || c == ',' || c.is_whitespace())
                    .unwrap_or(from.len()),
            };
            let path = from[..end].split("::").next().unwrap_or_default().to_string();
            let how: String = trimmed
                .trim_start_matches('[')
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '/')
                .collect();
            if path.len() > "res://".len() {
                found.push((path, how));
            }
            rest = &from[end..];
        }
    }
    found
}

/// Reads the Godot project at `project`.
pub fn check(project: &Path) -> Result<Report, String> {
    if !is_project(project) {
        return Err("not a Godot project: no project.godot here".into());
    }
    // (Its settings not read is a project not read: nothing of it would be judged, and it would pass.)
    std::fs::read_to_string(project.join("project.godot")).map_err(|e| format!("project.godot does not read: {e}"))?;
    let mut files = Vec::new();
    walk(project, project, &mut files);
    let there: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    let mut report = Report::default();
    for file in &files {
        let ext = file.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
        if let Some(asset) = file.strip_suffix(".import") {
            if !there.contains(asset) {
                report.orphan_import.push(file.clone());
            }
            continue;
        }
        if IMPORTED.contains(&ext.as_str()) && !there.contains(format!("{file}.import").as_str()) {
            report.not_imported.push(file.clone());
        }
        if !matches!(ext.as_str(), "tscn" | "tres" | "gd" | "cs" | "gdshader" | "godot" | "cfg") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(project.join(file)) else { continue };
        report.read += 1;
        let mut said = BTreeSet::new();
        for (path, how) in named(&text) {
            let rel = path.trim_start_matches("res://").trim_end_matches('/');
            // (The engine's own folder, and a path built at run time from a piece, are not the project's files.)
            if rel.starts_with(".godot/") || path.ends_with('/') || rel.contains(['%', '{', '+', '*']) {
                continue;
            }
            if !there.contains(rel) && !project.join(rel).exists() && said.insert(path.clone()) {
                report.broken.push(format!("{file}: {path} ({how})"));
            }
        }
        if file == "project.godot" {
            let main = text.lines().find_map(|l| l.trim().strip_prefix("run/main_scene=")).map(|v| v.trim_matches('"'));
            match main {
                None => {
                    report.main_scene = Some(
                        "The project names no scene to start in (run/main_scene of project.godot): it runs to nothing."
                            .into(),
                    );
                }
                // (Named by a uid: only the engine knows which file that is.)
                Some(scene) if scene.starts_with("uid://") => {}
                Some(scene) if !there.contains(scene.trim_start_matches("res://")) => {
                    report.main_scene = Some(format!("The scene the game starts in is not there: {scene}."));
                }
                Some(_) => {}
            }
        }
    }
    Ok(report)
}

/// How long a script that printed an error has to end by itself.
const FAILED_GRACE: Duration = Duration::from_secs(4);

/// The lines of Godot's output that are errors: its own, a script's, a failed load.
fn errors(log: &str) -> Vec<&str> {
    let is_error = |line: &&str| {
        line.starts_with("ERROR:")
            || line.starts_with("SCRIPT ERROR:")
            || line.starts_with("USER ERROR:")
            || line.contains("Parse Error:")
            || line.contains("Failed loading resource")
    };
    let mut found: Vec<&str> = log.lines().map(str::trim).filter(is_error).collect();
    found.dedup();
    found
}

/// Godot run on the project without its window. With no `script` it imports every asset and quits: what it
/// could not import or load is the failure. With one (a `res://` path or a file of the project, a script that
/// extends `SceneTree` or `MainLoop` and quits itself) it runs that.
pub fn run(
    project: &Path,
    script: Option<&str>,
    args: &[String],
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<String, String> {
    if !is_project(project) {
        return Err("not a Godot project: no project.godot here".into());
    }
    let mut cmd = std::process::Command::new(program()?);
    cmd.arg("--headless").arg("--path").arg(project);
    match script {
        Some(script) => {
            cmd.arg("--script").arg(script);
        }
        None => {
            cmd.arg("--import");
        }
    }
    cmd.args(args);
    // (A script that fails never reaches its quit(), and Godot runs on with nothing to do: it took the whole of
    // the call's time to say three lines of errors. Once a script's error is printed and Godot has not ended a
    // little after, it is stopped, and the errors are the failure.)
    let mut running = process::start(cmd).map_err(|e| format!("Godot did not start: {e}"))?;
    // (Silent that long after an error: a script that fails in one of a hundred files and works on prints on,
    // and is left to.)
    let (news, failed) = (running.news(), std::cell::Cell::new(None::<std::time::Instant>));
    let stuck = || {
        if let Some(lines) = news.lines()
            && (failed.get().is_some() || lines.iter().any(|l| l.contains("SCRIPT ERROR:")))
        {
            failed.set(Some(std::time::Instant::now()));
        }
        script.is_some() && failed.get().is_some_and(|since| since.elapsed() > FAILED_GRACE)
    };
    let waited = running.wait(Some(timeout), interrupt, &stuck).map_err(|e| format!("Godot did not finish: {e}"))?;
    let Some(out) = waited else {
        let said = running.said();
        drop(running);
        let found = errors(&said);
        return Err(format!(
            "The script failed and did not quit; Godot was stopped ({} error line(s)):\n{}",
            found.len(),
            found.iter().take(40).copied().collect::<Vec<_>>().join("\n")
        ));
    };
    let found = errors(&out.text);
    let tail = |n: usize| {
        let lines: Vec<&str> = out.text.lines().filter(|l| !l.trim().is_empty()).collect();
        lines[lines.len().saturating_sub(n)..].join("\n")
    };
    match out.ended {
        process::Ended::TimedOut => Err(format!(
            "Godot did not finish in {} s (a script it runs must call quit()).\n{}",
            timeout.as_secs(),
            tail(8)
        )),
        process::Ended::Exited(0) if found.is_empty() => Ok(format!("Godot finished with no errors.\n{}", tail(6))),
        _ => Err(format!(
            "Godot ended with {} ({} error line(s)):\n{}",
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

    #[test]
    fn a_godot_project_s_files_are_checked_without_godot() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(check(root).is_err());
        put(
            root,
            "project.godot",
            "[application]\nrun/main_scene=\"res://main.tscn\"\nconfig/icon=\"res://icon.svg\"\n",
        );
        put(root, "icon.svg", "<svg/>");
        put(root, "icon.svg.import", "[remap]\n");
        put(
            root,
            "main.tscn",
            "[gd_scene load_steps=3 format=3]\n[ext_resource type=\"Script\" path=\"res://player.gd\" id=\"1\"]\n\
             [ext_resource type=\"PackedScene\" path=\"res://props/crate.glb\" id=\"2\"]\n\
             [ext_resource type=\"Texture2D\" path=\"res://gone.png\" id=\"3\"]\n",
        );
        put(
            root,
            "player.gd",
            "extends Node\n# const OLD = preload(\"res://old.tscn\")\nconst Shot = preload(\"res://shot.tscn\")\n\
             var level = load(\"res://levels/%s.tscn\" % name)\nvar cache = \"res://.godot/imported/x.ctex\"\n",
        );
        put(root, "props/crate.glb", "");
        put(root, "props/old.png.import", "[remap]\n");
        put(root, "raw/.gdignore", "");
        put(root, "raw/source.png", "");
        put(root, ".godot/imported/x.ctex", "");
        let report = check(root).unwrap();
        assert_eq!(report.broken, ["main.tscn: res://gone.png (ext_resource)", "player.gd: res://shot.tscn (const)"]);
        assert_eq!(report.orphan_import, ["props/old.png.import"]);
        assert_eq!(report.not_imported, ["props/crate.glb"]);
        assert_eq!((report.read, report.main_scene.clone(), report.passes()), (3, None, false));
        assert!(report.told().starts_with("3 scenes, resources and scripts read; 2 path(s) nothing is at, 1 .import"));
        // (Mended, it passes; a project whose first scene is gone, or that names none, does not.)
        put(root, "gone.png", "");
        put(root, "shot.tscn", "[gd_scene format=3]\n");
        assert!(check(root).unwrap().passes());
        std::fs::remove_file(root.join("main.tscn")).unwrap();
        assert_eq!(
            check(root).unwrap().main_scene.as_deref(),
            Some("The scene the game starts in is not there: res://main.tscn.")
        );
        put(root, "project.godot", "[application]\nconfig/name=\"x\"\n");
        assert!(check(root).unwrap().main_scene.unwrap().contains("names no scene"));
        assert_eq!(errors("Godot Engine v4.4\nERROR: Failed loading resource: res://a.png.\n   at: load\nSCRIPT ERROR: Parse Error: x\nok").len(), 2);
    }

    #[test]
    fn a_path_in_quotes_is_whole_and_a_beginning_of_one_names_nothing() {
        let found = |text: &str| named(text).into_iter().map(|(path, _)| path).collect::<Vec<_>>();
        assert_eq!(found(r#"[ext_resource path="res://art/My Texture.png" id="1"]"#), ["res://art/My Texture.png"]);
        assert_eq!(found(r#"var s = load("res://levels/level_" + str(n) + ".tscn")"#), Vec::<String>::new());
        assert_eq!(found(r#"var s = load("res://levels/%s.tscn" % n)"#), Vec::<String>::new());
        assert_eq!(found(r#"a = preload("res://a.gd"); b = preload('res://b.gd')"#), ["res://a.gd", "res://b.gd"]);
    }
}
