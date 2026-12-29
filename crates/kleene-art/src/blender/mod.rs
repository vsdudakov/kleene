//! Blender, run without its window: a model file measured ([`facts`]), seen
//! from its sides ([`views`]), or a script of the model's own run in it
//! ([`script`]). The measuring and the pictures are kleene's own scripts, so
//! what a model is accepted on does not come from the script that made it.

mod facts;
pub mod live;

pub use facts::{Facts, Holds, Named, Object, Skin, Texture};

use facts::mm;

use kleene_core::Interrupt;
use kleene_core::process;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

const COMMON: &str = include_str!("scripts/common.py");
const FACTS: &str = include_str!("scripts/facts.py");
const VIEWS: &str = include_str!("scripts/views.py");
const BAKE: &str = include_str!("scripts/bake.py");
const RENDER: &str = include_str!("scripts/render.py");
const APART: &str = include_str!("scripts/apart.py");
const BALL: &str = include_str!("scripts/ball.py");
const CONVERT: &str = include_str!("scripts/convert.py");

/// The files Blender opens or imports here.
pub const MODELS: &[&str] = &["blend", "glb", "gltf", "fbx", "obj", "stl", "ply", "usd", "usda", "usdc", "usdz"];
pub const VIEW_NAMES: &[&str] = &["front", "back", "right", "left", "top", "bottom", "corner"];

/// Whether the path is named as a model Blender reads.
pub fn is_model(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    MODELS.contains(&ext.as_str())
}

static NAMED: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Names Blender's program from the settings (`tools.blender`).
pub fn configure(program: Option<PathBuf>) {
    if let Ok(mut named) = NAMED.write() {
        *named = program;
    }
}

/// Where Blender is: `KLEENE_BLENDER`, else the settings' `tools.blender`,
/// else `blender` on the path, else the app on macOS.
pub fn program() -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os("KLEENE_BLENDER").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(named));
    }
    if let Some(named) = NAMED.read().ok().and_then(|named| named.clone()) {
        return Ok(named);
    }
    let on_path = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(format!("blender{}", std::env::consts::EXE_SUFFIX)))
            .find(|p| p.is_file())
    });
    on_path.or_else(|| newest(Path::new("/Applications"))).ok_or_else(|| {
        "Blender was not found: install it (blender.org), or name its program in settings.json (`tools.blender`) or KLEENE_BLENDER.".to_string()
    })
}

/// A version as numbers, so that 4.10 is after 4.2.
fn version(text: &str) -> Vec<u32> {
    text.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
}

/// The newest of the Blender apps in `dir` (`Blender.app`, `Blender 4.2.app`, ...), by the
/// version each app says it is: with several installed, the latest is used unless one is named.
fn newest(dir: &Path) -> Option<PathBuf> {
    let apps = std::fs::read_dir(dir).ok()?.flatten().filter_map(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        let program = entry.path().join("Contents/MacOS/Blender");
        let is_app = entry.path().extension().is_some_and(|e| e == "app");
        if !name.starts_with("Blender") || !is_app || !program.is_file() {
            return None;
        }
        let about = std::fs::read_to_string(entry.path().join("Contents/Info.plist")).unwrap_or_default();
        let said =
            about.split("<key>CFBundleShortVersionString</key>").nth(1).and_then(|rest| rest.split("<string>").nth(1));
        Some((version(said.and_then(|s| s.split('<').next()).unwrap_or(&name)), program))
    });
    apps.max_by(|a, b| a.0.cmp(&b.0)).map(|(_, program)| program)
}

/// The last lines Blender said that are its own or a script's error.
fn said(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with("Blender quit")).collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

/// Runs Blender without a window in `dir`; what it printed.
///
/// # Errors
///
/// When Blender is not found, fails, or does not finish in `timeout`.
fn run(args: &[&std::ffi::OsStr], dir: &Path, timeout: Duration, interrupt: &Interrupt) -> Result<String, String> {
    let mut cmd = std::process::Command::new(program()?);
    cmd.args(["-b", "--factory-startup", "--python-exit-code", "1"]).args(args).current_dir(dir);
    let out = process::run(cmd, timeout, interrupt).map_err(|e| format!("Blender did not start: {e}"))?;
    match out.ended {
        process::Ended::Exited(0) => Ok(out.text),
        process::Ended::TimedOut => Err(format!("Blender did not finish in {} s.", timeout.as_secs())),
        _ => Err(format!("Blender failed ({}):\n{}", out.status(), said(&out.text))),
    }
}

/// Runs one of kleene's own scripts on `model`, its arguments after the model's path.
fn own(
    script: &str,
    model: &Path,
    more: &[&std::ffi::OsStr],
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    std::fs::write(dir.path().join("common.py"), COMMON).map_err(|e| e.to_string())?;
    std::fs::write(dir.path().join("own.py"), script).map_err(|e| e.to_string())?;
    let own = dir.path().join("own.py");
    let mut args: Vec<&std::ffi::OsStr> =
        vec!["--python".as_ref(), own.as_os_str(), "--".as_ref(), dir.path().as_os_str(), model.as_os_str()];
    args.extend_from_slice(more);
    run(&args, dir.path(), timeout, interrupt).map(|_| ())
}

/// What the model file at `model` is.
pub fn facts(model: &Path, timeout: Duration, interrupt: &Interrupt) -> Result<Facts, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let out = dir.path().join("facts.json");
    own(FACTS, model, &[out.as_os_str()], timeout, interrupt)?;
    let text = std::fs::read_to_string(&out).map_err(|_| "Blender measured nothing.".to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("Blender's measures could not be read: {e}"))
}

/// How a model is shown in its views, beside as it is: its edges drawn on it, in one colour, with a grid through
/// its unwrap, or by which side each face shows.
pub const SHOWN: &[&str] = &["wire", "clay", "checker", "faces"];

/// The model seen from `views` (see [`VIEW_NAMES`]), one square picture each of `pixels`; `show`: one of [`SHOWN`].
pub fn views(
    model: &Path,
    views: &[&str],
    show: Option<&str>,
    pixels: u32,
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<Vec<image::RgbaImage>, String> {
    if let Some(bad) = show.filter(|show| !SHOWN.contains(show)) {
        return Err(format!("no `show` `{bad}`: {}, or `uv` for the unwrap itself", SHOWN.join(", ")));
    }
    seen(model, views, pixels, show, timeout, interrupt)
}

/// The model's unwrap as a picture of `pixels`: where its islands lie in the UV square.
pub fn unwrap(model: &Path, pixels: u32, timeout: Duration, interrupt: &Interrupt) -> Result<image::RgbaImage, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let pixels = pixels.to_string();
    own(VIEWS, model, &[dir.path().as_os_str(), pixels.as_ref(), "uv".as_ref()], timeout, interrupt)?;
    let text =
        std::fs::read_to_string(dir.path().join("uv.json")).map_err(|_| "Blender wrote no unwrap.".to_string())?;
    let faces: Vec<Vec<[f64; 2]>> =
        serde_json::from_str(&text).map_err(|e| format!("the unwrap could not be read: {e}"))?;
    Ok(crate::pictures::pixels::unwrap(&faces, pixels.parse().unwrap_or(1024)))
}

/// [`views`], shown as `show` says: one of [`SHOWN`], or `mask`, the model's outline alone, white on black.
fn seen(
    model: &Path,
    views: &[&str],
    pixels: u32,
    show: Option<&str>,
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<Vec<image::RgbaImage>, String> {
    if let Some(bad) = views.iter().find(|v| !VIEW_NAMES.contains(v)) {
        return Err(format!("no view `{bad}`: {}", VIEW_NAMES.join(", ")));
    }
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let pixels = pixels.to_string();
    let mut more: Vec<&std::ffi::OsStr> = vec![dir.path().as_os_str(), pixels.as_ref()];
    more.extend(views.iter().map(|v| std::ffi::OsStr::new(*v)));
    if let Some(show) = show {
        more.push(show.as_ref());
    }
    own(VIEWS, model, &more, timeout, interrupt)?;
    views
        .iter()
        .map(|v| crate::pictures::pixels::open(&dir.path().join(format!("{v}.png"))).map(|i| i.to_rgba8()))
        .collect()
}

/// The maps a bake can make.
pub const MAPS: &[&str] = &["normal", "base_color", "ao", "roughness", "metallic", "emission"];

/// Bakes maps for the model at `low` as `spec` says (see `blender/bake.py`):
/// from a detailed model onto it, or from its own materials. Returns what
/// the script reports: the files written, the objects, the cage.
pub fn bake(
    low: &Path,
    spec: &serde_json::Value,
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<serde_json::Value, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let (given, report) = (dir.path().join("spec.json"), dir.path().join("report.json"));
    let mut spec = spec.clone();
    spec["report"] = report.to_string_lossy().into_owned().into();
    std::fs::write(&given, spec.to_string()).map_err(|e| e.to_string())?;
    own(BAKE, low, &[given.as_os_str()], timeout, interrupt)?;
    let text = std::fs::read_to_string(&report).map_err(|_| "Blender baked nothing.".to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("the bake's report could not be read: {e}"))
}

/// Renders the model or scene at `model` as `spec` says (see `blender/render.py`): a still, or a turn around it.
pub fn render(model: &Path, spec: &serde_json::Value, timeout: Duration, interrupt: &Interrupt) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let given = dir.path().join("spec.json");
    std::fs::write(&given, spec.to_string()).map_err(|e| e.to_string())?;
    own(RENDER, model, &[given.as_os_str()], timeout, interrupt)
}

/// A ball wearing the maps `spec` names (see `blender/ball.py`), rendered to its `output`.
pub fn ball(spec: &serde_json::Value, timeout: Duration, interrupt: &Interrupt) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let (given, scene) = (dir.path().join("ball.json"), dir.path().join("ball.blend"));
    std::fs::write(&given, spec.to_string()).map_err(|e| e.to_string())?;
    own(BALL, &given, &[scene.as_os_str()], timeout, interrupt)?;
    let shot = serde_json::json!({"output": spec["output"], "view": "front", "width": 768, "height": 768,
        "engine": "eevee", "samples": 32, "light": "studio", "wireframe": false, "transparent": false, "frames": 0, "fps": 24});
    render(&scene, &shot, timeout, interrupt)
}

/// What a conversion made beside the model itself.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Converted {
    pub lods: Vec<Part>,
    pub collision: Vec<Part>,
    pub lightmap_uv: Vec<String>,
    pub applied: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Part {
    pub name: String,
    pub triangles: u64,
}

/// Writes the model at `model` as `spec` says (see `blender/convert.py`).
pub fn convert(
    model: &Path,
    spec: &mut serde_json::Value,
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<Converted, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let (given, report) = (dir.path().join("spec.json"), dir.path().join("made.json"));
    spec["report"] = serde_json::json!(report);
    std::fs::write(&given, spec.to_string()).map_err(|e| e.to_string())?;
    own(CONVERT, model, &[given.as_os_str()], timeout, interrupt)?;
    let text = std::fs::read_to_string(&report).map_err(|_| "Blender wrote nothing.".to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("what Blender made could not be read: {e}"))
}

/// How much of the outline of the model at `source` the one at `model` keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    /// Seen from each of [`Outline::SIDES`], the part of the two outlines they share (1 the same outline, 0 nothing
    /// in common).
    pub kept: [f32; 4],
}

impl Outline {
    const SIDES: [&str; 4] = ["front", "right", "top", "corner"];

    /// The part kept, seen from the worst side.
    pub fn least(&self) -> f32 {
        self.kept.into_iter().fold(1.0, f32::min)
    }

    /// The outline kept, for the model: the worst side, then each.
    pub fn told(&self, source: &str) -> String {
        let sides: Vec<String> =
            Self::SIDES.iter().zip(self.kept).map(|(side, kept)| format!("{side} {:.1}%", kept * 100.0)).collect();
        format!(
            "Keeps {:.1}% of the outline of {source} from its worst side ({}). Each model is framed by its own size: a difference in size or place is not in this number.",
            self.least() * 100.0,
            sides.join(", ")
        )
    }
}

/// What a simplified model at `model` keeps of the outline of the one it was made from.
pub fn outline(model: &Path, source: &Path, timeout: Duration, interrupt: &Interrupt) -> Result<Outline, String> {
    let model = seen(model, &Outline::SIDES, 384, Some("mask"), timeout, interrupt)?;
    let source = seen(source, &Outline::SIDES, 384, Some("mask"), timeout, interrupt)?;
    Ok(Outline { kept: std::array::from_fn(|side| shared(&model[side], &source[side])) })
}

/// How far two surfaces lie from each other, in metres.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Gap {
    pub mean: f64,
    /// What 95 of 100 points are within.
    pub most_of: f64,
    pub most: f64,
}

/// How far the surface of a model lies from its source's, each way.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Apart {
    /// From the model's surface to the source's: where it stands off it.
    pub from_model: Option<Gap>,
    /// From the source's to the model's: what of the source is lost (a part taken away is far from all that is left).
    pub from_source: Option<Gap>,
}

impl Apart {
    /// The two gaps in millimetres, for the model.
    pub fn told(&self, source: &str) -> String {
        let gap = |gap: Option<Gap>| {
            gap.map_or("not measured".to_string(), |g| {
                format!("{} mm on average, 95% within {} mm, at most {} mm", mm(g.mean), mm(g.most_of), mm(g.most))
            })
        };
        format!(
            "Its surface lies off the surface of {source} by {}; the surface of {source} off its own by {} (a part \
             that is gone, or a model moved or sized otherwise, is far here).",
            gap(self.from_model),
            gap(self.from_source)
        )
    }
}

/// How far the surface of the model at `model` lies from the one it was made from.
pub fn apart(model: &Path, source: &Path, timeout: Duration, interrupt: &Interrupt) -> Result<Apart, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let out = dir.path().join("apart.json");
    own(APART, model, &[source.as_os_str(), out.as_os_str()], timeout, interrupt)?;
    let text = std::fs::read_to_string(&out).map_err(|_| "Blender measured nothing.".to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("Blender's measures could not be read: {e}"))
}

/// The model's outline from `view`, white on black, in a square of `pixels`.
pub fn mask(
    model: &Path,
    view: &str,
    pixels: u32,
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<image::RgbaImage, String> {
    seen(model, &[view], pixels, Some("mask"), timeout, interrupt)?
        .pop()
        .ok_or_else(|| "Blender showed nothing.".into())
}

/// The part of two outlines (white on black) they share.
fn shared(a: &image::RgbaImage, b: &image::RgbaImage) -> f32 {
    let subject = |image: &image::RgbaImage, x: u32, y: u32| image.get_pixel(x, y)[0] > 127;
    let (mut both, mut either) = (0u32, 0u32);
    for y in 0..a.height().min(b.height()) {
        for x in 0..a.width().min(b.width()) {
            let (in_a, in_b) = (subject(a, x, y), subject(b, x, y));
            both += u32::from(in_a && in_b);
            either += u32::from(in_a || in_b);
        }
    }
    if either == 0 { 1.0 } else { both as f32 / either as f32 }
}

/// Python that empties the scene Blender starts with.
const EMPTY_SCENE: &str = "import bpy; bpy.ops.wm.read_factory_settings(use_empty=True)";

/// Runs a script of the project's in Blender (in `root`), `file` opened first when given, else an empty scene.
pub fn script(
    root: &Path,
    script: &Path,
    file: Option<&Path>,
    args: &[String],
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<String, String> {
    let mut all: Vec<&std::ffi::OsStr> = Vec::new();
    match file {
        Some(file) => all.push(file.as_os_str()),
        // (Without a file the script starts in an empty scene, not Blender's own with its cube, camera and light:
        // a model imported and exported again took the cube with it.)
        None => all.extend_from_slice(&["--python-expr".as_ref(), EMPTY_SCENE.as_ref()]),
    }
    all.extend_from_slice(&["--python".as_ref(), script.as_os_str()]);
    if !args.is_empty() {
        all.push("--".as_ref());
        all.extend(args.iter().map(std::ffi::OsStr::new));
    }
    run(&all, root, timeout, interrupt).map(|text| said(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object() -> Object {
        Object {
            name: "Crate".into(),
            vertices: 8,
            triangles: 12,
            size: [1.2, 0.8, 0.6],
            scale: [1.0; 3],
            rotation: [0.0; 3],
            origin: None,
            open_edges: 0,
            bad_edges: 0,
            loose_vertices: 0,
            flat_faces: 0,
            ngons: 0,
            inward_faces: 0,
            uv: true,
            uv_layers: 1,
            images: vec![],
            faces: 6,
            quads: 6,
            uv_outside: 0,
            uv_overlap: Some(0.0),
            materials: vec![],
            empty_slots: 0,
            area: 0.0,
            uv_area: None,
            uv_mirrored: 0,
            uv_islands: None,
            uv_used: None,
            volume: None,
            skin: None,
            shape_keys: 0,
            modifiers: vec![],
        }
    }

    #[test]
    fn of_several_blenders_the_newest_is_used() {
        let tmp = tempfile::tempdir().unwrap();
        for (app, said) in [
            ("Blender.app", "4.2.3"),
            ("Blender 5.1.app", "5.1.2"),
            ("Blender 4.10.app", "4.10.0"),
            ("Other.app", "9.0"),
        ] {
            let inside = tmp.path().join(app).join("Contents");
            std::fs::create_dir_all(inside.join("MacOS")).unwrap();
            std::fs::write(inside.join("MacOS/Blender"), "").unwrap();
            let plist = format!("<key>CFBundleShortVersionString</key>\n\t<string>{said}</string>");
            std::fs::write(inside.join("Info.plist"), plist).unwrap();
        }
        assert!(newest(tmp.path()).unwrap().starts_with(tmp.path().join("Blender 5.1.app")));
        assert!(version("4.10.0") > version("4.2.3"));
        assert_eq!(newest(&tmp.path().join("none")), None);
    }

    #[test]
    fn what_an_artist_checks_of_an_unwrap_a_skin_and_a_scene_is_said() {
        // (A wall of 4 m2 whose unwrap takes a quarter of the square: half its side, 1024 texels over 2 m.)
        let wall = Object {
            name: "wall".into(),
            area: 4.0,
            uv_area: Some(0.25),
            uv_islands: Some(3),
            uv_used: Some(0.24),
            ..object()
        };
        assert_eq!(wall.density(2048).map(f64::round), Some(512.0));
        let screw = Object {
            name: "screw".into(),
            area: 0.01,
            uv_area: Some(0.25),
            uv_mirrored: 2,
            empty_slots: 1,
            volume: Some(0.000_002),
            images: vec![
                Texture { name: "screw.png".into(), size: [1000, 1024], missing: false },
                Texture { name: "gone.png".into(), size: [4096, 4096], missing: true },
            ],
            skin: Some(Skin { skeleton: "Rig".into(), bones: 20, unweighted: 5, over_four: 7 }),
            shape_keys: 2,
            modifiers: vec!["BEVEL".into()],
            materials: vec!["steel".into(), "paint".into()],
            ..object()
        };
        assert_eq!(screw.texture_side(), 4096);
        let holds: Holds = serde_json::from_value(serde_json::json!({
            "cameras": ["Camera", "Close"], "camera": "Close", "lights": {"sun": 1, "area": 2},
            "skeletons": [{"name": "Rig", "bones": 20}], "animations": [{"name": "walk", "seconds": 1.25}],
            "others": {"curve": 2}, "hidden_meshes": 1, "instances": 300, "instanced_triangles": 90000,
            "missing_libraries": ["//props.blend"],
        }))
        .unwrap();
        let facts = Facts {
            blender: "5.1".into(),
            objects: vec![wall, screw],
            uv_together: None,
            size: [2.0, 0.1, 2.0],
            low: [0.0; 3],
            triangles: 100,
            vertices: 60,
            holds,
        };
        let told = facts.told();
        for said in [
            "2 texture(s), about 91 MB of video memory uncompressed: gone.png 4096x4096 (its file is missing: pink), screw.png 1000x1024 (not a power of two).",
            "4 draw(s): one for each material of each object.",
            "Scene: 2 cameras, rendered from Close; lights: 2 area, 1 sun.",
            "Skeleton(s): Rig (20 bones).",
            "1 animation(s): walk 1.2 s.",
            "Not meshes, and in none of the counts: 2 curve.",
            "300 copies made by an instancer (geometry nodes, a collection placed again) draw 90000 triangles more",
            "1 mesh object(s) hidden from a render are not measured.",
            "Takes parts from files that are not there: //props.blend.",
            "Texel density differs 20.0 times between its objects at one texture size: wall 512 px/m, screw 10240 px/m at 2048 px.",
            "; 3 UV island(s) on 24% of the square; 512 px/m at 2048 px",
            "2 faces with a mirrored unwrap (a normal map reads turned over there); 1 material slot(s) with no material; 5 vertices no bone moves; 7 vertices more than four bones move",
            "; 20480 px/m at 4096 px; bent by Rig (20 bones); 2 shape key(s); modifiers not applied: bevel; holds 2.0 cm3",
        ] {
            assert!(told.contains(said), "{said}\n{told}");
        }
        // (A file that is its meshes alone gets no line of these.)
        let plain = Facts { objects: vec![object()], holds: Holds::default(), ..facts };
        assert_eq!(plain.told().lines().count(), 2, "{}", plain.told());
    }

    #[test]
    fn a_model_s_faults_are_named_and_a_clean_one_is_called_clean() {
        let clean = object();
        assert!(clean.closed() && !clean.transformed());
        let holed = Object { open_edges: 4, scale: [1.0, 2.0, 1.0], uv: false, ..object() };
        assert!(!holed.closed() && holed.transformed());
        let facts = Facts {
            blender: "5.1".into(),
            objects: vec![clean, holed],
            uv_together: None,
            size: [1.2, 0.8, 0.6],
            low: [-0.6, -0.4, 0.0],
            triangles: 24,
            vertices: 16,
            holds: Holds::default(),
        };
        let told = facts.told();
        assert!(told.starts_with("Size 1200.0 x 800.0 x 600.0 mm"), "{told}");
        assert_eq!(told.matches("a clean closed surface; UVs inside 0-1, not overlapping").count(), 1, "{told}");
        let stacked = Facts { objects: vec![Object { uv_overlap: Some(0.4), ..object() }], ..facts };
        assert!(stacked.told().ends_with("UVs overlap on 40% of what they cover"), "{}", stacked.told());
        assert!(
            told.contains("a clean closed surface")
                && told.contains("4 open edges (holes); no UVs; scale or rotation not applied")
        );
        let placed = Facts { objects: vec![Object { origin: Some([0.0, 0.0, 0.3]), ..object() }], ..stacked.clone() };
        assert!(placed.told().ends_with("; origin 0.0 x 0.0 x 300.0 mm from the centre of its bottom (X, Y, Z)"));
        let stood = Facts { objects: vec![Object { origin: Some([0.0005, 0.0, 0.0]), ..object() }], ..stacked.clone() };
        assert!(stood.told().ends_with("; origin at the centre of its bottom"), "{}", stood.told());
        let apart = Facts { uv_together: Some(0.9), ..stacked };
        assert!(apart.told().contains("lie over each other on 90%"), "{}", apart.told());
        assert!(is_model("a/Crate.GLB") && is_model("x.blend") && !is_model("x.png"));
        assert_eq!(said("a\n\nBlender quit\n"), "a");
    }

    #[test]
    fn an_outline_is_kept_as_much_as_the_two_share_and_its_worst_side_is_said() {
        // (A square of half the picture's width, and the same moved by half of its own.)
        let square = |left: u32| {
            image::RgbaImage::from_fn(40, 40, |x, y| {
                let inside = (left..left + 20).contains(&x) && (10..30).contains(&y);
                image::Rgba(if inside { [255; 4] } else { [0, 0, 0, 255] })
            })
        };
        assert!((shared(&square(10), &square(10)) - 1.0).abs() < 1e-6);
        assert!((shared(&square(10), &square(0)) - 1.0 / 3.0).abs() < 1e-6);
        let told = Outline { kept: [1.0, 0.875, 0.99, 0.95] }.told("tree.fbx");
        assert!(
            told.starts_with("Keeps 87.5% of the outline of tree.fbx from its worst side (front 100.0%, right 87.5%")
        );
    }

    /// With Blender itself: `cargo test -p kleene-art --lib blender -- --ignored`.
    #[test]
    #[ignore = "runs Blender"]
    fn blender_measures_and_shows_a_model_it_made() {
        let tmp = tempfile::tempdir().unwrap();
        let make = tmp.path().join("make.py");
        std::fs::write(
            &make,
            "import bpy\nbpy.ops.wm.read_factory_settings(use_empty=True)\nbpy.ops.mesh.primitive_cube_add(size=1)\no=bpy.context.object\no.scale=(1.2,0.8,0.6)\no.location=(0,0,0.3)\nbpy.ops.object.transform_apply(scale=True)\nbpy.ops.export_scene.gltf(filepath='crate.glb')\n",
        )
        .unwrap();
        let (wait, go) = (Duration::from_secs(120), Interrupt::default());
        script(tmp.path(), &make, None, &[], wait, &go).unwrap();
        let found = facts(&tmp.path().join("crate.glb"), wait, &go).unwrap();
        assert!(found.size.iter().zip([1.2, 0.8, 0.6]).all(|(a, b)| (a - b).abs() < 1e-4), "{found:?}");
        assert!(found.low[2].abs() < 1e-4 && found.triangles == 12 && found.objects[0].closed(), "{found:?}");
        assert!(found.objects[0].uv_overlap.unwrap() < 0.005, "{found:?}");
        // (`transform_apply` took its place too: it stands on its origin.)
        assert!(found.objects[0].origin.unwrap().iter().all(|d| d.abs() < 1e-4), "{found:?}");
        let two = "import bpy\nbpy.ops.wm.read_factory_settings(use_empty=True)\nbpy.ops.mesh.primitive_cube_add(size=1)\nbpy.ops.mesh.primitive_cube_add(size=1, location=(3,0,0))\nbpy.ops.object.select_all(action='SELECT')\nbpy.ops.object.join()\nbpy.ops.export_scene.gltf(filepath='two.glb')\n";
        std::fs::write(tmp.path().join("two.py"), two).unwrap();
        script(tmp.path(), &tmp.path().join("two.py"), None, &[], wait, &go).unwrap();
        let stacked = facts(&tmp.path().join("two.glb"), wait, &go).unwrap();
        assert!(stacked.objects[0].uv_overlap.unwrap() > 0.99, "{stacked:?}");
        // (Two cubes joined keep the origin of the one made last, at its middle: 1.5 m off the middle of both,
        // half a metre up.)
        let origin = stacked.objects[0].origin.unwrap();
        assert!(
            (origin[0] - 1.5).abs() < 1e-4 && origin[1].abs() < 1e-4 && (origin[2] - 0.5).abs() < 1e-4,
            "{origin:?}"
        );
        // (The same cube twice in one place is one surface once its vertices are joined, and two unwraps.)
        std::fs::write(tmp.path().join("two.py"), two.replace("location=(3,0,0)", "location=(0,0,0)")).unwrap();
        script(tmp.path(), &tmp.path().join("two.py"), None, &[], wait, &go).unwrap();
        let twice = facts(&tmp.path().join("two.glb"), wait, &go).unwrap();
        assert!(twice.objects[0].uv_overlap.unwrap() > 0.99, "{twice:?}");
        // (Two objects, each unwrapped well, in the same place of the square.)
        std::fs::write(tmp.path().join("two.py"), two.replace("bpy.ops.object.join()\n", "")).unwrap();
        script(tmp.path(), &tmp.path().join("two.py"), None, &[], wait, &go).unwrap();
        let pair = facts(&tmp.path().join("two.glb"), wait, &go).unwrap();
        assert!(pair.objects.iter().all(|o| o.uv_overlap.unwrap() < 0.005), "{pair:?}");
        assert!(pair.uv_together.unwrap() > 0.99, "{pair:?}");
        let seen = views(&tmp.path().join("crate.glb"), &["front", "top"], None, 128, wait, &go).unwrap();
        assert_eq!(seen.len(), 2);
        // The crate is lighter than the ground it is shown on, in the middle of the picture.
        assert!(seen[0].get_pixel(64, 64)[0] > seen[0].get_pixel(2, 2)[0]);
        // A crate keeps its own outline whole, and little of it against a ball's.
        std::fs::write(tmp.path().join("ball.py"), "import bpy\nbpy.ops.wm.read_factory_settings(use_empty=True)\nbpy.ops.mesh.primitive_uv_sphere_add(radius=0.2, location=(0,0,0.2))\nbpy.ops.export_scene.gltf(filepath='ball.glb')\n").unwrap();
        script(tmp.path(), &tmp.path().join("ball.py"), None, &[], wait, &go).unwrap();
        let (crate_, ball) = (tmp.path().join("crate.glb"), tmp.path().join("ball.glb"));
        assert!(outline(&crate_, &crate_, wait, &go).unwrap().least() > 0.999);
        assert!(outline(&crate_, &ball, wait, &go).unwrap().least() < 0.9);
        std::fs::write(&make, "raise RuntimeError('no such thing')\n").unwrap();
        let failed = script(tmp.path(), &make, None, &[], wait, &go).unwrap_err();
        assert!(failed.contains("no such thing"), "{failed}");
    }
}
