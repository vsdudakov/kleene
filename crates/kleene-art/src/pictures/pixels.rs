//! Work on pictures that needs no model: reading and writing them, their size,
//! transparency and whether they repeat without a seam, whether a baked normal
//! map or a render came out, and sheets of them to look at.

use image::imageops::FilterType;
use image::{DynamicImage, Rgba, RgbaImage};
use std::path::Path;

/// Opens a picture file.
///
/// # Errors
///
/// When it is not a picture that reads.
pub fn open(path: &Path) -> Result<DynamicImage, String> {
    image::open(path).map_err(|e| format!("cannot open the picture: {e}"))
}

/// Writes a picture, making its folder; a JPEG without its transparency.
///
/// # Errors
///
/// When the folder or the file cannot be written.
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

/// [`save`], without the channel of transparency when every pixel is opaque: a texture that has one is imported
/// as cut out.
pub fn save_texture(image: &RgbaImage, path: &Path) -> Result<(), String> {
    if image.pixels().any(|pixel| pixel[3] != 255) {
        return save(image, path);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let plain = DynamicImage::ImageRgba8(image.clone()).to_rgb8();
    plain.save(path).map_err(|e| format!("cannot write the picture: {e}"))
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

    /// Whether the seam is not seen: within both limits.
    pub fn hidden(&self) -> bool {
        self.step <= Self::MOST_STEP && self.shift <= Self::MOST_SHIFT
    }
}

/// How far the colours of two pixels are apart, 0 to 1; alpha is not counted.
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
    /// Whether both sides are powers of two.
    pub fn power_of_two(&self) -> bool {
        self.width.is_power_of_two() && self.height.is_power_of_two()
    }

    /// Whether it repeats both ways with no seam seen.
    pub fn seamless(&self) -> bool {
        self.seams.0.hidden() && self.seams.1.hidden()
    }

    /// The picture's size, transparency and seams, for the model.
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

/// Measures a picture: its size, its transparency, its seams.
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

/// Measures what a render shows: how its lightness varies, and how much of it is pink or black.
pub fn look(image: &RgbaImage) -> Look {
    let count = (image.width() as f32 * image.height() as f32).max(1.0);
    let light = |p: &Rgba<u8>| (0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])) / 255.0;
    let mean = image.pixels().map(light).sum::<f32>() / count;
    let spread = (image.pixels().map(|p| (light(p) - mean).powi(2)).sum::<f32>() / count).sqrt();
    let pink = image.pixels().filter(|p| p[0] > 200 && p[1] < 80 && p[2] > 200).count() as f32 / count;
    let dark = image.pixels().filter(|p| light(p) < 0.03).count() as f32 / count;
    Look { spread, pink, dark }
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

/// An unwrap drawn: the UV square of `side` px, white, each face's edges in ink where they lie in it (V up, as
/// a texture is seen), and what the faces cover tinted. What leaves the square is not drawn.
pub fn unwrap(faces: &[Vec<[f64; 2]>], side: u32) -> RgbaImage {
    let mut paper = RgbaImage::from_pixel(side, side, Rgba([255, 255, 255, 255]));
    let at = |[u, v]: [f64; 2]| (u * f64::from(side - 1), (1.0 - v) * f64::from(side - 1));
    let mut put = |x: f64, y: f64, ink: Rgba<u8>| {
        if x >= 0.0 && y >= 0.0 && x < f64::from(side) && y < f64::from(side) {
            paper.put_pixel(x as u32, y as u32, ink);
        }
    };
    // (Covered first, by the rows each face crosses; then the edges over it.)
    for face in faces {
        let corners: Vec<(f64, f64)> = face.iter().map(|c| at(*c)).collect();
        let (low, high) = corners.iter().fold((f64::MAX, f64::MIN), |(l, h), c| (l.min(c.1), h.max(c.1)));
        for row in (low.max(0.0) as u32)..=(high.min(f64::from(side - 1)).max(0.0) as u32) {
            let y = f64::from(row) + 0.5;
            let mut crossed: Vec<f64> = (0..corners.len())
                .filter_map(|i| {
                    let (a, b) = (corners[i], corners[(i + 1) % corners.len()]);
                    ((a.1 <= y) != (b.1 <= y)).then(|| a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0))
                })
                .collect();
            crossed.sort_by(f64::total_cmp);
            for pair in crossed.as_chunks::<2>().0 {
                for x in (pair[0].max(0.0) as u32)..=(pair[1].min(f64::from(side - 1)).max(0.0) as u32) {
                    put(f64::from(x), f64::from(row), Rgba([214, 228, 245, 255]));
                }
            }
        }
    }
    for face in faces {
        for i in 0..face.len() {
            let (a, b) = (at(face[i]), at(face[(i + 1) % face.len()]));
            let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0);
            // (A corner far off the square, as a broken unwrap has, would be walked to pixel by pixel.)
            if !steps.is_finite() || steps > f64::from(side) * 16.0 {
                continue;
            }
            for step in 0..=(steps as u32) {
                let t = f64::from(step) / steps;
                put(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, Rgba([40, 60, 90, 255]));
            }
        }
    }
    paper
}

/// Where a picture's subject is: what is not transparent, or, in a picture with no transparency, what is unlike
/// its corners (a photograph on a plain ground, a drawing on paper). White on black.
pub fn subject(image: &RgbaImage) -> image::GrayImage {
    let (w, h) = image.dimensions();
    let clear = image.pixels().any(|p| p[3] < 128);
    let corners =
        [(0, 0), (w.saturating_sub(1), 0), (0, h.saturating_sub(1)), (w.saturating_sub(1), h.saturating_sub(1))];
    let ground: Vec<Rgba<u8>> = corners.iter().map(|(x, y)| *image.get_pixel(*x, *y)).collect();
    image::GrayImage::from_fn(w, h, |x, y| {
        let pixel = image.get_pixel(x, y);
        let there = if clear { pixel[3] >= 128 } else { ground.iter().all(|g| apart(*pixel, *g) > 0.12) };
        image::Luma([if there { 255 } else { 0 }])
    })
}

/// A subject (white on black) cut to its own edges and laid in the middle of a square of `side`, as large as fits:
/// two subjects so laid are compared by their shapes, whatever the size and place of each in its picture. None
/// with no subject.
pub fn framed(mask: &image::GrayImage, side: u32) -> Option<image::GrayImage> {
    let lit: Vec<(u32, u32)> = mask.enumerate_pixels().filter(|(_, _, p)| p[0] > 127).map(|(x, y, _)| (x, y)).collect();
    let (x0, x1) = (lit.iter().map(|p| p.0).min()?, lit.iter().map(|p| p.0).max()?);
    let (y0, y1) = (lit.iter().map(|p| p.1).min()?, lit.iter().map(|p| p.1).max()?);
    let cut = image::imageops::crop_imm(mask, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image();
    let scale = f64::from(side) / f64::from(cut.width().max(cut.height()));
    let (w, h) = (((f64::from(cut.width()) * scale) as u32).max(1), ((f64::from(cut.height()) * scale) as u32).max(1));
    let sized = image::imageops::resize(&cut, w, h, image::imageops::FilterType::Triangle);
    let mut square = image::GrayImage::new(side, side);
    image::imageops::overlay(&mut square, &sized, i64::from((side - w) / 2), i64::from((side - h) / 2));
    Some(square)
}

/// Two subjects laid over each other: the part they share of what either covers, and a picture of it: grey where
/// both are, blue where the first alone is, red where the second alone is.
pub fn over(first: &image::GrayImage, second: &image::GrayImage) -> (f32, RgbaImage) {
    let (mut both, mut either) = (0u32, 0u32);
    let shown = RgbaImage::from_fn(first.width().min(second.width()), first.height().min(second.height()), |x, y| {
        let (a, b) = (first.get_pixel(x, y)[0] > 127, second.get_pixel(x, y)[0] > 127);
        both += u32::from(a && b);
        either += u32::from(a || b);
        Rgba(match (a, b) {
            (true, true) => [150, 150, 150, 255],
            (true, false) => [50, 110, 235, 255],
            (false, true) => [235, 70, 55, 255],
            (false, false) => [255, 255, 255, 255],
        })
    });
    (if either == 0 { 1.0 } else { both as f32 / either as f32 }, shown)
}

/// How wide a subject is for its height.
pub fn wide(mask: &image::GrayImage) -> Option<f64> {
    let lit: Vec<(u32, u32)> = mask.enumerate_pixels().filter(|(_, _, p)| p[0] > 127).map(|(x, y, _)| (x, y)).collect();
    let width = lit.iter().map(|p| p.0).max()? - lit.iter().map(|p| p.0).min()? + 1;
    let height = lit.iter().map(|p| p.1).max()? - lit.iter().map(|p| p.1).min()? + 1;
    Some(f64::from(width) / f64::from(height))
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
    fn an_unwrap_is_drawn_and_two_shapes_are_laid_over_each_other() {
        // (One face on the left half of the square: half of the picture is covered, its edge inked.)
        let drawn = unwrap(&[vec![[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]]], 64);
        assert_eq!(*drawn.get_pixel(10, 30), Rgba([214, 228, 245, 255]));
        assert_eq!(*drawn.get_pixel(50, 30), Rgba([255, 255, 255, 255]));
        assert_eq!(*drawn.get_pixel(0, 30), Rgba([40, 60, 90, 255]));
        // (A subject on a plain ground and one on a transparent one are found alike.)
        let mut photo = RgbaImage::from_pixel(40, 40, Rgba([240, 240, 240, 255]));
        let mut cut = RgbaImage::from_pixel(80, 80, Rgba([0, 0, 0, 0]));
        for y in 10..30 {
            for x in 15..25 {
                photo.put_pixel(x, y, Rgba([30, 60, 20, 255]));
                cut.put_pixel(x * 2, y * 2, Rgba([200, 10, 10, 255]));
                cut.put_pixel(x * 2 + 1, y * 2 + 1, Rgba([200, 10, 10, 255]));
                cut.put_pixel(x * 2 + 1, y * 2, Rgba([200, 10, 10, 255]));
                cut.put_pixel(x * 2, y * 2 + 1, Rgba([200, 10, 10, 255]));
            }
        }
        let (a, b) = (subject(&photo), subject(&cut));
        assert_eq!(wide(&a).map(|w| (w * 100.0).round()), Some(50.0));
        let (same, _) = over(&framed(&a, 64).unwrap(), &framed(&b, 64).unwrap());
        assert!(same > 0.97, "the same shape at another size and place: {same}");
        // (A square against it: half as wide again as it is high.)
        let square = image::GrayImage::from_fn(40, 40, |x, y| {
            image::Luma([if (10..30).contains(&x) && (10..30).contains(&y) { 255 } else { 0 }])
        });
        let (unlike, laid) = over(&framed(&a, 64).unwrap(), &framed(&square, 64).unwrap());
        assert!((0.45..0.55).contains(&unlike), "{unlike}");
        assert_eq!(*laid.get_pixel(2, 32), Rgba([235, 70, 55, 255]), "red: in the second alone");
        assert!(framed(&image::GrayImage::new(8, 8), 64).is_none(), "nothing to frame");
    }

    #[test]
    fn a_seam_is_told_a_bake_s_missed_rays_and_a_failed_render_are_seen_and_pictures_are_laid_out() {
        let lit = lit_noise(128, 128);
        let told = info(&DynamicImage::ImageRgba8(lit.clone()));
        assert!(!told.seamless(), "{}", told.told());
        assert!(told.seams.0.shift > Seam::MOST_SHIFT, "the light across shows as a shift: {:?}", told.seams.0);
        assert!(told.power_of_two() && told.transparent == 0.0);
        // One flat colour repeats without a seam.
        let flat = RgbaImage::from_pixel(64, 64, Rgba([90, 120, 30, 255]));
        assert!(info(&DynamicImage::ImageRgba8(flat)).seamless());
        let slope = RgbaImage::from_fn(16, 16, |x, _| Rgba([(x * 16) as u8, (x * 16) as u8, (x * 16) as u8, 255]));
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
        assert_eq!(sheet(&[slope.clone(), flat], 100).height(), 16);
        let four = vec![slope.clone(); 4];
        assert_eq!(grid(&four, 2, 100).dimensions(), (16 + 8 + 16, 16 + 8 + 16));
    }
}
