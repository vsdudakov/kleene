//! An artist's tools: Blender run and its models measured, shown, baked and
//! rendered; pictures generated or cut out; Unity projects read and run; and a
//! file put back as it was. The work itself is in this crate.

mod editors;
mod engines;
mod models;
mod outcome;
mod pictures;

pub use outcome::{CallContext, Effect, Outcome, ToolSpec, ToolView};

use crate::models::rules;
use crate::pictures::pixels;
use crate::product::engines;
use image::RgbaImage;
use kleene_core::model::images;
use kleene_core::paths::{contained, glob_match};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

pub struct Art {
    root: PathBuf,
    protect: Vec<String>,
    /// For one run of Blender.
    timeout: Duration,
}

/// How each kind of an artist's work is done, and what it is judged on. (An engine's guide is the engine's own.)
const GUIDES: &[(&str, &str)] = &[
    ("model3d", include_str!("../../guides/model3d.md")),
    ("optimize", include_str!("../../guides/optimize.md")),
    ("bake", include_str!("../../guides/bake.md")),
    ("render", include_str!("../../guides/render.md")),
    ("texture", include_str!("../../guides/texture.md")),
    ("picture", include_str!("../../guides/picture.md")),
];

/// Earlier versions kept of each file an artist's tool changes.
const BACKUPS: usize = 12;

/// A picture is made in minutes, not in a command's seconds.
const GENERATING: Duration = Duration::from_secs(600);
impl Art {
    /// The artist's tools of the project at `root`, which write nothing `protect` names.
    pub fn new(root: PathBuf, protect: Vec<String>, timeout: Duration) -> Art {
        Art { root, protect, timeout }
    }

    /// A file of the project: its path within it, and its whole path.
    ///
    /// # Errors
    ///
    /// When the path leaves the project or no file is there.
    fn existing(&self, path: &str) -> Result<(String, PathBuf), String> {
        let (path, full) = contained(&self.root, path)?;
        if full.is_file() { Ok((path, full)) } else { Err(format!("No file {path}.")) }
    }

    /// A path of the project a tool may write: within it, and whole.
    ///
    /// # Errors
    ///
    /// When it leaves the project, names nothing, or is protected.
    fn writable(&self, path: &str) -> Result<(String, PathBuf), String> {
        let (path, full) = contained(&self.root, path)?;
        if path.is_empty() {
            return Err("Name the file to write.".into());
        }
        if self.protect.iter().any(|g| glob_match(g, &path)) {
            return Err(format!("Refused: {path} is protected."));
        }
        Ok((path, full))
    }

    /// Keeps the file as it is now, before it is written over or a script
    /// works in it, so that "put it back as it was" can be done: the last
    /// [`BACKUPS`] of each file, under `.kleene/art/backups/`.
    fn back_up(&self, path: &str) {
        let full = self.root.join(path);
        if !full.is_file() {
            return;
        }
        let dir = self.backups(path);
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let mut kept = Self::kept(&dir);
        let next = kept.last().map_or(1, |(n, _)| n + 1);
        let _ = std::fs::copy(&full, dir.join(format!("{next:06}")));
        kept.push((next, dir.join(format!("{next:06}"))));
        for (_, old) in kept.iter().rev().skip(BACKUPS) {
            let _ = std::fs::remove_file(old);
        }
    }

    /// Keeps the picture about to be written over, and what the model is told of it: nothing where there was none.
    /// (A model asked to connect a texture generated another over it, and neither it nor the person knew.)
    fn replacing(&self, path: &str) -> &'static str {
        if !self.root.join(path).is_file() {
            return "";
        }
        self.back_up(path);
        "It replaced the file that was there: unless the request was to make that file anew, put it back now with \
         `asset_restore` and use it as it is. "
    }

    /// The folder the earlier versions of the file at `path` are kept in.
    fn backups(&self, path: &str) -> PathBuf {
        // (A file of a worktree beside the project is named by its whole path: kept under that path, not at it.)
        let under: PathBuf = std::path::Path::new(path)
            .components()
            .filter(|part| matches!(part, std::path::Component::Normal(_)))
            .collect();
        let outside = if std::path::Path::new(path).is_absolute() { "outside" } else { "" };
        self.root.join(".kleene/art/backups").join(outside).join(under)
    }

    /// The copies kept in `dir`, the oldest first.
    fn kept(dir: &std::path::Path) -> Vec<(u64, PathBuf)> {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        let mut kept: Vec<(u64, PathBuf)> =
            entries.filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, e.path()))).collect();
        kept.sort();
        kept
    }

    /// Keeps `image` for the model to look at; its marker.
    fn show(&self, image: &RgbaImage) -> Result<String, String> {
        let dir = self.root.join(images::KEPT);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = tempfile::Builder::new().suffix(".png").tempfile_in(&dir).map_err(|e| e.to_string())?;
        pixels::save(image, file.path())?;
        Ok(images::keep(&self.root, file.path())?.marker())
    }

    /// The `asset_restore` tool: puts a file back as it was `steps` changes ago, keeping what is there now.
    ///
    /// # Errors
    ///
    /// When no version is kept that far back, or a file cannot be read or written.
    fn asset_restore(&self, args: &Value) -> Result<Outcome, String> {
        let (path, full) = self.writable(text(args, "path"))?;
        let kept = Self::kept(&self.backups(&path));
        let back = args["steps"].as_u64().unwrap_or(1).max(1) as usize;
        let Some((_, copy)) = kept.iter().rev().nth(back - 1) else {
            return Err(format!("{path} has {} earlier version(s) kept; none {back} step(s) back.", kept.len()));
        };
        // (Read before what is there now is kept: keeping it may drop the oldest version, the very one asked for.)
        let earlier = std::fs::read(copy).map_err(|e| format!("cannot read the earlier version of {path}: {e}"))?;
        // (What is there now is kept too: a restore can itself be undone.)
        self.back_up(&path);
        std::fs::write(&full, earlier).map_err(|e| format!("cannot put {path} back: {e}"))?;
        Ok(Outcome::done(
            format!(
                "{path} is as it was {back} change(s) ago. What it was just now is kept as its latest earlier version."
            ),
            ToolView::Summary(format!("Restored {path} ({back} back)")),
        ))
    }

    /// The `asset_check` tool: the project's files, or one folder's, held to the project's rules.
    ///
    /// # Errors
    ///
    /// When the rules do not read, or the folder is not there.
    fn asset_check(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let given = rules::load(&self.root, None)?;
        // (As the path within the project: `./Assets` and the folder's whole path name the same files.)
        let under = match args["folder"].as_str().filter(|f| !f.is_empty()) {
            Some(folder) => {
                let (path, full) = contained(&self.root, folder)?;
                if !full.exists() {
                    return Err(format!("No folder {path}."));
                }
                Some(path)
            }
            None => None,
        };
        let report = rules::check(&self.root, &given, under.as_deref(), self.timeout, &context.interrupt)?;
        let summary = format!(
            "Checked {} asset(s): {}",
            report.files.len(),
            if report.passes() {
                "all keep to the rules".to_string()
            } else {
                format!("{} break them", report.files.iter().filter(|f| !f.broken.is_empty()).count())
            }
        );
        Ok(Outcome::done(
            format!("The project's assets against its rules ({}):\n{}", rules::FILE, report.told()),
            ToolView::Summary(summary),
        ))
    }
}

/// The guide to one kind of work: an artist's, or work in a project of an engine.
fn guide(work: &str) -> Result<Outcome, String> {
    let work = work.trim();
    let of_engine = engines().iter().find(|engine| engine.name() == work).map(|engine| engine.guide());
    let text = GUIDES.iter().find(|(name, _)| *name == work).map(|(_, text)| *text).or(of_engine).ok_or_else(|| {
        let known: Vec<&str> = GUIDES.iter().map(|(n, _)| *n).chain(engines().iter().map(|e| e.name())).collect();
        format!("No guide for {work}: {}.", known.join(", "))
    })?;
    Ok(Outcome::done(
        format!("{text}\n(The tools named here are this server's: `art__<name>`.)"),
        ToolView::Summary(format!("Read the guide: {work}")),
    ))
}

/// A text argument; empty when it is not given.
fn text<'a>(args: &'a Value, key: &str) -> &'a str {
    args[key].as_str().unwrap_or_default()
}

/// A tool as the agent is told of it.
fn spec(name: &str, label: &str, effect: Effect, subject: &str, description: &str, parameters: Value) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        label: label.into(),
        description: description.into(),
        parameters,
        effect,
        subject: Some(subject.into()),
    }
}

/// A tool's arguments: an object of `properties`, of which `required` must be given.
fn object(properties: Value, required: &[&str]) -> Value {
    let mut made = json!({"type": "object", "required": required});
    made["properties"] = properties;
    made
}

/// The schema of a text argument.
fn string() -> Value {
    json!({"type": "string"})
}

/// The schema of a list of texts.
fn list() -> Value {
    json!({"type": "array", "items": {"type": "string"}})
}

impl Art {
    /// Every tool, as the agent is told of it: a model's, a picture's, each engine's, each open editor's, and
    /// those of the project's assets and of the guides.
    pub fn specs(&self) -> Vec<ToolSpec> {
        use Effect::{Change, Observe};
        let s = string();
        let mut all = models::specs();
        all.extend(pictures::specs());
        all.extend(editors::specs());
        all.extend(engines::specs());
        let works: Vec<&str> = GUIDES.iter().map(|(n, _)| *n).chain(engines().iter().map(|e| e.name())).collect();
        let of_engines =
            engines().iter().map(|e| format!(", {} ({})", e.name(), e.guide_is_of())).collect::<Vec<_>>().concat();
        all.extend([
            spec(
                "asset_check",
                "Check assets",
                Observe,
                "folder",
                "Check every asset the project's rules name (.kleene/art.json) against them, and list the files that break one: a triangle budget, materials, bones, texels a metre, a texture's size and powers of two, a name's shape, closed surfaces, UVs, applied transforms, size. `folder`: only the files under it. With no rules file it says what one holds: write it when the person gives the project's budgets. The same check runs in a build as `kleene art check`.",
                object(json!({"folder": s}), &[]),
            ),
            spec(
                "asset_restore",
                "Restore",
                Change,
                "path",
                "Put a model or picture file back as it was before the last change an artist's tool made to it (`steps`: how many changes back, default 1). The last twelve versions of each file are kept; a restore can itself be undone.",
                object(json!({"path": s, "steps": {"type": "integer"}}), &["path"]),
            ),
            spec(
                "guide",
                "Guide",
                Observe,
                "work",
                &format!("How a kind of an artist's work is done and what it is judged on: read it before that work. `work`: model3d (a model built), optimize (a model made lighter), bake (maps baked), render (stills or a video), texture, picture (a picture worked on){of_engines}."),
                object(json!({"work": {"type": "string", "enum": works}}), &["work"]),
            ),
        ]);
        all
    }

    /// Runs the tool `name`; `None` when it is none of the artist's.
    pub fn call(&mut self, name: &str, args: &Value, context: &mut CallContext) -> Option<Outcome> {
        let done = match name {
            "model_facts" => self.model_facts(args, context),
            "model_views" => self.model_views(args, context),
            "blender" => self.blender(args, context),
            "image_generate" => self.image_generate(args, context),
            "image_cutout" => self.image_cutout(args, context),
            "image_edit" => self.image_edit(args, context),
            "model_generate" => self.model_generate(args, context),
            "asset_check" => self.asset_check(args, context),
            "model_convert" => self.model_convert(args, context),
            "model_bake" => self.model_bake(args, context),
            "model_render" => self.model_render(args, context),
            "asset_restore" => self.asset_restore(args),
            "guide" => guide(text(args, "work")).map(|mut told| {
                // (A normal map to connect to a material is a texture's work by its name: a model read that guide
                // alone, and looked on the web for the import type the engine's own gives.)
                for engine in engines() {
                    if engine.is_project(&self.root) && text(args, "work") != engine.name() {
                        told.for_model.push_str(engine.also());
                    }
                }
                told
            }),
            // (`unity_check`, `blender_live`: a tool of an engine or of an open editor, by its name.)
            _ => match (self.of_engine(name, args, context), self.of_editor(name, args, context)) {
                (Some(done), _) | (_, Some(done)) => done,
                _ => return None,
            },
        };
        Some(done.unwrap_or_else(Outcome::failed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn art(root: &std::path::Path) -> Art {
        Art::new(root.to_path_buf(), vec!["locked/**".into()], Duration::from_secs(60))
    }

    fn call(art: &mut Art, name: &str, args: &Value) -> Outcome {
        art.call(name, args, &mut CallContext::new(kleene_core::Interrupt::default())).expect("an artist's tool")
    }

    #[test]
    fn blender_runs_the_code_it_is_given_or_a_script_of_the_project() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::write(root.join("fix.py"), "import bpy\n").unwrap();
        let art = art(&root);
        for args in [json!({"code": "import bpy\nprint(1)"}), json!({"script": "import bpy\nprint(1)"})] {
            let (said, path, kept) = art.script_of(&args).unwrap();
            assert_eq!(said, "the code");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "import bpy\nprint(1)");
            assert!(kept.is_some() && !path.starts_with(&root), "the code is not left in the project");
        }
        let (said, path, kept) = art.script_of(&json!({"script": "fix.py"})).unwrap();
        assert_eq!((said.as_str(), path, kept.is_none()), ("fix.py", root.join("fix.py"), true));
        assert!(art.script_of(&json!({"script": "nope.py"})).unwrap_err().contains("No file nope.py"));
        assert!(art.script_of(&json!({})).unwrap_err().contains("`code`"));
        // (A script in the scratch folder, `$TMPDIR`, which kleene's commands write to.)
        let scratch = tempfile::Builder::new().suffix(".py").tempfile().unwrap();
        let named = scratch.path().to_string_lossy().to_string();
        assert_eq!(art.script_of(&json!({ "script": named })).unwrap().1, scratch.path());
    }

    /// With Blender itself: `cargo test -p kleene-art --lib model_s_facts -- --ignored`.
    #[test]
    #[ignore = "runs Blender"]
    fn a_model_s_facts_say_what_it_keeps_of_its_source_s_outline_and_what_its_gltf_holds() {
        let tmp = tempfile::tempdir().unwrap();
        let mut art = art(&tmp.path().canonicalize().unwrap());
        let code = "import bpy\nfor name, segments in (('ball', 64), ('light', 16), ('worse', 4)):\n    bpy.ops.wm.read_factory_settings(use_empty=True)\n    bpy.ops.mesh.primitive_uv_sphere_add(segments=segments, ring_count=max(segments // 2, 3))\n    bpy.ops.export_scene.gltf(filepath=name + '.glb')\n";
        let made = call(&mut art, "blender", &json!({ "code": code }));
        assert!(made.ok, "{}", made.for_model);
        let mut kept = |model: &str| {
            let said = call(&mut art, "model_facts", &json!({"path": model, "source": "ball.glb"}));
            assert!(said.ok && said.for_model.contains("glTF: 1 primitive(s)"), "{}", said.for_model);
            let least = said.for_model.split("Keeps ").nth(1).and_then(|s| s.split('%').next()).unwrap();
            least.parse::<f32>().unwrap()
        };
        let (same, light, worse) = (kept("ball.glb"), kept("light.glb"), kept("worse.glb"));
        assert!(same > 99.9 && (92.0..99.5).contains(&light) && worse < 85.0, "{same} {light} {worse}");
        let alone = call(&mut art, "model_facts", &json!({"path": "ball.glb"}));
        assert!(alone.ok && !alone.for_model.contains("outline"), "{}", alone.for_model);
    }

    #[test]
    fn a_texture_s_channels_are_packed_and_its_sides_made_powers_of_two_without_a_generator() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        pixels::save(&RgbaImage::from_pixel(100, 60, Rgba([51, 51, 51, 255])), &root.join("rough.png")).unwrap();
        let mut art = art(&root);
        let packed = call(
            &mut art,
            "image_edit",
            &json!({"op": "pack", "output": "maps/mask.png", "r": "0.5", "a": "rough.png:invert", "size": 8}),
        );
        assert!(packed.ok, "{}", packed.for_model);
        let written = pixels::open(&root.join("maps/mask.png")).unwrap().to_rgba8();
        assert_eq!((written.dimensions(), *written.get_pixel(3, 3)), ((8, 8), Rgba([128, 0, 0, 204])));
        let sized = call(&mut art, "image_edit", &json!({"op": "resize", "input": "rough.png", "output": "rough.png"}));
        assert!(
            sized.ok && sized.for_model.contains("128x64 px, powers of two; no transparency"),
            "{}",
            sized.for_model
        );
        // (Written over: the picture as it was can be put back.)
        assert!(call(&mut art, "asset_restore", &json!({"path": "rough.png"})).ok);
        assert_eq!(pixels::open(&root.join("rough.png")).unwrap().width(), 100);
        for (bad, said) in [
            (json!({"op": "blur", "output": "a.png"}), "No op `blur`"),
            (json!({"op": "pack", "output": "a.png"}), "at least one picture"),
            (json!({"op": "pack", "output": "a.png", "r": "gone.png"}), "No file gone.png"),
            (json!({"op": "resize", "input": "rough.png", "output": "locked/a.png"}), "protected"),
            (json!({"op": "resize", "input": "rough.png", "output": "a.txt"}), "Name a picture"),
            (json!({"op": "resize", "input": "rough.png", "output": "a.png", "size": 20000}), "`size` is a whole"),
            (json!({"op": "resize", "input": "rough.png", "output": "a.png", "width": 0}), "1 to 16384: 0 is not"),
            (json!({"op": "resize", "input": "rough.png", "output": "a.png", "height": 16000}), "at most 16384 px"),
        ] {
            let failed = call(&mut art, "image_edit", &bad);
            assert!(!failed.ok && failed.for_model.contains(said), "{}", failed.for_model);
        }
    }

    #[test]
    fn a_render_asked_for_what_it_cannot_give_is_refused_before_blender_starts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::write(root.join("a.glb"), "a model").unwrap();
        let mut art = art(&root);
        for (bad, said) in [
            (json!({"width": 16}), "`width` is a whole number of pixels, 64 to 8192: 16 is not"),
            (json!({"height": 9000}), "`height` is a whole number of pixels, 64 to 8192"),
            (json!({"quality": "high"}), "The quality is draft or final"),
            (json!({"view": "side"}), "No view `side`: front, back"),
            (json!({"turn_seconds": 4}), "`turn_seconds` is of a video"),
        ] {
            let mut args = json!({"path": "a.glb", "output": "a.png"});
            args.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
            let failed = call(&mut art, "model_render", &args);
            assert!(!failed.ok && failed.for_model.contains(said), "{}", failed.for_model);
        }
    }

    #[test]
    fn a_folder_that_is_not_there_and_a_project_that_does_not_read_are_failures_of_a_check() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join(".kleene")).unwrap();
        std::fs::write(root.join(rules::FILE), r#"{"rules": [{"files": "props/*.png", "max_texture": 64}]}"#).unwrap();
        let mut art = art(&root);
        let gone = call(&mut art, "asset_check", &json!({"folder": "prosp"}));
        assert!(!gone.ok && gone.for_model.contains("No folder prosp"), "{}", gone.for_model);
        std::fs::create_dir(root.join("props")).unwrap();
        assert!(call(&mut art, "asset_check", &json!({"folder": "props"})).ok);
        let none = call(&mut art, "godot_check", &json!({"project": "props"}));
        assert!(!none.ok && none.for_model.contains("not a Godot project"), "{}", none.for_model);
        std::fs::write(root.join("props/project.godot"), [0xff, 0xfe, 0x00]).unwrap();
        let unread = call(&mut art, "godot_check", &json!({"project": "props"}));
        assert!(!unread.ok && unread.for_model.contains("project.godot does not read"), "{}", unread.for_model);
        // (What is found broken in a project that reads is the check's result, not its failure.)
        std::fs::write(root.join("props/project.godot"), "config_version=5\n").unwrap();
        let found = call(&mut art, "godot_check", &json!({"project": "props"}));
        assert!(found.ok && found.for_model.contains("names no scene to start in"), "{}", found.for_model);
    }

    #[test]
    fn a_tool_of_an_open_editor_installs_the_bridge_where_there_is_none_and_says_what_is_left() {
        crate::bridge::tests::settings_apart();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let mut art = art(&root);
        let nowhere = call(&mut art, "unity_look", &json!({}));
        assert!(
            !nowhere.ok
                && nowhere.for_model.contains("could not be: ")
                && nowhere.for_model.contains("not a Unity project"),
            "{}",
            nowhere.for_model
        );
        for folder in ["Assets", "ProjectSettings"] {
            std::fs::create_dir(root.join(folder)).unwrap();
        }
        assert!(std::process::Command::new("git").arg("init").arg("-q").arg(&root).status().unwrap().success());
        let script = root.join("Packages/com.kleene.bridge/Editor/KleeneBridge.cs");
        let first = call(&mut art, "unity_look", &json!({}));
        for said in ["No Unity is open", "was installed just now", ".git/info/exclude", "bring Unity's window forward"]
        {
            assert!(!first.ok && first.for_model.contains(said), "{said}: {}", first.for_model);
        }
        let this = std::fs::read_to_string(&script).unwrap();
        let kept = std::fs::read_to_string(root.join(".git/info/exclude")).unwrap();
        assert!(kept.lines().any(|line| line == "/Packages/com.kleene.bridge/"), "{kept}");
        // Installed: nothing is written again, and the person is told what the bridge waits for.
        let again = call(&mut art, "unity_live", &json!({"code": "return 1;"}));
        assert!(!again.ok && again.for_model.contains("kleene's bridge is installed"), "{}", again.for_model);
        // An older kleene's: made this one's.
        std::fs::write(&script, "// an older kleene's").unwrap();
        let renewed = call(&mut art, "unity_look", &json!({}));
        assert!(!renewed.ok && renewed.for_model.contains("is this one's now"), "{}", renewed.for_model);
        assert_eq!(std::fs::read_to_string(&script).unwrap(), this);
        assert_eq!(crate::refresh_bridges(&root), Vec::<String>::new());
        // A call that was interrupted does not go on looking.
        let stop = kleene_core::Interrupt::default();
        stop.raise();
        let stopped = art.call("unity_look", &json!({}), &mut CallContext::new(stop)).unwrap();
        assert_eq!(stopped.for_model, "Stopped.");
        // Why an editor wrote no picture is said as the editor said it.
        let unity = crate::product::editor("unity").unwrap();
        let none = art.view_of(unity, &root.join("none.png"), Some("the window is minimized")).unwrap();
        assert_eq!(none, "(No picture of that Unity: the window is minimized.)");
    }

    #[test]
    fn each_kind_of_work_has_its_guide_and_another_is_said_with_those_there_are() {
        let tmp = tempfile::tempdir().unwrap();
        let mut art = art(tmp.path());
        let bake = call(&mut art, "guide", &json!({"work": "bake"}));
        assert!(bake.ok && bake.for_model.contains("cage_mm") && bake.for_model.contains("art__<name>"));
        for folder in ["Assets", "ProjectSettings"] {
            assert!(
                !call(&mut art, "guide", &json!({"work": "texture"})).for_model.contains("a Unity project: before")
            );
            std::fs::create_dir(tmp.path().join(folder)).unwrap();
        }
        assert!(call(&mut art, "guide", &json!({"work": "texture"})).for_model.contains("a Unity project: before"));
        assert!(!call(&mut art, "guide", &json!({"work": "unity"})).for_model.contains("a Unity project: before"));
        let none = call(&mut art, "guide", &json!({"work": "sculpt"}));
        assert!(!none.ok && none.for_model.contains("model3d, optimize"));
    }

    #[test]
    fn a_file_is_put_back_as_it_was_inside_the_project_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let mut art = art(&root);
        let lit = RgbaImage::from_fn(100, 60, |x, y| Rgba([(50 + x * 2) as u8, (40 + y * 3) as u8, 90, 255]));
        pixels::save(&lit, &root.join("wall.png")).unwrap();
        let was = std::fs::read(root.join("wall.png")).unwrap();

        // Written over after a tool kept it, and put back as it was; then the restore itself undone.
        art.back_up("wall.png");
        pixels::save(&RgbaImage::from_pixel(4, 4, Rgba([9, 8, 7, 255])), &root.join("wall.png")).unwrap();
        let now = std::fs::read(root.join("wall.png")).unwrap();
        assert!(call(&mut art, "asset_restore", &json!({"path": "wall.png"})).ok);
        assert_eq!(std::fs::read(root.join("wall.png")).unwrap(), was);
        assert!(call(&mut art, "asset_restore", &json!({"path": "wall.png"})).ok);
        assert_eq!(std::fs::read(root.join("wall.png")).unwrap(), now);
        let none = call(&mut art, "asset_restore", &json!({"path": "other.png"}));
        assert!(!none.ok && none.for_model.contains("0 earlier version(s)"), "{}", none.for_model);

        // A picture a generator or a cut-out writes over is kept, and the model is told; a new file is no news.
        let told = art.replacing("wall.png");
        assert!(told.contains("asset_restore"), "{told}");
        std::fs::write(root.join("wall.png"), "generated").unwrap();
        assert!(call(&mut art, "asset_restore", &json!({"path": "wall.png"})).ok);
        assert_eq!(std::fs::read(root.join("wall.png")).unwrap(), now);
        assert_eq!(art.replacing("new.png"), "");

        // Nothing is written outside the project or over what is protected.
        for (path, why) in [("../x.png", "not a path inside the project"), ("locked/x.png", "is protected")] {
            let refused = call(&mut art, "asset_restore", &json!({ "path": path }));
            assert!(!refused.ok && refused.for_model.contains(why), "{}", refused.for_model);
        }
        assert!(art.call("read", &json!({}), &mut CallContext::new(kleene_core::Interrupt::default())).is_none());
    }
}
