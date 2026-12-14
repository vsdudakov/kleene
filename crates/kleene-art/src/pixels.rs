//! Work on pictures that needs no model: reading and writing them, their size,
//! transparency and whether they repeat without a seam, whether a baked normal
//! map or a render came out, and sheets of them to look at.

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
