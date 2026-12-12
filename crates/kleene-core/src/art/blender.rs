//! Blender, run without its window: a model file measured ([`facts`]), seen
//! from its sides ([`views`]), or a script of the model's own run in it
//! ([`script`]). The measuring and the pictures are kleene's own scripts, so
//! what a workflow accepts a model on does not come from the script that made it.

use crate::interrupt::Interrupt;
use crate::process;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

const COMMON: &str = include_str!("blender/common.py");
const FACTS: &str = include_str!("blender/facts.py");
const VIEWS: &str = include_str!("blender/views.py");

/// The files Blender opens or imports here.
pub const MODELS: &[&str] = &["blend", "glb", "gltf", "fbx", "obj", "stl", "ply", "usd", "usda", "usdc", "usdz"];
pub const VIEW_NAMES: &[&str] = &["front", "back", "right", "left", "top", "bottom", "corner"];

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
    let on_path = std::env::var_os("PATH")
        .and_then(|paths| std::env::split_paths(&paths).map(|dir| dir.join("blender")).find(|p| p.is_file()));
    let app = PathBuf::from("/Applications/Blender.app/Contents/MacOS/Blender");
    on_path.or_else(|| app.is_file().then_some(app)).ok_or_else(|| {
        "Blender was not found: install it (blender.org), or name its program in settings.json (`tools.blender`) or KLEENE_BLENDER.".to_string()
    })
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Object {
    pub name: String,
    pub vertices: u64,
    pub triangles: u64,
    /// Metres, along X, Y and Z of the scene.
    pub size: [f64; 3],
    pub scale: [f64; 3],
    pub rotation: [f64; 3],
    /// Edges with a face on one side only: holes in the surface.
    pub open_edges: u64,
    /// Edges more than two faces meet at.
    pub bad_edges: u64,
    pub loose_vertices: u64,
    pub flat_faces: u64,
    pub ngons: u64,
    /// Faces that point into the object.
    pub inward_faces: u64,
    pub uv: bool,
    /// How many UV layers it has (a second one is for baked light or occlusion).
    #[serde(default)]
    pub uv_layers: u64,
    /// The pictures its materials use.
    #[serde(default)]
    pub images: Vec<Texture>,
    /// Faces whose UVs leave the 0 to 1 square.
    pub uv_outside: u64,
    pub materials: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Texture {
    pub name: String,
    pub size: [u32; 2],
}

impl Object {
    pub fn closed(&self) -> bool {
        self.open_edges == 0 && self.bad_edges == 0 && self.loose_vertices == 0
    }

    /// A scale or rotation left on the object: an engine imports it turned or sized wrong.
    pub fn transformed(&self) -> bool {
        self.scale.iter().any(|s| (s - 1.0).abs() > 1e-4) || self.rotation.iter().any(|r| r.abs() > 1e-4)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Facts {
    pub blender: String,
    pub objects: Vec<Object>,
    /// Metres, of all of it.
    pub size: [f64; 3],
    /// Its lowest corner.
    pub low: [f64; 3],
    pub triangles: u64,
    pub vertices: u64,
}

fn mm(metres: f64) -> String {
    format!("{:.1}", metres * 1000.0)
}

impl Facts {
    /// The materials of all its objects, each once.
    pub fn materials(&self) -> Vec<&str> {
        let mut all: Vec<&str> = self.objects.iter().flat_map(|o| o.materials.iter().map(String::as_str)).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The pictures its materials use, each once.
    pub fn textures(&self) -> Vec<&Texture> {
        let mut all: Vec<&Texture> = self.objects.iter().flat_map(|o| o.images.iter()).collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all.dedup_by(|a, b| a.name == b.name);
        all
    }

    pub fn told(&self) -> String {
        let mut lines = vec![format!(
            "Size {} x {} x {} mm (X width, Y depth, Z height); lowest point at Z {} mm; {} triangles, {} vertices, {} mesh object(s). Measured by Blender {}.",
            mm(self.size[0]),
            mm(self.size[1]),
            mm(self.size[2]),
            mm(self.low[2]),
            self.triangles,
            self.vertices,
            self.objects.len(),
            self.blender
        )];
        let materials = self.materials();
        if !materials.is_empty() {
            lines.push(format!("{} material(s): {}.", materials.len(), materials.join(", ")));
        }
        let textures = self.textures();
        if !textures.is_empty() {
            let listed: Vec<String> =
                textures.iter().map(|t| format!("{} {}x{}", t.name, t.size[0], t.size[1])).collect();
            lines.push(format!("{} texture(s): {}.", textures.len(), listed.join(", ")));
        }
        for o in &self.objects {
            let mut faults = Vec::new();
            for (count, what) in [
                (o.open_edges, "open edges (holes)"),
                (o.bad_edges, "edges where more than two faces meet"),
                (o.loose_vertices, "loose vertices"),
                (o.flat_faces, "faces without area"),
                (o.inward_faces, "faces pointing inward"),
                (o.uv_outside, "faces with UVs outside 0-1"),
            ] {
                if count > 0 {
                    faults.push(format!("{count} {what}"));
                }
            }
            if !o.uv {
                faults.push("no UVs".into());
            }
            if o.transformed() {
                faults.push("scale or rotation not applied".into());
            }
            lines.push(format!(
                "- {}: {} x {} x {} mm, {} triangles{}{}; {}",
                o.name,
                mm(o.size[0]),
                mm(o.size[1]),
                mm(o.size[2]),
                o.triangles,
                if o.ngons > 0 { format!(", {} n-gons", o.ngons) } else { String::new() },
                if o.materials.is_empty() { String::new() } else { format!(", materials {}", o.materials.join(", ")) },
                if faults.is_empty() { "a clean closed surface".into() } else { faults.join("; ") }
            ));
        }
        lines.join("\n")
    }
}

/// The last lines Blender said that are its own or a script's error.
fn said(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with("Blender quit")).collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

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

/// The model seen from `views` (see [`VIEW_NAMES`]), one square picture each of `pixels`.
pub fn views(
    model: &Path,
    views: &[&str],
    pixels: u32,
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
    own(VIEWS, model, &more, timeout, interrupt)?;
    views.iter().map(|v| super::pixels::open(&dir.path().join(format!("{v}.png"))).map(|i| i.to_rgba8())).collect()
}

/// How alike two models' outlines are, seen from the front, the right, the
/// top and a corner: the least, over the four, of the part of the two
/// outlines they share (1 the same outline, 0 nothing in common). What a
/// simplified model must keep of the one it was made from.
pub fn outline_kept(a: &Path, b: &Path, timeout: Duration, interrupt: &Interrupt) -> Result<f32, String> {
    const SIDES: [&str; 4] = ["front", "right", "top", "corner"];
    let seen_a = views(a, &SIDES, 256, timeout, interrupt)?;
    let seen_b = views(b, &SIDES, 256, timeout, interrupt)?;
    Ok(seen_a.iter().zip(&seen_b).map(|(a, b)| shared(a, b)).fold(1.0, f32::min))
}

/// The part of two pictures' subjects they share: what differs from each picture's own ground (its corner).
fn shared(a: &image::RgbaImage, b: &image::RgbaImage) -> f32 {
    let subject = |image: &image::RgbaImage, x: u32, y: u32| {
        let (ground, here) = (image.get_pixel(0, 0), image.get_pixel(x, y));
        (0..3).any(|c| ground[c].abs_diff(here[c]) > 12)
    };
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

/// Runs a script of the project's in Blender (in `root`), `file` opened first when given.
pub fn script(
    root: &Path,
    script: &Path,
    file: Option<&Path>,
    args: &[String],
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<String, String> {
    let mut all: Vec<&std::ffi::OsStr> = Vec::new();
    if let Some(file) = file {
        all.push(file.as_os_str());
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
            open_edges: 0,
            bad_edges: 0,
            loose_vertices: 0,
            flat_faces: 0,
            ngons: 0,
            inward_faces: 0,
            uv: true,
            uv_layers: 1,
            images: vec![],
            uv_outside: 0,
            materials: vec![],
        }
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
            size: [1.2, 0.8, 0.6],
            low: [-0.6, -0.4, 0.0],
            triangles: 24,
            vertices: 16,
        };
        let told = facts.told();
        assert!(told.starts_with("Size 1200.0 x 800.0 x 600.0 mm"), "{told}");
        assert!(
            told.contains("a clean closed surface")
                && told.contains("4 open edges (holes); no UVs; scale or rotation not applied")
        );
        assert!(is_model("a/Crate.GLB") && is_model("x.blend") && !is_model("x.png"));
        assert_eq!(said("a\n\nBlender quit\n"), "a");
    }

    /// With Blender itself: `cargo test -p kleene-core --lib art::blender -- --ignored`.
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
        let seen = views(&tmp.path().join("crate.glb"), &["front", "top"], 128, wait, &go).unwrap();
        assert_eq!(seen.len(), 2);
        // The crate is lighter than the ground it is shown on, in the middle of the picture.
        assert!(seen[0].get_pixel(64, 64)[0] > seen[0].get_pixel(2, 2)[0]);
        // A crate keeps its own outline whole, and little of it against a ball's.
        std::fs::write(tmp.path().join("ball.py"), "import bpy\nbpy.ops.wm.read_factory_settings(use_empty=True)\nbpy.ops.mesh.primitive_uv_sphere_add(radius=0.2, location=(0,0,0.2))\nbpy.ops.export_scene.gltf(filepath='ball.glb')\n").unwrap();
        script(tmp.path(), &tmp.path().join("ball.py"), None, &[], wait, &go).unwrap();
        let (crate_, ball) = (tmp.path().join("crate.glb"), tmp.path().join("ball.glb"));
        assert!(outline_kept(&crate_, &crate_, wait, &go).unwrap() > 0.999);
        assert!(outline_kept(&crate_, &ball, wait, &go).unwrap() < 0.9);
        std::fs::write(&make, "raise RuntimeError('no such thing')\n").unwrap();
        let failed = script(tmp.path(), &make, None, &[], wait, &go).unwrap_err();
        assert!(failed.contains("no such thing"), "{failed}");
    }
}
