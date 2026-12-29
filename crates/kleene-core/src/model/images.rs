//! Pictures a model is shown. A conversation stays text: a tool that shows
//! a picture keeps a copy the model's provider takes (PNG or JPEG, its long
//! side at most [`LONG_SIDE`]) under the project's `.kleene/images/` and
//! names it in its result with a marker, `[[image:<path>]]`. A model that
//! sees is sent the pictures the last markers name with the conversation;
//! one that does not reads the marker's line and the picture's size.
//!
//! Only a copy kept here is ever shown: a marker that some file's text
//! carries cannot make another file leave this computer.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where the copies are kept, in the project.
pub const KEPT: &str = ".kleene/images";
/// Pixels; a longer picture is made smaller (what providers read it at anyway).
pub const LONG_SIDE: u32 = 1568;
/// A copy larger than this is made smaller too.
const MOST_BYTES: usize = 3_500_000;
/// As many of the latest pictures as go with one request.
pub const SENT: usize = 8;
const OPEN: &str = "[[image:";

#[derive(Debug, PartialEq, Eq)]
pub struct Picture {
    /// The copy the model is sent.
    pub kept: PathBuf,
    /// The picture's own size, before it was made smaller.
    pub width: u32,
    pub height: u32,
    pub format: &'static str,
}

impl Picture {
    /// The marker that stands for the picture in a message's text.
    pub fn marker(&self) -> String {
        format!("{OPEN}{}]]", self.kept.display())
    }
}

/// Whether `path` is named as a picture.
pub fn named(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tga" | "tif" | "tiff" | "heic" | "psd" | "exr" | "hdr"
    )
}

/// What kind of picture the bytes are and its size, from its head.
pub fn kind(bytes: &[u8]) -> Option<(&'static str, u32, u32)> {
    let be = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let le16 = |at: usize| Some(u32::from(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?)));
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("png", be(16)?, be(20)?));
    }
    if bytes.starts_with(b"GIF8") {
        return Some(("gif", le16(6)?, le16(8)?));
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some(("webp", 0, 0));
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        // The frame's head (SOF0..SOF15, but the tables DHT, JPG and DAC) carries the size.
        let mut at = 2;
        while at + 9 < bytes.len() {
            if bytes[at] != 0xff {
                at += 1;
                continue;
            }
            let marker = bytes[at + 1];
            let length = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
            if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
                let side = |i: usize| u32::from(u16::from_be_bytes([bytes[at + i], bytes[at + i + 1]]));
                return Some(("jpeg", side(7), side(5)));
            }
            at += 2 + length.max(2);
        }
        return Some(("jpeg", 0, 0));
    }
    None
}

/// `from` as a PNG or JPEG no longer than [`LONG_SIDE`]: by the system's own converter (macOS), else by kleene where
/// it reads the kind (PNG, JPEG, WebP).
/// Makes the file at `to` with `make`, which writes where it is told: under another name first, so that whoever
/// finds `to` there (another agent keeping the same picture) finds all of it.
fn whole(to: &Path, make: impl FnOnce(&Path) -> bool) -> bool {
    // (A new file of a name nobody could have guessed: a link put there beforehand would be written through.)
    let ext = to.extension().and_then(|e| e.to_str()).unwrap_or_default();
    let dir = to.parent().unwrap_or(Path::new("."));
    let Ok(part) = tempfile::Builder::new().prefix(".part-").suffix(&format!(".{ext}")).tempfile_in(dir) else {
        return false;
    };
    make(part.path()) && part.persist(to).is_ok()
}

/// Converts a picture to `format` at `to`, by `sips` or else by kleene itself: whether it did.
fn converted(from: &Path, to: &Path, format: &str) -> bool {
    by_sips(from, to, format) || by_kleene(from, to, format).is_some()
}

/// Converts a picture with the `image` crate, scaled down to `LONG_SIDE`.
fn by_kleene(from: &Path, to: &Path, format: &str) -> Option<()> {
    let picture = image::ImageReader::open(from).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let long = picture.width().max(picture.height());
    let picture = if long > LONG_SIDE { picture.thumbnail(LONG_SIDE, LONG_SIDE) } else { picture };
    if format == "jpeg" {
        picture.to_rgb8().save_with_format(to, image::ImageFormat::Jpeg).ok()
    } else {
        picture.to_rgba8().save_with_format(to, image::ImageFormat::Png).ok()
    }
}

/// Converts a picture with macOS's `sips`, scaled down to `LONG_SIDE`: whether it did.
fn by_sips(from: &Path, to: &Path, format: &str) -> bool {
    Command::new("sips")
        .args(["-Z", &LONG_SIDE.to_string(), "-s", "format", format])
        .arg(from)
        .arg("--out")
        .arg(to)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Keeps a copy of the picture at `full` for the model, under `root`.
pub fn keep(root: &Path, full: &Path) -> Result<Picture, String> {
    let bytes = std::fs::read(full).map_err(|e| format!("cannot read the picture: {e}"))?;
    let name = format!("{:x}", Sha256::digest(&bytes));
    let dir = root.join(KEPT);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot keep the picture: {e}"))?;
    let found = kind(&bytes);
    let (format, width, height) = found.unwrap_or(("other", 0, 0));
    let as_it_is = matches!(format, "png" | "jpeg")
        && bytes.len() <= MOST_BYTES
        && width.max(height) <= LONG_SIDE
        && width.max(height) > 0;
    if as_it_is {
        let kept = dir.join(format!("{}.{}", &name[..24], if format == "png" { "png" } else { "jpg" }));
        if !kept.exists() {
            whole(&kept, |part| std::fs::write(part, &bytes).is_ok())
                .then_some(())
                .ok_or("cannot keep the picture: its copy could not be written")?;
        }
        return Ok(Picture { kept, width, height, format });
    }
    // (A photograph stays a JPEG: as a PNG it is several times the bytes.)
    let (to, ext) = if format == "jpeg" { ("jpeg", "jpg") } else { ("png", "png") };
    let kept = dir.join(format!("{}.{ext}", &name[..24]));
    if !kept.exists() && !whole(&kept, |part| converted(full, part, to)) {
        return Err(match found {
            Some(_) => "the picture could not be made smaller to show it.".into(),
            None => {
                "not a picture this can show (PNG, JPEG, GIF, WebP; others where macOS's `sips` reads them).".into()
            }
        });
    }
    // (Its own size where its head did not say: of the copy, when that was not made smaller.)
    let (width, height) = if width > 0 {
        (width, height)
    } else {
        std::fs::read(&kept).ok().and_then(|b| kind(&b)).map_or((0, 0), |(_, w, h)| (w, h))
    };
    Ok(Picture { kept, width, height, format })
}

/// Where `text` has the markers of kept pictures, and the copy each names (by its form: the file may be gone).
pub fn markers(text: &str) -> Vec<(std::ops::Range<usize>, PathBuf)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(start) = text[from..].find(OPEN).map(|at| from + at) {
        from = start + OPEN.len();
        let Some(end) = text[from..].find("]]").map(|at| from + at) else { break };
        let path = Path::new(&text[from..end]);
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
        if path.parent().is_some_and(|dir| dir.ends_with(KEPT))
            && path.is_absolute()
            && stem.len() == 24
            && stem.bytes().all(|b| b.is_ascii_hexdigit())
            && matches!(ext, "png" | "jpg")
        {
            found.push((start..end + 2, path.to_path_buf()));
            from = end + 2;
        }
    }
    found
}

/// How the `n`th picture of a message is shown to the person, in its marker's place.
pub fn label(n: usize) -> String {
    format!("[Image #{n}]")
}

/// `text` as the person reads it: each marker as `[Image #1]`.
pub fn readable(text: &str) -> String {
    let mut out = String::new();
    let mut from = 0;
    for (i, (range, _)) in markers(text).into_iter().enumerate() {
        out.push_str(&text[from..range.start]);
        out.push_str(&label(i + 1));
        from = range.end;
    }
    out + &text[from..]
}

/// The kept pictures a tool's result names, in order.
pub fn shown(result: &str) -> Vec<PathBuf> {
    // (A file of its own, not a link: a link so named in a project would send whatever it leads to.)
    let kept = |path: &PathBuf| path.symlink_metadata().is_ok_and(|file| file.is_file());
    markers(result).into_iter().map(|(_, path)| path).filter(kept).collect()
}

/// For each message, the pictures to send with it: those the tools' results
/// and the harness's messages name, the last [`SENT`] of the conversation only.
pub fn of_messages(messages: &[serde_json::Value]) -> Vec<Vec<PathBuf>> {
    let mut all: Vec<Vec<PathBuf>> = messages
        .iter()
        .map(|m| {
            if matches!(m["role"].as_str(), Some("tool" | "user")) {
                shown(m["content"].as_str().unwrap_or_default())
            } else {
                Vec::new()
            }
        })
        .collect();
    let mut left = SENT;
    for pictures in all.iter_mut().rev() {
        let keep = pictures.len().min(left);
        pictures.drain(..pictures.len() - keep);
        left -= keep;
    }
    all
}

/// The media type of a kept picture: JPEG for `.jpg`, else PNG.
pub fn media_type(path: &Path) -> &'static str {
    if path.extension().is_some_and(|e| e == "jpg") { "image/jpeg" } else { "image/png" }
}

/// Bytes as standard base64, padded.
pub fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = u32::from(chunk[0]) << 16
            | u32::from(*chunk.get(1).unwrap_or(&0)) << 8
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A PNG's head: enough to be told and measured.
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend_from_slice(&width.to_be_bytes());
        b.extend_from_slice(&height.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b
    }

    #[test]
    fn a_picture_is_kept_once_and_named_by_a_marker_only_a_kept_one_answers() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::write(root.join("ref.png"), png(640, 480)).unwrap();
        let picture = keep(&root, &root.join("ref.png")).unwrap();
        assert_eq!((picture.width, picture.height, picture.format), (640, 480, "png"));
        assert_eq!(keep(&root, &root.join("ref.png")).unwrap(), picture, "the same bytes, the same copy");
        let result = format!("ref.png: 640x480\n{}", picture.marker());
        assert_eq!(shown(&result), std::slice::from_ref(&picture.kept));
        // A marker naming any other file shows nothing.
        let other = format!("[[image:{}]] [[image:/etc/passwd]] [[image:", root.join("ref.png").display());
        assert!(shown(&other).is_empty());
        assert!(keep(&root, &root.join("nothing.png")).is_err());
        std::fs::write(root.join("notes.png"), "words").unwrap();
        assert!(keep(&root, &root.join("notes.png")).is_err(), "named as a picture and is not one");

        // Not what the model itself wrote, and only the last of a long conversation.
        let mut messages =
            vec![json!({"role": "assistant", "content": result}), json!({"role": "user", "content": result})];
        for _ in 0..SENT {
            messages.push(json!({"role": "tool", "content": result}));
        }
        let sent = of_messages(&messages);
        assert!(sent[0].is_empty() && sent[1].is_empty(), "the model's words, and the oldest picture");
        assert_eq!(sent.iter().map(Vec::len).sum::<usize>(), SENT);
    }

    #[test]
    fn a_marker_reads_as_a_numbered_picture() {
        let at = |c: char| format!("[[image:/p/.kleene/images/{}.png]]", c.to_string().repeat(24));
        let text = format!("{} как {}, не [[image:/etc/a.png]]", at('a'), at('b'));
        assert_eq!(readable(&text), "[Image #1] как [Image #2], не [[image:/etc/a.png]]");
        assert_eq!(readable("no [[image: here"), "no [[image: here");
    }

    #[test]
    fn a_large_picture_is_made_smaller_without_the_systems_converter() {
        let tmp = tempfile::tempdir().unwrap();
        let (from, to) = (tmp.path().join("a.png"), tmp.path().join("b.png"));
        image::RgbaImage::new(LONG_SIDE * 2, 20).save(&from).unwrap();
        by_kleene(&from, &to, "png").unwrap();
        assert_eq!(kind(&std::fs::read(&to).unwrap()), Some(("png", LONG_SIDE, 10)));
    }

    #[test]
    fn kinds_are_told_from_their_heads() {
        assert_eq!(kind(&png(3, 5)), Some(("png", 3, 5)));
        assert_eq!(kind(b"GIF89a\x02\0\x03\0"), Some(("gif", 2, 3)));
        let jpeg = [0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 17, 8, 0, 9, 0, 16, 3, 0, 0];
        assert_eq!(kind(&jpeg), Some(("jpeg", 16, 9)));
        assert_eq!(kind(b"words"), None);
        assert!(named("a/Ref.PNG") && named("t.tga") && !named("a.rs"));
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }
}
