//! A project's assets checked against what the project asks of them: `.kleene/art.json` names groups of files
//! and the most each may weigh, and [`check`] measures every file of a group and says which break which rule.
//! One call for the agent (`asset_check`) and one command for a build (`kleene art check`, which fails when
//! any file does).
//!
//! ```json
//! {"rules": [
//!   {"files": "Assets/Props/**/*.fbx", "name": "SM_*", "max_triangles": 5000, "max_materials": 2,
//!    "texel_density": [256, 1024], "max_texture": 2048, "power_of_two": true,
//!    "closed": true, "uv": true, "applied_transforms": true, "max_bones": 60},
//!   {"files": "Assets/**/*.png", "max_texture": 4096, "power_of_two": true}
//! ]}
//! ```

use crate::blender::{self, Facts};
use kleene_core::Interrupt;
use kleene_core::model::images;
use kleene_core::paths::glob_match;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where a project keeps its rules.
pub const FILE: &str = ".kleene/art.json";
/// As many files as one check measures: more is a rule too wide, not a project to wait for.
const MOST: usize = 2000;

/// What a group of files is asked to keep to. A rule left out asks nothing.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
// (Each is a key of the person's file, on or off: not a state of the program.)
#[expect(clippy::struct_excessive_bools)]
pub struct Rule {
    /// Which files, as a glob on the path from the project's root (`*` crosses folders).
    pub files: String,
    /// What the file's name without its extension matches, as a glob (`SM_*`).
    pub name: Option<String>,
    pub max_triangles: Option<u64>,
    pub max_materials: Option<usize>,
    pub max_bones: Option<u64>,
    /// The least and the most texels a metre of any object may get, at the size of its own texture (2048 with none).
    pub texel_density: Option<[f64; 2]>,
    /// The longest side a texture may have, a picture file's or a model's.
    pub max_texture: Option<u32>,
    #[serde(default)]
    pub power_of_two: bool,
    /// Every object a closed surface with no fault of its mesh.
    #[serde(default)]
    pub closed: bool,
    /// Every object unwrapped inside the square, nothing overlapping.
    #[serde(default)]
    pub uv: bool,
    #[serde(default)]
    pub applied_transforms: bool,
    /// The most its longest side may measure, in metres: a model a hundred times too large is a unit lost.
    pub max_size: Option<f64>,
    pub min_size: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub rules: Vec<Rule>,
}

/// The project's rules; an error that says what the file wants when there is none or it does not read.
pub fn load(root: &Path, named: Option<&Path>) -> Result<Rules, String> {
    let file = named.map_or_else(|| root.join(FILE), Path::to_path_buf);
    let text = std::fs::read_to_string(&file).map_err(|_| {
        format!(
            "No rules at {}. Write them there as JSON: {{\"rules\": [{{\"files\": \"Assets/Props/*.fbx\", \"name\": \"SM_*\", \
             \"max_triangles\": 5000, \"max_materials\": 2, \"texel_density\": [256, 1024], \"max_texture\": 2048, \
             \"power_of_two\": true, \"closed\": true, \"uv\": true, \"applied_transforms\": true, \"max_bones\": 60, \
             \"min_size\": 0.01, \"max_size\": 50}}]}}. `files` is a glob from the project's root; every other key may be left out.",
            file.display()
        )
    })?;
    let rules: Rules = serde_json::from_str(&text).map_err(|e| format!("{} does not read: {e}", file.display()))?;
    if rules.rules.is_empty() {
        return Err(format!("{} has no rules.", file.display()));
    }
    Ok(rules)
}

/// One file and what it breaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: String,
    pub broken: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub files: Vec<Found>,
    /// Files the rules name beyond [`MOST`], which were not measured.
    pub left: usize,
}

impl Report {
    /// Whether every file measured keeps to the rules, and none was left unmeasured.
    pub fn passes(&self) -> bool {
        self.left == 0 && self.files.iter().all(|f| f.broken.is_empty())
    }

    /// The report for the model: which files break which rules, and how many were left.
    pub fn told(&self) -> String {
        let broken: Vec<&Found> = self.files.iter().filter(|f| !f.broken.is_empty()).collect();
        let mut lines = vec![if self.files.is_empty() {
            "The rules name no file of the project: check their `files`.".to_string()
        } else if broken.is_empty() {
            format!("All {} file(s) the rules name keep to them.", self.files.len())
        } else {
            format!("{} of {} file(s) the rules name break them:", broken.len(), self.files.len())
        }];
        for found in broken {
            lines.push(format!("- {}: {}", found.path, found.broken.join("; ")));
        }
        if self.left > 0 {
            lines.push(format!("{} more file(s) were not measured: the rules name more than {MOST}.", self.left));
        }
        lines.join("\n")
    }
}

/// Folders that hold no asset of the person's, wherever they lie.
const NOT_ASSETS: &[&str] = &[".git", ".kleene", "node_modules", ".godot"];

/// Whether the folder `name` in `dir` is what a tool made there and no asset: Unity's own folders beside a
/// project's `Assets`, cargo's beside a `Cargo.toml`. (By name alone a folder of models named `obj` was passed by.)
fn made_by_a_tool(dir: &Path, name: &str) -> bool {
    match name {
        "Library" | "Temp" | "Logs" | "obj" => dir.join("Assets").is_dir() && dir.join("ProjectSettings").is_dir(),
        "target" => dir.join("Cargo.toml").is_file(),
        _ => false,
    }
}

/// Whether the rule's `files` names `path`: a glob where `**/` is any folders, none too (`Props/**/*.fbx` names
/// `Props/crate.fbx`).
fn names(files: &str, path: &str) -> bool {
    glob_match(files, path)
        || files.match_indices("**/").any(|(at, _)| names(&format!("{}{}", &files[..at], &files[at + 3..]), path))
}

/// The files under `dir` as paths from `root`, with `/`; not folders that hold no assets, a tool's own, or links.
fn walk(dir: &Path, root: &Path, into: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if path.is_dir() {
            if !NOT_ASSETS.contains(&name.as_str()) && !made_by_a_tool(dir, &name) && !path.is_symlink() {
                walk(&path, root, into);
            }
        } else if let Ok(rel) = path.strip_prefix(root) {
            into.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// A file's name without its folders and its extension.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// What a texture of `size` breaks.
fn texture(rule: &Rule, what: &str, size: [u32; 2], broken: &mut Vec<String>) {
    if let Some(most) = rule.max_texture.filter(|most| size[0].max(size[1]) > *most) {
        broken.push(format!("{what} is {}x{}, over {most} px", size[0], size[1]));
    }
    if rule.power_of_two && !size.iter().all(|side| side.is_power_of_two()) {
        broken.push(format!("{what} is {}x{}, not powers of two", size[0], size[1]));
    }
}

/// What a model measured as `facts` breaks of `rule`.
pub fn model(rule: &Rule, facts: &Facts) -> Vec<String> {
    let mut broken = Vec::new();
    if let Some(most) = rule.max_triangles.filter(|most| facts.triangles > *most) {
        broken.push(format!("{} triangles, over {most}", facts.triangles));
    }
    if let Some(most) = rule.max_materials.filter(|most| facts.materials().len() > *most) {
        broken.push(format!("{} materials, over {most}", facts.materials().len()));
    }
    let bones = facts.holds.skeletons.iter().map(|s| s.bones).max().unwrap_or(0);
    if let Some(most) = rule.max_bones.filter(|most| bones > *most) {
        broken.push(format!("a skeleton of {bones} bones, over {most}"));
    }
    let longest = facts.size.iter().copied().fold(0.0, f64::max);
    if let Some(most) = rule.max_size.filter(|most| longest > *most) {
        broken.push(format!("{longest:.2} m long, over {most} m"));
    }
    if let Some(least) = rule.min_size.filter(|least| longest < *least) {
        broken.push(format!("{longest:.4} m long, under {least} m"));
    }
    for texture_of in facts.textures() {
        texture(rule, &format!("texture {}", texture_of.name), texture_of.size, &mut broken);
        if texture_of.missing {
            broken.push(format!("texture {} is missing", texture_of.name));
        }
    }
    for object in &facts.objects {
        if let (Some([least, most]), Some(density)) = (rule.texel_density, object.density(object.texture_side()))
            && (density < least || density > most)
        {
            broken.push(format!("{}: {density:.0} px/m, outside {least}-{most}", object.name));
        }
        if rule.closed && !object.closed() {
            broken.push(format!("{}: not a clean closed surface", object.name));
        }
        if rule.uv && (!object.uv || object.uv_outside > 0 || object.uv_overlap.is_some_and(|part| part > 0.01)) {
            broken.push(format!("{}: no UVs, or UVs outside the square or overlapping", object.name));
        }
        if rule.applied_transforms && object.transformed() {
            broken.push(format!("{}: scale or rotation not applied", object.name));
        }
    }
    broken
}

/// Every file the rules name, measured; `under`: only files in this folder of the project.
pub fn check(
    root: &Path,
    rules: &Rules,
    under: Option<&str>,
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<Report, String> {
    let mut all = Vec::new();
    walk(root, root, &mut all);
    let under = under.map(|u| u.trim_matches('/')).filter(|u| !u.is_empty() && *u != ".");
    let mut report = Report::default();
    for path in all {
        if under.is_some_and(|folder| !path.starts_with(&format!("{folder}/")) && path != folder) {
            continue;
        }
        let named: Vec<&Rule> = rules.rules.iter().filter(|rule| names(&rule.files, &path)).collect();
        if named.is_empty() {
            continue;
        }
        if report.files.len() >= MOST {
            report.left += 1;
            continue;
        }
        if interrupt.is_raised() {
            return Err("Stopped.".into());
        }
        let mut broken = Vec::new();
        for rule in &named {
            if let Some(shape) = rule.name.as_deref().filter(|shape| !glob_match(shape, stem(&path))) {
                broken.push(format!("its name is not `{shape}`"));
            }
        }
        let full = root.join(&path);
        if blender::is_model(&path) {
            match blender::facts(&full, timeout, interrupt) {
                Ok(facts) => named.iter().for_each(|rule| broken.extend(model(rule, &facts))),
                Err(why) => {
                    broken.push(format!("Blender could not measure it: {}", why.lines().last().unwrap_or(&why)));
                }
            }
        } else if images::named(&path) {
            match image::image_dimensions(&full) {
                Ok((w, h)) => named.iter().for_each(|rule| texture(rule, "it", [w, h], &mut broken)),
                // (A format this reads no size of, a .psd or an .exr: its name alone is checked.)
                Err(_) if named.iter().all(|rule| rule.max_texture.is_none() && !rule.power_of_two) => {}
                Err(why) => broken.push(format!("its size could not be read: {why}")),
            }
        }
        broken.dedup();
        report.files.push(Found { path, broken });
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_and_names_are_checked_against_the_project_s_rules() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let none = load(root, None).unwrap_err();
        assert!(none.contains("No rules at") && none.contains("max_triangles"), "{none}");
        std::fs::create_dir_all(root.join(".kleene")).unwrap();
        std::fs::create_dir_all(root.join("Assets/Props")).unwrap();
        std::fs::create_dir_all(root.join("Library")).unwrap();
        std::fs::write(root.join(FILE), r#"{"rules": [{"files": "Assets/*.png", "maxtexture": 1}]}"#).unwrap();
        assert!(load(root, None).unwrap_err().contains("unknown field `maxtexture`"));
        std::fs::write(
            root.join(FILE),
            r#"{"rules": [{"files": "Assets/*.png", "name": "T_*", "max_texture": 64, "power_of_two": true}]}"#,
        )
        .unwrap();
        let picture =
            |path: &str, w, h| crate::pictures::pixels::save(&image::RgbaImage::new(w, h), &root.join(path)).unwrap();
        picture("Assets/T_wall.png", 64, 32);
        picture("Assets/Props/T_big.png", 128, 100);
        picture("Assets/Props/door.png", 16, 16);
        picture("Library/T_cache.png", 999, 999);
        picture("elsewhere.png", 999, 999);
        let rules = load(root, None).unwrap();
        let go = Interrupt::default();
        let report = check(root, &rules, None, Duration::from_secs(5), &go).unwrap();
        assert_eq!(
            report.files,
            [
                Found {
                    path: "Assets/Props/T_big.png".into(),
                    broken: vec!["it is 128x100, over 64 px".into(), "it is 128x100, not powers of two".into()]
                },
                Found { path: "Assets/Props/door.png".into(), broken: vec!["its name is not `T_*`".into()] },
                Found { path: "Assets/T_wall.png".into(), broken: vec![] },
            ]
        );
        assert!(!report.passes());
        assert!(report.told().starts_with("2 of 3 file(s) the rules name break them:"), "{}", report.told());
        let one = check(root, &rules, Some("Assets/Props/"), Duration::from_secs(5), &go).unwrap();
        assert_eq!(one.files.len(), 2);
        std::fs::remove_file(root.join("Assets/Props/T_big.png")).unwrap();
        std::fs::remove_file(root.join("Assets/Props/door.png")).unwrap();
        let clean = check(root, &rules, None, Duration::from_secs(5), &go).unwrap();
        assert!(clean.passes() && clean.told() == "All 1 file(s) the rules name keep to them.", "{}", clean.told());
        let nothing = check(root, &rules, Some("Sounds"), Duration::from_secs(5), &go).unwrap();
        assert!(nothing.told().contains("name no file"), "{}", nothing.told());
    }

    #[test]
    fn a_model_s_measures_are_checked_against_a_rule() {
        let facts: Facts = serde_json::from_value(serde_json::json!({
            "blender": "5.1", "uv_together": null, "size": [120.0, 80.0, 60.0], "low": [0, 0, 0],
            "triangles": 9000, "vertices": 5000,
            "holds": {"cameras": [], "camera": null, "lights": {}, "skeletons": [{"name": "Rig", "bones": 80}],
                      "animations": [], "others": {}, "hidden_meshes": 0, "instances": 0, "instanced_triangles": 0,
                      "missing_libraries": []},
            "objects": [{"name": "Crate", "triangles": 9000, "vertices": 5000, "size": [1.2, 0.8, 0.6],
                "open_edges": 4, "bad_edges": 0, "inward_faces": 0, "loose_vertices": 0, "flat_faces": 0, "ngons": 0,
                "uv": true, "uv_outside": 0, "uv_overlap": 0.3, "scale": [2.0, 1.0, 1.0], "rotation": [0, 0, 0],
                "origin": null, "materials": ["a", "b", "c"], "area": 4.0, "uv_area": 0.25,
                "images": [{"name": "c.png", "size": [4096, 1000], "missing": true}]}]
        }))
        .unwrap();
        let rule = Rule {
            files: "*".into(),
            max_triangles: Some(5000),
            max_materials: Some(2),
            max_bones: Some(60),
            texel_density: Some([256.0, 512.0]),
            max_texture: Some(2048),
            power_of_two: true,
            closed: true,
            uv: true,
            applied_transforms: true,
            max_size: Some(50.0),
            ..Rule::default()
        };
        assert_eq!(
            model(&rule, &facts),
            [
                "9000 triangles, over 5000",
                "3 materials, over 2",
                "a skeleton of 80 bones, over 60",
                "120.00 m long, over 50 m",
                "texture c.png is 4096x1000, over 2048 px",
                "texture c.png is 4096x1000, not powers of two",
                "texture c.png is missing",
                "Crate: 1024 px/m, outside 256-512",
                "Crate: not a clean closed surface",
                "Crate: no UVs, or UVs outside the square or overlapping",
                "Crate: scale or rotation not applied",
            ]
        );
        // (A rule that asks nothing still says a texture whose file is gone: no project wants one.)
        assert_eq!(model(&Rule { files: "*".into(), ..Rule::default() }, &facts), ["texture c.png is missing"]);
    }

    #[test]
    fn two_stars_and_a_slash_name_any_folders_and_none() {
        assert!(names("Assets/Props/**/*.fbx", "Assets/Props/SM_crate.fbx"));
        assert!(names("Assets/Props/**/*.fbx", "Assets/Props/a/b/SM_crate.fbx"));
        assert!(names("**/*.png", "top.png"));
        assert!(!names("Assets/Props/**/*.fbx", "Assets/Other/SM_crate.fbx"));
        let tmp = tempfile::tempdir().unwrap();
        for file in ["Models/obj/chair.obj", "Game/Library/cache.png", "Game/Assets/a.png", "Game/ProjectSettings/x"] {
            std::fs::create_dir_all(tmp.path().join(file).parent().unwrap()).unwrap();
            std::fs::write(tmp.path().join(file), "").unwrap();
        }
        let mut all = Vec::new();
        walk(tmp.path(), tmp.path(), &mut all);
        assert!(all.contains(&"Models/obj/chair.obj".to_string()), "a folder of models named obj is read: {all:?}");
        assert!(!all.iter().any(|f| f.contains("Library")), "Unity's own folder is not: {all:?}");
    }
}
