//! The tools that work on a picture: one generated or changed by words, a subject cut out, and exact work on a
//! texture's pixels.

use super::{Art, CallContext, Effect, GENERATING, Outcome, ToolSpec, ToolView, list, object, spec, string, text};
use crate::blender;
use crate::pictures::{generate, pixels, texture};
use image::RgbaImage;
use kleene_core::model::images;
use serde_json::{Value, json};

/// The tools of this file, as the agent is told of them.
pub(super) fn specs() -> Vec<ToolSpec> {
    use Effect::{Change, Execute};
    let (s, list) = (string(), list());
    vec![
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
            "image_edit",
            "Edit picture",
            Change,
            "output",
            "Exact work on a texture's pixels, which a generator would only guess at; nothing is generated. `op`: pack (one picture from channels: `r`, `g`, `b`, `a`, each a picture's brightness `rough.png`, one of its channels `orm.png:g`, either turned over `rough.png:invert`, or a number 0 to 1; e.g. glTF's ORM is r occlusion, g roughness, b metallic; Unity's metallic-smoothness is r metallic, a `rough.png:invert`); normal_from_height (`input` a height picture, white high; `strength`, 2 by default); flip_green (`input` a normal map: OpenGL's to DirectX's or back); seamless (`input` made to repeat without a seam; `band`, the part of each side faded, 0.2 by default); resize (`input` at `size` or `width` and `height`, each 1 to 16384 px, or with neither at the powers of two nearest its sides); ball (a render of a ball wearing the maps `base_color`, `normal`, `roughness`, `metallic`, `orm`, `emission`, to look at a material before it is put on a model; `repeat`: how many times they go round it). `output`: the picture to write.",
            object(
                json!({"op": {"type": "string", "enum": ["pack", "normal_from_height", "flip_green", "seamless", "resize", "ball"]}, "input": s, "output": s, "r": s, "g": s, "b": s, "a": s, "strength": {"type": "number"}, "band": {"type": "number"}, "size": {"type": "integer"}, "width": {"type": "integer"}, "height": {"type": "integer"}, "base_color": s, "normal": s, "roughness": s, "metallic": s, "orm": s, "emission": s, "repeat": {"type": "number"}}),
                &["op", "output"],
            ),
        ),
    ]
}

impl Art {
    /// The `image_generate` tool: a picture made from a prompt, and from `inputs` when given.
    ///
    /// # Errors
    ///
    /// When the prompt is empty, a path is refused, or the generator fails.
    pub(super) fn image_generate(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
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

    /// The `image_cutout` tool: a picture's subject without its background, as a `.png`.
    ///
    /// # Errors
    ///
    /// When the output is not a `.png`, a path is refused, or the cut-out fails.
    pub(super) fn image_cutout(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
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

    /// One channel of a packed picture, read as [`texture::asked`] says.
    pub(super) fn channel(&self, args: &Value, key: &str, default: f32) -> Result<texture::Source, String> {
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

    /// The `image_edit` tool: one `op` on a picture, written to `output`.
    ///
    /// # Errors
    ///
    /// When the output is no picture's name, a size is not 1 to 16384 pixels, or the `op` cannot be done.
    pub(super) fn image_edit(&self, args: &Value, context: &CallContext) -> Result<Outcome, String> {
        let op = text(args, "op");
        let (output, full) = self.writable(text(args, "output"))?;
        if !images::named(&output) {
            return Err("Name a picture to write (.png, .jpg, .tga).".into());
        }
        let side = |key: &str| match args[key].as_u64() {
            None if args[key].is_null() => Ok(None),
            Some(px) if (1..=16384).contains(&px) => Ok(Some(px as u32)),
            _ => Err(format!("`{key}` is a whole number of pixels, 1 to 16384: {} is not.", args[key])),
        };
        let (width, height) = (side("width")?, side("height")?);
        let size = match (width, height, side("size")?) {
            (Some(w), Some(h), _) => Some((w, h)),
            (_, _, Some(s)) => Some((s, s)),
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
                // (One side asked: the other keeps the picture's shape.)
                let other = |asked: u32, of: u32, across: u32| {
                    let kept = (f64::from(asked) * f64::from(across) / f64::from(of.max(1))).round().max(1.0);
                    if kept > 16384.0 {
                        return Err(format!(
                            "With one side {asked} px the other would be {kept:.0} px, and a side is at most 16384 px."
                        ));
                    }
                    Ok((asked, kept as u32))
                };
                let size = match (size, width, height) {
                    (None, Some(w), None) => Some(other(w, image.width(), image.height())?),
                    (None, None, Some(h)) => {
                        let (h, w) = other(h, image.height(), image.width())?;
                        Some((w, h))
                    }
                    _ => size,
                };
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
}
