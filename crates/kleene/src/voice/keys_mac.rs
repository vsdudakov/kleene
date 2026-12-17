//! The voice's keys on macOS: a small program of kleene's own (`keys.swift`, built once into the voice's folder) holds
//! them with Carbon's hot keys, which need no permission, and prints a line for each press.

use super::{Combo, said, taken};
use crate::voice::Msg;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;

const SOURCE: &str = include_str!("keys.swift");

pub struct Keys {
    child: Child,
}

impl Keys {
    pub(in crate::voice) fn start(dir: &Path, keys: &[Combo; 2], to: Sender<Msg>, lang: &str) -> Result<Keys, String> {
        let mut child = Command::new(built(dir)?)
            .args(keys.iter().map(Combo::spec))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}{e}", said(lang, "Клавиши голоса: ".into(), "the voice's keys: ".into())))?;
        let stopped = || said(lang, "Клавиши голоса остановились".into(), "the voice's keys stopped".into());
        let mut lines = BufReader::new(child.stdout.take().ok_or_else(stopped)?).lines();
        let held = Keys { child };
        // (The first line says the keys are held; a key another program holds is said before it, by its spec.)
        let mut refused = Vec::new();
        loop {
            match lines.next() {
                Some(Ok(line)) if line == "R" => break,
                Some(Ok(line)) => refused.extend(line.strip_prefix("E ").map(str::to_string)),
                _ => return Err(stopped()),
            }
        }
        if !refused.is_empty() {
            let names: Vec<String> =
                keys.iter().filter(|k| refused.contains(&k.spec())).map(ToString::to_string).collect();
            return Err(taken(lang, &names.join(", ")));
        }
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                let cancel = match line.as_str() {
                    "K" => false,
                    "C" => true,
                    _ => continue,
                };
                if to.send(Msg::Key(cancel)).is_err() {
                    return;
                }
            }
        });
        Ok(held)
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        // (Its input closed, it ends itself; killed too, should it not.)
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The program in `dir`, built when it is not there or its source has changed.
fn built(dir: &Path) -> Result<PathBuf, String> {
    let (program, stamp) = (dir.join("keys"), dir.join("keys.built.swift"));
    if program.is_file() && std::fs::read_to_string(&stamp).is_ok_and(|kept| kept == SOURCE) {
        return Ok(program);
    }
    let io = |e: std::io::Error| format!("cannot build the voice's keys: {e}");
    // (In a folder of its own and then put in place: another kleene may be building it, or using the one there.)
    let work = dir.join(format!(".keys-{}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(io)?;
    let (source, made) = (work.join("keys.swift"), work.join("keys"));
    std::fs::write(&source, SOURCE).map_err(io)?;
    let mut swiftc = Command::new("swiftc");
    swiftc.args(["-O", "-suppress-warnings"]).arg(&source).arg("-o").arg(&made);
    crate::voice::ear::run(&mut swiftc, "swiftc (xcode-select --install)")?;
    let _ = std::fs::remove_file(&stamp);
    std::fs::rename(&made, &program).map_err(io)?;
    let _ = std::fs::remove_dir_all(&work);
    // (Written last: a build cut short is built again.)
    std::fs::write(&stamp, SOURCE).map_err(io)?;
    Ok(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A press cannot be made here: macOS gives a program's made-up keys to other programs only with the
    /// Accessibility permission, which a test does not have. What is checked: the program is built, holds the keys
    /// and ends with them.
    #[test]
    fn the_keys_are_held_while_the_voice_is_on_and_let_go_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let (to, _from) = std::sync::mpsc::channel();
        let (keys, _) = super::super::combos(None, None, "en");
        let keys = Keys::start(dir.path(), &keys, to, "en").unwrap();
        let pid = keys.child.id();
        let alive = |pid: u32| {
            let check = Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status();
            check.unwrap().success()
        };
        assert!(alive(pid));
        drop(keys);
        assert!(!alive(pid));
        // (Built once: the second start takes the program there.)
        let (to, _from) = std::sync::mpsc::channel();
        let (own, _) = super::super::combos(Some("cmd+shift+f9"), Some("ctrl+alt+k"), "en");
        assert!(Keys::start(dir.path(), &own, to, "en").is_ok());
    }
}
