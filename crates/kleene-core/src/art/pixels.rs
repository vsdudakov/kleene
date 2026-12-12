//! Work on pictures that needs no model: sizes, whether a texture repeats
//! without a seam, making one that does, a normal map from heights, an
//! atlas of several pictures, sheets to look at. What a texture artist
//! measures by eye is measured here, so a workflow can accept or refuse a
//! picture on what it is and not on what a model says of it.

use image::imageops::FilterType;
use image::{DynamicImage, Rgba, RgbaImage};
use std::path::Path;

pub fn open(path: &Path) -> Result<DynamicImage, String> {
    image::open(path).map_err(|e| format!("cannot open the picture: {e}"))
}

pub fn save(image: &RgbaImage, path: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let saved = if matches!(ext.as_str(), "jpg" | "jpeg") {
        // (JPEG keeps no transparency.)
        DynamicImage::ImageRgba8(image.clone()).to_rgb8().save(path)
    } else {
        image.save(path)
    };
    saved.map_err(|e| format!("cannot write the picture: {e}"))
}

/// How a picture meets itself when repeated, along one direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seam {
    /// How much the pixels across the edge differ, over how much neighbours
    /// inside differ: about 1 where the edge is like any other place.
    pub step: f32,
    /// How far the two edges' average colours are apart, 0 to 1: a light
    /// that falls across the picture shows here and not in `step`.
    pub shift: f32,
}

impl Seam {
    pub const MOST_STEP: f32 = 1.6;
    pub const MOST_SHIFT: f32 = 0.06;

    pub fn hidden(&self) -> bool {
        self.step <= Self::MOST_STEP && self.shift <= Self::MOST_SHIFT
    }
}

fn apart(a: Rgba<u8>, b: Rgba<u8>) -> f32 {
    (0..3).map(|c| (f32::from(a[c]) - f32::from(b[c])).abs()).sum::<f32>() / (3.0 * 255.0)
}

/// The seam where the right edge meets the left (`across` false: the bottom meets the top).
fn seam(image: &RgbaImage, down: bool) -> Seam {
    let (w, h) = image.dimensions();
    let (along, across) = if down { (h, w) } else { (w, h) };
    let at = |a: u32, c: u32| if down { *image.get_pixel(c, a) } else { *image.get_pixel(a, c) };
    if along < 4 {
        return Seam { step: 1.0, shift: 0.0 };
    }
    let mut edge = 0.0;
    let mut inside = 0.0;
    for c in 0..across {
        edge += apart(at(along - 1, c), at(0, c));
        for a in 1..along {
            inside += apart(at(a - 1, c), at(a, c));
        }
    }
    let edge = edge / across as f32;
    let inside = inside / (across as f32 * (along - 1) as f32);
    // (A picture of one flat colour has no steps at all: its edge is no seam.)
    let step = if edge < 0.004 { edge / inside.max(0.004) } else { edge / inside.max(1e-4) };
    let strip = (along / 32).max(2);
    let mean = |from: u32| {
        let mut sum = [0f32; 3];
        for a in from..from + strip {
            for c in 0..across {
                let p = at(a, c);
                for (s, v) in sum.iter_mut().zip(p.0) {
                    *s += f32::from(v);
                }
            }
        }
        sum.map(|s| s / (strip * across) as f32 / 255.0)
    };
    let (first, last) = (mean(0), mean(along - strip));
    let shift = first.iter().zip(last).map(|(a, b)| (a - b).abs()).sum::<f32>() / 3.0;
    Seam { step, shift }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// Whether the file keeps transparency at all.
    pub alpha: bool,
    /// The part of it that is not fully opaque, 0 to 1.
    pub transparent: f32,
    /// Left to right, and top to bottom.
    pub seams: (Seam, Seam),
}

impl Info {
    pub fn power_of_two(&self) -> bool {
        self.width.is_power_of_two() && self.height.is_power_of_two()
    }

    pub fn seamless(&self) -> bool {
        self.seams.0.hidden() && self.seams.1.hidden()
    }

    pub fn told(&self) -> String {
        let seam = |s: Seam| {
            format!(
                "step {:.2}, colour shift {:.3}{}",
                s.step,
                s.shift,
                if s.hidden() { "" } else { " (a visible seam)" }
            )
        };
        format!(
            "{}x{} px{}; {}; repeated left-right: {}; repeated top-bottom: {}. (A seam is hidden at step <= {} and shift <= {}.)",
            self.width,
            self.height,
            if self.power_of_two() { ", powers of two" } else { ", not powers of two" },
            if self.alpha {
                format!("has transparency, {:.1}% of it not opaque", self.transparent * 100.0)
            } else {
                "no transparency".into()
            },
            seam(self.seams.0),
            seam(self.seams.1),
            Seam::MOST_STEP,
            Seam::MOST_SHIFT
        )
    }
}

pub fn info(image: &DynamicImage) -> Info {
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    let clear = rgba.pixels().filter(|p| p[3] < 255).count();
    Info {
        width,
        height,
        alpha: image.color().has_alpha(),
        transparent: clear as f32 / (width * height).max(1) as f32,
        seams: (seam(&rgba, false), seam(&rgba, true)),
    }
}

/// The picture moved by (`dx`, `dy`), what leaves one edge entering at the other.
pub fn offset(image: &RgbaImage, dx: u32, dy: u32) -> RgbaImage {
    let (w, h) = image.dimensions();
    RgbaImage::from_fn(w, h, |x, y| *image.get_pixel((x + w - dx % w) % w, (y + h - dy % h) % h))
}

fn mix(a: Rgba<u8>, b: Rgba<u8>, t: f32) -> Rgba<u8> {
    let mut out = [0u8; 4];
    for c in 0..4 {
        out[c] = (f32::from(a[c]) * (1.0 - t) + f32::from(b[c]) * t).round() as u8;
    }
    Rgba(out)
}

/// A texture that repeats without a seam, made from one that does not: moved
/// by half, its edges are what its middle was, and the seam now in the
/// middle is covered by the picture as it was, faded in over `band` of the
/// size (0 to 0.5). Once across, once down. Right for surfaces without one
/// large shape (stone, plaster, fabric, ground); a picture of bricks or tiles
/// needs its pattern to fit first.
pub fn seamless(image: &RgbaImage, band: f32) -> RgbaImage {
    let band = band.clamp(0.02, 0.5);
    let cover = |at: u32, size: u32| {
        let from_middle = (at as f32 + 0.5 - size as f32 / 2.0).abs() / size as f32;
        let t = (1.0 - from_middle / band).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let (w, h) = image.dimensions();
    let moved = offset(image, w / 2, 0);
    let across = RgbaImage::from_fn(w, h, |x, y| mix(*moved.get_pixel(x, y), *image.get_pixel(x, y), cover(x, w)));
    let moved = offset(&across, 0, h / 2);
    RgbaImage::from_fn(w, h, |x, y| mix(*moved.get_pixel(x, y), *across.get_pixel(x, y), cover(y, h)))
}

/// A tangent-space normal map (green up, as Blender and Unity read it) from
/// the picture's lightness as height; the map repeats where the picture does.
pub fn normal_map(image: &RgbaImage, strength: f32) -> RgbaImage {
    let (w, h) = image.dimensions();
    let height = |x: i64, y: i64| {
        let p = image.get_pixel(x.rem_euclid(i64::from(w)) as u32, y.rem_euclid(i64::from(h)) as u32);
        (0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])) / 255.0
    };
    RgbaImage::from_fn(w, h, |x, y| {
        let (x, y) = (i64::from(x), i64::from(y));
        let sobel = |dx: i64, dy: i64| {
            let side = |s: i64| {
                height(x + s * dx - dy, y + s * dy - dx)
                    + 2.0 * height(x + s * dx, y + s * dy)
                    + height(x + s * dx + dy, y + s * dy + dx)
            };
            side(1) - side(-1)
        };
        let (gx, gy) = (sobel(1, 0) * strength, sobel(0, 1) * strength);
        let length = (gx * gx + gy * gy + 1.0).sqrt();
        let channel = |v: f32| ((v / length * 0.5 + 0.5) * 255.0).round() as u8;
        // (The picture's rows run down, the map's green points up.)
        Rgba([channel(-gx), channel(gy), channel(1.0), 255])
    })
}

/// The picture with some of its channels (red, green, blue, alpha, in that
/// order) taken from the lightness of other pictures, each brought to its
/// size: how an engine wants several maps in one file (occlusion, roughness
/// and metalness; metalness with smoothness in its alpha).
pub fn channels(image: &RgbaImage, from: [Option<&RgbaImage>; 4]) -> RgbaImage {
    let (w, h) = image.dimensions();
    let sized: Vec<Option<RgbaImage>> = from
        .iter()
        .map(|other| other.map(|o| if o.dimensions() == (w, h) { o.clone() } else { resized(o, w, h) }))
        .collect();
    RgbaImage::from_fn(w, h, |x, y| {
        let mut pixel = *image.get_pixel(x, y);
        for (channel, other) in sized.iter().enumerate() {
            if let Some(other) = other {
                let p = other.get_pixel(x, y);
                pixel[channel] =
                    (0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])).round() as u8;
            }
        }
        pixel
    })
}

/// The picture with the named channels (0 red to 3 alpha) turned over: roughness to smoothness, a DirectX normal map's green to OpenGL's.
pub fn inverted(image: &RgbaImage, which: [bool; 4]) -> RgbaImage {
    let mut out = image.clone();
    for pixel in out.pixels_mut() {
        for (channel, turn) in which.iter().enumerate() {
            if *turn {
                pixel[channel] = 255 - pixel[channel];
            }
        }
    }
    out
}

/// The part of a normal map's pixels that are directions out of the surface:
/// about one long, and not pointing into it. What a bake's rays missed is
/// black or grey, and is neither.
pub fn normals_sound(image: &RgbaImage) -> f32 {
    let (mut sound, mut all) = (0u64, 0u64);
    for p in image.pixels().filter(|p| p[3] > 0) {
        all += 1;
        let v = [0, 1, 2].map(|c| f32::from(p[c]) / 127.5 - 1.0);
        let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        sound += u64::from(v[2] > 0.0 && (0.8..=1.2).contains(&length));
    }
    if all == 0 { 0.0 } else { sound as f32 / all as f32 }
}

/// What tells a render from a failed one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// How much its lightness varies, 0 (one flat colour) to about 0.5.
    pub spread: f32,
    /// The part of it that is the magenta of a missing texture or shader.
    pub pink: f32,
    /// The part of it that is black.
    pub dark: f32,
}

impl Look {
    /// Something is seen in it, lit, with its textures.
    pub fn rendered(&self) -> bool {
        self.spread > 0.02 && self.pink < 0.01 && self.dark < 0.98
    }
}

pub fn look(image: &RgbaImage) -> Look {
    let count = (image.width() as f32 * image.height() as f32).max(1.0);
    let light = |p: &Rgba<u8>| (0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])) / 255.0;
    let mean = image.pixels().map(light).sum::<f32>() / count;
    let spread = (image.pixels().map(|p| (light(p) - mean).powi(2)).sum::<f32>() / count).sqrt();
    let pink = image.pixels().filter(|p| p[0] > 200 && p[1] < 80 && p[2] > 200).count() as f32 / count;
    let dark = image.pixels().filter(|p| light(p) < 0.03).count() as f32 / count;
    Look { spread, pink, dark }
}

pub fn resized(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    image::imageops::resize(image, width.max(1), height.max(1), FilterType::Lanczos3)
}

/// No longer than `long` on its long side.
pub fn within(image: &RgbaImage, long: u32) -> RgbaImage {
    let (w, h) = image.dimensions();
    if w.max(h) <= long {
        return image.clone();
    }
    let scale = long as f32 / w.max(h) as f32;
    image::imageops::resize(
        image,
        ((w as f32 * scale) as u32).max(1),
        ((h as f32 * scale) as u32).max(1),
        FilterType::Triangle,
    )
}

/// The picture `n` times across and down, as it would lie on a surface.
pub fn tiled(image: &RgbaImage, n: u32, long: u32) -> RgbaImage {
    let one = within(image, (long / n.max(1)).max(1));
    let (w, h) = one.dimensions();
    RgbaImage::from_fn(w * n, h * n, |x, y| *one.get_pixel(x % w, y % h))
}

/// Pictures beside one another at one height, a gap between them, on grey.
pub fn sheet(images: &[RgbaImage], long: u32) -> RgbaImage {
    const GAP: u32 = 8;
    let count = images.len().max(1) as u32;
    let each = (long.saturating_sub(GAP * (count - 1)) / count).max(1);
    let small: Vec<RgbaImage> = images.iter().map(|i| within(i, each)).collect();
    let height = small.iter().map(RgbaImage::height).max().unwrap_or(1);
    let width = small.iter().map(RgbaImage::width).sum::<u32>() + GAP * (count - 1);
    let mut out = RgbaImage::from_pixel(width.max(1), height, Rgba([96, 96, 96, 255]));
    let mut x = 0;
    for image in &small {
        image::imageops::overlay(&mut out, image, i64::from(x), i64::from((height - image.height()) / 2));
        x += image.width() + GAP;
    }
    out
}

/// Pictures in rows of `columns`, each row a [`sheet`], the whole no wider than `long`.
pub fn grid(images: &[RgbaImage], columns: usize, long: u32) -> RgbaImage {
    const GAP: u32 = 8;
    let rows: Vec<RgbaImage> = images.chunks(columns.max(1)).map(|row| sheet(row, long)).collect();
    let width = rows.iter().map(RgbaImage::width).max().unwrap_or(1);
    let height = rows.iter().map(RgbaImage::height).sum::<u32>() + GAP * (rows.len().max(1) as u32 - 1);
    let mut out = RgbaImage::from_pixel(width, height.max(1), Rgba([96, 96, 96, 255]));
    let mut y = 0;
    for row in &rows {
        image::imageops::overlay(&mut out, row, 0, i64::from(y));
        y += row.height() + GAP;
    }
    out
}

/// What changed between two pictures of one size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    /// The part of the pixels that differ by more than a rounding, 0 to 1.
    pub part: f32,
    /// The mean difference over all pixels, 0 to 1.
    pub mean: f32,
    /// The pixels that differ where the mask says nothing may (0 without a mask).
    pub outside: u64,
}

/// `mask`: white where a change is allowed. Sizes must agree.
pub fn change(before: &RgbaImage, after: &RgbaImage, mask: Option<&RgbaImage>) -> Result<Change, String> {
    if before.dimensions() != after.dimensions() {
        return Err(format!("the sizes differ: {:?} and {:?}", before.dimensions(), after.dimensions()));
    }
    if mask.is_some_and(|m| m.dimensions() != before.dimensions()) {
        return Err("the mask is not the picture's size".into());
    }
    let (mut differ, mut outside, mut sum) = (0u64, 0u64, 0f64);
    for (x, y, a) in before.enumerate_pixels() {
        let b = after.get_pixel(x, y);
        let most = (0..4).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
        sum += f64::from(apart(*a, *b));
        if most > 3 {
            differ += 1;
            if mask.is_some_and(|m| m.get_pixel(x, y)[0] < 128) {
                outside += 1;
            }
        }
    }
    let all = (u64::from(before.width()) * u64::from(before.height())).max(1);
    Ok(Change { part: differ as f32 / all as f32, mean: (sum / all as f64) as f32, outside })
}

/// Where a picture lies in an atlas.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Placed {
    pub name: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// Left, bottom, right, top, 0 to 1 with 0 at the bottom, as UVs are.
    pub uv: [f32; 4],
}

/// Several pictures in one, the smallest power-of-two square they fit in
/// (up to `most`), `padding` pixels around each filled with its own edge so
/// that a smaller mip level does not bleed a neighbour in.
pub fn atlas(pictures: &[(String, RgbaImage)], padding: u32, most: u32) -> Result<(RgbaImage, Vec<Placed>), String> {
    if pictures.is_empty() {
        return Err("no pictures to pack".into());
    }
    let mut order: Vec<usize> = (0..pictures.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((pictures[i].1.height(), pictures[i].1.width())));
    let mut size = 64u32;
    let placed = loop {
        if size > most {
            return Err(format!("the pictures do not fit an atlas of {most}x{most} with {padding} px around each"));
        }
        // Shelves: the tallest first, each row as high as its first picture.
        let (mut x, mut y, mut shelf) = (0u32, 0u32, 0u32);
        let mut places = Vec::new();
        let mut fits = true;
        for &i in &order {
            let (w, h) = (pictures[i].1.width() + 2 * padding, pictures[i].1.height() + 2 * padding);
            if x + w > size {
                x = 0;
                y += shelf;
                shelf = 0;
            }
            if w > size || y + h > size {
                fits = false;
                break;
            }
            places.push((i, x + padding, y + padding));
            x += w;
            shelf = shelf.max(h);
        }
        if fits {
            break places;
        }
        size *= 2;
    };
    let mut out = RgbaImage::new(size, size);
    let mut where_ = Vec::new();
    for (i, x0, y0) in placed {
        let (name, picture) = &pictures[i];
        let (w, h) = picture.dimensions();
        let pad = i64::from(padding);
        for dy in -pad..i64::from(h) + pad {
            for dx in -pad..i64::from(w) + pad {
                let from =
                    picture.get_pixel(dx.clamp(0, i64::from(w) - 1) as u32, dy.clamp(0, i64::from(h) - 1) as u32);
                out.put_pixel((i64::from(x0) + dx) as u32, (i64::from(y0) + dy) as u32, *from);
            }
        }
        let s = size as f32;
        where_.push(Placed {
            name: name.clone(),
            x: x0,
            y: y0,
            width: w,
            height: h,
            uv: [x0 as f32 / s, 1.0 - (y0 + h) as f32 / s, (x0 + w) as f32 / s, 1.0 - y0 as f32 / s],
        });
    }
    where_.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((out, where_))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A surface with no large shape and a light falling across it: noise on a gradient.
    fn lit_noise(w: u32, h: u32) -> RgbaImage {
        let mut seed = 7u32;
        RgbaImage::from_fn(w, h, |x, y| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 24) as f32 / 255.0 * 60.0;
            let light = 60.0 + 100.0 * x as f32 / w as f32 + 40.0 * y as f32 / h as f32;
            let v = (light + noise) as u8;
            Rgba([v, v, (f32::from(v) * 0.8) as u8, 255])
        })
    }

    #[test]
    fn a_seam_is_seen_where_a_light_falls_across_and_gone_once_made_seamless() {
        let lit = lit_noise(128, 128);
        let before = info(&DynamicImage::ImageRgba8(lit.clone()));
        assert!(!before.seamless(), "{}", before.told());
        assert!(before.seams.0.shift > Seam::MOST_SHIFT, "the light across shows as a shift: {:?}", before.seams.0);
        assert!(before.power_of_two() && before.transparent == 0.0);
        let made = seamless(&lit, 0.25);
        let after = info(&DynamicImage::ImageRgba8(made.clone()));
        assert!(after.seamless(), "{}", after.told());
        assert_eq!(made.dimensions(), lit.dimensions());
        // One flat colour repeats without a seam; a hard edge in the middle is no seam either.
        let flat = RgbaImage::from_pixel(64, 64, Rgba([90, 120, 30, 255]));
        assert!(info(&DynamicImage::ImageRgba8(flat)).seamless());
        // Half dark, half light: its edges do not meet.
        let halves =
            RgbaImage::from_fn(
                64,
                64,
                |x, _| if x < 32 { Rgba([20, 20, 20, 255]) } else { Rgba([220, 220, 220, 255]) },
            );
        let halves = info(&DynamicImage::ImageRgba8(halves));
        assert!(!halves.seams.0.hidden() && halves.seams.1.hidden(), "{}", halves.told());
    }

    #[test]
    fn moving_a_picture_by_its_size_changes_nothing_and_a_change_is_counted_under_its_mask() {
        let lit = lit_noise(32, 16);
        assert_eq!(offset(&lit, 32, 16), lit);
        assert_ne!(offset(&lit, 5, 0), lit);
        assert_eq!(offset(&offset(&lit, 5, 3), 27, 13), lit);
        let mut painted = lit.clone();
        for y in 4..8 {
            for x in 4..12 {
                painted.put_pixel(x, y, Rgba([255, 0, 0, 255]));
            }
        }
        let inside = RgbaImage::from_fn(32, 16, |x, y| {
            if (4..12).contains(&x) && (4..8).contains(&y) { Rgba([255; 4]) } else { Rgba([0, 0, 0, 255]) }
        });
        let narrow = RgbaImage::from_fn(32, 16, |x, y| {
            if (4..8).contains(&x) && (4..8).contains(&y) { Rgba([255; 4]) } else { Rgba([0, 0, 0, 255]) }
        });
        assert_eq!(change(&lit, &painted, Some(&inside)).unwrap().outside, 0);
        assert_eq!(change(&lit, &painted, Some(&narrow)).unwrap().outside, 16);
        let all = change(&lit, &painted, None).unwrap();
        assert!((all.part - 32.0 / 512.0).abs() < 1e-6 && all.outside == 0);
        assert!(change(&lit, &lit_noise(8, 8), None).is_err());
    }

    #[test]
    fn an_atlas_holds_each_picture_whole_with_its_edge_around_it() {
        let colour = |c: [u8; 3], w, h| RgbaImage::from_pixel(w, h, Rgba([c[0], c[1], c[2], 255]));
        let pictures = vec![
            ("wood".to_string(), colour([150, 90, 40], 100, 60)),
            ("metal".to_string(), colour([120, 120, 130], 60, 100)),
            ("label".to_string(), colour([250, 250, 250], 30, 30)),
        ];
        let (image, placed) = atlas(&pictures, 4, 4096).unwrap();
        assert_eq!(image.dimensions(), (256, 256), "the smallest power of two they fit");
        assert_eq!(placed.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["label", "metal", "wood"]);
        for (i, a) in placed.iter().enumerate() {
            let source = &pictures.iter().find(|(n, _)| *n == a.name).unwrap().1;
            assert_eq!((a.width, a.height), source.dimensions());
            // Its own colour inside, and in the padding around it.
            assert_eq!(image.get_pixel(a.x, a.y), source.get_pixel(0, 0));
            assert_eq!(image.get_pixel(a.x - 4, a.y - 4), source.get_pixel(0, 0));
            assert_eq!(image.get_pixel(a.x + a.width + 3, a.y + a.height + 3), source.get_pixel(0, 0));
            assert!(a.uv[0] < a.uv[2] && a.uv[1] < a.uv[3] && a.uv.iter().all(|v| (0.0..=1.0).contains(v)));
            for b in &placed[i + 1..] {
                let apart = a.x + a.width + 8 <= b.x
                    || b.x + b.width + 8 <= a.x
                    || a.y + a.height + 8 <= b.y
                    || b.y + b.height + 8 <= a.y;
                assert!(apart, "{a:?} and {b:?} keep their padding apart");
            }
        }
        assert!(atlas(&pictures, 4, 128).is_err());
        assert!(atlas(&[], 4, 128).is_err());
    }

    #[test]
    fn a_flat_height_gives_a_flat_normal_and_a_slope_tilts_it() {
        let flat = normal_map(&RgbaImage::from_pixel(8, 8, Rgba([128, 128, 128, 255])), 2.0);
        assert!(flat.pixels().all(|p| p.0 == [128, 128, 255, 255]));
        // Lighter to the right: the surface rises there, its normal leans left (red below the middle).
        let slope = RgbaImage::from_fn(16, 16, |x, _| Rgba([(x * 16) as u8, (x * 16) as u8, (x * 16) as u8, 255]));
        let n = normal_map(&slope, 2.0);
        assert!(n.get_pixel(8, 8)[0] < 120 && n.get_pixel(8, 8)[1] == 128, "{:?}", n.get_pixel(8, 8));
        assert_eq!(tiled(&slope, 2, 64).dimensions(), (32, 32));
        assert_eq!(sheet(&[slope.clone(), flat], 100).height(), 16);
        assert_eq!(within(&slope, 8).dimensions(), (8, 8));
        // A normal map of a flat surface is sound; one a bake's rays missed half of is not.
        let flat = RgbaImage::from_pixel(8, 8, Rgba([128, 128, 255, 255]));
        assert!(normals_sound(&flat) > 0.999);
        let missed =
            RgbaImage::from_fn(8, 8, |x, _| if x < 4 { Rgba([128, 128, 255, 255]) } else { Rgba([0, 0, 0, 255]) });
        assert!((normals_sound(&missed) - 0.5).abs() < 0.01);
        // A render shows something; a black frame, a flat one and a pink one do not.
        assert!(look(&slope).rendered());
        assert!(!look(&RgbaImage::from_pixel(8, 8, Rgba([0, 0, 0, 255]))).rendered());
        assert!(!look(&flat).rendered());
        let pink =
            RgbaImage::from_fn(8, 8, |x, _| if x < 4 { Rgba([255, 0, 255, 255]) } else { Rgba([40, 90, 40, 255]) });
        assert!(!look(&pink).rendered() && look(&pink).pink > 0.4);
        // Metalness with smoothness in its alpha, as Unity reads it: roughness turned over.
        let metal = RgbaImage::from_pixel(4, 4, Rgba([255, 255, 255, 255]));
        let rough = RgbaImage::from_pixel(2, 2, Rgba([51, 51, 51, 255]));
        let packed = inverted(&channels(&metal, [None, None, None, Some(&rough)]), [false, false, false, true]);
        assert!(packed.pixels().all(|p| p.0 == [255, 255, 255, 204]), "{:?}", packed.get_pixel(0, 0));
        let four = vec![slope.clone(); 4];
        assert_eq!(grid(&four, 2, 100).dimensions(), (16 + 8 + 16, 16 + 8 + 16));
    }
}
