//! Exact work on a texture's pixels, which a generator only guesses at: its channels packed from several
//! pictures ([`pack`]), a normal map from heights ([`normals`]) and its green turned over ([`flip_green`]),
//! its edges made to meet ([`tiled`]), its sides made powers of two ([`sized`]).

use image::{GrayImage, Luma, Rgba, RgbaImage, imageops::FilterType};

/// What one channel of a packed texture is filled from.
pub enum Source {
    /// One value everywhere, 0 to 1.
    Value(f32),
    /// A picture's channel (`r`, `g`, `b`, `a`) or its brightness (none), turned over (1 - it) when asked.
    Picture { image: RgbaImage, channel: Option<usize>, inverted: bool },
}

/// A channel as asked for: a number, or a picture's file with the channel of it and whether it is turned over.
#[derive(Debug, PartialEq)]
pub enum Asked<'a> {
    Value(f32),
    Picture { file: &'a str, channel: Option<usize>, inverted: bool },
}

/// How a channel is asked for: `0.5`, `rough.png`, `orm.png:g`, `rough.png:invert`, `orm.png:g:invert`. The file
/// and the rest; None when it is a number.
pub fn asked(spec: &str) -> Result<Asked<'_>, String> {
    let spec = spec.trim();
    if let Ok(value) = spec.parse::<f32>() {
        if !(0.0..=1.0).contains(&value) {
            return Err(format!("a channel's value is from 0 to 1, not {value}"));
        }
        return Ok(Asked::Value(value));
    }
    // (The colon after a Windows drive's letter, `C:\\…`, is the path's own.)
    let bytes = spec.as_bytes();
    let drive =
        bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/');
    let path_end = spec[if drive { 2 } else { 0 }..].find(':').map_or(spec.len(), |at| at + if drive { 2 } else { 0 });
    let (file, rest) = spec.split_at(path_end);
    if file.is_empty() {
        return Err("a channel wants a picture or a number".into());
    }
    let parts = rest.split(':').skip(1);
    let (mut channel, mut inverted) = (None, false);
    for part in parts {
        match part.to_ascii_lowercase().as_str() {
            "r" => channel = Some(0),
            "g" => channel = Some(1),
            "b" => channel = Some(2),
            "a" => channel = Some(3),
            "invert" => inverted = true,
            other => return Err(format!("no `{other}` of a picture: r, g, b, a, invert")),
        }
    }
    Ok(Asked::Picture { file, channel, inverted })
}

/// A pixel's lightness, 0 to 1 (Rec. 709).
fn light(pixel: Rgba<u8>) -> f32 {
    (0.2126 * f32::from(pixel[0]) + 0.7152 * f32::from(pixel[1]) + 0.0722 * f32::from(pixel[2])) / 255.0
}

/// One picture of `size` whose red, green, blue and alpha are the four sources, each sized to it.
pub fn pack(sources: [Source; 4], size: (u32, u32)) -> RgbaImage {
    let mut packed = RgbaImage::new(size.0, size.1);
    for (at, source) in sources.into_iter().enumerate() {
        match source {
            Source::Value(value) => {
                let value = (value * 255.0).round() as u8;
                packed.pixels_mut().for_each(|p| p[at] = value);
            }
            Source::Picture { image, channel, inverted } => {
                let image = if image.dimensions() == size {
                    image
                } else {
                    image::imageops::resize(&image, size.0, size.1, FilterType::Lanczos3)
                };
                for (to, from) in packed.pixels_mut().zip(image.pixels()) {
                    let value = channel.map_or_else(|| (light(*from) * 255.0).round() as u8, |c| from[c]);
                    to[at] = if inverted { 255 - value } else { value };
                }
            }
        }
    }
    packed
}

/// A normal map (OpenGL: green up, as Blender and glTF read it) of a picture's brightness taken as height,
/// white high; the picture is taken to repeat, so that a tile's normals meet at its edges. `strength`: how steep
/// a full step of black to white over one pixel is made, 1 a slope of one in one.
pub fn normals(heights: &RgbaImage, strength: f32) -> RgbaImage {
    let (w, h) = heights.dimensions();
    let height = GrayImage::from_fn(w, h, |x, y| Luma([(light(*heights.get_pixel(x, y)) * 255.0).round() as u8]));
    let at = |x: i64, y: i64| {
        f32::from(height.get_pixel(x.rem_euclid(i64::from(w)) as u32, y.rem_euclid(i64::from(h)) as u32)[0]) / 255.0
    };
    RgbaImage::from_fn(w, h, |x, y| {
        let (x, y) = (i64::from(x), i64::from(y));
        // (Sobel: the slope across, and down the picture.)
        let across = (at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1)
            - at(x - 1, y - 1)
            - 2.0 * at(x - 1, y)
            - at(x - 1, y + 1))
            / 4.0;
        let down = (at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1)
            - at(x - 1, y - 1)
            - 2.0 * at(x, y - 1)
            - at(x + 1, y - 1))
            / 4.0;
        // (Up in the texture is up the picture: a height growing downwards leans the normal up.)
        let (nx, ny, nz) = (-across * strength, down * strength, 1.0);
        let long = (nx * nx + ny * ny + nz * nz).sqrt();
        let byte = |v: f32| ((v / long * 0.5 + 0.5) * 255.0).round() as u8;
        Rgba([byte(nx), byte(ny), byte(nz), 255])
    })
}

/// A normal map with its green turned over: OpenGL's (Blender, glTF, Unity) to DirectX's (Unreal), or back.
pub fn flip_green(normal: &RgbaImage) -> RgbaImage {
    let mut flipped = normal.clone();
    flipped.pixels_mut().for_each(|p| p[1] = 255 - p[1]);
    flipped
}

/// The picture made to repeat without a seam, at its own size: a band at each edge (`band`, a part of the side,
/// 0 to 0.5) is faded into what lies beyond the opposite edge, and the picture, smaller by the band, is sized
/// back. What is in the band is in the result twice, half seen: a strong single feature there shows as a ghost.
pub fn tiled(image: &RgbaImage, band: f32) -> RgbaImage {
    let (w, h) = image.dimensions();
    // (A line of pixels has no band to fade.)
    if w < 2 || h < 2 {
        return image.clone();
    }
    let band = band.clamp(0.02, 0.5);
    let (bx, by) = (((w as f32 * band) as u32).clamp(1, w / 2), ((h as f32 * band) as u32).clamp(1, h / 2));
    let mix = |a: Rgba<u8>, b: Rgba<u8>, t: f32| {
        let mut out = [0u8; 4];
        for (i, value) in out.iter_mut().enumerate() {
            *value = (f32::from(a[i]) * (1.0 - t) + f32::from(b[i]) * t).round() as u8;
        }
        Rgba(out)
    };
    // (Across: the first `bx` columns begin as what lay past the right edge and become their own.)
    let across = RgbaImage::from_fn(w - bx, h, |x, y| {
        if x < bx {
            mix(*image.get_pixel(x + w - bx, y), *image.get_pixel(x, y), (x as f32 + 0.5) / bx as f32)
        } else {
            *image.get_pixel(x, y)
        }
    });
    let both = RgbaImage::from_fn(w - bx, h - by, |x, y| {
        if y < by {
            mix(*across.get_pixel(x, y + h - by), *across.get_pixel(x, y), (y as f32 + 0.5) / by as f32)
        } else {
            *across.get_pixel(x, y)
        }
    });
    image::imageops::resize(&both, w, h, FilterType::Lanczos3)
}

/// The power of two nearest a side (in ratio), no less than 4.
pub fn power_of_two(side: u32) -> u32 {
    let above = side.max(4).next_power_of_two();
    let below = above / 2;
    if below >= 4 && f64::from(side) / f64::from(below) < f64::from(above) / f64::from(side) { below } else { above }
}

/// The picture at `size`, or with none at the powers of two nearest its sides.
pub fn sized(image: &RgbaImage, size: Option<(u32, u32)>) -> RgbaImage {
    let (w, h) = size.unwrap_or((power_of_two(image.width()), power_of_two(image.height())));
    if (w, h) == image.dimensions() {
        image.clone()
    } else {
        image::imageops::resize(image, w, h, FilterType::Lanczos3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_are_packed_from_pictures_and_numbers() {
        // (Unity's metallic-smoothness: metal in red, smoothness, which is one less the roughness, in alpha.)
        let metal = RgbaImage::from_pixel(4, 4, Rgba([255, 255, 255, 255]));
        let orm = RgbaImage::from_pixel(2, 2, Rgba([10, 51, 200, 255]));
        let packed = pack(
            [
                Source::Picture { image: metal, channel: None, inverted: false },
                Source::Value(0.0),
                Source::Value(0.5),
                Source::Picture { image: orm, channel: Some(1), inverted: true },
            ],
            (4, 4),
        );
        assert_eq!(*packed.get_pixel(3, 3), Rgba([255, 0, 128, 204]));
        assert_eq!(asked("orm.png:g:invert"), Ok(Asked::Picture { file: "orm.png", channel: Some(1), inverted: true }));
        assert_eq!(asked("0.25"), Ok(Asked::Value(0.25)));
        assert_eq!(asked("rough.png"), Ok(Asked::Picture { file: "rough.png", channel: None, inverted: false }));
        assert!(asked("2").is_err() && asked("a.png:x").is_err());
        // (A Windows path keeps its drive's colon.)
        let rough = Asked::Picture { file: r"C:\art\rough.png", channel: Some(0), inverted: false };
        assert_eq!(asked(r"C:\art\rough.png:r"), Ok(rough));
        assert_eq!(asked("D:/a.png"), Ok(Asked::Picture { file: "D:/a.png", channel: None, inverted: false }));
    }

    #[test]
    fn heights_become_normals_that_lean_away_from_what_is_high() {
        // (A ridge down the middle: to its left the surface faces left, to its right, right; flat is straight up.)
        let ridge = RgbaImage::from_fn(16, 16, |x, _| {
            let v = if (6..10).contains(&x) { 255 } else { 0 };
            Rgba([v, v, v, 255])
        });
        let normal = normals(&ridge, 2.0);
        assert!(normal.get_pixel(5, 8)[0] < 100, "left of the ridge faces -X: {:?}", normal.get_pixel(5, 8));
        assert!(normal.get_pixel(10, 8)[0] > 155, "right of it faces +X: {:?}", normal.get_pixel(10, 8));
        assert_eq!(*normal.get_pixel(1, 8), Rgba([128, 128, 255, 255]));
        assert!(crate::pictures::pixels::normals_sound(&normal) > 0.99);
        // (A step across: lit from above in OpenGL's green, and the other way once flipped.)
        let step = RgbaImage::from_fn(16, 16, |_, y| {
            let v = if (6..10).contains(&y) { 255 } else { 0 };
            Rgba([v, v, v, 255])
        });
        let normal = normals(&step, 2.0);
        assert!(normal.get_pixel(8, 5)[1] > 155, "above the ridge faces up the picture: {:?}", normal.get_pixel(8, 5));
        assert!(flip_green(&normal).get_pixel(8, 5)[1] < 100);
    }

    #[test]
    fn a_picture_is_made_to_repeat_and_its_sides_powers_of_two() {
        // (Dark at the left running to light at the right: a seam where it repeats.)
        let ramp = RgbaImage::from_fn(64, 64, |x, y| Rgba([(x * 4) as u8, (y * 4) as u8, 90, 255]));
        let before = crate::pictures::pixels::info(&image::DynamicImage::ImageRgba8(ramp.clone()));
        assert!(!before.seamless(), "{}", before.told());
        let made = tiled(&ramp, 0.25);
        assert_eq!(made.dimensions(), (64, 64));
        let after = crate::pictures::pixels::info(&image::DynamicImage::ImageRgba8(made));
        assert!(after.seamless(), "{}", after.told());
        assert_eq!(
            [power_of_two(1000), power_of_two(1500), power_of_two(3), power_of_two(2048)],
            [1024, 2048, 4, 2048]
        );
        assert_eq!(sized(&ramp, None).dimensions(), (64, 64));
        assert_eq!(sized(&RgbaImage::new(100, 300), None).dimensions(), (128, 256));
        assert_eq!(sized(&ramp, Some((32, 16))).dimensions(), (32, 16));
    }

    #[test]
    fn a_line_of_pixels_is_left_as_it_is_by_the_seam() {
        let line = RgbaImage::from_pixel(1, 9, Rgba([9, 8, 7, 255]));
        assert_eq!(tiled(&line, 0.25), line);
    }
}
