//! An artist's tools: pictures looked at, measured and changed; Blender run
//! and its models measured and shown; pictures generated; and the brief a
//! piece of work is accepted on. The work itself is in this crate.

use crate::tools::{CallContext, Effect, Outcome, ToolSpec, ToolView};
use crate::{blender, brief, generate, pixels, unity, video};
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

/// How each kind of an artist's work is done, and what it is judged on.
const GUIDES: &[(&str, &str)] = &[
    ("model3d", include_str!("../guides/model3d.md")),
    ("optimize", include_str!("../guides/optimize.md")),
    ("bake", include_str!("../guides/bake.md")),
    ("render", include_str!("../guides/render.md")),
    ("texture", include_str!("../guides/texture.md")),
    ("picture", include_str!("../guides/picture.md")),
    ("unity", include_str!("../guides/unity.md")),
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
            "Baked onto {low}{} ({} object(s)), {size} px, rays from {:.1} mm outside the surface:",
            high.as_ref().map_or(" from its own materials".to_string(), |(path, _)| format!(" from {path}")),
            report["onto"].as_array().map_or(0, Vec::len),
            report["cage"].as_f64().unwrap_or(0.0) * 1000.0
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
        let (mut width, mut height) = (side("width", 1920), side("height", 1080));
        if draft {
            // (A draft is to look at while working: a third of the pixels, a few samples.)
            let most = width.max(height);
            if most > 960 {
                (width, height) = (width * 960 / most, height * 960 / most);
            }
        }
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
            "engine": engine, "samples": samples, "light": light, "wireframe": args["wireframe"] == true, "frames": frames, "fps": fps});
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

    fn opened(&self, path: &str) -> Result<(String, RgbaImage), String> {
        let (path, full) = self.existing(path)?;
        let image = pixels::open(&full).map_err(|why| format!("{path}: {why}"))?;
        Ok((path, image.to_rgba8()))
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
        let facts = blender::facts(&full, self.timeout, &context.interrupt)?;
        Ok(Outcome::done(
            format!("{path}\n{}", facts.told()),
            ToolView::Summary(format!("Measured {path}: {} triangles", facts.triangles)),
        ))
    }

    fn model_views(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (path, full) = self.existing(text(args, "path"))?;
        let asked: Vec<&str> = args["views"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let views = if asked.is_empty() { vec!["front", "right", "top", "corner"] } else { asked };
        if views.len() > 6 {
            return Err("At most six views at once.".into());
        }
        let (each, columns) = if views.len() <= 2 { (768, 2) } else { (512, views.len().div_ceil(2)) };
        let seen = blender::views(&full, &views, each, self.timeout, &context.interrupt)?;
        let marker = self.show(&pixels::grid(&seen, columns, 1568))?;
        Ok(Outcome::done(
            format!(
                "{path} seen without perspective from: {} (left to right, row by row; `corner` is in perspective). Front looks along +Y, right along -X, top down along -Z with +Y up.\n{marker}",
                views.join(", ")
            ),
            ToolView::Summary(format!("Rendered {path}: {}", views.join(", "))),
        ))
    }

    fn blender(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (script, script_full) = self.existing(text(args, "script"))?;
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

    fn image_info(&self, args: &Value) -> Result<Outcome, String> {
        let (path, full) = self.existing(text(args, "path"))?;
        let info = pixels::info(&pixels::open(&full).map_err(|why| format!("{path}: {why}"))?);
        Ok(Outcome::done(
            format!("{path}: {}", info.told()),
            ToolView::Summary(format!("Measured {path}: {}x{}", info.width, info.height)),
        ))
    }

    fn image_tile(&self, args: &Value) -> Result<Outcome, String> {
        let (path, image) = self.opened(text(args, "path"))?;
        let times = args["times"].as_u64().unwrap_or(3).clamp(2, 4) as u32;
        let marker = self.show(&pixels::tiled(&image, times, 1536))?;
        let info = pixels::info(&image::DynamicImage::ImageRgba8(image));
        Ok(Outcome::done(
            format!(
                "{path} repeated {times} times across and down, as it would lie on a surface. {}\n{marker}",
                info.told()
            ),
            ToolView::Summary(format!("Tiled {path} {times}x{times}")),
        ))
    }

    fn image_compare(&self, args: &Value) -> Result<Outcome, String> {
        let (before_path, before) = self.opened(text(args, "before"))?;
        let (after_path, after) = self.opened(text(args, "after"))?;
        let mask = match args["mask"].as_str().filter(|m| !m.is_empty()) {
            Some(mask) => Some(self.opened(mask)?.1),
            None => None,
        };
        let measured = match pixels::change(&before, &after, mask.as_ref()) {
            Ok(c) => format!(
                "{:.2}% of the pixels differ (mean difference {:.4}){}.",
                c.part * 100.0,
                c.mean,
                if mask.is_some() { format!("; {} of them outside the mask", c.outside) } else { String::new() }
            ),
            Err(why) => format!("Not measured pixel by pixel: {why}."),
        };
        let marker = self.show(&pixels::sheet(&[before, after], 1568))?;
        Ok(Outcome::done(
            format!("{before_path} (left) beside {after_path} (right). {measured}\n{marker}"),
            ToolView::Summary(format!("Compared {before_path} and {after_path}")),
        ))
    }

    fn image_edit(&self, args: &Value) -> Result<Outcome, String> {
        let (input, mut image) = self.opened(text(args, "input"))?;
        let (output, full) = self.writable(text(args, "output"))?;
        let steps = args["steps"].as_array().filter(|s| !s.is_empty()).ok_or("Name at least one step.")?;
        self.back_up(&output);
        let mut done = Vec::new();
        for step in steps {
            let number = |key: &str| step[key].as_u64().and_then(|n| u32::try_from(n).ok());
            let part = |key: &str, otherwise: f32| step[key].as_f64().map_or(otherwise, |v| v as f32);
            let op = step["op"].as_str().unwrap_or_default();
            let (w, h) = image.dimensions();
            image = match op {
                "resize" => {
                    let (nw, nh) = match (number("width"), number("height")) {
                        (Some(nw), Some(nh)) => (nw, nh),
                        (Some(nw), None) => (nw, (u64::from(h) * u64::from(nw) / u64::from(w)).max(1) as u32),
                        (None, Some(nh)) => ((u64::from(w) * u64::from(nh) / u64::from(h)).max(1) as u32, nh),
                        (None, None) => return Err("resize: give `width`, `height` or both.".into()),
                    };
                    if nw == 0 || nh == 0 || nw > 16384 || nh > 16384 {
                        return Err("resize: sides are 1 to 16384 px.".into());
                    }
                    pixels::resized(&image, nw, nh)
                }
                "power_of_two" => pixels::resized(&image, nearest_power(w), nearest_power(h)),
                "crop" => {
                    let (x, y) = (number("x").unwrap_or(0), number("y").unwrap_or(0));
                    let (cw, ch) = (
                        number("width").unwrap_or(w.saturating_sub(x)),
                        number("height").unwrap_or(h.saturating_sub(y)),
                    );
                    if cw == 0 || ch == 0 || x.saturating_add(cw) > w || y.saturating_add(ch) > h {
                        return Err(format!("crop: the part must lie inside the {w}x{h} picture."));
                    }
                    image::imageops::crop_imm(&image, x, y, cw, ch).to_image()
                }
                "offset" => pixels::offset(&image, number("x").unwrap_or(w / 2), number("y").unwrap_or(h / 2)),
                "seamless" => pixels::seamless(&image, part("band", 0.25)),
                "normal_map" => pixels::normal_map(&image, part("strength", 2.0)),
                "grayscale" => image::DynamicImage::ImageRgba8(image).grayscale().to_rgba8(),
                "channels" => {
                    let mut from: [Option<RgbaImage>; 4] = [None, None, None, None];
                    for (slot, key) in from.iter_mut().zip(["red", "green", "blue", "alpha"]) {
                        if let Some(named) = step[key].as_str().filter(|n| !n.is_empty()) {
                            *slot = Some(self.opened(named)?.1);
                        }
                    }
                    if from.iter().all(Option::is_none) {
                        return Err("channels: name a picture for `red`, `green`, `blue` or `alpha`.".into());
                    }
                    pixels::channels(&image, [from[0].as_ref(), from[1].as_ref(), from[2].as_ref(), from[3].as_ref()])
                }
                "invert" => {
                    let named: Vec<&str> =
                        step["of"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    let which = ["red", "green", "blue", "alpha"].map(|c| named.contains(&c));
                    if !which.contains(&true) {
                        return Err("invert: name the channels in `of`: red, green, blue, alpha.".into());
                    }
                    pixels::inverted(&image, which)
                }
                "opaque" => {
                    let mut flat = RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255]));
                    image::imageops::overlay(&mut flat, &image, 0, 0);
                    flat
                }
                other => {
                    return Err(format!(
                        "No step `{other}`: resize, power_of_two, crop, offset, seamless, normal_map, grayscale, opaque, channels, invert."
                    ));
                }
            };
            done.push(op);
        }
        pixels::save(&image, &full)?;
        let info = pixels::info(&image::DynamicImage::ImageRgba8(image));
        Ok(Outcome::done(
            format!("Wrote {output} from {input} ({}). {}", done.join(", "), info.told()),
            ToolView::Summary(format!("Wrote {output} ({}x{})", info.width, info.height)),
        ))
    }

    fn image_atlas(&self, args: &Value) -> Result<Outcome, String> {
        let (output, full) = self.writable(text(args, "output"))?;
        let mut pictures = Vec::new();
        for input in args["inputs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let (path, image) = self.opened(input)?;
            pictures.push((path, image));
        }
        let padding = args["padding"].as_u64().unwrap_or(4).min(64) as u32;
        let most = args["max_size"].as_u64().unwrap_or(4096).clamp(64, 16384) as u32;
        let (atlas, placed) = pixels::atlas(&pictures, padding, most)?;
        pixels::save(&atlas, &full)?;
        let map = full.with_extension("json");
        let listed =
            json!({"atlas": output, "size": [atlas.width(), atlas.height()], "padding": padding, "pictures": placed});
        std::fs::write(&map, serde_json::to_string_pretty(&listed).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let marker = self.show(&pixels::within(&atlas, images::LONG_SIDE))?;
        let lines: Vec<String> = placed
            .iter()
            .map(|p| {
                format!(
                    "- {}: x {} y {} {}x{} px; UV {:.4} {:.4} to {:.4} {:.4}",
                    p.name, p.x, p.y, p.width, p.height, p.uv[0], p.uv[1], p.uv[2], p.uv[3]
                )
            })
            .collect();
        Ok(Outcome::done(
            format!(
                "Wrote {output} ({}x{}, {} pictures, {padding} px of each one's own edge around it) and {} with where each lies (UVs with 0 at the bottom).\n{}\n{marker}",
                atlas.width(),
                atlas.height(),
                placed.len(),
                map.file_name().unwrap_or_default().to_string_lossy(),
                lines.join("\n")
            ),
            ToolView::Summary(format!(
                "Packed {} pictures into {output} ({}x{})",
                placed.len(),
                atlas.width(),
                atlas.height()
            )),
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
        generate::picture(prompt, &inputs, &full, GENERATING, &context.interrupt)?;
        let image = pixels::open(&full)?.to_rgba8();
        let info = pixels::info(&image::DynamicImage::ImageRgba8(image.clone()));
        let marker = self.show(&pixels::within(&image, images::LONG_SIDE))?;
        Ok(Outcome::done(
            format!(
                "Wrote {output}. {}\nA generated picture is whatever the generator made of the words: look at it, and measure what the task asks before relying on it.\n{marker}",
                info.told()
            ),
            ToolView::Summary(format!("Generated {output} ({}x{})", info.width, info.height)),
        ))
    }

    fn image_cutout(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (input, from) = self.existing(text(args, "input"))?;
        let (output, full) = self.writable(text(args, "output"))?;
        if !output.to_ascii_lowercase().ends_with(".png") {
            return Err("A cut-out keeps transparency: name a .png to write.".into());
        }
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
                "Wrote {output}: the subject of {input} on a transparent background (shown on a checkerboard). {}\n{marker}",
                info.told()
            ),
            ToolView::Summary(format!("Cut out {output}")),
        ))
    }

    fn asset_brief(&self, args: &Value) -> Result<Outcome, String> {
        let wants: brief::Brief =
            serde_json::from_value(args.clone()).map_err(|e| format!("The brief does not read: {e}."))?;
        let faults = wants.faults(&self.root);
        if !faults.is_empty() {
            return Err(format!("The brief cannot be measured as written:\n- {}", faults.join("\n- ")));
        }
        wants.keep(&self.root)?;
        let lines: Vec<String> =
            serde_json::to_string_pretty(&wants).unwrap_or_default().lines().map(String::from).collect();
        Ok(Outcome::done(
            "The brief is kept. The work is accepted when every output measures as it says; asset_check measures it.",
            ToolView::Lines(lines),
        ))
    }
}

impl Art {
    /// Measures the work against its brief, with the pictures of the result and the brief's references to look at.
    fn asset_check(&self, context: &CallContext) -> Result<Outcome, String> {
        let wants = brief::Brief::load(&self.root)
            .ok_or("There is no brief to accept the work on: record it with asset_brief first.")?;
        let report = brief::check(&self.root, &wants, self.timeout, &context.interrupt);
        let mut told = if report.passes {
            format!("Measured against the brief: every requirement holds.\n{}", report.told())
        } else {
            format!(
                "Measured against the brief: not accepted yet. Correct what FAIL names (the brief stands as it is), \
                 then check again.\n{}",
                report.told()
            )
        };
        if report.passes {
            for reference in &wants.references {
                if let Ok(picture) = images::keep(&self.root, &self.root.join(reference)) {
                    told.push_str(&format!(
                        "\nThe reference {reference}, to say whether the work also looks right:\n{}",
                        picture.marker()
                    ));
                }
            }
        }
        Ok(Outcome { ok: report.passes, for_model: told, view: ToolView::Lines(report.lines) })
    }
}

/// The guide to one kind of work.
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

fn nearest_power(side: u32) -> u32 {
    let up = side.max(1).next_power_of_two();
    let down = (up / 2).max(1);
    if side - down < up - side { down } else { up }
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
            spec("model_facts", "Measure", Observe, "path",
                "Measure a 3D model file (.blend, .glb, .gltf, .fbx, .obj, .stl, .ply, .usd) with Blender: its size in millimetres along X, Y and Z, triangles, and each object's faults (holes, faces pointing inward, missing UVs, scale not applied).",
                object(json!({"path": s}), &["path"])),
            spec("model_views", "Render", Observe, "path",
                "Look at a 3D model file: Blender renders it from the sides named and shows you the pictures. Views: front, back, right, left, top, bottom (without perspective, to compare proportions with a reference) and corner. Default: front, right, top, corner.",
                object(json!({"path": s, "views": list}), &["path"])),
            spec("blender", "Blender", Execute, "script",
                "Run a Python script of the project in Blender without its window (bpy), from the project's root. `file`: a .blend to open first (it is kept as it was, and asset_restore puts it back). `args`: what the script reads after `--` in sys.argv. A script error fails the call with its last lines. Sizes in Blender are metres; save or export what the script makes.",
                object(json!({"script": s, "file": s, "args": list}), &["script"])),
            spec("image_info", "Measure", Observe, "path",
                "Measure a picture: its size, whether its sides are powers of two, its transparency, and whether it repeats without a seam left-right and top-bottom.",
                object(json!({"path": s}), &["path"])),
            spec("image_tile", "Tile", Observe, "path",
                "Look at a texture repeated across and down, as it would lie on a surface: seams and patterns that repeat too plainly show here. `times`: 2 to 4, default 3.",
                object(json!({"path": s, "times": {"type": "integer"}}), &["path"])),
            spec("image_compare", "Compare", Observe, "after",
                "Look at two pictures side by side, with how much of them differs. `mask` (white where a change is allowed): also counts the pixels that differ outside it.",
                object(json!({"before": s, "after": s, "mask": s}), &["before", "after"])),
            spec("image_edit", "Image", Change, "output",
                "Write a picture made from another by steps, in order. Steps: {op: resize, width?, height?} (one side keeps the proportions); {op: power_of_two} (to the nearest); {op: crop, x, y, width, height}; {op: offset, x?, y?} (wrapping; by half when left out); {op: seamless, band?} (makes a texture without one large shape repeat without a seam); {op: normal_map, strength?} (from lightness as height; green up); {op: grayscale}; {op: opaque} (on white); {op: channels, red?, green?, blue?, alpha?} (each a picture whose lightness becomes that channel: occlusion, roughness and metalness in one file, or smoothness in alpha); {op: invert, of: [red|green|blue|alpha]} (roughness to smoothness; a DirectX normal map's green to OpenGL's). The output's extension is its format (.png, .jpg, .webp, .tga, .bmp, .tif). The file that was there is kept and can be put back with asset_restore.",
                object(json!({"input": s, "output": s, "steps": {"type": "array", "items": {"type": "object", "properties": {"op": s}, "required": ["op"]}}}), &["input", "output", "steps"])),
            spec("image_atlas", "Atlas", Change, "output",
                "Pack several pictures into one square power-of-two atlas, each with `padding` px of its own edge around it (default 4), and write beside it a .json with where each lies in pixels and in UVs.",
                object(json!({"inputs": list, "output": s, "padding": {"type": "integer"}, "max_size": {"type": "integer"}}), &["inputs", "output"])),
            spec("image_generate", "Generate", Execute, "output",
                "Make a picture from words with an image generator, or change pictures of the project by words (`inputs`: remove an object, clean a surface, extend, restyle). Takes about a minute. Say what a texture is of, that it is seen flat from the front in even light, and that it must repeat without seams. The result is shown to you.",
                object(json!({"prompt": s, "output": s, "inputs": list}), &["prompt", "output"])),
            spec("image_cutout", "Cut out", Change, "output",
                "Write a picture's subject on a transparent background (a .png), found by the system itself; nothing is generated.",
                object(json!({"input": s, "output": s}), &["input", "output"])),
            spec("model_bake", "Bake", Execute, "low",
                "Bake maps for a model with Blender (Cycles): from a detailed model onto a light one (`high`), or from the model's own materials into pictures (no `high`). `low` must have UVs. `maps`: normal, base_color, ao, roughness, metallic, emission. Writes `<output>_<map>.png` (`output` is a path without an extension; by default beside the model, under its name). `size` in px (2048). `cage_mm`: how far outside the light model's surface the rays start (2% of its size when left out; raise it when details are cut off, lower it when parts bleed into each other). `apply`: also write the light model with the maps connected, to another file (.blend, .glb, .fbx). The two models must lie in the same place. What is left out is as the last bake of this model said it: to bake again after the unwrap was corrected, name `low` alone.",
                object(json!({"low": s, "high": s, "maps": list, "size": {"type": "integer"}, "output": s, "cage_mm": {"type": "number"}, "margin": {"type": "integer"}, "samples": {"type": "integer"}, "apply": s}), &["low"])),
            spec("model_render", "Render", Execute, "path",
                "Render a model or a .blend scene with Blender to a picture (`output` .png or .jpg), or one turn of the camera around it to a video (`output` .mp4, `turn_seconds`, 6 by default). `view`: front, back, right, left, top, bottom or corner; left out, the scene's own camera when it has one, else a corner. `light`: scene (the file's own lights and world; the default), studio, sun, warm, night. `engine`: eevee (default), cycles, workbench. `quality`: draft (default: small and quick, to look at while working) or final (the size asked, more samples: only for what the person will be given). `width`, `height` in px (1920x1080). `wireframe`: the mesh's edges drawn over it. For a camera path, lights or a scene set up your own way, write a script and run it with `blender`.",
                object(json!({"path": s, "output": s, "view": s, "light": s, "engine": s, "quality": s, "width": {"type": "integer"}, "height": {"type": "integer"}, "wireframe": {"type": "boolean"}, "turn_seconds": {"type": "number"}}), &["path", "output"])),
            spec("unity_check", "Unity check", Observe, "project",
                "Read a Unity project as files, without running Unity: assets with no .meta, .meta files of assets that are gone, a GUID two assets have, and scenes, prefabs and materials that name an asset nothing has (what shows as a pink material, a missing prefab or a missing script). `project`: its folder (the one holding Assets), `.` by default.",
                object(json!({"project": s}), &[])),
            spec("unity_run", "Unity", Execute, "project",
                "Run Unity on the project without its window: it imports and compiles, calls `method` when one is given (a static C# method `Class.Method` of an editor script, e.g. a build or an import you wrote), and quits. Its error lines fail the call. `args`: more arguments for Unity's command line. Needs Unity installed; minutes on a large project.",
                object(json!({"project": s, "method": s, "args": list}), &[])),
            spec("asset_restore", "Restore", Change, "path",
                "Put a model or picture file back as it was before the last change an artist's tool made to it (`steps`: how many changes back, default 1). The last twelve versions of each file are kept; a restore can itself be undone.",
                object(json!({"path": s, "steps": {"type": "integer"}}), &["path"])),
            ToolSpec {
                name: "asset_brief".into(),
                label: "Brief".into(),
                description: "Record what the work is accepted on: each file it must leave and what that file must measure. Write only what the person asked or what plainly follows; leave the rest out.".into(),
                parameters: serde_json::to_value(schemars::schema_for!(brief::Brief)).expect("brief schema"),
                effect: Observe,
                subject: Some("goal".into()),
            },
            spec("guide", "Guide", Observe, "work",
                "How a kind of an artist's work is done and what it is judged on: read it before that work. `work`: model3d (a model built), optimize (a model made lighter), bake (maps baked), render (stills or a video), texture, picture (a picture worked on), unity (a Unity project).",
                object(json!({"work": {"type": "string", "enum": ["model3d", "optimize", "bake", "render", "texture", "picture", "unity"]}}), &["work"])),
            spec("asset_check", "Accept", Observe, "",
                "Measure the work against its brief (asset_brief): each output, each requirement said as holding or FAIL, with pictures of the result to look at. The work is done when every requirement holds and it also looks right.",
                object(json!({}), &[])),
        ]
    }

    pub fn call(&mut self, name: &str, args: &Value, context: &mut CallContext) -> Option<Outcome> {
        let done = match name {
            "model_facts" => self.model_facts(args, context),
            "model_views" => self.model_views(args, context),
            "blender" => self.blender(args, context),
            "image_info" => self.image_info(args),
            "image_tile" => self.image_tile(args),
            "image_compare" => self.image_compare(args),
            "image_edit" => self.image_edit(args),
            "image_atlas" => self.image_atlas(args),
            "image_generate" => self.image_generate(args, context),
            "image_cutout" => self.image_cutout(args, context),
            "model_bake" => self.model_bake(args, context),
            "model_render" => self.model_render(args, context),
            "unity_check" => self.unity_check(args),
            "unity_run" => self.unity_run(args, context),
            "asset_restore" => self.asset_restore(args),
            "asset_brief" => self.asset_brief(args),
            "asset_check" => self.asset_check(context),
            "guide" => guide(text(args, "work")),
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
    fn each_kind_of_work_has_its_guide_and_another_is_said_with_those_there_are() {
        let tmp = tempfile::tempdir().unwrap();
        let mut art = art(tmp.path());
        let bake = call(&mut art, "guide", &json!({"work": "bake"}));
        assert!(bake.ok && bake.for_model.contains("cage_mm") && bake.for_model.contains("art__<name>"));
        let none = call(&mut art, "guide", &json!({"work": "sculpt"}));
        assert!(!none.ok && none.for_model.contains("model3d, optimize"));
    }

    #[test]
    fn a_texture_is_made_seamless_tiled_packed_and_briefed_inside_the_project_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let mut art = art(&root);
        let lit = RgbaImage::from_fn(100, 60, |x, y| Rgba([(50 + x * 2) as u8, (40 + y * 3) as u8, 90, 255]));
        pixels::save(&lit, &root.join("wall.png")).unwrap();

        let info = call(&mut art, "image_info", &json!({"path": "wall.png"}));
        assert!(
            info.ok
                && info.for_model.contains("100x60 px, not powers of two")
                && info.for_model.contains("(a visible seam)"),
            "{}",
            info.for_model
        );

        let edited = call(
            &mut art,
            "image_edit",
            &json!({"input": "wall.png", "output": "out/wall_t.png", "steps": [{"op": "power_of_two"}, {"op": "seamless"}]}),
        );
        assert!(edited.ok, "{}", edited.for_model);
        assert!(
            edited.for_model.contains("128x64 px, powers of two") && !edited.for_model.contains("visible seam"),
            "{}",
            edited.for_model
        );

        let tiled = call(&mut art, "image_tile", &json!({"path": "out/wall_t.png"}));
        assert_eq!(images::shown(&tiled.for_model).len(), 1, "{}", tiled.for_model);

        let compared = call(&mut art, "image_compare", &json!({"before": "wall.png", "after": "out/wall_t.png"}));
        assert!(compared.ok && compared.for_model.contains("Not measured pixel by pixel: the sizes differ"));

        let atlas = call(
            &mut art,
            "image_atlas",
            &json!({"inputs": ["wall.png", "out/wall_t.png"], "output": "out/atlas.png"}),
        );
        assert!(atlas.ok && atlas.for_model.contains("256x256, 2 pictures"), "{}", atlas.for_model);
        let map: Value = serde_json::from_str(&std::fs::read_to_string(root.join("out/atlas.json")).unwrap()).unwrap();
        assert_eq!(map["pictures"].as_array().unwrap().len(), 2);

        // Nothing is written outside the project or over what is protected, and no step is made up.
        for (output, why) in [("../x.png", "not a path inside the project"), ("locked/x.png", "is protected")] {
            let refused = call(
                &mut art,
                "image_edit",
                &json!({"input": "wall.png", "output": output, "steps": [{"op": "grayscale"}]}),
            );
            assert!(!refused.ok && refused.for_model.contains(why), "{}", refused.for_model);
        }
        // Written over, and put back as it was; then the restore itself undone.
        let was = std::fs::read(root.join("out/wall_t.png")).unwrap();
        let over = call(
            &mut art,
            "image_edit",
            &json!({"input": "wall.png", "output": "out/wall_t.png", "steps": [{"op": "invert", "of": ["red"]}, {"op": "channels", "alpha": "wall.png"}]}),
        );
        assert!(over.ok, "{}", over.for_model);
        let now = std::fs::read(root.join("out/wall_t.png")).unwrap();
        assert_ne!(now, was);
        assert!(call(&mut art, "asset_restore", &json!({"path": "out/wall_t.png"})).ok);
        assert_eq!(std::fs::read(root.join("out/wall_t.png")).unwrap(), was);
        assert!(call(&mut art, "asset_restore", &json!({"path": "out/wall_t.png"})).ok);
        assert_eq!(std::fs::read(root.join("out/wall_t.png")).unwrap(), now);
        let none = call(&mut art, "asset_restore", &json!({"path": "wall.png"}));
        assert!(!none.ok && none.for_model.contains("0 earlier version(s)"), "{}", none.for_model);
        let unknown = call(
            &mut art,
            "image_edit",
            &json!({"input": "wall.png", "output": "y.png", "steps": [{"op": "sharpen"}]}),
        );
        assert!(!unknown.ok && unknown.for_model.starts_with("No step `sharpen`") && !root.join("y.png").exists());

        let vague = call(&mut art, "asset_brief", &json!({"goal": "a wall", "outputs": [{"path": "notes.txt"}]}));
        assert!(!vague.ok && vague.for_model.contains("neither a model nor a picture"), "{}", vague.for_model);
        let kept = call(
            &mut art,
            "asset_brief",
            &json!({"goal": "a wall", "outputs": [{"path": "out/wall_t.png", "picture": {"seamless": true, "power_of_two": true}}]}),
        );
        assert!(kept.ok, "{}", kept.for_model);
        assert!(brief::Brief::load(&root).is_some());
        assert!(art.call("read", &json!({}), &mut CallContext::new(kleene_core::Interrupt::default())).is_none());
        assert_eq!((nearest_power(100), nearest_power(60), nearest_power(1), nearest_power(96)), (128, 64, 1, 128));
    }
}
