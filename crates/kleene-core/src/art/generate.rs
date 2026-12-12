//! Pictures that need a model of their own: one made from words, or changed
//! by them ([`picture`]), and a subject cut from its background ([`cutout`]).
//!
//! Made by Codex's built-in generator under the person's own login, since
//! that is there with nothing to install or pay for apart; or by a command
//! of the person's (`KLEENE_IMAGEGEN`, else the settings' `tools.imagegen`),
//! run through the shell with
//! `KLEENE_PROMPT`, `KLEENE_OUTPUT` (a PNG to write) and `KLEENE_INPUTS`
//! (the pictures to change, one path a line) in its environment.

use crate::interrupt::Interrupt;
use crate::process;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CUTOUT: &str = include_str!("cutout.swift");
const NO_TOOL: &str = "NO_IMAGE_TOOL";

static NAMED: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// Names the person's own generator command from the settings (`tools.imagegen`).
pub fn configure(command: Option<String>) {
    if let Ok(mut named) = NAMED.write() {
        *named = command;
    }
}

fn own_command() -> Option<std::ffi::OsString> {
    std::env::var_os("KLEENE_IMAGEGEN")
        .filter(|c| !c.is_empty())
        .or_else(|| NAMED.read().ok().and_then(|named| named.clone()).map(Into::into))
}

/// Makes the picture `prompt` asks for at `output` (a PNG), from `inputs` when it is a change to them.
pub fn picture(
    prompt: &str,
    inputs: &[PathBuf],
    output: &Path,
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let made = dir.path().join("out.png");
    if let Some(command) = own_command() {
        let mut cmd = std::process::Command::new("sh");
        let listed: Vec<String> = inputs.iter().map(|p| p.display().to_string()).collect();
        cmd.arg("-c").arg(command).current_dir(dir.path());
        cmd.env("KLEENE_PROMPT", prompt).env("KLEENE_OUTPUT", &made).env("KLEENE_INPUTS", listed.join("\n"));
        let out =
            process::run(cmd, timeout, interrupt).map_err(|e| format!("the generator command did not start: {e}"))?;
        if !out.success() {
            return Err(format!("the generator command failed ({}): {}", out.status(), tail(&out.text)));
        }
    } else {
        codex(prompt, inputs, dir.path(), timeout, interrupt)?;
    }
    // (Whatever it wrote, kept as the PNG it is named.)
    let image = super::pixels::open(&made).map_err(|_| "the generator wrote no picture.".to_string())?;
    super::pixels::save(&image.to_rgba8(), output)
}

fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(6)..].join("\n")
}

fn codex(prompt: &str, inputs: &[PathBuf], dir: &Path, timeout: Duration, interrupt: &Interrupt) -> Result<(), String> {
    let mut cmd = std::process::Command::new("codex");
    cmd.args([
        "exec",
        "--json",
        "--sandbox",
        "workspace-write",
        "--skip-git-repo-check",
        "--ephemeral",
        "--color",
        "never",
    ]);
    for input in inputs {
        cmd.arg(format!("--image={}", input.display()));
    }
    let change = if inputs.is_empty() {
        "Make one picture"
    } else {
        "Change the attached picture as asked, keeping everything not asked about as it is. Make one picture"
    };
    cmd.arg(format!(
        "{change} with your built-in image generation tool and save it as out.png in the current directory. \
         Do not draw it with code and do not write any other file. If you have no image generation tool, \
         answer exactly {NO_TOOL} and do nothing else.\n\nThe picture: {prompt}"
    ));
    cmd.current_dir(dir);
    let out = process::run(cmd, timeout, interrupt)
        .map_err(|e| format!("no picture generator: Codex did not start ({e}). Install Codex and sign in, or name a command that makes a picture in settings.json (`tools.imagegen`)."))?;
    if out.ended == process::Ended::TimedOut {
        return Err(format!("the picture was not made in {} s.", timeout.as_secs()));
    }
    if out.text.contains(NO_TOOL) && !dir.join("out.png").is_file() {
        return Err("Codex has no image generation tool under this login. Name a command that makes a picture in settings.json (`tools.imagegen`).".into());
    }
    if !dir.join("out.png").is_file() {
        return Err(format!(
            "Codex made no picture ({}): {}",
            out.status(),
            tail(&out.text).chars().take(600).collect::<String>()
        ));
    }
    Ok(())
}

/// The program that cuts a subject out, built once into the person's cache (macOS).
fn cutter() -> Result<PathBuf, String> {
    if !cfg!(target_os = "macos") {
        return Err("cutting a subject out uses macOS's Vision; on another system use image_generate with the picture as input.".into());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).ok_or("no HOME")?;
    let dir = home.join(".cache/kleene/art");
    let (program, stamp) = (dir.join("cutout"), dir.join("cutout.swift"));
    if program.is_file() && std::fs::read_to_string(&stamp).is_ok_and(|kept| kept == CUTOUT) {
        return Ok(program);
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&stamp);
    let source = dir.join("cutout.build.swift");
    std::fs::write(&source, CUTOUT).map_err(|e| e.to_string())?;
    let built = std::process::Command::new("swiftc")
        .args(["-O", "-suppress-warnings"])
        .arg(&source)
        .arg("-o")
        .arg(&program)
        .output()
        .map_err(|e| format!("swiftc did not start ({e}): xcode-select --install"))?;
    let _ = std::fs::remove_file(&source);
    if !built.status.success() {
        return Err(format!("swiftc failed: {}", tail(&String::from_utf8_lossy(&built.stderr))));
    }
    std::fs::write(&stamp, CUTOUT).map_err(|e| e.to_string())?;
    Ok(program)
}

/// The subject of `input` on a transparent background, at `output` (a PNG).
pub fn cutout(input: &Path, output: &Path, interrupt: &Interrupt) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let made = dir.path().join("out.png");
    let mut cmd = std::process::Command::new(cutter()?);
    cmd.arg(input).arg(&made);
    let out = process::run(cmd, Duration::from_secs(120), interrupt).map_err(|e| e.to_string())?;
    if !out.success() {
        return Err(format!("the subject could not be cut out: {}", tail(&out.text)));
    }
    let image = super::pixels::open(&made)?;
    super::pixels::save(&image.to_rgba8(), output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_of_the_person_s_makes_the_picture_and_its_failure_is_said() {
        // (One test: the variable is the process's.)
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source.png");
        super::super::pixels::save(&image::RgbaImage::from_pixel(4, 2, image::Rgba([9, 8, 7, 255])), &source).unwrap();
        let out = tmp.path().join("deep/made.png");
        // SAFETY: no other test of this crate reads or sets this variable.
        unsafe {
            std::env::set_var(
                "KLEENE_IMAGEGEN",
                "test \"$KLEENE_PROMPT\" = 'a wall' && cp \"$KLEENE_INPUTS\" \"$KLEENE_OUTPUT\"",
            );
        };
        let go = Interrupt::default();
        picture("a wall", std::slice::from_ref(&source), &out, Duration::from_secs(20), &go).unwrap();
        assert_eq!(super::super::pixels::open(&out).unwrap().to_rgba8().dimensions(), (4, 2));
        let failed = picture("a door", &[source], &out, Duration::from_secs(20), &go).unwrap_err();
        unsafe { std::env::remove_var("KLEENE_IMAGEGEN") };
        assert!(failed.starts_with("the generator command failed"), "{failed}");
    }
}
