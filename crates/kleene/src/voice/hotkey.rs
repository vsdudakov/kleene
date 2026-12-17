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
pub fn press(dir: &Path, cancel: bool) -> Result<String, String> {
    let dir = dir.join("hotkey");
    let mut doors: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|_| "no kleene listens: turn the voice on in it first (/voice)".to_string())?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let port: u16 = e.file_name().to_str()?.parse().ok()?;
            Some((e.metadata().ok()?.modified().ok()?, port, e.path()))
        })
        .collect();
    doors.sort_by_key(|(at, ..)| std::cmp::Reverse(*at));
    for (_, port, file) in doors {
        if knock(port, if cancel { CANCEL } else { KEY }) {
            return Ok(format!("pressed in the kleene on port {port}"));
        }
        let _ = std::fs::remove_file(file);
    }
    Err("no kleene listens: turn the voice on in it first (/voice)".into())
}

fn knock(port: u16, what: &[u8]) -> bool {
    let Ok(socket) = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)) else { return false };
    let _ = socket.set_read_timeout(Some(WAIT));
    let mut buf = [0u8; 8];
    socket.send_to(what, (Ipv4Addr::LOCALHOST, port)).is_ok()
        && socket.recv_from(&mut buf).is_ok_and(|(n, _)| &buf[..n] == ANSWER)
}

/// How to bind the key to a shortcut of the system, which works whichever program is in front.
pub fn setup(lang: &str) -> String {
    let tr = |ru, en| super::talk::tr(lang, ru, en);
    let command = std::env::current_exe().map_or_else(|_| "kleene".into(), |p| p.display().to_string());
    let steps = if cfg!(target_os = "macos") {
        tr(
            "Приложение «Команды»: новая команда, действие «Выполнить shell-скрипт» с этой командой; в её свойствах \
             (кнопка i) «Добавить сочетание клавиш» и нажмите клавиши (не Cmd+F5: она занята VoiceOver).",
            "Shortcuts app: New Shortcut, add \"Run Shell Script\" with this command; in its Details (the i button) \
             choose \"Add Keyboard Shortcut\" and press the keys (not Cmd+F5: macOS has it for VoiceOver).",
        )
    } else if cfg!(windows) {
        tr(
            "Сделайте ярлык (.lnk) на эту команду в папке меню «Пуск», откройте его свойства и впишите клавиши в поле \
             «Быстрый вызов».",
            "Make a shortcut (.lnk) to this command in the Start menu folder, open its Properties and put the keys in \
             \"Shortcut key\".",
        )
    } else {
        tr(
            "Настройки, Клавиатура, Свои сочетания (GNOME или KDE): добавьте эту команду и нажмите клавиши. В Wayland \
             глобальны только сочетания самого рабочего стола.",
            "Settings, Keyboard, Custom Shortcuts (GNOME or KDE): add this command and press the keys. Under Wayland \
             only the desktop's own shortcuts are global.",
        )
    };
    let opened = open_shortcuts(&format!("{command} voice key"));
    let cancel = tr(
        "Вторая клавиша (по желанию) сбрасывает запись, ничего не отправляя:",
        "A second key (optional) drops the recording and sends nothing:",
    );
    format!(
        "{}\n  {command} voice key\n\n{steps}{opened}\n\n{cancel}\n  {command} voice key cancel",
        tr("Повесьте на клавишу команду:", "Bind this command to a key:")
    )
}

/// On macOS: puts the command on the clipboard and opens the Shortcuts app, so that it is only pasted; says so.
fn open_shortcuts(command: &str) -> String {
    use std::io::Write;
    use std::process::{Command, Stdio};
    if !cfg!(target_os = "macos") {
        return String::new();
    }
    let copied = Command::new("pbcopy").stdin(Stdio::piped()).spawn().is_ok_and(|mut child| {
        let wrote = child.stdin.take().is_some_and(|mut stdin| stdin.write_all(command.as_bytes()).is_ok());
        wrote && child.wait().is_ok_and(|s| s.success())
    });
    let opened = Command::new("open").args(["-a", "Shortcuts"]).status().is_ok_and(|s| s.success());
    match (copied, opened) {
        (true, true) => "\n\nThe command is on the clipboard and the Shortcuts app is open: paste it (Cmd+V).".into(),
        (true, false) => "\n\nThe command is on the clipboard: paste it (Cmd+V).".into(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn the_key_reaches_the_voice_that_listens_and_a_closed_one_is_cleaned_up() {
        let dir = std::env::temp_dir().join(format!("kleene-hotkey-{}", std::process::id()));
        let (to, from) = mpsc::channel();
        let door = Door::open(&dir, to).unwrap();
        assert!(press(&dir, false).is_ok());
        assert!(matches!(from.recv_timeout(Duration::from_secs(1)), Ok(Msg::Key(false))));
        assert!(press(&dir, true).is_ok());
        assert!(matches!(from.recv_timeout(Duration::from_secs(1)), Ok(Msg::Key(true))));
        drop(door);
        assert!(press(&dir, false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
