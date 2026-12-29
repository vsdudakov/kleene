//! The tools that work on a model: it is measured, looked at, converted, generated, baked and rendered by a
//! Blender run without its window, and a script of the model's own is run there.

use super::{Art, CallContext, Effect, GENERATING, Outcome, ToolSpec, ToolView, list, object, spec, string, text};
use crate::blender;
use crate::models::gltf;
use crate::pictures::{generate, pixels, video};
use kleene_core::model::images;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The tools of this file, as the agent is told of them.
pub(super) fn specs() -> Vec<ToolSpec> {
    use Effect::{Execute, Observe};
    let (s, list) = (string(), list());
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
            "model_generate",
            "Generate model",
            Execute,
            "output",
            "Make a 3D model from words, or from pictures of the thing (`inputs`), with the person's own generator command (settings `tools.modelgen`); it fails and says so when none is set. `output`: the .glb to write. It is measured and shown to you as it comes: a generated mesh is a start to scale, lighten and bake, not a finished asset. Takes minutes.",
            object(json!({"prompt": s, "output": s, "inputs": list}), &["output"]),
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
            "Render a model or a .blend scene with Blender to a picture (`output` .png or .jpg), or one turn of the camera around it to a video (`output` .mp4, `turn_seconds`, 6 by default). `view`: front, back, right, left, top, bottom or corner; left out, the scene's own camera when it has one, else a corner. `light`: scene (the file's own lights and world; the default), studio, sun, warm, night. `engine`: eevee (default), cycles, workbench. `quality`: draft (default: few samples, quick, to look at while working) or final (more samples: for what the person will be given). `width`, `height` in px, 64 to 8192, always as asked (left out: 960x540 for a draft, 1920x1080 final). `wireframe`: the mesh's edges drawn over it. `transparent`: a .png with no background, the model alone. For a camera path, lights or a scene set up your own way, write a script and run it with `blender`.",
            object(
                json!({"path": s, "output": s, "view": s, "light": s, "engine": s, "quality": s, "width": {"type": "integer"}, "height": {"type": "integer"}, "wireframe": {"type": "boolean"}, "transparent": {"type": "boolean"}, "turn_seconds": {"type": "number"}}),
                &["path", "output"],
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
    ]
}

impl Art {
    /// The `model_facts` tool: a model measured by Blender, and against its `source` when one is given.
    ///
    /// # Errors
    ///
    /// When a file is not there, or Blender cannot measure it.
    pub(super) fn model_facts(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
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
    pub(super) fn against(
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

    /// The `model_views` tool: a model seen from the sides asked, its unwrap, or it against a reference.
    ///
    /// # Errors
    ///
    /// When a file is not there, or Blender cannot draw it.
    pub(super) fn model_views(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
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

    /// The `model_convert` tool: a model written in another format beside its source, with LODs when asked.
    ///
    /// # Errors
    ///
    /// When the output is no model's name or is the source, `lods` are out of range, or Blender fails.
    pub(super) fn model_convert(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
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
        let extra: u64 = made.lods.iter().filter(|l| !l.name.ends_with("_LOD0")).map(|l| l.triangles).sum::<u64>()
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

    /// The `model_generate` tool: a `.glb` made from a prompt, from pictures, or both.
    ///
    /// # Errors
    ///
    /// When neither is given, the output is not a `.glb`, or the generator fails.
    pub(super) fn model_generate(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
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

    /// Bakes maps for a model. What is not said is as the last bake of the
    /// same model said it ("I corrected the unwrap, bake again" is the path alone).
    pub(super) fn model_bake(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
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

    /// The `model_render` tool: a still of a model, or a video of a turn around it.
    ///
    /// # Errors
    ///
    /// When the output's name or the quality is none known, or the render fails.
    pub(super) fn model_render(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let (path, full) = self.existing(text(args, "path"))?;
        let (output, out_full) = self.writable(text(args, "output"))?;
        let is_video = video::is_video(&output);
        if !is_video && !images::named(&output) {
            return Err("Name a .png or .jpg to render a still, or an .mp4 for a turn around the model.".into());
        }
        let draft = match args["quality"].as_str().unwrap_or("draft") {
            "draft" => true,
            "final" => false,
            _ => return Err("The quality is draft or final.".into()),
        };
        let view = args["view"].as_str();
        if let Some(bad) = view.filter(|view| !blender::VIEW_NAMES.contains(view)) {
            return Err(format!("No view `{bad}`: {}.", blender::VIEW_NAMES.join(", ")));
        }
        if !is_video && !args["turn_seconds"].is_null() {
            return Err("`turn_seconds` is of a video: name an .mp4 as `output`, or leave it out for a still.".into());
        }
        let engine = args["engine"].as_str().unwrap_or("eevee");
        if !["eevee", "cycles", "workbench"].contains(&engine) {
            return Err("The engine is eevee, cycles or workbench.".into());
        }
        let light = args["light"].as_str().unwrap_or("scene");
        if !["scene", "studio", "sun", "warm", "night"].contains(&light) {
            return Err("The light is scene (the file's own), studio, sun, warm or night.".into());
        }
        let side = |key: &str, default: u64| match args[key].as_u64() {
            None if args[key].is_null() => Ok(default),
            Some(px) if (64..=8192).contains(&px) => Ok(px),
            _ => Err(format!("`{key}` is a whole number of pixels, 64 to 8192: {} is not.", args[key])),
        };
        // (A draft is to look at while working: a few samples, and smaller when no size is asked. The size asked is
        // the size written: a draft made smaller than asked was taken for a fault, and rendered again by a script.)
        let (mut width, mut height) = if draft {
            (side("width", 960)?, side("height", 540)?)
        } else {
            (side("width", 1920)?, side("height", 1080)?)
        };
        // (A video's sides are even numbers; a still is the size asked.)
        if is_video {
            (width, height) = (width / 2 * 2, height / 2 * 2);
        }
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
        let spec = json!({"output": out_full, "view": view, "width": width, "height": height,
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

    /// The script a call to `blender` runs: its `code`, written to a file of its own, or the project's file `script`.
    /// (A `script` of several lines is code: models give the script itself there, as `code`.)
    pub(super) fn script_of(&self, args: &Value) -> Result<(String, PathBuf, Option<tempfile::TempPath>), String> {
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

    /// The `blender` tool: a script run in Blender without a window, on `file` when given (backed up first).
    ///
    /// # Errors
    ///
    /// When the script or the file is not there, or Blender fails.
    pub(super) fn blender(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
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
}
