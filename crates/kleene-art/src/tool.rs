//! An artist's tools: Blender run and its models measured, shown, baked and
//! rendered; pictures generated or cut out; Unity projects read and run; and a
//! file put back as it was. The work itself is in this crate.

use crate::tools::{CallContext, Effect, Outcome, ToolSpec, ToolView};
use crate::{blender, generate, gltf, godot, live, pixels, rules, texture, unity, video};
use image::RgbaImage;
use kleene_core::model::images;
use kleene_core::paths::{contained, glob_match};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Art {
    root: PathBuf,
    protect: Vec<String>,
    /// For one run of Blender.
    timeout: Duration,
}

/// How each kind of an artist's work is done, and what it is judged on.
const GUIDES: &[(&str, &str)] = &[
    ("model3d", include_str!("../guides/model3d.md")),
    ("optimize", include_str!("../guides/optimize.md")),
    ("bake", include_str!("../guides/bake.md")),
    ("render", include_str!("../guides/render.md")),
    ("texture", include_str!("../guides/texture.md")),
    ("picture", include_str!("../guides/picture.md")),
    ("unity", include_str!("../guides/unity.md")),
    ("godot", include_str!("../guides/godot.md")),
];

/// Earlier versions kept of each file an artist's tool changes.
const BACKUPS: usize = 12;

/// A picture is made in minutes, not in a command's seconds.
const GENERATING: Duration = Duration::from_secs(600);

impl Art {
    pub fn new(root: PathBuf, protect: Vec<String>, timeout: Duration) -> Art {
        Art { root, protect, timeout }
    }

    fn existing(&self, path: &str) -> Result<(String, PathBuf), String> {
        let (path, full) = contained(&self.root, path)?;
        if full.is_file() { Ok((path, full)) } else { Err(format!("No file {path}.")) }
    }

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

    fn backups(&self, path: &str) -> PathBuf {
        self.root.join(".kleene/art/backups").join(path)
    }

    /// The copies kept in `dir`, the oldest first.
    fn kept(dir: &std::path::Path) -> Vec<(u64, PathBuf)> {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        let mut kept: Vec<(u64, PathBuf)> =
            entries.filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, e.path()))).collect();
        kept.sort();
        kept
    }

    fn asset_restore(&self, args: &Value) -> Result<Outcome, String> {
        let (path, full) = self.writable(text(args, "path"))?;
        let kept = Self::kept(&self.backups(&path));
        let back = args["steps"].as_u64().unwrap_or(1).max(1) as usize;
        let Some((_, copy)) = kept.iter().rev().nth(back - 1) else {
            return Err(format!("{path} has {} earlier version(s) kept; none {back} step(s) back.", kept.len()));
        };
        let copy = copy.clone();
        // (What is there now is kept too: a restore can itself be undone.)
        self.back_up(&path);
        std::fs::copy(&copy, &full).map_err(|e| format!("cannot put {path} back: {e}"))?;
        Ok(Outcome::done(
            format!(
                "{path} is as it was {back} change(s) ago. What it was just now is kept as its latest earlier version."
            ),
            ToolView::Summary(format!("Restored {path} ({back} back)")),
        ))
    }

    /// Bakes maps for a model. What is not said is as the last bake of the
    /// same model said it ("I corrected the unwrap, bake again" is the path alone).
    fn model_bake(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (low, low_full) = self.existing(text(args, "low"))?;
        let recipe = self.root.join(".kleene/art/bakes").join(format!("{low}.json"));
        let last: Value =
            std::fs::read_to_string(&recipe).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let said = |key: &str| if args[key].is_null() { last[key].clone() } else { args[key].clone() };
        let maps: Vec<String> = match said("maps").as_array() {
            Some(maps) if !maps.is_empty() => maps.iter().filter_map(Value::as_str).map(String::from).collect(),
            _ => return Err(format!("Name the maps to bake: {}.", blender::MAPS.join(", "))),
        };
        if let Some(bad) = maps.iter().find(|m| !blender::MAPS.contains(&m.as_str())) {
            return Err(format!("No map `{bad}`: {}.", blender::MAPS.join(", ")));
        }
        let size = said("size").as_u64().unwrap_or(2048);
        if !(64..=8192).contains(&size) {
            return Err("A baked map is 64 to 8192 px a side.".into());
        }
        let high = match said("high").as_str().filter(|h| !h.is_empty()) {
            Some(high) => Some(self.existing(high)?),
            None => None,
        };
        let stem = low.rsplit_once('.').map_or(low.as_str(), |(stem, _)| stem).to_string();
        let prefix = said("output").as_str().filter(|o| !o.is_empty()).map_or(stem, String::from);
        let mut written = Vec::new();
        for map in &maps {
            let (path, full) = self.writable(&format!("{prefix}_{map}.png"))?;
            self.back_up(&path);
            written.push((map.clone(), path, full));
        }
        let apply = match said("apply").as_str().filter(|a| !a.is_empty()) {
            Some(apply) => {
                let (path, full) = self.writable(apply)?;
                if full == low_full {
                    return Err("`apply` writes the model with its maps connected to another file, not over the one baked onto.".into());
                }
                self.back_up(&path);
                Some((path, full))
            }
            None => None,
        };
        let samples =
            said("samples").as_u64().unwrap_or(if maps.iter().any(|m| m == "ao") { 32 } else { 4 }).clamp(1, 1024);
        let spec = json!({
            "high": high.as_ref().map(|(_, full)| full),
            "maps": maps,
            "size": size,
            "prefix": self.root.join(&prefix),
            "cage": said("cage_mm").as_f64().map(|mm| mm / 1000.0),
            "margin": said("margin").as_u64().unwrap_or(16).min(64),
            "samples": samples,
            "apply": apply.as_ref().map(|(_, full)| full),
        });
        // (A bake is minutes where a measure is seconds.)
        let report = blender::bake(&low_full, &spec, self.timeout * 3, &context.interrupt)?;
        let kept = json!({"high": high.as_ref().map(|(path, _)| path), "maps": maps, "size": size, "output": prefix,
            "cage_mm": said("cage_mm"), "margin": said("margin"), "samples": said("samples"), "apply": apply.as_ref().map(|(path, _)| path)});
        if let Some(dir) = recipe.parent() {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(&recipe, kept.to_string());
        }
        let mut lines = vec![format!(
            "Baked onto {low}{} ({} object(s)), {size} px, rays from {:.1} mm outside the surface, on {}:",
            high.as_ref().map_or(" from its own materials".to_string(), |(path, _)| format!(" from {path}")),
            report["onto"].as_array().map_or(0, Vec::len),
            report["cage"].as_f64().unwrap_or(0.0) * 1000.0,
            report["device"].as_str().unwrap_or("the processor")
        )];
        let mut shown = Vec::new();
        for (map, path, full) in &written {
            let image = pixels::open(full)?.to_rgba8();
            let note = if map == "normal" {
                let sound = pixels::normals_sound(&image);
                format!(
                    ": {:.1}% sound directions{}",
                    sound * 100.0,
                    if sound < 0.97 {
                        " (rays missed: move the cage with `cage_mm`, or the two models do not lie in the same place)"
                    } else {
                        ""
                    }
                )
            } else {
                String::new()
            };
            lines.push(format!("- {path}{note}"));
            shown.push(pixels::within(&image, 512));
        }
        if let Some((path, _)) = &apply {
            lines.push(format!("{path}: the model with these maps connected (occlusion is a file only: an engine reads it, Blender's material does not)."));
        }
        lines.push("The maps, in that order:".into());
        let marker = self.show(&pixels::grid(&shown, shown.len().min(3), 1568))?;
        Ok(Outcome::done(
            format!(
                "{}
{marker}",
                lines.join(
                    "
"
                )
            ),
            ToolView::Summary(format!("Baked {} map(s) onto {low}", written.len())),
        ))
    }

    fn model_render(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (path, full) = self.existing(text(args, "path"))?;
        let (output, out_full) = self.writable(text(args, "output"))?;
        let is_video = video::is_video(&output);
        if !is_video && !images::named(&output) {
            return Err("Name a .png or .jpg to render a still, or an .mp4 for a turn around the model.".into());
        }
        let draft = args["quality"].as_str().unwrap_or("draft") != "final";
        let engine = args["engine"].as_str().unwrap_or("eevee");
        if !["eevee", "cycles", "workbench"].contains(&engine) {
            return Err("The engine is eevee, cycles or workbench.".into());
        }
        let light = args["light"].as_str().unwrap_or("scene");
        if !["scene", "studio", "sun", "warm", "night"].contains(&light) {
            return Err("The light is scene (the file's own), studio, sun, warm or night.".into());
        }
        let side = |key: &str, default: u64| args[key].as_u64().unwrap_or(default).clamp(64, 8192);
        // (A draft is to look at while working: a few samples, and smaller when no size is asked. The size asked is
        // the size written: a draft made smaller than asked was taken for a fault, and rendered again by a script.)
        let (mut width, mut height) =
            if draft { (side("width", 960), side("height", 540)) } else { (side("width", 1920), side("height", 1080)) };
        // (A video's sides are even numbers.)
        (width, height) = (width / 2 * 2, height / 2 * 2);
        let samples = match (engine, draft) {
            ("cycles", true) => 24,
            ("cycles", false) => 192,
            (_, true) => 16,
            (_, false) => 64,
        };
        let fps = if draft { 12 } else { 24 };
        let seconds = args["turn_seconds"].as_f64().unwrap_or(6.0).clamp(1.0, 60.0);
        let frames = if is_video { (seconds * f64::from(fps)).round() as u64 } else { 0 };
        self.back_up(&output);
        let spec = json!({"output": out_full, "view": args["view"].as_str(), "width": width, "height": height,
            "engine": engine, "samples": samples, "light": light, "wireframe": args["wireframe"] == true, "transparent": args["transparent"] == true, "frames": frames, "fps": fps});
        blender::render(&full, &spec, self.timeout * 3, &context.interrupt)?;
        let quality = if draft { "a draft" } else { "final quality" };
        if is_video {
            let clip = video::measure(&out_full, &context.interrupt)?;
            let frames = video::frames(&out_full, &clip, 4, &context.interrupt)?;
            let marker = self.show(&pixels::grid(&frames, 2, 1400))?;
            return Ok(Outcome::done(
                format!("Wrote {output}: one turn around {path}, {}x{}, {:.1} s at {:.0} frames a second, {engine}, {quality}. Four frames along it:
{marker}", clip.width, clip.height, clip.seconds, clip.fps),
                ToolView::Summary(format!("Rendered {output} ({:.1} s)", clip.seconds)),
            ));
        }
        let image = pixels::open(&out_full)?.to_rgba8();
        let look = pixels::look(&image);
        let marker = self.show(&pixels::within(&image, images::LONG_SIDE))?;
        Ok(Outcome::done(
            format!(
                "Wrote {output}: {path} rendered {}x{}, {engine}, light `{light}`, {quality}.{}
{marker}",
                image.width(),
                image.height(),
                if look.rendered() {
                    String::new()
                } else {
                    format!(
                        " It does not look like a render: lightness varies by {:.3}, {:.0}% black, {:.1}% pink (a missing texture).",
                        look.spread,
                        look.dark * 100.0,
                        look.pink * 100.0
                    )
                }
            ),
            ToolView::Summary(format!("Rendered {output} ({}x{})", image.width(), image.height())),
        ))
    }

    fn unity_project(&self, args: &Value) -> Result<(String, PathBuf), String> {
        let named = args["project"].as_str().filter(|p| !p.is_empty()).unwrap_or(".");
        let (path, full) = contained(&self.root, named)?;
        Ok((if path.is_empty() { ".".into() } else { path }, full))
    }

    fn unity_check(&self, args: &Value) -> Result<Outcome, String> {
        let (path, full) = self.unity_project(args)?;
        let found = unity::check(&full)?;
        let summary =
            format!("Unity project {path}: {}", if found.passes() { "its files hold together" } else { "broken" });
        Ok(Outcome::done(
            format!(
                "The Unity project at {path}, read as files (Unity was not run):
{}",
                found.told()
            ),
            ToolView::Summary(summary),
        ))
    }

    fn unity_run(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (path, full) = self.unity_project(args)?;
        let method = args["method"].as_str().filter(|m| !m.is_empty());
        let more: Vec<String> =
            args["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        let said = unity::run(&full, method, &more, self.timeout * 3, &context.interrupt)?;
        Ok(Outcome::done(
            said,
            ToolView::Summary(format!("Unity ran on {path}{}", method.map_or(String::new(), |m| format!(" ({m})")))),
        ))
    }

    /// The viewport of an open Blender, asked of it with `request`; what it answered and the picture's marker.
    fn seen_live(&self, args: &Value, mut request: Value, wait: Duration) -> Result<(Value, String), String> {
        let (open, secret) = live::chosen(args["file"].as_str())?;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let shot = dir.path().join("viewport.png");
        request["path"] = json!(shot);
        let answer = live::ask(open.port, &secret, &request, wait).map_err(|why| match why {
            live::Refused::Failed(why) => format!("Blender: {why}"),
            _ => "The open Blender stopped answering (it is busy, or was closed).".to_string(),
        })?;
        let marker = match pixels::open(&shot) {
            Ok(image) => self.show(&pixels::within(&image.to_rgba8(), images::LONG_SIDE))?,
            Err(_) => "(No picture of the viewport: no 3D viewport is open in that Blender.)".to_string(),
        };
        Ok((answer, marker))
    }

    fn blender_look(&self, args: &Value) -> Result<Outcome, String> {
        let (answer, marker) = self.seen_live(args, json!({"op": "look"}), Duration::from_secs(60))?;
        let state = &answer["state"];
        Ok(Outcome::done(
            format!(
                "The Blender the person has open, as it is now:\n{}\nIts viewport, as they see it:\n{marker}",
                live::told(state)
            ),
            ToolView::Summary(format!(
                "Looked into the open Blender: {}",
                state["active"].as_str().unwrap_or("nothing active")
            )),
        ))
    }

    fn blender_live(&self, args: &Value) -> Result<Outcome, String> {
        let code = text(args, "code");
        if code.trim().is_empty() {
            return Err("Give `code`, the Python to run in the open Blender.".into());
        }
        let (answer, marker) = self.seen_live(args, json!({"op": "run", "code": code}), self.timeout)?;
        let said = answer["said"].as_str().unwrap_or_default().trim_end();
        let state = live::told(&answer["state"]);
        if let Some(error) = answer["error"].as_str() {
            return Err(format!(
                "The code failed in the open Blender (what it did before failing stays, as one undo step):\n{error}\n{said}\nThe Blender now:\n{state}"
            ));
        }
        Ok(Outcome::done(
            format!(
                "Ran in the open Blender; one Ctrl+Z of the person's takes it back.{}\nThe Blender now:\n{state}\nIts viewport:\n{marker}",
                if said.is_empty() { String::new() } else { format!(" It printed:\n{said}") }
            ),
            ToolView::Lines(said.lines().map(String::from).collect()),
        ))
    }

    fn godot_check(&self, args: &Value) -> Result<Outcome, String> {
        let (path, full) = self.unity_project(args)?;
        let found = godot::check(&full)?;
        let summary =
            format!("Godot project {path}: {}", if found.passes() { "its files hold together" } else { "broken" });
        Ok(Outcome::done(
            format!("The Godot project at {path}, read as files (Godot was not run):\n{}", found.told()),
            ToolView::Summary(summary),
        ))
    }

    fn godot_run(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (path, full) = self.unity_project(args)?;
        let script = args["script"].as_str().filter(|s| !s.is_empty());
        let more: Vec<String> =
            args["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        let said = godot::run(&full, script, &more, self.timeout * 3, &context.interrupt)?;
        let what = script.map_or_else(|| "imported its assets".to_string(), |s| format!("ran {s}"));
        Ok(Outcome::done(said, ToolView::Summary(format!("Godot {what} on {path}"))))
    }

    /// Keeps `image` for the model to look at; its marker.
    fn show(&self, image: &RgbaImage) -> Result<String, String> {
        let dir = self.root.join(images::KEPT);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = tempfile::Builder::new().suffix(".png").tempfile_in(&dir).map_err(|e| e.to_string())?;
        pixels::save(image, file.path())?;
        Ok(images::keep(&self.root, file.path())?.marker())
    }

    fn model_facts(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (path, full) = self.existing(text(args, "path"))?;
        let source = args["source"].as_str().filter(|s| !s.is_empty()).map(|s| self.existing(s)).transpose()?;
        let facts = blender::facts(&full, self.timeout, &context.interrupt)?;
        let mut told = format!("{path}\n{}", facts.told());
        if gltf::is_gltf(&full) {
            told = format!("{told}\n{}", gltf::read(&full)?.told());
        }
        let mut summary = format!("Measured {path}: {} triangles", facts.triangles);
        if let Some((source, source_full)) = source {
            let outline = blender::outline(&full, &source_full, self.timeout, &context.interrupt)?;
            told = format!("{told}\n{}", outline.told(&source));
            // (The outline says nothing of what lies inside it: a face pushed in, a dent smoothed away.)
            let apart = blender::apart(&full, &source_full, self.timeout, &context.interrupt)?;
            told = format!("{told}\n{}", apart.told(&source));
            summary = format!("{summary}, {:.0}% of the outline of {source}", outline.least() * 100.0);
        }
        Ok(Outcome::done(told, ToolView::Summary(summary)))
    }

    /// The model's outline from `view` laid over the subject of a reference picture, each cut to its own edges:
    /// how much of the two shapes is shared, and where they differ.
    fn against(
        &self,
        path: &str,
        full: &Path,
        reference: &str,
        view: &str,
        context: &CallContext,
    ) -> Result<Outcome, String> {
        let (named, reference_full) = self.existing(reference)?;
        let picture = pixels::open(&reference_full)?.to_rgba8();
        let theirs = pixels::subject(&picture);
        let ours = image::DynamicImage::ImageRgba8(blender::mask(full, view, 768, self.timeout, &context.interrupt)?)
            .to_luma8();
        let (Some(their_shape), Some(our_shape)) = (pixels::framed(&theirs, 640), pixels::framed(&ours, 640)) else {
            return Err(format!(
                "No subject was found in {named}: it wants a picture of the thing alone, on a transparent or a plain ground (image_cutout makes one)."
            ));
        };
        let (shared, laid) = pixels::over(&their_shape, &our_shape);
        let marker = self.show(&laid)?;
        let (their_wide, our_wide) = (pixels::wide(&theirs).unwrap_or(1.0), pixels::wide(&ours).unwrap_or(1.0));
        Ok(Outcome::done(
            format!(
                "{path} from the {view} over the subject of {named}, each cut to its own edges and sized alike: they share {:.0}% of what either covers. The reference is {their_wide:.2} wide for its height, the model {our_wide:.2}. Grey is in both; blue is in the reference and not in the model; red is in the model and not in the reference. (The reference's subject is what is not transparent, or what is unlike the picture's corners; a view in perspective, or a shadow under the thing, is in this number too.)\n{marker}",
                shared * 100.0
            ),
            ToolView::Summary(format!("{path} against {named}: {:.0}% shared", shared * 100.0)),
        ))
    }

    fn model_views(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (path, full) = self.existing(text(args, "path"))?;
        let asked: Vec<&str> = args["views"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let show = args["show"].as_str().filter(|s| !s.is_empty());
        if let Some(reference) = args["reference"].as_str().filter(|r| !r.is_empty()) {
            return self.against(&path, &full, reference, asked.first().copied().unwrap_or("front"), context);
        }
        if show == Some("uv") {
            let unwrap = blender::unwrap(&full, 1024, self.timeout, &context.interrupt)?;
            let marker = self.show(&unwrap)?;
            return Ok(Outcome::done(
                format!(
                    "The unwrap of {path}: the UV square whole, its faces drawn where they lie in it (white is unused).\n{marker}"
                ),
                ToolView::Summary(format!("Showed the unwrap of {path}")),
            ));
        }
        let views = if asked.is_empty() { vec!["front", "right", "top", "corner"] } else { asked };
        if views.len() > 6 {
            return Err("At most six views at once.".into());
        }
        let (each, columns) = if views.len() <= 2 { (768, 2) } else { (512, views.len().div_ceil(2)) };
        let seen = blender::views(&full, &views, show, each, self.timeout, &context.interrupt)?;
        let marker = self.show(&pixels::grid(&seen, columns, 1568))?;
        let shown = match show {
            Some("wire") => " Shown with its edges drawn on it.",
            Some("clay") => " Shown in one colour, without its textures.",
            Some("checker") => {
                " Shown with a grid of squares through its unwrap: where the squares are stretched or of unlike size, a texture is too."
            }
            Some("faces") => " Blue is the side a face shows, red its back: a red face points in.",
            _ => "",
        };
        Ok(Outcome::done(
            format!(
                "{path} seen without perspective from: {} (left to right, row by row; `corner` is in perspective). Front looks along +Y, right along -X, top down along -Z with +Y up.{shown}\n{marker}",
                views.join(", ")
            ),
            ToolView::Summary(format!("Rendered {path}: {}", views.join(", "))),
        ))
    }

    /// The script a call to `blender` runs: its `code`, written to a file of its own, or the project's file `script`.
    /// (A `script` of several lines is code: models give the script itself there, as `code`.)
    fn script_of(&self, args: &Value) -> Result<(String, PathBuf, Option<tempfile::TempPath>), String> {
        let code = match (text(args, "code"), text(args, "script")) {
            (code, _) if !code.trim().is_empty() => code,
            (_, script) if script.contains('\n') => script,
            (_, script) => {
                if script.trim().is_empty() {
                    return Err("Give `code`, the Python to run, or `script`, a .py file of the project.".into());
                }
                // (A script in the scratch folder kleene gives its commands, `$TMPDIR`, which this server shares.)
                let scratch = Path::new(script.trim());
                if scratch.is_absolute() && scratch.is_file() && scratch.starts_with(std::env::temp_dir()) {
                    return Ok((script.trim().to_string(), scratch.to_path_buf(), None));
                }
                let (path, full) = self.existing(script)?;
                return Ok((path, full, None));
            }
        };
        let mut file =
            tempfile::Builder::new().prefix("kleene-blender-").suffix(".py").tempfile().map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut file, code.as_bytes()).map_err(|e| e.to_string())?;
        let file = file.into_temp_path();
        Ok(("the code".into(), file.to_path_buf(), Some(file)))
    }

    fn blender(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        // (`_kept`: the file of the code, removed once Blender has run it.)
        let (script, script_full, _kept) = self.script_of(args)?;
        let file = match args["file"].as_str().filter(|f| !f.is_empty()) {
            Some(file) => {
                let (path, full) = self.existing(file)?;
                // (The script may save over the file it was given.)
                self.back_up(&path);
                Some(full)
            }
            None => None,
        };
        let more: Vec<String> =
            args["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        let said = blender::script(&self.root, &script_full, file.as_deref(), &more, self.timeout, &context.interrupt)?;
        Ok(Outcome::done(
            format!("Blender ran {script} to its end. Its last lines:\n{said}"),
            ToolView::Lines(said.lines().map(String::from).collect()),
        ))
    }

    fn image_generate(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let prompt = text(args, "prompt").trim();
        if prompt.is_empty() {
            return Err("Say what the picture is.".into());
        }
        let (output, full) = self.writable(text(args, "output"))?;
        let mut inputs = Vec::new();
        for input in args["inputs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            inputs.push(self.existing(input)?.1);
        }
        let replaced = self.replacing(&output);
        generate::picture(prompt, &inputs, &full, GENERATING, &context.interrupt)?;
        let image = pixels::open(&full)?.to_rgba8();
        let info = pixels::info(&image::DynamicImage::ImageRgba8(image.clone()));
        let marker = self.show(&pixels::within(&image, images::LONG_SIDE))?;
        Ok(Outcome::done(
            format!(
                "Wrote {output}. {replaced}{}\nA generated picture is whatever the generator made of the words: look at it, and measure what the task asks before relying on it.\n{marker}",
                info.told()
            ),
            ToolView::Summary(format!("Generated {output} ({}x{})", info.width, info.height)),
        ))
    }

    fn asset_check(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let given = rules::load(&self.root, None)?;
        let under = args["folder"].as_str().filter(|f| !f.is_empty());
        if let Some(folder) = under {
            contained(&self.root, folder)?;
        }
        let report = rules::check(&self.root, &given, under, self.timeout, &context.interrupt)?;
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

    fn model_generate(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let prompt = text(args, "prompt").trim();
        let mut inputs = Vec::new();
        for input in args["inputs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            inputs.push(self.existing(input)?.1);
        }
        if prompt.is_empty() && inputs.is_empty() {
            return Err("Say what the model is of, or give pictures of it.".into());
        }
        let (output, full) = self.writable(text(args, "output"))?;
        if !output.to_ascii_lowercase().ends_with(".glb") {
            return Err(
                "A generated model is written as a .glb: name one (model_convert writes it in another format after)."
                    .into(),
            );
        }
        let replaced = self.replacing(&output);
        generate::model(prompt, &inputs, &full, GENERATING, &context.interrupt)?;
        // (Whatever the command wrote, measured and looked at as any other model: a file Blender cannot read is no model.)
        let facts = blender::facts(&full, self.timeout, &context.interrupt)
            .map_err(|e| format!("The generator wrote {output}, which Blender could not read as a model: {e}"))?;
        let seen =
            blender::views(&full, &["front", "right", "top", "corner"], None, 512, self.timeout, &context.interrupt)?;
        let marker = self.show(&pixels::grid(&seen, 2, 1568))?;
        Ok(Outcome::done(
            format!(
                "Wrote {output}. {replaced}A generated model is whatever the generator made of the words: its size is seldom the real one, its triangles are many and uneven, its unwrap is in small pieces. Measure it against what was asked, and scale, lighten (guide `optimize`) and bake it before it is used.\n{}\nFrom the front, the right, the top and a corner:\n{marker}",
                facts.told()
            ),
            ToolView::Summary(format!("Generated {output}: {} triangles", facts.triangles)),
        ))
    }

    /// One channel of a packed picture, read as [`texture::asked`] says.
    fn channel(&self, args: &Value, key: &str, default: f32) -> Result<texture::Source, String> {
        let Some(spec) = args[key].as_str().filter(|s| !s.trim().is_empty()) else {
            return Ok(texture::Source::Value(args[key].as_f64().map_or(default, |v| v as f32).clamp(0.0, 1.0)));
        };
        Ok(match texture::asked(spec)? {
            texture::Asked::Picture { file, channel, inverted } => {
                let image = pixels::open(&self.existing(file)?.1)?.to_rgba8();
                texture::Source::Picture { image, channel, inverted }
            }
            texture::Asked::Value(value) => texture::Source::Value(value),
        })
    }

    fn image_edit(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let op = text(args, "op");
        let (output, full) = self.writable(text(args, "output"))?;
        if !images::named(&output) {
            return Err("Name a picture to write (.png, .jpg, .tga).".into());
        }
        let size = match (args["width"].as_u64(), args["height"].as_u64(), args["size"].as_u64()) {
            (Some(w), Some(h), _) => Some((w.clamp(1, 16384) as u32, h.clamp(1, 16384) as u32)),
            (_, _, Some(s)) => Some((s.clamp(1, 16384) as u32, s.clamp(1, 16384) as u32)),
            _ => None,
        };
        let input = || -> Result<(String, RgbaImage), String> {
            let (path, from) = self.existing(text(args, "input"))?;
            Ok((path, pixels::open(&from)?.to_rgba8()))
        };
        let (made, did) = match op {
            "pack" => {
                let sources = [
                    self.channel(args, "r", 0.0)?,
                    self.channel(args, "g", 0.0)?,
                    self.channel(args, "b", 0.0)?,
                    self.channel(args, "a", 1.0)?,
                ];
                let largest = sources
                    .iter()
                    .filter_map(|s| match s {
                        texture::Source::Picture { image, .. } => Some(image.dimensions()),
                        texture::Source::Value(_) => None,
                    })
                    .max_by_key(|(w, h)| u64::from(*w) * u64::from(*h));
                let size = size.or(largest).ok_or("Give at least one picture among r, g, b, a, or a `size`.")?;
                let said = |key: &str| args[key].as_str().map_or_else(|| args[key].to_string(), String::from);
                let did = format!(
                    "red from {}, green from {}, blue from {}, alpha from {} (a picture with no channel named gives its brightness; null is 0, and 1 for alpha)",
                    said("r"),
                    said("g"),
                    said("b"),
                    said("a")
                );
                (texture::pack(sources, size), did)
            }
            "normal_from_height" => {
                let (path, image) = input()?;
                let strength = args["strength"].as_f64().unwrap_or(2.0).clamp(0.05, 50.0) as f32;
                let normal = texture::normals(&image, strength);
                (
                    normal,
                    format!(
                        "a normal map of the heights in {path} (white high), strength {strength}, green up as Blender, glTF and Unity read it (for Unreal flip it: op flip_green), made as of a picture that repeats"
                    ),
                )
            }
            "flip_green" => {
                let (path, image) = input()?;
                (
                    texture::flip_green(&image),
                    format!("{path} with its green turned over (OpenGL's normal map to DirectX's, or back)"),
                )
            }
            "seamless" => {
                let (path, image) = input()?;
                let band = args["band"].as_f64().unwrap_or(0.2).clamp(0.02, 0.5) as f32;
                (
                    texture::tiled(&image, band),
                    format!(
                        "{path} made to repeat: a band of {:.0}% at its edges faded into the opposite edge (a strong single feature in the band shows twice, as a ghost: look)",
                        band * 100.0
                    ),
                )
            }
            "resize" => {
                let (path, image) = input()?;
                let sized = texture::sized(&image, size);
                let how = if size.is_some() { "at the size asked" } else { "at the powers of two nearest its sides" };
                (sized, format!("{path} ({}x{}) {how}", image.width(), image.height()))
            }
            "ball" => {
                let mut spec =
                    json!({"output": full, "repeat": args["repeat"].as_f64().unwrap_or(2.0).clamp(0.25, 16.0)});
                let mut worn = Vec::new();
                for map in ["base_color", "normal", "roughness", "metallic", "orm", "emission"] {
                    if let Some(file) = args[map].as_str().filter(|f| !f.is_empty()) {
                        let (path, from) = self.existing(file)?;
                        spec[map] = json!(from);
                        worn.push(format!("{map} {path}"));
                    }
                }
                if worn.is_empty() {
                    return Err(
                        "Give the maps to look at: base_color, normal, roughness, metallic, orm, emission.".into()
                    );
                }
                self.back_up(&output);
                if let Some(folder) = full.parent() {
                    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
                }
                blender::ball(&spec, self.timeout, &context.interrupt)?;
                let image = pixels::open(&full)?.to_rgba8();
                let marker = self.show(&pixels::within(&image, images::LONG_SIDE))?;
                return Ok(Outcome::done(
                    format!(
                        "Wrote {output}: a ball one metre across wearing {}, under studio light.\n{marker}",
                        worn.join(", ")
                    ),
                    ToolView::Summary(format!("Rendered {output}: the material on a ball")),
                ));
            }
            other => {
                return Err(format!("No op `{other}`: pack, normal_from_height, flip_green, seamless, resize, ball."));
            }
        };
        let replaced = self.replacing(&output);
        // (With no transparency in it, written without the channel: a texture that has one is imported as cut out.)
        let opaque = made.pixels().all(|p| p[3] == 255);
        let made = if opaque {
            image::DynamicImage::ImageRgba8(made).to_rgb8().into()
        } else {
            image::DynamicImage::ImageRgba8(made)
        };
        if let Some(folder) = full.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        made.save(&full).map_err(|e| format!("{output} was not written: {e}"))?;
        let info = pixels::info(&made);
        let made = made.to_rgba8();
        let marker = self.show(&pixels::within(&made, images::LONG_SIDE))?;
        Ok(Outcome::done(
            format!("Wrote {output}: {did}. {replaced}{}\n{marker}", info.told()),
            ToolView::Summary(format!("Wrote {output} ({op}, {}x{})", info.width, info.height)),
        ))
    }

    fn model_convert(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (path, full) = self.existing(text(args, "path"))?;
        let (output, out_full) = self.writable(text(args, "output"))?;
        if !blender::is_model(&output) {
            return Err("Name the model to write: .glb, .gltf, .fbx, .obj, .stl or .blend.".into());
        }
        if out_full == full {
            return Err("Write the converted model beside its source, not over it.".into());
        }
        let lods: Vec<f64> = args["lods"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
        if lods.iter().any(|r| !(0.01..1.0).contains(r)) || lods.len() > 5 {
            return Err(
                "`lods`: up to five parts of the triangles to keep, each above 0 and below 1 (0.5, 0.25).".into()
            );
        }
        let before = blender::facts(&full, self.timeout, &context.interrupt)?;
        self.back_up(&output);
        if let Some(folder) = out_full.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        let mut spec = json!({"output": out_full, "lods": lods, "collision": args["collision"] == true,
            "lightmap_uv": args["lightmap_uv"] == true, "apply_transforms": args["apply_transforms"] == true,
            "triangulate": args["triangulate"] == true});
        let made = blender::convert(&full, &mut spec, self.timeout, &context.interrupt)?;
        let after = blender::facts(&out_full, self.timeout, &context.interrupt)?;
        let mut told = format!("Wrote {output} from {path}.");
        // (What a format drops is said by the two measures, not assumed: read back from the file written.)
        let grown = |a: f64, b: f64| if b.abs() < 1e-9 { 0.0 } else { (a - b).abs() / b.abs() };
        let off = (0..3).map(|i| grown(after.size[i], before.size[i])).fold(0.0, f64::max);
        if off > 0.01 {
            told.push_str(&format!(
                " ITS SIZE CHANGED: {:.1} x {:.1} x {:.1} mm, the source is {:.1} x {:.1} x {:.1} mm (a unit or an axis lost on the way).",
                after.size[0] * 1000.0, after.size[1] * 1000.0, after.size[2] * 1000.0,
                before.size[0] * 1000.0, before.size[1] * 1000.0, before.size[2] * 1000.0
            ));
        } else {
            told.push_str(" Its size is the source's.");
        }
        let extra: u64 = made.lods.iter().skip_while(|l| l.name.ends_with("_LOD0")).map(|l| l.triangles).sum::<u64>()
            + made.collision.iter().map(|c| c.triangles).sum::<u64>();
        if lods.is_empty() && args["collision"] != true && after.triangles != before.triangles {
            told.push_str(&format!(" Triangles: {} where the source has {}.", after.triangles, before.triangles));
        }
        let (had, has) = (before.materials().len(), after.materials().len());
        if had != has {
            told.push_str(&format!(" Materials: {has} where the source has {had}."));
        }
        let (had, has) = (before.textures().len(), after.textures().len());
        if had != has {
            told.push_str(&format!(" Textures: {has} where the source has {had} (this format does not carry them, or their files are elsewhere)."));
        }
        let (had, has) = (before.holds.skeletons.len(), after.holds.skeletons.len());
        if had != has {
            told.push_str(&format!(" Skeletons: {has} where the source has {had}."));
        }
        let (had, has) = (before.holds.animations.len(), after.holds.animations.len());
        if had != has {
            told.push_str(&format!(" Animations: {has} where the source has {had}."));
        }
        let listed = |parts: &[blender::Part]| {
            parts.iter().map(|p| format!("{} {} triangles", p.name, p.triangles)).collect::<Vec<_>>().join(", ")
        };
        if !made.lods.is_empty() {
            told.push_str(&format!("\nLevels of detail, each an object of the file: {}.", listed(&made.lods)));
        }
        if !made.collision.is_empty() {
            told.push_str(&format!(
                "\nCollision hulls (convex, named as Unreal reads them): {}.",
                listed(&made.collision)
            ));
        }
        if !made.lightmap_uv.is_empty() {
            told.push_str(&format!(
                "\nA second UV set `Lightmap` with nothing overlapping was made for: {}.",
                made.lightmap_uv.join(", ")
            ));
        }
        if made.applied > 0 {
            told.push_str(&format!("\nRotation and scale applied on {} object(s).", made.applied));
        }
        let copies =
            if extra > 0 { format!(" ({extra} of its triangles are the copies above)") } else { String::new() };
        told.push_str(&format!("\nThe file written, measured{copies}:\n{}", after.told()));
        Ok(Outcome::done(
            told,
            ToolView::Summary(format!("Converted {path} to {output}: {} triangles", after.triangles)),
        ))
    }

    fn image_cutout(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (input, from) = self.existing(text(args, "input"))?;
        let (output, full) = self.writable(text(args, "output"))?;
        if !output.to_ascii_lowercase().ends_with(".png") {
            return Err("A cut-out keeps transparency: name a .png to write.".into());
        }
        let replaced = self.replacing(&output);
        generate::cutout(&from, &full, &context.interrupt)?;
        let image = pixels::open(&full)?.to_rgba8();
        let info = pixels::info(&image::DynamicImage::ImageRgba8(image.clone()));
        // (On a checkerboard, so that what is gone is seen as gone.)
        let mut board = RgbaImage::from_fn(image.width(), image.height(), |x, y| {
            if (x / 16 + y / 16) % 2 == 0 {
                image::Rgba([200, 200, 200, 255])
            } else {
                image::Rgba([120, 120, 120, 255])
            }
        });
        image::imageops::overlay(&mut board, &image, 0, 0);
        let marker = self.show(&pixels::within(&board, images::LONG_SIDE))?;
        Ok(Outcome::done(
            format!(
                "Wrote {output}: the subject of {input} on a transparent background (shown on a checkerboard). {replaced}{}\n{marker}",
                info.told()
            ),
            ToolView::Summary(format!("Cut out {output}")),
        ))
    }
}

/// The guide to one kind of work.
/// Said after any other guide in a Unity project.
const ALSO_UNITY: &str = "\n\nThis is a Unity project: before you change a file under `Assets/`, read the guide `unity` too. \
                          It gives what a `.meta` and a `.mat` hold (a normal map's import type among it).";

/// Said after any other guide in a Godot project.
const ALSO_GODOT: &str = "\n\nThis is a Godot project: before you change a scene, a resource or a script of it, read the \
                          guide `godot` too. It gives how its files name each other and how an asset is imported.";

fn guide(work: &str) -> Result<Outcome, String> {
    let (_, text) = GUIDES.iter().find(|(name, _)| *name == work.trim()).ok_or_else(|| {
        format!("No guide for {work}: {}.", GUIDES.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", "))
    })?;
    Ok(Outcome::done(
        format!("{text}\n(The tools named here are this server's: `art__<name>`.)"),
        ToolView::Summary(format!("The {} guide", work.trim())),
    ))
}

fn text<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

impl Art {
    pub fn specs(&self) -> Vec<ToolSpec> {
        use Effect::{Change, Execute, Observe};
        let s = json!({"type": "string"});
        let list = json!({"type": "array", "items": {"type": "string"}});
        let object = |properties: Value, required: &[&str]| json!({"type": "object", "properties": properties, "required": required});
        let spec = |name: &str, label: &str, effect, subject: &str, description: &str, parameters: Value| ToolSpec {
            name: name.into(),
            label: label.into(),
            description: description.into(),
            parameters,
            effect,
            subject: Some(subject.into()),
        };
        vec![
            spec(
                "model_facts",
                "Measure",
                Observe,
                "path",
                "Measure a 3D model file (.blend, .glb, .gltf, .fbx, .obj, .stl, .ply, .usd) with Blender: its size in millimetres along X, Y and Z, triangles, and each object's faults (holes, faces pointing inward, missing UVs, scale not applied); of a .glb or .gltf also its tangents, second UVs, compression and the format of its pictures. `source`: the model it was made from, to say also how much of that one's outline it keeps, from the front, the right, the top and a corner, and how far its surface lies from that one's in millimetres. Also said: texels a metre of each object gets, its UV islands, a skeleton and the vertices it does not move, textures whose file is missing, draws, and what a scene holds beside meshes (cameras, lights, animations, instances).",
                object(json!({"path": s, "source": s}), &["path"]),
            ),
            spec(
                "model_views",
                "Render",
                Observe,
                "path",
                "Look at a 3D model file: Blender renders it from the sides named and shows you the pictures. Views: front, back, right, left, top, bottom (without perspective, to compare proportions with a reference) and corner. Default: front, right, top, corner. `show`: wire (its edges drawn on it: the topology), clay (one colour, no textures: the shape), checker (a grid through its unwrap: stretching, and unlike texel sizes), faces (blue a face's front, red its back: faces that point in), or uv (the unwrap itself as a picture). `reference`: a picture of the thing from the first view named (front when none), on a transparent or plain ground: the model's outline is laid over its subject, and you are told how much the two shapes share and shown where they differ.",
                object(
                    json!({"path": s, "views": list, "show": {"type": "string", "enum": ["wire", "clay", "checker", "faces", "uv"]}, "reference": s}),
                    &["path"],
                ),
            ),
            spec(
                "blender",
                "Blender",
                Execute,
                "script",
                "Run Python in Blender without its window (bpy), from the project's root: `code`, the script itself, or `script`, a .py file of the project or of your scratch folder. `file`: a .blend to open first (it is kept as it was, and asset_restore puts it back). `args`: what the script reads after `--` in sys.argv. A script error fails the call with its last lines. Sizes in Blender are metres; save or export what the script makes.",
                object(json!({"code": s, "script": s, "file": s, "args": list}), &[]),
            ),
            spec(
                "image_generate",
                "Generate",
                Execute,
                "output",
                "Make a picture from words with an image generator, or change pictures of the project by words (`inputs`: remove an object, clean a surface, extend, restyle). Takes about a minute. Say what a texture is of, that it is seen flat from the front in even light, and that it must repeat without seams. `output` is a new file: a picture that is already there is used as it is, unless it is the one to change. The result is shown to you.",
                object(json!({"prompt": s, "output": s, "inputs": list}), &["prompt", "output"]),
            ),
            spec(
                "image_cutout",
                "Cut out",
                Change,
                "output",
                "Write a picture's subject on a transparent background (a .png), found by the system itself; nothing is generated.",
                object(json!({"input": s, "output": s}), &["input", "output"]),
            ),
            spec(
                "asset_check",
                "Check assets",
                Observe,
                "folder",
                "Check every asset the project's rules name (.kleene/art.json) against them, and list the files that break one: a triangle budget, materials, bones, texels a metre, a texture's size and powers of two, a name's shape, closed surfaces, UVs, applied transforms, size. `folder`: only the files under it. With no rules file it says what one holds: write it when the person gives the project's budgets. The same check runs in a build as `kleene art check`.",
                object(json!({"folder": s}), &[]),
            ),
            spec(
                "model_generate",
                "Generate model",
                Execute,
                "output",
                "Make a 3D model from words, or from pictures of the thing (`inputs`), with the person's own generator command (settings `tools.modelgen`); it fails and says so when none is set. `output`: the .glb to write. It is measured and shown to you as it comes: a generated mesh is a start to scale, lighten and bake, not a finished asset. Takes minutes.",
                object(json!({"prompt": s, "output": s, "inputs": list}), &["output"]),
            ),
            spec(
                "image_edit",
                "Edit picture",
                Change,
                "output",
                "Exact work on a texture's pixels, which a generator would only guess at; nothing is generated. `op`: pack (one picture from channels: `r`, `g`, `b`, `a`, each a picture's brightness `rough.png`, one of its channels `orm.png:g`, either turned over `rough.png:invert`, or a number 0 to 1; e.g. glTF's ORM is r occlusion, g roughness, b metallic; Unity's metallic-smoothness is r metallic, a `rough.png:invert`); normal_from_height (`input` a height picture, white high; `strength`, 2 by default); flip_green (`input` a normal map: OpenGL's to DirectX's or back); seamless (`input` made to repeat without a seam; `band`, the part of each side faded, 0.2 by default); resize (`input` at `size` or `width` and `height`, or with neither at the powers of two nearest its sides); ball (a render of a ball wearing the maps `base_color`, `normal`, `roughness`, `metallic`, `orm`, `emission`, to look at a material before it is put on a model; `repeat`: how many times they go round it). `output`: the picture to write.",
                object(
                    json!({"op": {"type": "string", "enum": ["pack", "normal_from_height", "flip_green", "seamless", "resize", "ball"]}, "input": s, "output": s, "r": s, "g": s, "b": s, "a": s, "strength": {"type": "number"}, "band": {"type": "number"}, "size": {"type": "integer"}, "width": {"type": "integer"}, "height": {"type": "integer"}, "base_color": s, "normal": s, "roughness": s, "metallic": s, "orm": s, "emission": s, "repeat": {"type": "number"}}),
                    &["op", "output"],
                ),
            ),
            spec(
                "model_convert",
                "Convert",
                Execute,
                "path",
                "Write a model in another format with Blender (`output`: .glb, .gltf, .fbx, .obj, .stl, .blend), and say what the file written has lost against its source: it is read back and measured (size, triangles, materials, textures, skeletons, animations). On the way, when asked: `lods` (parts of the triangles to keep, e.g. [0.5, 0.25]: each object becomes <name>_LOD0 with lighter copies _LOD1, _LOD2 beside it), `collision` (a convex hull of each object, UCX_<name>_00), `lightmap_uv` (a second UV set with nothing overlapping, for baked light), `apply_transforms` (rotation and scale), `triangulate`. The source is left as it is.",
                object(
                    json!({"path": s, "output": s, "lods": {"type": "array", "items": {"type": "number"}}, "collision": {"type": "boolean"}, "lightmap_uv": {"type": "boolean"}, "apply_transforms": {"type": "boolean"}, "triangulate": {"type": "boolean"}}),
                    &["path", "output"],
                ),
            ),
            spec(
                "model_bake",
                "Bake",
                Execute,
                "low",
                "Bake maps for a model with Blender (Cycles): from a detailed model onto a light one (`high`), or from the model's own materials into pictures (no `high`). `low` must have UVs. `maps`: normal, base_color, ao, roughness, metallic, emission. Writes `<output>_<map>.png` (`output` is a path without an extension; by default beside the model, under its name). `size` in px (2048). `cage_mm`: how far outside the light model's surface the rays start (2% of its size when left out; raise it when details are cut off, lower it when parts bleed into each other). `apply`: also write the light model with the maps connected, to another file (.blend, .glb, .fbx). The two models must lie in the same place. What is left out is as the last bake of this model said it: to bake again after the unwrap was corrected, name `low` alone.",
                object(
                    json!({"low": s, "high": s, "maps": list, "size": {"type": "integer"}, "output": s, "cage_mm": {"type": "number"}, "margin": {"type": "integer"}, "samples": {"type": "integer"}, "apply": s}),
                    &["low"],
                ),
            ),
            spec(
                "model_render",
                "Render",
                Execute,
                "path",
                "Render a model or a .blend scene with Blender to a picture (`output` .png or .jpg), or one turn of the camera around it to a video (`output` .mp4, `turn_seconds`, 6 by default). `view`: front, back, right, left, top, bottom or corner; left out, the scene's own camera when it has one, else a corner. `light`: scene (the file's own lights and world; the default), studio, sun, warm, night. `engine`: eevee (default), cycles, workbench. `quality`: draft (default: few samples, quick, to look at while working) or final (more samples: for what the person will be given). `width`, `height` in px, always as asked (left out: 960x540 for a draft, 1920x1080 final). `wireframe`: the mesh's edges drawn over it. `transparent`: a .png with no background, the model alone. For a camera path, lights or a scene set up your own way, write a script and run it with `blender`.",
                object(
                    json!({"path": s, "output": s, "view": s, "light": s, "engine": s, "quality": s, "width": {"type": "integer"}, "height": {"type": "integer"}, "wireframe": {"type": "boolean"}, "transparent": {"type": "boolean"}, "turn_seconds": {"type": "number"}}),
                    &["path", "output"],
                ),
            ),
            spec(
                "unity_check",
                "Unity check",
                Observe,
                "project",
                "Read a Unity project as files, without running Unity: assets with no .meta, .meta files of assets that are gone, a GUID two assets have, and scenes, prefabs and materials that name an asset nothing has (with what it was for and what is seen of it: a missing material or shader shows pink, a missing texture untextured, a missing mesh not at all) or by an object it cannot have. `project`: its folder (the one holding Assets), `.` by default.",
                object(json!({"project": s}), &[]),
            ),
            spec(
                "unity_run",
                "Unity",
                Execute,
                "project",
                "Run Unity on the project without its window: it imports and compiles, calls `method` when one is given (a static C# method `Class.Method` of an editor script, e.g. a build or an import you wrote), and quits. Its error lines fail the call. `args`: more arguments for Unity's command line. Needs Unity installed; minutes on a large project.",
                object(json!({"project": s, "method": s, "args": list}), &[]),
            ),
            spec(
                "blender_look",
                "Look in Blender",
                Observe,
                "file",
                "Look into the Blender the person has open (it needs kleene's bridge add-on there: `kleene art install`): the file, the mode, the active object and what is selected, every object with its size and place, and the viewport as they see it now, as a picture. Use it when they speak of what is on their screen (\"this\", \"the selected one\", \"what I have open\"). `file`: which Blender, by the end of its file's path, when several are open.",
                object(json!({"file": s}), &[]),
            ),
            spec(
                "blender_live",
                "Blender (open)",
                Execute,
                "code",
                "Run Python (bpy) in the Blender the person has open, in the file they are working on, and see the viewport after: `code` runs on Blender's main thread with a 3D viewport as its context, so operators work as from its own console; `bpy.context` is theirs (selection, mode, active object). What it changes is one undo step of theirs. Nothing is saved unless the code saves. Keep it short: Blender's window waits while it runs. For work that needs no open window (a batch, a bake, an export of a file) use `blender` instead.",
                object(json!({"code": s, "file": s}), &["code"]),
            ),
            spec(
                "godot_check",
                "Godot check",
                Observe,
                "project",
                "Read a Godot project as files, without running Godot: scenes, resources and scripts that name a path (res://…) nothing is at, with the file that names it; .import files of assets that are gone; assets not imported yet; and whether the scene the game starts in is there. `project`: its folder (with project.godot), the project's root when left out.",
                object(json!({"project": s}), &[]),
            ),
            spec(
                "godot_run",
                "Godot",
                Execute,
                "project",
                "Run Godot on the project without its window. With no `script` it imports every asset and quits; with one (a script of the project that extends SceneTree, does its work in _init() and calls quit()) it runs that. Its error lines are the failure. Godot must be installed (`tools.godot` names it).",
                object(json!({"project": s, "script": s, "args": list}), &[]),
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
                "How a kind of an artist's work is done and what it is judged on: read it before that work. `work`: model3d (a model built), optimize (a model made lighter), bake (maps baked), render (stills or a video), texture, picture (a picture worked on), unity (a Unity project: materials, a texture's import, prefabs, scenes), godot (a Godot project: scenes, resources, imports).",
                object(
                    json!({"work": {"type": "string", "enum": ["model3d", "optimize", "bake", "render", "texture", "picture", "unity", "godot"]}}),
                    &["work"],
                ),
            ),
        ]
    }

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
            "unity_check" => self.unity_check(args),
            "unity_run" => self.unity_run(args, context),
            "blender_look" => self.blender_look(args),
            "blender_live" => self.blender_live(args),
            "godot_check" => self.godot_check(args),
            "godot_run" => self.godot_run(args, context),
            "asset_restore" => self.asset_restore(args),
            "guide" => guide(text(args, "work")).map(|mut told| {
                // (A normal map to connect to a material is a texture's work by its name: a model read that guide
                // alone, and looked on the web for the import type the other one gives.)
                let unity = self.root.join("Assets").is_dir() && self.root.join("ProjectSettings").is_dir();
                if unity && text(args, "work") != "unity" {
                    told.for_model.push_str(ALSO_UNITY);
                }
                if godot::is_project(&self.root) && text(args, "work") != "godot" {
                    told.for_model.push_str(ALSO_GODOT);
                }
                told
            }),
            _ => return None,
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
        ] {
            let failed = call(&mut art, "image_edit", &bad);
            assert!(!failed.ok && failed.for_model.contains(said), "{}", failed.for_model);
        }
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
