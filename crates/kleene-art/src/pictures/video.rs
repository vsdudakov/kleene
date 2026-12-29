//! A rendered video measured and shown: its size, length and frames, read
//! with `ffprobe` and `ffmpeg` (a fly-through is accepted on these).

use kleene_core::Interrupt;
use kleene_core::process;
use std::path::Path;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub width: u32,
    pub height: u32,
    pub seconds: f64,
    pub fps: f64,
}

/// Whether the path is named as a video.
pub fn is_video(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm" | "avi")
}

/// Runs one of ffmpeg's tools; what it printed.
///
/// # Errors
///
/// When the tool is not installed, or cannot read the video.
fn tool(name: &str, args: &[&std::ffi::OsStr], interrupt: &Interrupt) -> Result<String, String> {
    let mut cmd = std::process::Command::new(name);
    cmd.args(args);
    let out = process::run(cmd, WAIT, interrupt)
        .map_err(|_| format!("`{name}` was not found: a video is measured with ffmpeg's tools (install ffmpeg)."))?;
    if out.success() { Ok(out.text) } else { Err(format!("{name} could not read the video: {}", out.text.trim())) }
}

/// A frame rate as ffprobe writes it: `30/1`, `24000/1001`.
fn rate(text: &str) -> f64 {
    let (over, under) = text.split_once('/').unwrap_or((text, "1"));
    let (over, under): (f64, f64) = (over.parse().unwrap_or(0.0), under.parse().unwrap_or(1.0));
    if under == 0.0 { 0.0 } else { over / under }
}

/// The clip `ffprobe` described, from its JSON.
///
/// # Errors
///
/// When the answer does not read, or names no video in the file.
fn read(said: &str) -> Result<Clip, String> {
    let json = said.find('{').map(|at| &said[at..]).unwrap_or_default();
    let doc: serde_json::Value = serde_json::from_str(json).map_err(|_| "ffprobe's answer does not read")?;
    let stream = &doc["streams"][0];
    let number = |value: &serde_json::Value| value.as_u64().and_then(|n| u32::try_from(n).ok());
    let (Some(width), Some(height)) = (number(&stream["width"]), number(&stream["height"])) else {
        return Err("the file has no video in it".into());
    };
    let seconds = |value: &serde_json::Value| value.as_str().and_then(|s| s.parse::<f64>().ok());
    Ok(Clip {
        width,
        height,
        seconds: seconds(&doc["format"]["duration"]).or_else(|| seconds(&stream["duration"])).unwrap_or(0.0),
        fps: rate(stream["r_frame_rate"].as_str().unwrap_or("0")),
    })
}

/// A video's size, length and frame rate, as `ffprobe` measures them.
///
/// # Errors
///
/// When `ffprobe` is not installed, or the file has no video.
pub fn measure(path: &Path, interrupt: &Interrupt) -> Result<Clip, String> {
    let args: [&std::ffi::OsStr; 9] = [
        "-v".as_ref(),
        "error".as_ref(),
        "-select_streams".as_ref(),
        "v:0".as_ref(),
        "-show_entries".as_ref(),
        "stream=width,height,r_frame_rate,duration:format=duration".as_ref(),
        "-of".as_ref(),
        "json".as_ref(),
        path.as_os_str(),
    ];
    read(&tool("ffprobe", &args, interrupt)?)
}

/// `count` frames of it, evenly along its length.
pub fn frames(path: &Path, clip: &Clip, count: u32, interrupt: &Interrupt) -> Result<Vec<image::RgbaImage>, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut found = Vec::new();
    for i in 0..count {
        let at = format!("{:.3}", clip.seconds * (f64::from(i) + 0.5) / f64::from(count));
        let out = dir.path().join(format!("{i}.png"));
        let args: [&std::ffi::OsStr; 10] = [
            "-v".as_ref(),
            "error".as_ref(),
            "-y".as_ref(),
            "-ss".as_ref(),
            at.as_ref(),
            "-i".as_ref(),
            path.as_os_str(),
            "-frames:v".as_ref(),
            "1".as_ref(),
            out.as_os_str(),
        ];
        tool("ffmpeg", &args, interrupt)?;
        found.push(super::pixels::open(&out)?.to_rgba8());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_is_told_by_its_name_and_read_from_ffprobe_s_answer() {
        assert!(is_video("out/fly.MP4") && !is_video("out/fly.png"));
        let said = r#"{"streams": [{"width": 1920, "height": 1080, "r_frame_rate": "24000/1001"}], "format": {"duration": "6.5"}}"#;
        let clip = read(said).unwrap();
        assert_eq!((clip.width, clip.height, clip.seconds), (1920, 1080, 6.5));
        assert!((clip.fps - 23.976).abs() < 0.001);
        assert!(read(r#"{"streams": []}"#).is_err());
        assert!(read("no such file").is_err());
    }
}
