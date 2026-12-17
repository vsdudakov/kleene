//! The voice's keys on Linux: grabbed on the X server's root window, which gives them to kleene whichever program is
//! in front. Under Wayland the X server is `XWayland`, whose grabs see only the keys of X programs: there the desktop's
//! own shortcut runs `kleene voice key`.

use super::{Combo, Key, said, taken};
use crate::voice::Msg;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, Grab, GrabMode, Keycode, ModMask, Window,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// What X calls `combo`: what is held, and the keysym of the key.
fn grab(combo: &Combo) -> (ModMask, u32) {
    let held = [
        (combo.ctrl, ModMask::CONTROL),
        (combo.alt, ModMask::M1),
        (combo.shift, ModMask::SHIFT),
        (combo.meta, ModMask::M4),
    ];
    let held = held.iter().filter(|(on, _)| *on).fold(ModMask::from(0u16), |all, (_, one)| all | *one);
    let keysym = match combo.key {
        // (A letter's keysym is its small letter's code, a digit's the digit's.)
        Key::Char(c) => u32::from(c.to_ascii_lowercase()),
        Key::Space => 0x0020,
        Key::Escape => 0xff1b,
        Key::Enter => 0xff0d,
        Key::Tab => 0xff09,
        Key::F(n) => 0xffbe + u32::from(n) - 1,
    };
    (held, keysym)
}

pub struct Keys {
    x: Arc<RustConnection>,
    /// A window of its own, never shown, which the message that ends it is sent to.
    window: Window,
    reading: Option<JoinHandle<()>>,
}

impl Keys {
    pub(in crate::voice) fn start(_dir: &Path, keys: &[Combo; 2], to: Sender<Msg>, lang: &str) -> Result<Keys, String> {
        Keys::on(None, keys, to, lang)
    }

    /// On the X server `display` (`:1`), or the one of `$DISPLAY`.
    fn on(display: Option<&str>, keys: &[Combo; 2], to: Sender<Msg>, lang: &str) -> Result<Keys, String> {
        let failed = |e: &dyn std::fmt::Display| {
            format!("{}{e}", said(lang, "Клавиши голоса: ".into(), "the voice's keys: ".into()))
        };
        let (x, screen) = x11rb::connect(display).map_err(|e| {
            said(
                lang,
                format!(
                    "Клавишам голоса нужен X-сервер ({e}): повесьте `kleene voice key` на сочетание рабочего стола"
                ),
                format!(
                    "the voice's keys need an X server ({e}): bind `kleene voice key` to a shortcut of the desktop's"
                ),
            )
        })?;
        let root = x.setup().roots[screen].root;
        let [(send_held, send), (drop_held, drop)] = [grab(&keys[0]), grab(&keys[1])];
        let (send, drop) = (keycode(&x, send)?, keycode(&x, drop)?);
        // (Held whether Caps Lock or Num Lock is on, or both: they are modifiers too.)
        let locks = [ModMask::from(0u16), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2];
        for ((code, held), name) in [(send, send_held), (drop, drop_held)].into_iter().zip(keys) {
            for lock in locks {
                x.grab_key(false, root, held | lock, code, GrabMode::ASYNC, GrabMode::ASYNC)
                    .map_err(|e| failed(&e))?
                    .check()
                    .map_err(|_| taken(lang, &name.to_string()))?;
            }
        }
        let window = x.generate_id().map_err(|e| failed(&e))?;
        x.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())
            .map_err(|e| failed(&e))?
            .check()
            .map_err(|e| failed(&e))?;
        let x = Arc::new(x);
        let events = Arc::clone(&x);
        let reading = std::thread::spawn(move || {
            while let Ok(event) = events.wait_for_event() {
                let cancel = match event {
                    // (What is held besides the locks, as grabbed: two keys may be one key with more held.)
                    Event::KeyPress(key) if key.detail == send && held(key.state.into()) == send_held => false,
                    Event::KeyPress(key) if key.detail == drop && held(key.state.into()) == drop_held => true,
                    Event::ClientMessage(end) if end.window == window => return,
                    _ => continue,
                };
                if to.send(Msg::Key(cancel)).is_err() {
                    return;
                }
            }
        });
        Ok(Keys { x, window, reading: Some(reading) })
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        // (Let go and answered for: the server frees a closed connection's grabs only once it sees it closed, and the
        // voice turned on again at once would find them held.)
        let root = self.x.setup().roots.iter().map(|screen| screen.root);
        for root in root.collect::<Vec<_>>() {
            let _ = self.x.ungrab_key(Grab::ANY, root, ModMask::ANY);
        }
        let _ = self.x.sync();
        // (An event of no mask goes to the program that made the window: this one, whose reader it ends.)
        let end = ClientMessageEvent::new(32, self.window, 0u32, [0u32; 5]);
        let sent = self.x.send_event(false, self.window, EventMask::NO_EVENT, end).is_ok() && self.x.flush().is_ok();
        if let Some(reading) = self.reading.take().filter(|_| sent) {
            let _ = reading.join();
        }
    }
}

/// Of what a press says is held, Shift, Ctrl, Alt and Super: not the locks, nor the mouse's buttons.
fn held(state: u16) -> ModMask {
    let kept = ModMask::SHIFT | ModMask::CONTROL | ModMask::M1 | ModMask::M4;
    ModMask::from(state & u16::from(kept))
}

/// The key that types `keysym` on this keyboard.
fn keycode(x: &RustConnection, keysym: u32) -> Result<Keycode, String> {
    let failed = |e: &dyn std::fmt::Display| format!("the voice's keys: the keyboard: {e}");
    let (min, max) = (x.setup().min_keycode, x.setup().max_keycode);
    let map = x.get_keyboard_mapping(min, max - min + 1).map_err(|e| failed(&e))?.reply().map_err(|e| failed(&e))?;
    let per = usize::from(map.keysyms_per_keycode).max(1);
    let at = map.keysyms.chunks(per).position(|syms| syms.contains(&keysym));
    at.and_then(|at| u8::try_from(at).ok())
        .map(|at| min + at)
        .ok_or_else(|| format!("the voice's keys: the keyboard has no key for {keysym:#x}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;
    use x11rb::protocol::xproto::{KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
    use x11rb::protocol::xtest::ConnectionExt as _;

    /// An X server of the test's own (Xvfb), so that no key is pressed on the person's screen; ended when dropped.
    struct Server(Child, String);

    impl Server {
        fn start() -> Server {
            // (`-displayfd 1`: it takes a number no other server has, and writes it once it takes connections.
            // `-noreset`: else it starts again whenever its last program leaves, and the next is cut off.)
            let mut child = Command::new("Xvfb")
                .args(["-displayfd", "1", "-nolisten", "tcp", "-noreset"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("the test needs Xvfb (apt install xvfb)");
            let mut number = String::new();
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut number).unwrap();
            assert!(!number.trim().is_empty(), "Xvfb did not start");
            Server(child, format!(":{}", number.trim()))
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Presses `combo` on the server, as a person would, and lets it go.
    fn press(display: &str, combo: &str) {
        let (x, screen) = x11rb::connect(Some(display)).unwrap();
        let root = x.setup().roots[screen].root;
        let combo = Combo::parse(combo, "en").unwrap();
        let (_, key) = grab(&combo);
        // (Control_L, Alt_L, Shift_L, Super_L, held as it says, and then its key.)
        let held = [(combo.ctrl, 0xffe3), (combo.alt, 0xffe9), (combo.shift, 0xffe1), (combo.meta, 0xffeb)];
        let mut codes: Vec<_> = held.iter().filter(|(on, _)| *on).map(|(_, sym)| keycode(&x, *sym).unwrap()).collect();
        codes.push(keycode(&x, key).unwrap());
        for code in &codes {
            x.xtest_fake_input(KEY_PRESS_EVENT, *code, 0, root, 0, 0, 0).unwrap();
        }
        for code in codes.iter().rev() {
            x.xtest_fake_input(KEY_RELEASE_EVENT, *code, 0, root, 0, 0, 0).unwrap();
        }
        x.sync().unwrap();
    }

    /// What the voice was given of the next press: whether it drops the request.
    fn pressed(from: &mpsc::Receiver<Msg>) -> Option<bool> {
        match from.recv_timeout(Duration::from_secs(5)) {
            Ok(Msg::Key(cancel)) => Some(cancel),
            _ => None,
        }
    }

    #[test]
    fn a_press_of_the_keys_reaches_the_voice_and_a_second_holder_is_told_they_are_taken() {
        let server = Server::start();
        let (to, from) = mpsc::channel();
        let (own, _) = super::super::combos(None, None, "en");
        let keys = Keys::on(Some(&server.1), &own, to, "en").unwrap();
        press(&server.1, "ctrl+alt+space");
        assert_eq!(pressed(&from), Some(false));
        press(&server.1, "ctrl+alt+escape");
        assert_eq!(pressed(&from), Some(true));
        // (Another kleene's voice, on at once: it is told, and the first keeps them.)
        let (other, _) = mpsc::channel();
        let taken = Keys::on(Some(&server.1), &own, other, "en").err().unwrap();
        assert!(taken.contains("held by another program"), "{taken}");
        press(&server.1, "ctrl+alt+space");
        assert_eq!(pressed(&from), Some(false));
        // (Dropped, its reader ends and the keys are free again.)
        drop(keys);
        assert!(from.recv_timeout(Duration::from_secs(1)).is_err());
        let (again, _) = mpsc::channel();
        let again = Keys::on(Some(&server.1), &own, again, "en");
        assert!(again.is_ok(), "{:?}", again.err());
    }

    #[test]
    fn the_keys_the_settings_give_are_the_ones_held() {
        let server = Server::start();
        let (to, from) = mpsc::channel();
        // (One key with more held is another: Ctrl+Alt+K sends, Ctrl+Alt+Shift+K drops.)
        let (keys, wrong) = super::super::combos(Some("ctrl+alt+k"), Some("ctrl+alt+shift+k"), "en");
        assert_eq!(wrong, None);
        let _keys = Keys::on(Some(&server.1), &keys, to, "en").unwrap();
        press(&server.1, "ctrl+alt+shift+k");
        assert_eq!(pressed(&from), Some(true));
        press(&server.1, "ctrl+alt+k");
        assert_eq!(pressed(&from), Some(false));
        // (kleene's own are not held now.)
        press(&server.1, "ctrl+alt+space");
        assert!(from.recv_timeout(Duration::from_millis(500)).is_err());
    }
}
