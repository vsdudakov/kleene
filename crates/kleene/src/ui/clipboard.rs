//! The clipboard's text, copied to and pasted from the input; a picture from it (Ctrl+V), or one whose file was
//! dropped on the terminal, as in Claude Code.

use kleene_core::interrupt::Interrupt;
use kleene_core::model::images;
use kleene_core::process;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// How long the system's own program has to give the picture.
const PATIENCE: Duration = Duration::from_secs(10);

/// The marker of the clipboard's picture, its copy kept under `root`; why there is none, in words.
fn picture(root: &Path) -> Result<String, String> {
    let file = tempfile_in_scratch().ok_or("no folder for the clipboard's picture")?;
    let taken = take(&file);
    let kept = match taken {
        Some(path) => images::keep(root, &path).map(|p| p.marker()),
        None => Err(NONE.into()),
    };
    let _ = std::fs::remove_file(&file);
    kept
}

/// Puts `text` in the clipboard: by the system's program, and where that is not the person's own computer (over SSH)
/// or has none, by asking the terminal (OSC 52, written to `out`; not every terminal does it).
pub fn copy(text: &str, out: &mut impl Write) -> std::io::Result<()> {
    if std::env::var_os("SSH_CONNECTION").is_none() && give(text) {
        return Ok(());
    }
    write!(out, "\x1b]52;c;{}\x07", images::base64(text.as_bytes()))?;
    out.flush()
}

/// What the clipboard has for the input.
pub enum Content {
    /// The marker of a picture, kept.
    Picture(String),
    Text(String),
}

/// The clipboard's picture, else its text, else why there is nothing: read on a thread of its own, since the system's
/// programs can be slow to answer.
pub fn read(root: &Path) -> Receiver<Result<Content, String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let root = root.to_path_buf();
    std::thread::spawn(move || {
        let _ = tx.send(match picture(&root) {
            Ok(marker) => Ok(Content::Picture(marker)),
            Err(why) => text().map(Content::Text).ok_or(why),
        });
    });
    rx
}

/// The clipboard's text, when it has one.
fn text() -> Option<String> {
    printed(taker()).filter(|t| !t.is_empty())
}

/// Gives text to the first clipboard program that takes it: whether one did.
fn give(text: &str) -> bool {
    // (Not `process::run`: on Linux the program leaves one behind that holds the clipboard, and it must live on.)
    givers().into_iter().any(|mut cmd| {
        cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        let Ok(mut child) = cmd.spawn() else { return false };
        let written = child.stdin.take().is_some_and(|mut to| to.write_all(text.as_bytes()).is_ok());
        child.wait().is_ok_and(|status| status.success()) && written
    })
}

/// (macOS's programs read and write ASCII alone where no locale says more.)
#[cfg(target_os = "macos")]
fn utf8(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.env("LC_ALL", "en_US.UTF-8");
    cmd
}

/// The programs that take text for the clipboard, in the order to try.
#[cfg(target_os = "macos")]
fn givers() -> Vec<Command> {
    vec![utf8("pbcopy")]
}

/// The program that prints the clipboard's text.
#[cfg(target_os = "macos")]
fn taker() -> Command {
    utf8("pbpaste")
}

/// A PowerShell command that runs `script` with no profile and no prompt.
#[cfg(windows)]
fn powershell(script: &str) -> Command {
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    cmd
}

/// The programs that take text for the clipboard, in the order to try.
#[cfg(windows)]
fn givers() -> Vec<Command> {
    vec![powershell(
        "[Console]::InputEncoding = [Text.Encoding]::UTF8; Set-Clipboard -Value ([Console]::In.ReadToEnd())",
    )]
}

/// The program that prints the clipboard's text.
#[cfg(windows)]
fn taker() -> Command {
    powershell("[Console]::OutputEncoding = [Text.Encoding]::UTF8; [Console]::Out.Write((Get-Clipboard -Raw))")
}

/// The programs that take text for the clipboard, in the order to try: Wayland's, then X11's.
#[cfg(not(any(target_os = "macos", windows)))]
fn givers() -> Vec<Command> {
    let mut xclip = Command::new("xclip");
    xclip.args(["-selection", "clipboard", "-i"]);
    vec![Command::new("wl-copy"), xclip]
}

/// The program that prints the clipboard's text: Wayland's, else X11's.
#[cfg(not(any(target_os = "macos", windows)))]
fn taker() -> Command {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "wl-paste --no-newline 2>/dev/null || xclip -selection clipboard -o 2>/dev/null"]);
    cmd
}

#[cfg(not(target_os = "linux"))]
const NONE: &str = "No picture in the clipboard";
#[cfg(target_os = "linux")]
const NONE: &str = "No picture in the clipboard (it is read by wl-paste or xclip: one of them must be installed)";

/// A file for one reading of the clipboard: its own, as a second reading may begin before the first has ended.
fn tempfile_in_scratch() -> Option<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let nth = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Some(process::scratch()?.join(format!("clipboard-{nth}.png")))
}

/// What the program wrote, to the last line break.
fn printed(cmd: Command) -> Option<String> {
    let out = process::run(cmd, PATIENCE, &Interrupt::default()).ok()?;
    out.success().then_some(out.text)
}

/// What a command printed, without the line ends at its end: none when it failed.
fn said(cmd: Command) -> Option<String> {
    printed(cmd).map(|text| text.trim_end_matches(['\r', '\n']).to_string())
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

/// The clipboard's picture: a copied picture file itself, else the picture saved as PNG in `file`.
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

/// The clipboard's picture saved as PNG in `file`: none when it holds no picture.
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
