//! What the voice sounds like: the tones of its states, made here, and its
//! words, said by macOS's own speech (`say`: «Milena» for Russian) into
//! sound that goes out through the microphone's app, so the voice does not
//! hear itself.

use super::talk::Sound;
use std::path::Path;
use std::process::{Command, Stdio};

pub const RATE: usize = 48_000;
/// Words a minute.
const SPEED: &str = "200";

/// Tones one after another: (Hz, or 0 for quiet; ms; how loud).
fn tone(parts: &[(f32, usize, f32)]) -> Vec<f32> {
    let mut out = Vec::new();
    for &(hz, ms, loud) in parts {
        let n = RATE * ms / 1000;
        let fade = (n as f32 / 2.0).min(RATE as f32 * 0.008);
        for i in 0..n {
            let edge = (i as f32 / fade).min((n - 1 - i) as f32 / fade).min(1.0);
            out.push(if hz > 0.0 {
                (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin() * loud * edge
            } else {
                0.0
            });
        }
    }
    out
}

/// Notes that ring out and overlap, as a soft bell's do: (Hz, starts at ms, rings for ms).
fn bell(notes: &[(f32, usize, usize)]) -> Vec<f32> {
    let length = notes.iter().map(|&(_, at, ms)| at + ms).max().unwrap_or(0);
    let mut out = vec![0.0; RATE * length / 1000];
    for &(hz, at, ms) in notes {
        let (from, n) = (RATE * at / 1000, RATE * ms / 1000);
        let (rise, fall) = (RATE as f32 * 0.012, n as f32 / 5.0);
        for i in 0..n.min(out.len() - from) {
            let t = i as f32;
            // (An octave above it, quieter and gone sooner, is what makes it a bell and not a beep.)
            let edge = (t / rise).min((n - 1 - i) as f32 / (RATE as f32 * 0.03)).min(1.0);
            let w = std::f32::consts::TAU * hz * t / RATE as f32;
            out[from + i] +=
                0.07 * edge * ((-t / fall).exp() * w.sin() + 0.25 * (-t / (fall / 2.0)).exp() * (2.0 * w).sin());
        }
    }
    out
}

pub fn sound(sound: Sound) -> Vec<f32> {
    match sound {
        Sound::Heard => tone(&[(880.0, 90, 0.12)]),
        Sound::Sent => tone(&[(660.0, 70, 0.12), (0.0, 40, 0.0), (990.0, 90, 0.12)]),
        Sound::Off => tone(&[(440.0, 80, 0.08), (0.0, 30, 0.0), (330.0, 110, 0.08)]),
        Sound::Error => tone(&[(196.0, 280, 0.12)]),
        Sound::Ask => {
            tone(&[(660.0, 80, 0.12), (0.0, 30, 0.0), (880.0, 80, 0.12), (0.0, 30, 0.0), (1100.0, 110, 0.12)])
        }
        Sound::Ready => {
            tone(&[(523.0, 80, 0.12), (0.0, 30, 0.0), (659.0, 80, 0.12), (0.0, 30, 0.0), (784.0, 120, 0.12)])
        }
        Sound::Rest => bell(&[(784.0, 0, 420), (587.0, 130, 520)]),
    }
}

/// A text in sentences: the next is made into sound while one is heard.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        current.push(c);
        if matches!(c, '.' | '!' | '?' | '…' | '\n') && chars.peek().is_none_or(|next| next.is_whitespace()) {
            if current.chars().any(char::is_alphanumeric) {
                out.push(current.trim().to_string());
            }
            current.clear();
        }
    }
    if current.chars().any(char::is_alphanumeric) {
        out.push(current.trim().to_string());
    }
    out
}

fn russian(text: &str) -> bool {
    text.chars().any(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё'))
}

/// The samples of a WAV file of 32-bit floats, its channels made one.
fn wav_f32(bytes: &[u8]) -> Option<Vec<f32>> {
    let mut at = 12;
    let mut channels = 1usize;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
        let data = bytes.get(at + 8..(at + 8 + size).min(bytes.len()))?;
        match &bytes[at..at + 4] {
            b"fmt " => channels = usize::from(u16::from_le_bytes(data.get(2..4)?.try_into().ok()?)).max(1),
            b"data" => {
                let all = data.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c));
                let all: Vec<f32> = all.collect();
                return Some(all.chunks(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32).collect());
            }
            _ => {}
        }
        at += 8 + size + size % 2;
    }
    None
}

/// A sentence as sound (mono, [`RATE`]), made in `dir`.
pub fn speak(text: &str, dir: &Path) -> Result<Vec<f32>, String> {
    let file = dir.join(format!("say-{}.wav", std::process::id()));
    let voice = if russian(text) { "Milena" } else { "Samantha" };
    let made = |with_voice: bool| {
        let mut cmd = Command::new("say");
        if with_voice {
            cmd.args(["-v", voice]);
        }
        cmd.args(["-r", SPEED, "--file-format=WAVE", &format!("--data-format=LEF32@{RATE}"), "-o"])
            .arg(&file)
            .arg("--")
            .arg(text)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    // (A voice that is not installed: the system's own.)
    if !made(true) && !made(false) {
        return Err("`say` could not speak".into());
    }
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&file);
    wav_f32(&bytes).ok_or_else(|| "`say` wrote no sound".to_string())
}

/// Said when the microphone's app is gone (it is the speakers too): by the system itself.
pub fn last_words(text: &str) {
    let _ = Command::new("say").args(["-v", "Milena", text]).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_said_a_sentence_at_a_time() {
        assert_eq!(sentences("Починил скидку. Запустить тесты? Да…"), ["Починил скидку.", "Запустить тесты?", "Да…"]);
        assert_eq!(sentences("Файл a.rs готов"), ["Файл a.rs готов"], "a dot inside a name ends nothing");
        assert!(sentences(" ... ").is_empty());
        assert!(russian("Готово") && !russian("Done"));
    }

    #[test]
    fn the_tones_are_short_and_quiet_and_a_wav_s_samples_are_read() {
        for s in [Sound::Heard, Sound::Sent, Sound::Off, Sound::Error, Sound::Ask, Sound::Ready, Sound::Rest] {
            let samples = sound(s);
            assert!(samples.len() > RATE / 20 && samples.len() < RATE, "{s:?}");
            assert!(samples.iter().all(|x| x.abs() <= 0.13), "{s:?}");
            assert!(
                samples[0].abs() < 0.01 && samples[samples.len() - 1].abs() < 0.01,
                "{s:?} begins and ends at nothing"
            );
        }
        let mut wav =
            b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x03\0\x02\0\x80\xbb\0\0\0\0\0\0\x08\0\x20\0data\x10\0\0\0".to_vec();
        for x in [0.5f32, 0.1, -1.0, 0.0] {
            wav.extend_from_slice(&x.to_le_bytes());
        }
        assert_eq!(wav_f32(&wav), Some(vec![0.3, -0.5]), "two channels made one");
    }
}
