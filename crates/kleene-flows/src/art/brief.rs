//! What a piece of an artist's work is accepted on: the files it must leave
//! and what each must measure. The model writes it from the person's words
//! before it makes anything; the harness measures the files against it
//! afterwards, so "done" is the measure's word and not the model's.

use super::{blender, gltf, pixels, unity, video};
use crate::interrupt::Interrupt;
use crate::model::images;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

/// Where the brief of the work in hand is kept, in the project.
pub const KEPT: &str = ".kleene/art/brief.json";

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Brief {
    /// What is to be made, in a sentence.
    pub goal: String,
    /// Every file the work must leave, with what it must measure.
    pub outputs: Vec<Output>,
    /// Pictures the result is to look like (paths in the project).
    #[serde(default)]
    pub references: Vec<String>,
    /// A Unity project the work is in (a folder in the project, `.` for the
    /// project itself): its files must hold together after the work, every
    /// asset with its .meta and nothing naming an asset that is not there.
    #[serde(default)]
    pub unity_project: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Output {
    /// The file, a path in the project: a model (.blend, .glb, .fbx, .obj, ...) or a picture (.png, .jpg, ...).
    pub path: String,
    /// What a model file must measure.
    #[serde(default)]
    pub model: Option<Model>,
    /// What a picture must measure.
    #[serde(default)]
    pub picture: Option<Picture>,
    /// What a video (.mp4, .mov) must measure.
    #[serde(default)]
    pub video: Option<Video>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Video {
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// It lasts at least this long.
    #[serde(default)]
    pub min_seconds: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Model {
    /// Its size in millimetres: X (width), Y (depth), Z (height). Leave out what was not asked.
    #[serde(default)]
    pub size_mm: Option<[f64; 3]>,
    /// How far a side may be off, as a part of it (0.02 is 2%); 0.02 when left out.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// The most triangles it may have.
    #[serde(default)]
    pub max_triangles: Option<u64>,
    /// Every object a closed surface (no holes, no loose parts); true when left out.
    #[serde(default)]
    pub closed: Option<bool>,
    /// It must have UVs inside the 0 to 1 square.
    #[serde(default)]
    pub uv: Option<bool>,
    /// It stands on the ground: its lowest point at Z = 0.
    #[serde(default)]
    pub on_ground: Option<bool>,
    /// The model it was made from (a simplification, a retopology): it must
    /// keep that model's size and its outline from four sides.
    #[serde(default)]
    pub like: Option<String>,
    /// With `like`: the part of the outline to keep, 0 to 1; 0.92 when left out.
    #[serde(default)]
    pub min_outline: Option<f32>,
    /// The most materials it may have (one draw call each in an engine).
    #[serde(default)]
    pub max_materials: Option<u64>,
    /// Every object has a second UV layer (for baked light or occlusion).
    #[serde(default)]
    pub second_uv: Option<bool>,
    /// The longest side any of its textures may have, in pixels.
    #[serde(default)]
    pub max_texture_px: Option<u32>,
    /// The most the file may weigh, in megabytes.
    #[serde(default)]
    pub max_file_mb: Option<f64>,
    /// A glTF file: every piece of it has tangents (a normal map needs them in a web viewer).
    #[serde(default)]
    pub tangents: Option<bool>,
    /// A glTF file: true, its geometry must be compressed with Draco; false, it must not be.
    #[serde(default)]
    pub draco: Option<bool>,
    /// A glTF file: the format all its pictures must have (`webp`, `png`, `jpeg`, `ktx2`).
    #[serde(default)]
    pub texture_format: Option<String>,
    /// At least this part of its faces have four sides, 0 to 1 (a retopology). Not for
    /// a .glb or an .stl, which keep triangles only: name a .blend, .fbx or .obj.
    #[serde(default)]
    pub min_quads: Option<f32>,
    /// It is to be 3D-printed: one closed surface an object, no faces of no area,
    /// none pointing inward. (Walls too thin to print and overhangs are not measured.)
    #[serde(default)]
    pub printable: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// Both sides powers of two (a texture).
    #[serde(default)]
    pub power_of_two: Option<bool>,
    /// It repeats without a visible seam.
    #[serde(default)]
    pub seamless: Option<bool>,
    /// true: it must have a transparent part (a subject cut out). false: it must be fully opaque.
    #[serde(default)]
    pub transparent: Option<bool>,
    /// The picture it was made from, which it must have the size of (a cleaning or a cut-out).
    #[serde(default)]
    pub source: Option<String>,
    /// With `source`: a mask (white where a change is allowed); nothing outside it may differ.
    #[serde(default)]
    pub mask: Option<String>,
    /// With `source`: the most of the picture that may differ, 0 to 1 (a cleaning changes a part, not all).
    #[serde(default)]
    pub max_changed: Option<f32>,
    /// With `source`: at least this many times its width and height (an upscale).
    #[serde(default)]
    pub times_source: Option<f32>,
    /// It is a normal map: its pixels are directions out of the surface (a bake whose rays missed leaves pixels that are not).
    #[serde(default)]
    pub normal_map: Option<bool>,
    /// It is a render: something is seen in it, lit, and none of it is the pink of a missing texture.
    #[serde(default)]
    pub rendered: Option<bool>,
}

impl Brief {
    /// What is wrong with the brief itself, before anything is made.
    pub fn faults(&self, root: &Path) -> Vec<String> {
        let mut faults = Vec::new();
        if self.outputs.is_empty() && self.unity_project.is_none() {
            faults.push("name at least one output file".to_string());
        }
        if let Some(project) = &self.unity_project {
            match crate::workspace::paths::contained(root, project) {
                Ok((_, full)) if !unity::is_project(&full) => {
                    faults.push(format!("{project}: not a Unity project (no Assets and ProjectSettings folders)"));
                }
                Err(why) => faults.push(why),
                Ok(_) => {}
            }
        }
        let inside = |path: &str| crate::workspace::paths::contained(root, path).map(|(_, full)| full);
        for o in &self.outputs {
            if let Err(why) = inside(&o.path) {
                faults.push(why);
            }
            if video::is_video(&o.path) {
                if o.model.is_some() || o.picture.is_some() {
                    faults.push(format!("{}: a video takes `video`, not `model` or `picture`", o.path));
                }
                continue;
            }
            if o.video.is_some() {
                faults.push(format!("{}: not a video file (.mp4, .mov)", o.path));
            }
            let (is_model, is_picture) = (blender::is_model(&o.path), images::named(&o.path));
            match (&o.model, &o.picture) {
                (Some(_), Some(_)) => faults.push(format!("{}: either a model or a picture, not both", o.path)),
                (Some(_), None) if !is_model => {
                    faults.push(format!("{}: not a model file ({})", o.path, blender::MODELS.join(", ")));
                }
                (None, Some(_)) if !is_picture => faults.push(format!("{}: not a picture file", o.path)),
                (None, None) if !is_model && !is_picture => {
                    faults.push(format!("{}: neither a model nor a picture", o.path));
                }
                _ => {}
            }
            if let Some(m) = &o.model {
                if m.size_mm.is_some_and(|s| s.iter().any(|v| v.is_nan() || *v <= 0.0)) {
                    faults.push(format!("{}: sizes are millimetres above zero", o.path));
                }
                if m.tolerance.is_some_and(|t| !(0.0..=0.5).contains(&t)) {
                    faults.push(format!("{}: the tolerance is a part between 0 and 0.5", o.path));
                }
                // (Whatever the case of its extension, as `blender::is_model` takes it: `Crate.FBX`
                // was refused here as a format that keeps triangles only.)
                let ext = o.path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
                let keeps_quads = matches!(ext.as_str(), "blend" | "fbx" | "obj");
                if m.min_quads.is_some() && !keeps_quads {
                    faults.push(format!(
                        "{}: `min_quads` needs a .blend, .fbx or .obj (this format keeps triangles only)",
                        o.path
                    ));
                }
                let gltf_only = m.tangents.is_some() || m.draco.is_some() || m.texture_format.is_some();
                if gltf_only && !gltf::is_gltf(Path::new(&o.path)) {
                    faults.push(format!("{}: `tangents`, `draco` and `texture_format` are of a .glb or .gltf", o.path));
                }
                if let Some(like) = &m.like {
                    match inside(like) {
                        Ok(_) if like == &o.path => {
                            faults.push(format!("{}: `like` is the model it was made from, another file", o.path));
                        }
                        Ok(full) if !full.is_file() => faults.push(format!("{}: no file {like}", o.path)),
                        Err(why) => faults.push(why),
                        Ok(_) => {}
                    }
                }
            }
            if let Some(p) = &o.picture {
                for named in [&p.source, &p.mask].into_iter().flatten() {
                    match inside(named) {
                        Ok(full) if !full.is_file() => faults.push(format!("{}: no file {named}", o.path)),
                        Err(why) => faults.push(why),
                        Ok(_) => {}
                    }
                }
                if p.source.is_none() && (p.mask.is_some() || p.max_changed.is_some() || p.times_source.is_some()) {
                    faults.push(format!("{}: `mask`, `max_changed` and `times_source` need `source`", o.path));
                }
            }
        }
        for reference in &self.references {
            match inside(reference) {
                Ok(full) if !full.is_file() => faults.push(format!("no reference {reference}")),
                Err(why) => faults.push(why),
                Ok(_) => {}
            }
        }
        faults
    }

    pub fn load(root: &Path) -> Option<Brief> {
        serde_json::from_str(&std::fs::read_to_string(root.join(KEPT)).ok()?).ok()
    }

    pub fn keep(&self, root: &Path) -> Result<(), String> {
        let path = root.join(KEPT);
        std::fs::create_dir_all(path.parent().unwrap_or(root)).map_err(|e| e.to_string())?;
        std::fs::write(path, serde_json::to_string_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
    }
}

/// What measuring the work against its brief found.
#[derive(Debug, Default)]
pub struct Report {
    pub passes: bool,
    /// One line a requirement, said whether it holds; then the measures.
    pub lines: Vec<String>,
    /// Markers of the pictures to look at: the model's views, the texture repeated.
    pub shown: Vec<String>,
}

impl Report {
    pub fn told(&self) -> String {
        let mut text = self.lines.join("\n");
        for marker in &self.shown {
            text.push('\n');
            text.push_str(marker);
        }
        text
    }
}

struct Lines<'a> {
    report: &'a mut Report,
    path: &'a str,
}

impl Lines<'_> {
    fn need(&mut self, holds: bool, what: impl std::fmt::Display) {
        self.report.passes &= holds;
        self.report.lines.push(format!("{} {}: {what}", if holds { "OK  " } else { "FAIL" }, self.path));
    }

    fn note(&mut self, what: impl std::fmt::Display) {
        self.report.lines.push(format!("     {}: {what}", self.path));
    }
}

/// A picture kept for the model to look at; said in the report when it cannot be.
fn show(root: &Path, image: &image::RgbaImage, report: &mut Report) {
    let dir = root.join(images::KEPT);
    let made = std::fs::create_dir_all(&dir)
        .ok()
        .and_then(|()| tempfile::Builder::new().suffix(".png").tempfile_in(&dir).ok());
    let kept = made.and_then(|file| {
        pixels::save(image, file.path()).ok()?;
        let picture = images::keep(root, file.path()).ok()?;
        Some(picture.marker())
    });
    if let Some(marker) = kept {
        report.shown.push(marker);
    }
}

fn model(root: &Path, full: &Path, wants: &Model, lines: &mut Lines<'_>, timeout: Duration, interrupt: &Interrupt) {
    let facts = match blender::facts(full, timeout, interrupt) {
        Ok(facts) => facts,
        Err(why) => return lines.need(false, why),
    };
    lines.need(!facts.objects.is_empty(), format!("{} mesh object(s)", facts.objects.len()));
    if let Some(size) = wants.size_mm {
        let tolerance = wants.tolerance.unwrap_or(0.02);
        for (axis, (asked, is)) in ["X width", "Y depth", "Z height"].iter().zip(size.iter().zip(facts.size)) {
            let is = is * 1000.0;
            // (A millimetre is always allowed: files keep sizes as 32-bit numbers.)
            let off = (is - asked).abs();
            lines.need(
                off <= (asked * tolerance).max(1.0),
                format!("{axis} {is:.1} mm, asked {asked:.1} mm (within {:.0}%)", tolerance * 100.0),
            );
        }
    }
    if let Some(most) = wants.max_triangles {
        lines.need(facts.triangles <= most, format!("{} triangles, at most {most}", facts.triangles));
    }
    if wants.closed.unwrap_or(true) {
        let open: Vec<&str> = facts.objects.iter().filter(|o| !o.closed()).map(|o| o.name.as_str()).collect();
        lines.need(
            open.is_empty(),
            if open.is_empty() {
                "every object is a closed surface".into()
            } else {
                format!("not closed surfaces: {}", open.join(", "))
            },
        );
        let inward: u64 = facts.objects.iter().map(|o| o.inward_faces).sum();
        lines.need(inward == 0, format!("{inward} faces point inward"));
    }
    if wants.uv == Some(true) {
        let without: Vec<&str> =
            facts.objects.iter().filter(|o| !o.uv || o.uv_outside > 0).map(|o| o.name.as_str()).collect();
        lines.need(
            without.is_empty(),
            if without.is_empty() {
                "UVs inside 0-1 on every object".into()
            } else {
                format!("no UVs, or UVs outside 0-1: {}", without.join(", "))
            },
        );
    }
    if let Some(most) = wants.max_materials {
        let materials = facts.materials();
        lines.need(materials.len() as u64 <= most, format!("{} material(s), at most {most}", materials.len()));
    }
    if wants.second_uv == Some(true) {
        let without: Vec<&str> = facts.objects.iter().filter(|o| o.uv_layers < 2).map(|o| o.name.as_str()).collect();
        lines.need(
            without.is_empty(),
            if without.is_empty() {
                "a second UV layer on every object".into()
            } else {
                format!("no second UV layer: {}", without.join(", "))
            },
        );
    }
    if let Some(most) = wants.max_texture_px {
        let large: Vec<String> = facts
            .textures()
            .iter()
            .filter(|t| t.size[0].max(t.size[1]) > most)
            .map(|t| format!("{} {}x{}", t.name, t.size[0], t.size[1]))
            .collect();
        lines.need(
            large.is_empty(),
            if large.is_empty() {
                format!("no texture over {most} px")
            } else {
                format!("textures over {most} px: {}", large.join(", "))
            },
        );
    }
    if let Some(least) = wants.min_quads {
        let (quads, faces): (u64, u64) = facts.objects.iter().fold((0, 0), |(q, f), o| (q + o.quads, f + o.faces));
        let part = if faces == 0 { 0.0 } else { quads as f32 / faces as f32 };
        lines.need(
            part >= least,
            format!("{:.1}% of {faces} faces have four sides, at least {:.0}%", part * 100.0, least * 100.0),
        );
    }
    if wants.printable == Some(true) {
        let flat: u64 = facts.objects.iter().map(|o| o.flat_faces).sum();
        lines.need(flat == 0, format!("{flat} faces of no area"));
        let open: Vec<&str> = facts.objects.iter().filter(|o| !o.closed()).map(|o| o.name.as_str()).collect();
        let inward: u64 = facts.objects.iter().map(|o| o.inward_faces).sum();
        lines.need(
            open.is_empty() && inward == 0,
            if open.is_empty() && inward == 0 {
                "watertight: every object one closed surface facing out".into()
            } else {
                format!("not watertight: {} open, {inward} faces pointing inward", open.join(", "))
            },
        );
        lines.note("walls too thin to print and overhangs are not measured: look in the slicer");
    }
    if wants.tangents.is_some() || wants.draco.is_some() || wants.texture_format.is_some() || gltf::is_gltf(full) {
        match gltf::read(full) {
            Err(why) => lines.need(false, why),
            Ok(found) => {
                if wants.tangents == Some(true) {
                    lines.need(
                        found.without_tangents == 0,
                        format!("{} of {} primitive(s) without tangents", found.without_tangents, found.primitives),
                    );
                }
                if let Some(asked) = wants.draco {
                    lines.need(
                        found.draco == asked,
                        format!(
                            "geometry {} with Draco, asked {}",
                            if found.draco { "compressed" } else { "not compressed" },
                            if asked { "compressed" } else { "not" }
                        ),
                    );
                }
                if let Some(format) = &wants.texture_format {
                    let format = format.to_ascii_lowercase().replace("jpg", "jpeg");
                    let other: Vec<&str> =
                        found.pictures.iter().filter(|p| **p != format).map(String::as_str).collect();
                    lines.need(
                        other.is_empty(),
                        if other.is_empty() {
                            format!("{} picture(s), all {format}", found.pictures.len())
                        } else {
                            format!("pictures not {format}: {}", other.join(", "))
                        },
                    );
                }
                lines.note(found.told());
            }
        }
    }
    if let Some(most) = wants.max_file_mb {
        let weighs = std::fs::metadata(full).map_or(0.0, |m| m.len() as f64 / 1_048_576.0);
        lines.need(weighs <= most, format!("the file weighs {weighs:.2} MB, at most {most}"));
    }
    if let Some(like) = &wants.like {
        let source = root.join(like);
        match blender::facts(&source, timeout, interrupt) {
            Err(why) => lines.need(false, format!("{like}: {why}")),
            Ok(before) => {
                for (axis, (was, is)) in ["X", "Y", "Z"].iter().zip(before.size.iter().zip(facts.size)) {
                    let off = (is - was).abs() * 1000.0;
                    lines.need(
                        off <= (was * 1000.0 * 0.01).max(1.0),
                        format!("{axis} {:.1} mm, {like} has {:.1} mm (within 1%)", is * 1000.0, was * 1000.0),
                    );
                }
                lines.note(format!("{like} has {} triangles, this has {}", before.triangles, facts.triangles));
                let least = wants.min_outline.unwrap_or(0.92);
                match blender::outline_kept(&source, full, timeout, interrupt) {
                    Ok(kept) => lines.need(
                        kept >= least,
                        format!(
                            "keeps {:.1}% of the outline of {like} from its worst side, at least {:.0}%",
                            kept * 100.0,
                            least * 100.0
                        ),
                    ),
                    Err(why) => lines.need(false, format!("the outlines could not be compared: {why}")),
                }
                if let Ok(views) =
                    blender::views(&source, &["front", "right", "top", "corner"], 512, timeout, interrupt)
                {
                    lines.note(format!("{like} shown first below (the front and the right above, the top and a corner below), then this model the same way"));
                    show(root, &pixels::grid(&views, 2, 1100), lines.report);
                }
            }
        }
    }
    if wants.on_ground == Some(true) {
        lines.need(facts.low[2].abs() <= 0.001, format!("lowest point at Z {:.1} mm, asked 0", facts.low[2] * 1000.0));
    }
    let turned: Vec<&str> = facts.objects.iter().filter(|o| o.transformed()).map(|o| o.name.as_str()).collect();
    if full.extension().is_some_and(|e| e.eq_ignore_ascii_case("blend")) {
        lines.need(
            turned.is_empty(),
            if turned.is_empty() {
                "scale and rotation applied".into()
            } else {
                format!("scale or rotation not applied: {}", turned.join(", "))
            },
        );
    }
    for line in facts.told().lines() {
        lines.note(line);
    }
    match blender::views(full, &["front", "right", "top", "corner"], 512, timeout, interrupt) {
        Ok(views) => {
            lines.note("shown below: the front and the right above, the top and a corner below");
            show(root, &pixels::grid(&views, 2, 1100), lines.report);
        }
        Err(why) => lines.note(format!("could not be rendered: {why}")),
    }
}

fn picture(root: &Path, full: &Path, wants: &Picture, lines: &mut Lines<'_>) {
    let image = match pixels::open(full) {
        Ok(image) => image,
        Err(why) => return lines.need(false, why),
    };
    let info = pixels::info(&image);
    if let Some(w) = wants.width {
        lines.need(info.width == w, format!("width {} px, asked {w}", info.width));
    }
    if let Some(h) = wants.height {
        lines.need(info.height == h, format!("height {} px, asked {h}", info.height));
    }
    if wants.power_of_two == Some(true) {
        lines.need(info.power_of_two(), format!("{}x{}, sides powers of two", info.width, info.height));
    }
    if wants.seamless == Some(true) {
        lines.need(info.seamless(), "repeats without a visible seam (measures below)");
    }
    match wants.transparent {
        Some(true) => lines.need(
            info.alpha && info.transparent > 0.005 && info.transparent < 0.995,
            format!(
                "{:.1}% transparent (a cut-out has a part that is and a part that is not)",
                info.transparent * 100.0
            ),
        ),
        Some(false) => {
            lines.need(info.transparent == 0.0, format!("{:.1}% transparent, asked none", info.transparent * 100.0));
        }
        None => {}
    }
    let rgba = image.to_rgba8();
    if wants.normal_map == Some(true) {
        let sound = pixels::normals_sound(&rgba);
        lines.need(sound >= 0.97, format!("{:.1}% of it are directions out of the surface, at least 97% (the rest is what a bake's rays missed, or not a normal map)", sound * 100.0));
    }
    if wants.rendered == Some(true) {
        let look = pixels::look(&rgba);
        lines.need(look.rendered(), format!("a render: lightness varies by {:.3} (over 0.02), {:.1}% black, {:.1}% the pink of a missing texture (under 1%)", look.spread, look.dark * 100.0, look.pink * 100.0));
    }
    let opened = |named: &str| pixels::open(&root.join(named)).map(|i| i.to_rgba8());
    if let Some(source) = &wants.source {
        match opened(source) {
            Err(why) => lines.need(false, format!("{source}: {why}")),
            Ok(before) => {
                if let Some(times) = wants.times_source {
                    let (w, h) = (before.width() as f32 * times, before.height() as f32 * times);
                    lines.need(
                        info.width as f32 >= w - 0.5 && info.height as f32 >= h - 0.5,
                        format!(
                            "{}x{}, asked at least {times} times {source} ({}x{})",
                            info.width,
                            info.height,
                            before.width(),
                            before.height()
                        ),
                    );
                } else if before.dimensions() != rgba.dimensions()
                    && wants.mask.is_none()
                    && wants.max_changed.is_none()
                {
                    // (A crop or a resize of its source: another size is what was asked, and there is
                    // nothing to compare pixel by pixel. Said, and not a failure: a crop to a square
                    // failed this for ever, with the right file made at the first call.)
                    lines.note(format!(
                        "made from {source} at another size ({}x{}, the source {}x{}): not compared pixel by pixel",
                        rgba.width(),
                        rgba.height(),
                        before.width(),
                        before.height()
                    ));
                    lines.note("shown below: as it was, then as it is");
                    show(root, &pixels::sheet(&[before, rgba.clone()], 1568), lines.report);
                } else {
                    let mask = wants.mask.as_deref().map(opened);
                    match (pixels::change(&before, &rgba, mask.as_ref().and_then(|m| m.as_ref().ok())), mask) {
                        (_, Some(Err(why))) => lines.need(false, format!("the mask: {why}")),
                        (Err(why), _) => lines.need(false, format!("against {source}: {why}")),
                        (Ok(change), mask) => {
                            if mask.is_some() {
                                lines.need(
                                    change.outside == 0,
                                    format!("{} pixels differ from {source} outside the mask", change.outside),
                                );
                            }
                            if let Some(most) = wants.max_changed {
                                lines.need(
                                    change.part <= most,
                                    format!(
                                        "{:.1}% of the picture differs from {source}, at most {:.1}%",
                                        change.part * 100.0,
                                        most * 100.0
                                    ),
                                );
                            }
                            lines.need(
                                change.part > 0.0,
                                format!("{:.1}% of the picture differs from {source}", change.part * 100.0),
                            );
                            lines.note("shown below: as it was, then as it is");
                            show(root, &pixels::sheet(&[before, rgba.clone()], 1568), lines.report);
                        }
                    }
                }
            }
        }
    }
    lines.note(info.told());
    if wants.seamless == Some(true) {
        lines.note("shown below repeated three times across and down");
        show(root, &pixels::tiled(&rgba, 3, 1536), lines.report);
    } else if wants.source.is_none() || wants.times_source.is_some() {
        lines.note("shown below");
        show(root, &pixels::within(&rgba, images::LONG_SIDE), lines.report);
    }
}

fn clip(root: &Path, full: &Path, wants: &Video, lines: &mut Lines<'_>, interrupt: &Interrupt) {
    let found = match video::measure(full, interrupt) {
        Ok(found) => found,
        Err(why) => return lines.need(false, why),
    };
    if let Some(w) = wants.width {
        lines.need(found.width == w, format!("width {} px, asked {w}", found.width));
    }
    if let Some(h) = wants.height {
        lines.need(found.height == h, format!("height {} px, asked {h}", found.height));
    }
    if let Some(least) = wants.min_seconds {
        lines.need(found.seconds + 0.05 >= least, format!("{:.1} s long, at least {least}", found.seconds));
    }
    lines.need(
        found.seconds > 0.0,
        format!("{}x{}, {:.1} s at {:.0} frames a second", found.width, found.height, found.seconds, found.fps),
    );
    match video::frames(full, &found, 4, interrupt) {
        Ok(frames) => {
            let seen = frames.iter().filter(|f| pixels::look(f).rendered()).count();
            lines.need(seen == frames.len(), format!("{seen} of {} frames along it show something", frames.len()));
            lines.note("four frames along it shown below, row by row");
            show(root, &pixels::grid(&frames, 2, 1400), lines.report);
        }
        Err(why) => lines.note(format!("its frames could not be read: {why}")),
    }
}

/// Measures every output of `brief` in `root`.
pub fn check(root: &Path, brief: &Brief, timeout: Duration, interrupt: &Interrupt) -> Report {
    let mut report = Report { passes: true, ..Report::default() };
    for output in &brief.outputs {
        let mut lines = Lines { report: &mut report, path: &output.path };
        let full = root.join(&output.path);
        if !full.is_file() {
            lines.need(false, "the file is not there");
            continue;
        }
        if video::is_video(&output.path) {
            clip(root, &full, &output.video.clone().unwrap_or_default(), &mut lines, interrupt);
        } else if blender::is_model(&output.path) {
            model(root, &full, &output.model.clone().unwrap_or_default(), &mut lines, timeout, interrupt);
        } else {
            picture(root, &full, &output.picture.clone().unwrap_or_default(), &mut lines);
        }
    }
    if let Some(project) = &brief.unity_project {
        let mut lines = Lines { report: &mut report, path: project };
        match unity::check(&root.join(project)) {
            Err(why) => lines.need(false, why),
            Ok(found) => {
                lines.need(found.passes(), "the Unity project's files hold together (below)");
                for line in found.told().lines() {
                    lines.note(line);
                }
            }
        }
    }
    report.passes &= !brief.outputs.is_empty() || brief.unity_project.is_some();
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn brief(picture: Picture) -> Brief {
        Brief {
            goal: "a texture".into(),
            outputs: vec![Output { path: "out/wall.png".into(), model: None, picture: Some(picture), video: None }],
            references: vec![],
            unity_project: None,
        }
    }

    #[test]
    fn a_picture_is_accepted_on_what_it_measures() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let go = Interrupt::default();
        let wants = brief(Picture {
            width: Some(64),
            height: Some(64),
            power_of_two: Some(true),
            seamless: Some(true),
            transparent: Some(false),
            ..Picture::default()
        });
        assert!(wants.faults(&root).is_empty());
        let missing = check(&root, &wants, Duration::from_secs(5), &go);
        assert!(!missing.passes && missing.lines[0].starts_with("FAIL out/wall.png: the file is not there"));

        // Half dark, half light: the right size, and a seam.
        let halves =
            RgbaImage::from_fn(
                64,
                64,
                |x, _| if x < 32 { Rgba([20, 20, 20, 255]) } else { Rgba([220, 220, 220, 255]) },
            );
        pixels::save(&halves, &root.join("out/wall.png")).unwrap();
        let seam = check(&root, &wants, Duration::from_secs(5), &go);
        assert!(!seam.passes, "{}", seam.told());
        assert_eq!(seam.lines.iter().filter(|l| l.starts_with("FAIL")).count(), 1, "{}", seam.told());
        assert_eq!(seam.shown.len(), 1, "the texture repeated, to look at");
        assert_eq!(images::shown(&seam.told()).len(), 1);

        pixels::save(&RgbaImage::from_pixel(64, 64, Rgba([120, 90, 60, 255])), &root.join("out/wall.png")).unwrap();
        let flat = check(&root, &wants, Duration::from_secs(5), &go);
        assert!(flat.passes, "{}", flat.told());
    }

    #[test]
    fn a_cleaning_may_change_only_what_its_mask_allows() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let before = RgbaImage::from_fn(32, 32, |x, y| Rgba([(x * 8) as u8, (y * 8) as u8, 90, 255]));
        let mask =
            RgbaImage::from_fn(32, 32, |x, y| if x < 8 && y < 8 { Rgba([255; 4]) } else { Rgba([0, 0, 0, 255]) });
        pixels::save(&before, &root.join("photo.png")).unwrap();
        pixels::save(&mask, &root.join("mask.png")).unwrap();
        let wants = Brief {
            goal: "the wire removed".into(),
            outputs: vec![Output {
                path: "clean.png".into(),
                model: None,
                picture: Some(Picture {
                    source: Some("photo.png".into()),
                    mask: Some("mask.png".into()),
                    max_changed: Some(0.2),
                    ..Picture::default()
                }),
                video: None,
            }],
            references: vec!["photo.png".into()],
            unity_project: None,
        };
        assert!(wants.faults(&root).is_empty(), "{:?}", wants.faults(&root));
        let go = Interrupt::default();
        let mut after = before.clone();
        after.put_pixel(2, 2, Rgba([255, 255, 255, 255]));
        pixels::save(&after, &root.join("clean.png")).unwrap();
        assert!(check(&root, &wants, Duration::from_secs(5), &go).passes);
        after.put_pixel(20, 20, Rgba([255, 255, 255, 255]));
        pixels::save(&after, &root.join("clean.png")).unwrap();
        let outside = check(&root, &wants, Duration::from_secs(5), &go);
        assert!(
            !outside.passes
                && outside.told().contains("FAIL clean.png: 1 pixels differ from photo.png outside the mask"),
            "{}",
            outside.told()
        );
        // Nothing changed at all is no cleaning.
        pixels::save(&before, &root.join("clean.png")).unwrap();
        assert!(!check(&root, &wants, Duration::from_secs(5), &go).passes);
    }

    #[test]
    fn a_crop_or_a_resize_of_its_source_is_not_failed_for_being_another_size() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let before = RgbaImage::from_fn(64, 48, |x, y| Rgba([(x * 4) as u8, (y * 5) as u8, 90, 255]));
        pixels::save(&before, &root.join("photo.png")).unwrap();
        let square = RgbaImage::from_fn(48, 48, |x, y| *before.get_pixel(x + 8, y));
        pixels::save(&square, &root.join("square.png")).unwrap();
        let picture = |more: Picture| Brief {
            goal: "the middle square".into(),
            outputs: vec![Output {
                path: "square.png".into(),
                model: None,
                picture: Some(Picture { source: Some("photo.png".into()), width: Some(48), height: Some(48), ..more }),
                video: None,
            }],
            references: vec![],
            unity_project: None,
        };
        let go = Interrupt::default();
        let cropped = check(&root, &picture(Picture::default()), Duration::from_secs(5), &go);
        assert!(
            cropped.passes && cropped.told().contains("at another size (48x48, the source 64x48)"),
            "{}",
            cropped.told()
        );
        // (What may change is measured pixel by pixel, and that needs the source's own size.)
        let cleaned = check(
            &root,
            &picture(Picture { max_changed: Some(0.2), ..Picture::default() }),
            Duration::from_secs(5),
            &go,
        );
        assert!(!cleaned.passes && cleaned.told().contains("the sizes differ"), "{}", cleaned.told());
    }

    #[test]
    fn a_brief_that_cannot_be_measured_is_refused_before_the_work() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let bad = Brief {
            goal: "x".into(),
            outputs: vec![
                Output { path: "../out.glb".into(), model: Some(Model::default()), picture: None, video: None },
                Output {
                    path: "a.png".into(),
                    model: Some(Model { size_mm: Some([0.0, 1.0, 1.0]), ..Model::default() }),
                    picture: None,
                    video: None,
                },
                Output { path: "b.txt".into(), model: None, picture: None, video: None },
                Output {
                    path: "c.png".into(),
                    model: None,
                    picture: Some(Picture { mask: Some("m.png".into()), ..Picture::default() }),
                    video: None,
                },
            ],
            references: vec!["ref.png".into()],
            unity_project: None,
        };
        let faults = bad.faults(&root);
        assert_eq!(faults.len(), 7, "{faults:#?}");
        assert!(Brief::default().faults(&root)[0].contains("at least one output"));
        // (An extension is the same in capitals: `Crate.FBX` keeps its quads, `Crate.GLB` does not.)
        let quads = |path: &str| Brief {
            goal: "a retopology".into(),
            outputs: vec![Output {
                path: path.into(),
                model: Some(Model { min_quads: Some(0.9), ..Model::default() }),
                picture: None,
                video: None,
            }],
            references: vec![],
            unity_project: None,
        };
        for kept in ["Crate.FBX", "crate.Blend", "crate.obj"] {
            assert!(quads(kept).faults(&root).is_empty(), "{kept}: {:?}", quads(kept).faults(&root));
        }
        let triangles = quads("Crate.GLB").faults(&root);
        assert!(triangles.len() == 1 && triangles[0].contains("`min_quads` needs"), "{triangles:?}");
        let good = brief(Picture::default());
        good.keep(&root).unwrap();
        assert_eq!(Brief::load(&root), Some(good));
    }

    /// With Blender itself: `cargo test -p kleene-core --lib art::brief -- --ignored`.
    #[test]
    #[ignore = "runs Blender"]
    fn a_model_is_accepted_on_its_size_and_surface() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let make = root.join("make.py");
        std::fs::write(&make, "import bpy\nbpy.ops.wm.read_factory_settings(use_empty=True)\nbpy.ops.mesh.primitive_cube_add(size=1)\no=bpy.context.object\no.scale=(1.2,0.8,0.6)\no.location=(0,0,0.3)\nbpy.ops.object.transform_apply(scale=True)\nbpy.ops.export_scene.gltf(filepath='crate.glb')\n").unwrap();
        let (wait, go) = (Duration::from_secs(120), Interrupt::default());
        blender::script(&root, &make, None, &[], wait, &go).unwrap();
        let wants = |size: [f64; 3], most| Brief {
            goal: "a crate".into(),
            outputs: vec![Output {
                path: "crate.glb".into(),
                model: Some(Model {
                    size_mm: Some(size),
                    max_triangles: Some(most),
                    on_ground: Some(true),
                    ..Model::default()
                }),
                picture: None,
                video: None,
            }],
            references: vec![],
            unity_project: None,
        };
        let right = check(&root, &wants([1200.0, 800.0, 600.0], 100), wait, &go);
        assert!(right.passes && right.shown.len() == 1, "{}", right.told());
        let wrong = check(&root, &wants([1200.0, 800.0, 900.0], 8), wait, &go);
        let failed: Vec<&String> = wrong.lines.iter().filter(|l| l.starts_with("FAIL")).collect();
        assert_eq!(failed.len(), 2, "{}", wrong.told());
        assert!(
            failed[0].contains("Z height 600.0 mm, asked 900.0 mm") && failed[1].contains("12 triangles, at most 8")
        );
    }
}
