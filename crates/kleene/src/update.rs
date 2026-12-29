//! Whether a newer kleene is out, and how to get it the way this one was installed.
//!
//! At the terminal's start, at most once a day, kleene asks GitHub for its latest release (one request, nothing
//! about the person in it) and keeps the answer in `~/.config/kleene/update.json`. `"update_check": false` in the
//! settings or `KLEENE_NO_UPDATE_CHECK=1` turns it off; `kleene run` never asks.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LATEST: &str = "https://api.github.com/repos/vsdudakov/kleene/releases/latest";
const DAY: u64 = 24 * 60 * 60;

/// This kleene's version.
pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `x.y.z` as numbers; a `v` before it and anything after a `-` or `+` left out.
fn parse(version: &str) -> Option<(u64, u64, u64)> {
    let version = version.trim().trim_start_matches('v');
    let core = version.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    Some((parts.next()??, parts.next().flatten().unwrap_or(0), parts.next().flatten().unwrap_or(0)))
}

/// `latest`, when it is newer than `current`.
pub fn newer(latest: &str, current: &str) -> Option<String> {
    let (l, c) = (parse(latest)?, parse(current)?);
    (l > c).then(|| latest.trim().trim_start_matches('v').to_string())
}

/// The latest release's version: the one kept from today (unless `fresh`, as `/update` asks, or it is older than
/// this kleene, kept before this one was installed), else asked of GitHub (and kept). `None` when it cannot be
/// known now.
pub fn latest(config_dir: &Path, fresh: bool) -> Option<String> {
    let kept = config_dir.join("update.json");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Some((at, version)) = read_kept(&kept)
        && !fresh
        && still_so(at, &version, now)
    {
        return Some(version);
    }
    let answer: serde_json::Value = ureq::get(LATEST)
        .set("User-Agent", &format!("kleene/{}", current()))
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(5))
        .call()
        .ok()?
        .into_json()
        .ok()?;
    let version = answer["tag_name"].as_str()?.trim_start_matches('v').to_string();
    keep(&kept, now, &version);
    Some(version)
}

/// Whether a kept answer still holds: from the last day, and not older than this kleene.
fn still_so(at: u64, version: &str, now: u64) -> bool {
    now.saturating_sub(at) < DAY && newer(current(), version).is_none()
}

/// The kept answer: when it was asked, and the latest version; `None` when no file reads so.
fn read_kept(file: &Path) -> Option<(u64, String)> {
    let value: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    Some((value["checked"].as_u64()?, value["latest"].as_str()?.to_string()))
}

/// Kept whole or not at all: written to a file of this process's own, then renamed over the old one (two kleene
/// at once each write a whole answer).
fn keep(file: &Path, at: u64, version: &str) {
    let Some(dir) = file.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    let new = dir.join(format!("update.json.{}", std::process::id()));
    let text = serde_json::json!({"checked": at, "latest": version}).to_string();
    if std::fs::write(&new, text).is_ok() && std::fs::rename(&new, file).is_err() {
        let _ = std::fs::remove_file(&new);
    }
}

/// How this kleene was installed, by where its program is.
#[derive(Debug, PartialEq, Eq)]
pub enum Installed {
    Homebrew,
    Apt,
    Dnf,
    Scoop,
    Cargo,
    /// The Windows installer, or a program put somewhere by hand: no command updates it.
    ByHand,
}

impl Installed {
    /// This kleene's way, from the path of its program.
    pub fn here() -> Installed {
        let exe = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok()).unwrap_or_default();
        let packaged = |db: &str| Path::new(db).exists();
        Installed::of(&exe, packaged("/var/lib/dpkg/info/kleene.list"), packaged("/usr/bin/rpm"))
    }

    /// The way of a program at `exe`; `/usr/bin/kleene` is apt's or dnf's by which of them is there.
    fn of(exe: &Path, in_dpkg: bool, has_rpm: bool) -> Installed {
        let path = exe.to_string_lossy().replace('\\', "/").to_lowercase();
        if path.contains("/cellar/") || path.contains("/homebrew/") || path.contains("/linuxbrew/") {
            Installed::Homebrew
        } else if path.contains("/scoop/") {
            Installed::Scoop
        } else if path.contains("/.cargo/bin/") {
            Installed::Cargo
        } else if path == "/usr/bin/kleene" && in_dpkg {
            Installed::Apt
        } else if path == "/usr/bin/kleene" && has_rpm {
            Installed::Dnf
        } else {
            Installed::ByHand
        }
    }

    /// The command that updates it; `None` for one installed by hand.
    pub fn command(&self) -> Option<&'static str> {
        Some(match self {
            Installed::Homebrew => "brew update && brew upgrade kleene",
            Installed::Apt => "sudo apt update && sudo apt install --only-upgrade kleene",
            Installed::Dnf => "sudo dnf upgrade --refresh kleene",
            Installed::Scoop => "scoop update kleene",
            Installed::Cargo => "cargo install --git https://github.com/vsdudakov/kleene --locked --force kleene",
            Installed::ByHand => return None,
        })
    }

    /// Whether the command can run while this kleene runs: Windows does not replace a program in use.
    pub fn runs_here(&self) -> bool {
        !cfg!(windows) && self.command().is_some()
    }
}

/// How an update's command ended.
pub enum Outcome {
    /// The `kleene` the shell finds is the version asked for.
    Installed,
    /// The command ended well, but `kleene --version` says this instead (`nothing` when it says none).
    NotYet(String),
    /// The command failed: how it ended.
    Ended(String),
    /// The command could not be run.
    NotStarted(String),
}

/// Runs `command` at the terminal (where `sudo` can ask for the password), then asks the `kleene` the shell finds
/// which version it is: a package manager may end well and change nothing, its repository not having `version`
/// yet.
pub fn apply(command: &str, version: &str) -> Outcome {
    match std::process::Command::new("sh").arg("-c").arg(command).status() {
        Ok(status) if status.success() => {
            let says = std::process::Command::new("sh")
                .args(["-c", "kleene --version"])
                .output()
                .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
                .unwrap_or_default();
            if says.split_whitespace().any(|word| word == version) {
                Outcome::Installed
            } else {
                Outcome::NotYet(if says.is_empty() { "nothing".into() } else { says })
            }
        }
        Ok(status) => Outcome::Ended(status.to_string()),
        Err(e) => Outcome::NotStarted(e.to_string()),
    }
}

/// What the kleene just installed is started with, once this one has ended: set by `/update`.
static AGAIN: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// The arguments this kleene was started with (`args`), to continue the conversation `chat` and no other.
fn again(args: impl IntoIterator<Item = String>, chat: Option<&str>) -> Vec<String> {
    let mut kept = Vec::new();
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-c" | "--continue" => {}
            // (Its id is optional: the word after it is one unless it is an option.)
            "-r" | "--resume" => {
                args.next_if(|next| !next.starts_with('-'));
            }
            // (The id joined to it: `--resume=9-1`, `-r9-1`.)
            _ if arg.starts_with("--resume=") || (arg.starts_with("-r") && !arg.starts_with("--")) => {}
            _ => kept.push(arg),
        }
    }
    if let Some(id) = chat {
        kept.extend(["--resume".to_string(), id.to_string()]);
    }
    kept
}

/// Has the updated kleene started in this one's place when it ends, in the conversation `chat`.
pub fn start_again_with(chat: Option<&str>) {
    let _ = AGAIN.set(again(std::env::args().skip(1), chat));
}

/// Starts the updated kleene in this one's place, when `/update` asked for it: the `kleene` the shell finds, as
/// the update was checked. Returns when nothing was asked, or it could not start.
pub fn start_again() {
    #[cfg(unix)]
    if let Some(args) = AGAIN.get() {
        let failed = std::os::unix::process::CommandExt::exec(std::process::Command::new("kleene").args(args));
        eprintln!("kleene: the updated kleene did not start ({failed}): run `kleene` again.");
    }
}

/// Where to download it by hand.
pub const RELEASES: &str = "https://github.com/vsdudakov/kleene/releases/latest";

/// Whether the person turned the check off.
pub fn turned_off(settings: &[PathBuf]) -> bool {
    std::env::var("KLEENE_NO_UPDATE_CHECK").is_ok_and(|v| v == "1")
        || settings.iter().any(|file| {
            std::fs::read_to_string(file)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .is_some_and(|value| value["update_check"] == false)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_release_is_offered() {
        assert_eq!(newer("v1.1.0", "1.0.0").as_deref(), Some("1.1.0"));
        assert_eq!(newer("1.0.10", "1.0.9").as_deref(), Some("1.0.10"));
        assert_eq!(newer("2.0.0", "1.9.9").as_deref(), Some("2.0.0"));
        assert!(newer("v1.0.0", "1.0.0").is_none());
        assert!(newer("0.9.0", "1.0.0").is_none());
        assert!(newer("not a version", "1.0.0").is_none());
        assert_eq!(parse("v1.2.3-rc.1"), Some((1, 2, 3)));
    }

    #[test]
    fn the_answer_is_kept_for_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("update.json");
        keep(&file, 100, "1.2.0");
        assert_eq!(read_kept(&file), Some((100, "1.2.0".into())));
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        keep(&file, now, "9.9.9");
        // (Kept from today: GitHub is not asked.)
        assert_eq!(latest(dir.path(), false).as_deref(), Some("9.9.9"));
        assert!(std::fs::read_dir(dir.path()).unwrap().count() == 1, "no file of a writer left behind");
    }

    #[test]
    fn an_answer_kept_before_this_kleene_was_installed_is_asked_again() {
        let now = 10 * DAY;
        assert!(still_so(now - 60, current(), now));
        assert!(still_so(now - 60, "99.0.0", now));
        assert!(!still_so(now - 60, "0.0.1", now), "older than this kleene: kept before it was installed");
        assert!(!still_so(now - 2 * DAY, current(), now), "a day old");
    }

    #[test]
    fn the_way_it_was_installed_is_read_from_where_it_is() {
        let of = |p: &str, dpkg, rpm| Installed::of(Path::new(p), dpkg, rpm);
        assert_eq!(of("/opt/homebrew/Cellar/kleene/1.0.0/bin/kleene", false, false), Installed::Homebrew);
        assert_eq!(of("/home/linuxbrew/.linuxbrew/Cellar/kleene/1.0.0/bin/kleene", false, true), Installed::Homebrew);
        assert_eq!(of("/usr/bin/kleene", true, false), Installed::Apt);
        assert_eq!(of("/usr/bin/kleene", false, true), Installed::Dnf);
        assert_eq!(of(r"C:\Users\a\scoop\apps\kleene\1.0.0\kleene.exe", false, false), Installed::Scoop);
        assert_eq!(of("/home/a/.cargo/bin/kleene", false, false), Installed::Cargo);
        assert_eq!(of(r"C:\Program Files\kleene\kleene.exe", false, false), Installed::ByHand);
        assert_eq!(of("/usr/local/bin/kleene", false, false), Installed::ByHand);
        assert!(Installed::ByHand.command().is_none() && !Installed::ByHand.runs_here());
    }

    #[test]
    fn the_updated_kleene_starts_as_this_one_did_in_the_same_chat() {
        let started = |args: &[&str], chat| again(args.iter().map(ToString::to_string), chat).join(" ");
        assert_eq!(started(&[], None), "");
        assert_eq!(started(&["--model", "codex", "--voice"], Some("17-4")), "--model codex --voice --resume 17-4");
        assert_eq!(started(&["-c", "--root=../a"], Some("17-4")), "--root=../a --resume 17-4");
        assert_eq!(started(&["-r", "9-1", "--inline"], Some("17-4")), "--inline --resume 17-4");
        assert_eq!(started(&["--resume=9-1", "-r", "--auto"], Some("17-4")), "--auto --resume 17-4");
        assert_eq!(started(&["-r9-1", "--root", "a"], Some("17-4")), "--root a --resume 17-4");
        assert_eq!(started(&["--continue"], None), "", "a chat that was cleared is not continued");
    }

    #[test]
    fn the_check_is_turned_off_in_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(&file, r#"{"update_check": false}"#).unwrap();
        assert!(turned_off(std::slice::from_ref(&file)));
        std::fs::write(&file, r#"{"model": "codex"}"#).unwrap();
        assert!(!turned_off(&[file]));
    }
}
