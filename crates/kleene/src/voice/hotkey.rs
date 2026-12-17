//! A key in place of the word: `kleene voice key`, bound to a system-wide shortcut, tells the kleene that
//! listens to begin a request, or to send it. A voice listens on a local UDP port and keeps that port as a file's name
//! in `<voice dir>/hotkey`; the command tries the files from the newest and answers go to the first that replies,
//! so a file left by a kleene that ended is only removed.

use super::Msg;
use std::net::{Ipv4Addr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

const KEY: &[u8] = b"kleene-hotkey";
const CANCEL: &[u8] = b"kleene-hotkey-cancel";
const ANSWER: &[u8] = b"ok";
const WAIT: Duration = Duration::from_millis(500);

/// A voice's door for the key; closed when it is dropped.
pub struct Door {
    file: PathBuf,
    open: Arc<AtomicBool>,
}

impl Door {
    /// Opens it: each key that comes is a [`Msg::Key`] to `to`.
    pub(super) fn open(dir: &Path, to: Sender<Msg>) -> Result<Door, String> {
        let failed = |e: std::io::Error| format!("the hotkey: {e}");
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).map_err(failed)?;
        socket.set_read_timeout(Some(WAIT)).map_err(failed)?;
        let port = socket.local_addr().map_err(failed)?.port();
        let dir = dir.join("hotkey");
        std::fs::create_dir_all(&dir).map_err(failed)?;
        let file = dir.join(port.to_string());
        std::fs::write(&file, "").map_err(failed)?;
        let open = Arc::new(AtomicBool::new(true));
        let alive = Arc::clone(&open);
        std::thread::spawn(move || {
            let mut buf = [0u8; 32];
            while alive.load(Ordering::SeqCst) {
                let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
                let pressed = match &buf[..n] {
                    KEY => Some(false),
                    CANCEL => Some(true),
                    _ => None,
                };
                if pressed.is_some_and(|cancel| to.send(Msg::Key(cancel)).is_ok()) {
                    let _ = socket.send_to(ANSWER, from);
                }
            }
        });
        Ok(Door { file, open })
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.open.store(false, Ordering::SeqCst);
        let _ = std::fs::remove_file(&self.file);
    }
}

/// Presses the key in the newest kleene that listens; what is said of it, either way.
pub fn press(dir: &Path, cancel: bool, lang: &str) -> Result<String, String> {
    let dir = dir.join("hotkey");
    let none = || {
        said(
            lang,
            "ни один kleene не слушает: сначала включите в нём голос (/voice)".into(),
            "no kleene listens: turn the voice on in it first (/voice)".into(),
        )
    };
    let mut doors: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|_| none())?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let port: u16 = e.file_name().to_str()?.parse().ok()?;
            Some((e.metadata().ok()?.modified().ok()?, port, e.path()))
        })
        .collect();
    doors.sort_by_key(|(at, ..)| std::cmp::Reverse(*at));
    for (_, port, file) in doors {
        if knock(port, if cancel { CANCEL } else { KEY }) {
            return Ok(said(
                lang,
                format!("нажато в kleene на порту {port}"),
                format!("pressed in the kleene on port {port}"),
            ));
        }
        let _ = std::fs::remove_file(file);
    }
    Err(none())
}

fn knock(port: u16, what: &[u8]) -> bool {
    let Ok(socket) = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)) else { return false };
    let _ = socket.set_read_timeout(Some(WAIT));
    let mut buf = [0u8; 8];
    socket.send_to(what, (Ipv4Addr::LOCALHOST, port)).is_ok()
        && socket.recv_from(&mut buf).is_ok_and(|(n, _)| &buf[..n] == ANSWER)
}

/// The keys themselves, global, while the voice is on, whichever program is in front, with nothing to set up: the first
/// ([`NAMES`]) begins a request or sends it, the second drops it. Each system's own, which needs no permission:
/// Carbon's hot keys on macOS, the X server's grabs on Linux, `RegisterHotKey` on Windows. `Keys::start(dir, to)`
/// sends each press to `to` as a [`Msg::Key`] until the `Keys` is dropped.
#[cfg(target_os = "macos")]
#[path = "keys_mac.rs"]
mod keys;
#[cfg(target_os = "linux")]
#[path = "keys_x11.rs"]
mod keys;
#[cfg(windows)]
#[path = "keys_windows.rs"]
mod keys;
pub use keys::Keys;

/// A key with what is held with it: `ctrl+alt+space`, `cmd+shift+k`, `f9`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct Combo {
    pub ctrl: bool,
    /// Alt, Option on macOS.
    pub alt: bool,
    pub shift: bool,
    /// Cmd on macOS, the Windows key, Super on Linux.
    pub meta: bool,
    pub key: Key,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A letter (`a` to `z`) or a digit.
    Char(char),
    Space,
    Escape,
    Enter,
    Tab,
    /// F1 to F12.
    F(u8),
}

impl Combo {
    /// From the settings: the names joined by `+`, in any case and order (`Ctrl+Alt+Space`). A key held alone would be
    /// taken from what the person types: a letter, a digit, Space, Enter or Tab needs Ctrl, Alt or Cmd with it.
    pub fn parse(text: &str, lang: &str) -> Result<Combo, String> {
        let wrong =
            |ru: &str, en: &str| said(lang, format!("клавиша «{text}»: {ru}"), format!("the key «{text}»: {en}"));
        let mut combo = Combo { ctrl: false, alt: false, shift: false, meta: false, key: Key::Space };
        let mut key = None;
        for name in text.split('+').map(|n| n.trim().to_lowercase()) {
            let named = match name.as_str() {
                "ctrl" | "control" => {
                    combo.ctrl = true;
                    continue;
                }
                "alt" | "option" | "opt" => {
                    combo.alt = true;
                    continue;
                }
                "shift" => {
                    combo.shift = true;
                    continue;
                }
                "cmd" | "command" | "meta" | "super" | "win" => {
                    combo.meta = true;
                    continue;
                }
                "space" => Key::Space,
                "esc" | "escape" => Key::Escape,
                "enter" | "return" => Key::Enter,
                "tab" => Key::Tab,
                n if n.len() == 1 && n.chars().all(|c| c.is_ascii_alphanumeric()) => {
                    Key::Char(n.chars().next().unwrap_or_default())
                }
                n => match n.strip_prefix('f').and_then(|f| f.parse::<u8>().ok()) {
                    Some(f @ 1..=12) => Key::F(f),
                    _ => {
                        return Err(wrong(&format!("нет клавиши «{name}»"), &format!("no key is called «{name}»")));
                    }
                },
            };
            if key.replace(named).is_some() {
                return Err(wrong("одна клавиша с Ctrl, Alt, Shift или Cmd", "one key, with Ctrl, Alt, Shift or Cmd"));
            }
        }
        combo.key = key.ok_or_else(|| {
            wrong("кроме Ctrl, Alt, Shift или Cmd нужна клавиша", "no key besides Ctrl, Alt, Shift or Cmd")
        })?;
        if !(matches!(combo.key, Key::F(_)) || combo.ctrl || combo.alt || combo.meta) {
            return Err(wrong(
                "нужен Ctrl, Alt или Cmd, иначе она сработает при наборе текста",
                "it needs Ctrl, Alt or Cmd, else it is taken from what is typed",
            ));
        }
        Ok(combo)
    }

    /// As kleene's program of keys on macOS takes it: `ctrl+alt+space`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn spec(&self) -> String {
        let held = [(self.ctrl, "ctrl+"), (self.alt, "alt+"), (self.shift, "shift+"), (self.meta, "meta+")];
        let held: String = held.iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect();
        let key = match self.key {
            Key::Char(c) => c.to_string(),
            Key::Space => "space".into(),
            Key::Escape => "escape".into(),
            Key::Enter => "enter".into(),
            Key::Tab => "tab".into(),
            Key::F(n) => format!("f{n}"),
        };
        held + &key
    }
}

/// As this system names it: `Control+Option+Space` on macOS, `Ctrl+Alt+Space` elsewhere.
impl std::fmt::Display for Combo {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mac = cfg!(target_os = "macos");
        let held = [
            (self.ctrl, if mac { "Control" } else { "Ctrl" }),
            (self.alt, if mac { "Option" } else { "Alt" }),
            (self.shift, "Shift"),
            (
                self.meta,
                if mac {
                    "Cmd"
                } else if cfg!(windows) {
                    "Win"
                } else {
                    "Super"
                },
            ),
        ];
        for (_, name) in held.iter().filter(|(on, _)| *on) {
            write!(f, "{name}+")?;
        }
        match self.key {
            Key::Char(c) => write!(f, "{}", c.to_ascii_uppercase()),
            Key::Space => write!(f, "Space"),
            Key::Escape => write!(f, "Esc"),
            Key::Enter => write!(f, "Enter"),
            Key::Tab => write!(f, "Tab"),
            Key::F(n) => write!(f, "F{n}"),
        }
    }
}

/// The voice's two keys, the one that begins and sends and the one that drops, as the settings have them
/// (`"voice_key_send"`, `"voice_key_drop"`), else Ctrl+Alt+Space and Ctrl+Alt+Esc (Control+Option on macOS); and what
/// is wrong in the settings, said: kleene's own two are then taken.
pub fn combos(send: Option<&str>, drop: Option<&str>, lang: &str) -> ([Combo; 2], Option<String>) {
    let own = || {
        let own = |text| Combo::parse(text, "en").unwrap_or_else(|_| unreachable!("kleene's own keys are keys"));
        [own("ctrl+alt+space"), own("ctrl+alt+escape")]
    };
    let [own_send, own_drop] = own();
    let given = |text: Option<&str>, own: Combo| text.map_or(Ok(own), |text| Combo::parse(text, lang));
    let told = |ru: String, en: String| {
        Some(said(
            lang,
            format!("Клавиши голоса: {ru}; взяты клавиши kleene"),
            format!("the voice's keys: {en}; kleene's own are taken"),
        ))
    };
    match (given(send, own_send), given(drop, own_drop)) {
        (Ok(send), Ok(drop)) if send == drop => (own(), told(format!("обе {send}"), format!("both are {send}"))),
        (Ok(send), Ok(drop)) => ([send, drop], None),
        (Err(why), _) | (_, Err(why)) => (own(), told(why.clone(), why)),
    }
}

/// `ru` where the voice speaks Russian, else `en`.
pub fn said(lang: &str, ru: String, en: String) -> String {
    if lang == "ru" { ru } else { en }
}

/// The keys `names` are held by another program.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
pub fn taken(lang: &str, names: &str) -> String {
    said(
        lang,
        format!("Клавиши голоса: {names} уже заняты другой программой"),
        format!("the voice's keys: {names} held by another program"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_key_is_read_in_any_case_and_order_and_a_wrong_one_says_why() {
        let combo = Combo::parse(" Alt + CTRL + k ", "en").unwrap();
        assert_eq!(combo, Combo { ctrl: true, alt: true, shift: false, meta: false, key: Key::Char('k') });
        assert_eq!(combo.spec(), "ctrl+alt+k");
        let mac = cfg!(target_os = "macos");
        assert_eq!(combo.to_string(), if mac { "Control+Option+K" } else { "Ctrl+Alt+K" });
        assert_eq!(Combo::parse("cmd+shift+f9", "en").unwrap().spec(), "shift+meta+f9");
        assert_eq!(Combo::parse("option+esc", "en").unwrap().key, Key::Escape);
        // (An F key may be alone; a key that types may not, nor two keys, nor none, nor one unknown.)
        assert!(Combo::parse("f5", "en").is_ok());
        assert!(Combo::parse("shift+k", "en").unwrap_err().contains("needs Ctrl, Alt or Cmd"));
        assert!(Combo::parse("space", "en").is_err());
        assert!(Combo::parse("ctrl+a+b", "en").unwrap_err().contains("one key"));
        assert!(Combo::parse("ctrl+alt", "en").unwrap_err().contains("no key"));
        assert!(Combo::parse("ctrl+f13", "en").unwrap_err().contains("no key is called «f13»"));
    }

    #[test]
    fn what_is_wrong_with_a_key_is_said_in_the_language_of_the_voice() {
        assert!(Combo::parse("ctrl+f13", "ru").unwrap_err().contains("нет клавиши «f13»"));
        assert!(Combo::parse("shift+k", "ru").unwrap_err().contains("нужен Ctrl, Alt или Cmd"));
        assert!(combos(Some("ctrl+alt+k"), Some("alt+ctrl+K"), "ru").1.unwrap().contains("обе"));
        assert!(taken("ru", "Ctrl+Alt+K").contains("заняты другой программой"));
        assert!(press(std::path::Path::new("/nonexistent"), false, "ru").unwrap_err().contains("не слушает"));
    }

    #[test]
    fn the_settings_give_the_keys_else_kleene_s_own_are_taken_and_why_is_said() {
        let own = |send: &str, drop: &str| [Combo::parse(send, "en").unwrap(), Combo::parse(drop, "en").unwrap()];
        assert_eq!(combos(None, None, "en"), (own("ctrl+alt+space", "ctrl+alt+esc"), None));
        assert_eq!(combos(Some("ctrl+alt+k"), None, "en"), (own("ctrl+alt+k", "ctrl+alt+esc"), None));
        let (keys, wrong) = combos(Some("ctrl+alt+k"), Some("hyper+k"), "en");
        assert_eq!(keys, own("ctrl+alt+space", "ctrl+alt+esc"));
        assert!(wrong.unwrap().contains("no key is called «hyper»"));
        let (keys, wrong) = combos(Some("ctrl+alt+k"), Some("alt+ctrl+K"), "en");
        assert_eq!(keys, own("ctrl+alt+space", "ctrl+alt+esc"));
        assert!(wrong.unwrap().contains("both are"));
    }

    #[test]
    fn the_key_reaches_the_voice_that_listens_and_a_closed_one_is_cleaned_up() {
        let dir = std::env::temp_dir().join(format!("kleene-hotkey-{}", std::process::id()));
        let (to, from) = mpsc::channel();
        let door = Door::open(&dir, to).unwrap();
        assert!(press(&dir, false, "en").is_ok());
        assert!(matches!(from.recv_timeout(Duration::from_secs(1)), Ok(Msg::Key(false))));
        assert!(press(&dir, true, "en").is_ok());
        assert!(matches!(from.recv_timeout(Duration::from_secs(1)), Ok(Msg::Key(true))));
        drop(door);
        assert!(press(&dir, false, "en").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
