//! Pictures that need a model of their own: one made from words, or changed
//! by them ([`picture`]), and a subject cut from its background ([`cutout`]).
//!
//! Made by Codex's built-in generator under the person's own login, since
//! that is there with nothing to install or pay for apart; or by a command
//! of the person's (`KLEENE_IMAGEGEN`, else the settings' `tools.imagegen`),
//! run through the shell with
//! `KLEENE_PROMPT`, `KLEENE_OUTPUT` (a PNG to write) and `KLEENE_INPUTS`
//! (the pictures to change, one path a line) in its environment.
//!
//! A 3D model from words or pictures ([`model`]) is made by a command of the
//! person's alone (`KLEENE_MODELGEN`, else `tools.modelgen`), run the same
//! way with a .glb to write as `KLEENE_OUTPUT`: no generator of models comes
//! with a login the person already has.

use kleene_core::Interrupt;
use kleene_core::process;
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

static MODELS: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// Names the person's own command that generates a 3D model, from the settings (`tools.modelgen`).
pub fn configure_models(command: Option<String>) {
    if let Ok(mut named) = MODELS.write() {
        *named = command;
    }
}

/// Makes the 3D model `prompt` asks for at `output` (a .glb), from the pictures `inputs` when it is made of them.
pub fn model(
    prompt: &str,
    inputs: &[PathBuf],
    output: &Path,
    timeout: Duration,
    interrupt: &Interrupt,
) -> Result<(), String> {
    let command = std::env::var_os("KLEENE_MODELGEN")
        .filter(|c| !c.is_empty())
        .or_else(|| MODELS.read().ok().and_then(|named| named.clone()).map(Into::into))
        .ok_or(
            "No generator of 3D models is set: name a command of yours in settings.json (`tools.modelgen`) or in \
             KLEENE_MODELGEN. It is run through the shell with KLEENE_PROMPT, KLEENE_INPUTS (pictures, one path a \
             line) and KLEENE_OUTPUT (the .glb to write) in its environment. Until then, build the model in Blender.",
        )?;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let made = dir.path().join("out.glb");
    let mut cmd = std::process::Command::new("sh");
    let listed: Vec<String> = inputs.iter().map(|p| p.display().to_string()).collect();
    cmd.arg("-c").arg(command).current_dir(dir.path());
    cmd.env("KLEENE_PROMPT", prompt).env("KLEENE_OUTPUT", &made).env("KLEENE_INPUTS", listed.join("\n"));
    let out = process::run(cmd, timeout, interrupt).map_err(|e| format!("the generator command did not start: {e}"))?;
    if out.ended == process::Ended::TimedOut {
        return Err(format!("the model was not made in {} s.", timeout.as_secs()));
    }
    if !out.success() {
        return Err(format!("the generator command failed ({}): {}", out.status(), tail(&out.text)));
    }
    if !made.is_file() {
        return Err(format!("the generator command wrote no model at $KLEENE_OUTPUT: {}", tail(&out.text)));
    }
    if let Some(folder) = output.parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    std::fs::copy(&made, output).map(|_| ()).map_err(|e| e.to_string())
}

/// The person's own generator command: `KLEENE_IMAGEGEN`, else the one named to kleene.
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
    super::pixels::save_texture(&image.to_rgba8(), output)
}

/// The last six lines that say something: what a failed command printed.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(6)..].join("\n")
}

/// Has Codex make the picture, as `out.png` in `dir`.
///
/// # Errors
///
/// When Codex does not start, has no image tool, makes no picture, or does not end in `timeout`.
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
    let home = kleene_core::home().map(PathBuf::from).ok_or("no HOME")?;
    let dir = home.join(".cache/kleene/art");
    let (program, stamp) = (dir.join("cutout"), dir.join("cutout.swift"));
    if program.is_file() && std::fs::read_to_string(&stamp).is_ok_and(|kept| kept == CUTOUT) {
        return Ok(program);
    }
    built(&dir, |source, program| {
        let made = std::process::Command::new("swiftc")
            .args(["-O", "-suppress-warnings"])
            .arg(source)
            .arg("-o")
            .arg(program)
            .output()
            .map_err(|e| format!("swiftc did not start ({e}): xcode-select --install"))?;
        if !made.status.success() {
            return Err(format!("swiftc failed: {}", tail(&String::from_utf8_lossy(&made.stderr))));
        }
        Ok(())
    })
}

/// The program `compile` makes of the source, put in `dir` as `cutout` with the source it was made
/// from beside it. Built in a folder of its own and moved into place whole: two calls at once shared
/// one source file and one program file, so the first deleted the source the second was compiling
/// ("swiftc failed"), or a half-written program was taken as ready.
fn built(dir: &Path, compile: impl FnOnce(&Path, &Path) -> Result<(), String>) -> Result<PathBuf, String> {
    let (program, stamp) = (dir.join("cutout"), dir.join("cutout.swift"));
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let own = tempfile::Builder::new().prefix("cutout.build.").tempdir_in(dir).map_err(|e| e.to_string())?;
    let (source, made) = (own.path().join("cutout.build.swift"), own.path().join("cutout"));
    std::fs::write(&source, CUTOUT).map_err(|e| e.to_string())?;
    compile(&source, &made)?;
    // (The program first and the stamp after it: a stamp is only ever beside a whole program.)
    std::fs::rename(&made, &program).map_err(|e| e.to_string())?;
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
        let made = super::super::pixels::open(&out).unwrap();
        assert_eq!(made.to_rgba8().dimensions(), (4, 2));
        assert_eq!(made.color(), image::ColorType::Rgb8, "opaque: written without the channel of transparency");
        let failed = picture("a door", &[source], &out, Duration::from_secs(20), &go).unwrap_err();
        unsafe { std::env::remove_var("KLEENE_IMAGEGEN") };
        assert!(failed.starts_with("the generator command failed"), "{failed}");
    }

    #[test]
    fn a_command_of_the_person_s_makes_the_model_and_with_none_it_is_said_how_to_name_one() {
        // (One test: the variable is the process's.)
        let tmp = tempfile::tempdir().unwrap();
        let photo = tmp.path().join("chair.png");
        std::fs::write(&photo, "a picture").unwrap();
        let out = tmp.path().join("deep/chair.glb");
        let go = Interrupt::default();
        let none = model("a chair", &[], &out, Duration::from_secs(20), &go).unwrap_err();
        assert!(none.contains("tools.modelgen") && none.contains("KLEENE_OUTPUT"), "{none}");
        // SAFETY: no other test of this crate reads or sets this variable.
        unsafe {
            std::env::set_var(
                "KLEENE_MODELGEN",
                "test \"$KLEENE_PROMPT\" = 'a chair' && cp \"$KLEENE_INPUTS\" \"$KLEENE_OUTPUT\"",
            );
        };
        model("a chair", std::slice::from_ref(&photo), &out, Duration::from_secs(20), &go).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "a picture");
        let failed = model("a table", std::slice::from_ref(&photo), &out, Duration::from_secs(20), &go).unwrap_err();
        unsafe { std::env::set_var("KLEENE_MODELGEN", "true") };
        let nothing = model("a chair", &[photo], &out, Duration::from_secs(20), &go).unwrap_err();
        unsafe { std::env::remove_var("KLEENE_MODELGEN") };
        assert!(failed.starts_with("the generator command failed"), "{failed}");
        assert!(nothing.starts_with("the generator command wrote no model"), "{nothing}");
    }

    #[test]
    fn the_cutter_built_by_several_calls_at_once_is_whole_for_each() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("art");
        // (In place of swiftc: the source copied in two halves, slowly, as a compiler writes its program.)
        let compile = |source: &Path, program: &Path| {
            use std::io::Write;
            let text = std::fs::read(source).map_err(|e| format!("the source is gone: {e}"))?;
            let (first, second) = text.split_at(text.len() / 2);
            let mut file = std::fs::File::create(program).map_err(|e| e.to_string())?;
            file.write_all(first).map_err(|e| e.to_string())?;
            std::thread::sleep(Duration::from_millis(30));
            std::fs::read(source).map_err(|e| format!("the source is gone: {e}"))?;
            file.write_all(second).map_err(|e| e.to_string())
        };
        std::thread::scope(|scope| {
            let calls: Vec<_> = (0..6)
                .map(|at| {
                    let dir = &dir;
                    scope.spawn(move || {
                        std::thread::sleep(Duration::from_millis(at * 10));
                        let program = built(dir, compile)?;
                        // (Whenever a call has its program, the program is all there.)
                        std::fs::read_to_string(&program).map(|made| made == CUTOUT).map_err(|e| e.to_string())
                    })
                })
                .collect();
            for call in calls {
                assert_eq!(call.join().unwrap(), Ok(true));
            }
        });
        assert_eq!(std::fs::read_to_string(dir.join("cutout.swift")).unwrap(), CUTOUT);
        let mut left: Vec<_> =
            std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["cutout", "cutout.swift"], "nothing of a build is left behind");
    }
}
