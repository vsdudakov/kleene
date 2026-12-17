//! The voice's keys on Windows: hot keys of the system (`RegisterHotKey`), held by a thread of their own whose message
//! queue gets each press.

use super::{Combo, Key, said, taken};
use crate::voice::Msg;
use std::path::Path;
use std::ptr::null_mut;
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey, VK_ESCAPE, VK_F1,
    VK_RETURN, VK_SPACE, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_HOTKEY, WM_QUIT,
};

/// The ids each press comes with: of the key that begins and sends, of the one that drops.
const SEND: i32 = 1;
const DROP: i32 = 2;

/// What Windows calls `combo`: what is held, and the key.
fn hot(combo: &Combo) -> (u32, u32) {
    let held = [(combo.ctrl, MOD_CONTROL), (combo.alt, MOD_ALT), (combo.shift, MOD_SHIFT), (combo.meta, MOD_WIN)];
    let held = held.iter().filter(|(on, _)| *on).fold(MOD_NOREPEAT, |all, (_, one)| all | one);
    let key = match combo.key {
        // (A letter's key is its capital's code, a digit's the digit's.)
        Key::Char(c) => c.to_ascii_uppercase() as u16,
        Key::Space => VK_SPACE,
        Key::Escape => VK_ESCAPE,
        Key::Enter => VK_RETURN,
        Key::Tab => VK_TAB,
        Key::F(n) => VK_F1 + u16::from(n) - 1,
    };
    (held, u32::from(key))
}

pub struct Keys {
    /// The thread that holds them, which `WM_QUIT` ends.
    thread: u32,
    holding: Option<JoinHandle<()>>,
}

impl Keys {
    pub(in crate::voice) fn start(_dir: &Path, keys: &[Combo; 2], to: Sender<Msg>, lang: &str) -> Result<Keys, String> {
        let keys: Vec<_> = [SEND, DROP].into_iter().zip(keys.iter().map(|k| (hot(k), k.to_string()))).collect();
        let (ready, readied) = mpsc::channel();
        let holding = std::thread::spawn(move || {
            let mut msg = MSG::default();
            // SAFETY: `msg` is a MSG of this thread's; peeking makes the thread's message queue, which the keys' presses
            // and `WM_QUIT` are posted to.
            unsafe { PeekMessageW(&raw mut msg, null_mut(), 0, 0, PM_NOREMOVE) };
            // SAFETY: no argument.
            let thread = unsafe { GetCurrentThreadId() };
            let mut held = Vec::new();
            let mut taken = Vec::new();
            for (id, ((held_with, key), name)) in keys {
                // SAFETY: no window: the presses are posted to this thread.
                let ok = unsafe { RegisterHotKey(null_mut(), id, held_with, key) };
                if ok == 0 { taken.push(name) } else { held.push(id) }
            }
            let all = taken.is_empty();
            let _ = ready.send((thread, taken));
            // SAFETY: as above; a result of 0 is `WM_QUIT`, of -1 an error.
            while all && unsafe { GetMessageW(&raw mut msg, null_mut(), 0, 0) } > 0 {
                if msg.message == WM_HOTKEY && to.send(Msg::Key(msg.wParam == DROP as usize)).is_err() {
                    break;
                }
            }
            for id in held {
                // SAFETY: a key this thread holds.
                unsafe { UnregisterHotKey(null_mut(), id) };
            }
        });
        let stopped = || said(lang, "Клавиши голоса остановились".into(), "the voice's keys stopped".into());
        let (thread, names) = readied.recv().map_err(|_| stopped())?;
        let keys = Keys { thread, holding: Some(holding) };
        if names.is_empty() { Ok(keys) } else { Err(taken(lang, &names.join(", "))) }
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        // SAFETY: a thread's id; one that has ended already only makes this fail.
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
        if let Some(holding) = self.holding.take() {
            let _ = holding.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_F9;

    /// A press as Windows gives it: `WM_HOTKEY`, with the key's id, in the queue of the thread that holds the keys.
    fn press(keys: &Keys, id: i32) {
        // SAFETY: the thread that holds the keys, alive while `keys` is.
        assert_ne!(unsafe { PostThreadMessageW(keys.thread, WM_HOTKEY, id as usize, 0) }, 0);
    }

    #[test]
    fn a_press_of_the_keys_reaches_the_voice_and_a_second_holder_is_told_they_are_taken() {
        let (to, from) = mpsc::channel();
        let (own, _) = super::super::combos(None, None, "en");
        let keys = Keys::start(Path::new("."), &own, to, "en").unwrap();
        press(&keys, SEND);
        assert!(matches!(from.recv_timeout(Duration::from_secs(5)), Ok(Msg::Key(false))));
        press(&keys, DROP);
        assert!(matches!(from.recv_timeout(Duration::from_secs(5)), Ok(Msg::Key(true))));
        // (Another kleene's voice, on at once: it is told, and the first keeps them.)
        let (other, _) = mpsc::channel();
        let taken = Keys::start(Path::new("."), &own, other, "en").err().unwrap();
        assert!(taken.contains("held by another program"), "{taken}");
        press(&keys, SEND);
        assert!(matches!(from.recv_timeout(Duration::from_secs(5)), Ok(Msg::Key(false))));
        // (Dropped, its thread ends and lets the keys go.)
        drop(keys);
        assert!(from.recv_timeout(Duration::from_secs(1)).is_err());
        let (again, _) = mpsc::channel();
        assert!(Keys::start(Path::new("."), &own, again, "en").is_ok());
    }

    #[test]
    fn the_keys_the_settings_give_are_the_ones_held() {
        let (keys, wrong) = super::super::combos(Some("ctrl+alt+shift+k"), Some("win+shift+f9"), "en");
        assert_eq!(wrong, None);
        assert_eq!(hot(&keys[0]), (MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, u32::from(b'K')));
        assert_eq!(hot(&keys[1]), (MOD_WIN | MOD_SHIFT | MOD_NOREPEAT, u32::from(VK_F9)));
        let (to, _) = mpsc::channel();
        let held = Keys::start(Path::new("."), &keys, to, "en").unwrap();
        // (Windows holds those very keys: a second holder of them is refused.)
        let (other, _) = mpsc::channel();
        let taken = Keys::start(Path::new("."), &keys, other, "en").err().unwrap();
        assert!(taken.contains("Ctrl+Alt+Shift+K") && taken.contains("Shift+Win+F9"), "{taken}");
        drop(held);
    }
}
