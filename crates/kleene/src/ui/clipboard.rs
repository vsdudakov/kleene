//! A picture from the clipboard (Ctrl+V), or one whose file was dropped on the terminal, as in Claude Code.

use kleene_core::interrupt::Interrupt;
use kleene_core::model::images;
use kleene_core::process;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// How long the system's own program has to give the picture.
const PATIENCE: Duration = Duration::from_secs(10);

/// The marker of the clipboard's picture, its copy kept under `root`; why there is none, in words.
pub fn picture(root: &Path) -> Result<String, String> {
    let file = tempfile_in_scratch().ok_or("no folder for the clipboard's picture")?;
    let taken = take(&file);
    let kept = match taken {
        Some(path) => images::keep(root, &path).map(|p| p.marker()),
        None => Err(NONE.into()),
    };
    let _ = std::fs::remove_file(&file);
    kept
}

#[cfg(not(target_os = "linux"))]
const NONE: &str = "No picture in the clipboard";
#[cfg(target_os = "linux")]
const NONE: &str = "No picture in the clipboard (it is read by wl-paste or xclip: one of them must be installed)";

fn tempfile_in_scratch() -> Option<PathBuf> {
    Some(process::scratch()?.join("clipboard.png"))
}

fn said(cmd: Command) -> Option<String> {
    let out = process::run(cmd, PATIENCE, &Interrupt::default()).ok()?;
    out.success().then(|| out.text.trim_end_matches(['\r', '\n']).to_string())
}

/// The picture's file: the one copied in the file manager, else the clipboard's picture written to `file`.
#[cfg(target_os = "macos")]
fn take(file: &Path) -> Option<PathBuf> {
    let script = |lines: &[&str]| {
        let mut cmd = Command::new("osascript");
        for line in lines {
            cmd.args(["-e", line]);
        }
        cmd
    };
    // (A file copied in Finder has its icon for a picture: its own name comes first.)
    let copied = said(script(&["POSIX path of (the clipboard as «class furl»)"])).map(PathBuf::from);
    if let Some(path) = copied.filter(|p| p.is_file()) {
        return images::named(&path.to_string_lossy()).then_some(path);
    }
    let mut cmd = script(&[
        "on run argv",
        "set found to the clipboard as «class PNGf»",
        "set out to open for access (POSIX file (item 1 of argv)) with write permission",
        "set eof out to 0",
        "write found to out",
        "close access out",
        "end run",
    ]);
    cmd.arg(file);
    said(cmd).map(|_| file.to_path_buf())
}

#[cfg(windows)]
fn take(file: &Path) -> Option<PathBuf> {
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-STA", "-Command"]);
    cmd.arg(
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
         [Console]::OutputEncoding = [Text.Encoding]::UTF8; \
         $c = [Windows.Forms.Clipboard]; \
         if ($c::ContainsFileDropList()) { $c::GetFileDropList()[0]; exit 0 } \
         $p = $c::GetImage(); if (-not $p) { exit 1 } \
         $p.Save($env:KLEENE_PICTURE, [Drawing.Imaging.ImageFormat]::Png); $env:KLEENE_PICTURE",
    );
    cmd.env("KLEENE_PICTURE", file);
    said(cmd).map(PathBuf::from).filter(|p| p.is_file() && images::named(&p.to_string_lossy()))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn take(file: &Path) -> Option<PathBuf> {
    let mut cmd = Command::new("sh");
    cmd.args([
        "-c",
        "wl-paste --no-newline --type image/png > \"$1\" 2>/dev/null && [ -s \"$1\" ] || \
         { xclip -selection clipboard -t image/png -o > \"$1\" 2>/dev/null && [ -s \"$1\" ]; }",
        "sh",
    ]);
    cmd.arg(file);
    said(cmd).map(|_| file.to_path_buf())
}

/// The pictures whose files were dropped on the terminal: it pastes their paths, quoted or with `\` before a space.
/// None when anything else is in `pasted`.
pub fn dropped(pasted: &str) -> Option<Vec<PathBuf>> {
    let picture = |path: &str| {
        let path = Path::new(path);
        (path.is_absolute() && images::named(&path.to_string_lossy()) && path.is_file()).then(|| path.to_path_buf())
    };
    let pasted = pasted.trim();
    if pasted.is_empty() || pasted.lines().count() > 1 {
        return None;
    }
    if let Some(one) = picture(pasted) {
        return Some(vec![one]);
    }
    let files: Vec<PathBuf> = words(pasted).iter().map(|word| picture(word)).collect::<Option<_>>()?;
    (!files.is_empty()).then_some(files)
}

/// `text` in words as a shell reads them.
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let (mut word, mut quote) = (String::new(), None);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, quote) {
            ('\\', None) if !cfg!(windows) => word.extend(chars.next()),
            ('\'' | '"', None) => quote = Some(c),
            (c, Some(q)) if c == q => quote = None,
            (' ', None) => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            _ => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn files_dropped_on_the_terminal_are_told_from_text() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("Screen Shot 1.png"), dir.path().join("b.jpg"));
        for file in [&a, &b, &dir.path().join("notes.txt")] {
            std::fs::write(file, "x").unwrap();
        }
        let escaped = a.display().to_string().replace(' ', "\\ ");
        for pasted in [a.display().to_string(), escaped.clone(), format!("'{}' ", a.display())] {
            assert_eq!(dropped(&pasted), Some(vec![a.clone()]), "{pasted}");
        }
        assert_eq!(dropped(&format!("{escaped} {}", b.display())), Some(vec![a.clone(), b.clone()]));
        for text in
            ["", "\"\"", "'", "b.jpg", "look at this", &format!("see {}", b.display()), &format!("{}\nx", b.display())]
        {
            assert_eq!(dropped(text), None, "{text}");
        }
        assert_eq!(dropped(&dir.path().join("notes.txt").display().to_string()), None);
    }
}
