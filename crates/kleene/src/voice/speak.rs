//! What the voice sounds like: the tones of its states, made here, and its
//! words, said by the system's own speech into sound that goes out through
//! the ear, so the voice does not hear itself: macOS's `say` («Milena» for
//! Russian), `espeak-ng` on Linux, Windows's own synthesizer.

use super::talk::Sound;
use std::path::Path;
use std::process::{Command, Stdio};

pub const RATE: usize = 48_000;
/// Words a minute.
#[cfg_attr(windows, allow(dead_code))]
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

/// The samples of a WAV file of 32-bit floats, its channels made one.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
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

/// The samples of a WAV file of 16-bit numbers and its rate, its channels made one.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn wav_i16(bytes: &[u8]) -> Option<(Vec<f32>, u32)> {
    let mut at = 12;
    let (mut channels, mut rate) = (1usize, 22_050u32);
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
        // (A program writing to its output does not know the length yet: the data is then all that follows.)
        let data = bytes.get(at + 8..(at + 8).saturating_add(size).min(bytes.len()))?;
        match &bytes[at..at + 4] {
            b"fmt " => {
                channels = usize::from(u16::from_le_bytes(data.get(2..4)?.try_into().ok()?)).max(1);
                rate = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
            }
            b"data" => {
                let all: Vec<f32> =
                    data.as_chunks::<2>().0.iter().map(|c| f32::from(i16::from_le_bytes(*c)) / 32768.0).collect();
                let mono = all.chunks(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32).collect();
                return Some((mono, rate));
            }
            _ => {}
        }
        at = at.saturating_add(8 + size + size % 2);
    }
    None
}

/// Sound brought to [`RATE`], each new sample between the two it lies between.
fn at_rate(samples: &[f32], rate: u32) -> Vec<f32> {
    if samples.is_empty() || rate as usize == RATE || rate == 0 {
        return samples.to_vec();
    }
    let count = samples.len() * RATE / rate as usize;
    (0..count)
        .map(|i| {
            let at = i as f64 * f64::from(rate) / RATE as f64;
            let (a, part) = (at as usize, (at - at.floor()) as f32);
            let (first, second) = (samples[a.min(samples.len() - 1)], samples[(a + 1).min(samples.len() - 1)]);
            first + (second - first) * part
        })
        .collect()
}

/// A sentence as sound (mono, [`RATE`]): by `espeak-ng`, which writes it to its output.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn speak(text: &str, _dir: &Path, lang: &str) -> Result<Vec<f32>, String> {
    let voice = if lang == "ru" { "ru" } else { "en" };
    let said = ["espeak-ng", "espeak"].iter().find_map(|program| {
        let out = Command::new(program)
            .args(["-v", voice, "-s", SPEED, "--stdout", "--", text])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status.success().then_some(out.stdout)
    });
    let bytes = said.ok_or("no speech: install espeak-ng (apt install espeak-ng)")?;
    let (samples, rate) = wav_i16(&bytes).ok_or("espeak-ng wrote no sound")?;
    Ok(at_rate(&samples, rate))
}

/// What PowerShell runs to say `KLEENE_SAY_TEXT` with Windows's own synthesizer, into `KLEENE_SAY_FILE` when it is named.
#[cfg(windows)]
const SAY: &str = "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
    if ($env:KLEENE_SAY_FILE) { $s.SetOutputToWaveFile($env:KLEENE_SAY_FILE) }; $s.Speak($env:KLEENE_SAY_TEXT); $s.Dispose()";

/// A sentence as sound (mono, [`RATE`]), made in `dir`: by Windows's own synthesizer.
#[cfg(windows)]
pub fn speak(text: &str, dir: &Path, _lang: &str) -> Result<Vec<f32>, String> {
    let file = dir.join(format!("say-{}.wav", std::process::id()));
    let made = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SAY])
        .env("KLEENE_SAY_TEXT", text)
        .env("KLEENE_SAY_FILE", &file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !made {
        return Err("Windows's speech could not speak".into());
    }
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&file);
    let (samples, rate) = wav_i16(&bytes).ok_or("Windows's speech wrote no sound")?;
    Ok(at_rate(&samples, rate))
}

/// A sentence as sound (mono, [`RATE`]), made in `dir`.
#[cfg(target_os = "macos")]
pub fn speak(text: &str, dir: &Path, lang: &str) -> Result<Vec<f32>, String> {
    let file = dir.join(format!("say-{}.wav", std::process::id()));
    let voice = if lang == "ru" { "Milena" } else { "Samantha" };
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

/// What speaks: the person's own voice where they have one ([`super::blue`]), else the system's.
pub struct Mouth {
    own: Option<super::blue::Voice>,
    /// The language it says (`en`, `ru`), whatever the letters of the text.
    lang: &'static str,
}

impl Mouth {
    /// Loads the person's own voice if `setup` names its file; `log` is told what is going on (`start`) and
    /// why it is the system's voice after all (`error`).
    pub fn new(setup: &super::Setup, log: &mut dyn FnMut(&'static str, String)) -> Mouth {
        let lang = setup.language;
        let Some(print) = setup.own_voice() else { return Mouth { own: None, lang } };
        let dir = setup.dir.join("blue");
        let size = super::blue::missing(&dir);
        if size > 0 {
            log("start", super::fetched_line("your voice's model", 0.0, size));
        }
        for wrong in setup.speech.iter().flat_map(|file| super::blue::rules(file)) {
            log("error", wrong);
        }
        let mut told = 0u32;
        let loaded = super::blue::Voice::load(&dir, print, setup.speed, setup.live, lang, &mut |part| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let percent = (part * 100.0) as u32;
            if size > 0 && percent > told {
                told = percent;
                log("start", super::fetched_line("your voice's model", part, size));
            }
        });
        match loaded {
            Ok(voice) => {
                log("start", "your own voice speaks".into());
                Mouth { own: Some(voice), lang }
            }
            Err(why) => {
                log("error", format!("your own voice could not be loaded ({why}); the system's voice speaks."));
                Mouth { own: None, lang }
            }
        }
    }

    /// A text in the sentences this mouth says: its own voice has its own rules of what is said aloud.
    pub fn sentences(&self, text: &str) -> Vec<String> {
        match &self.own {
            Some(voice) => voice.sentences(text),
            None => sentences(text),
        }
    }

    /// A sentence as sound (mono, [`RATE`]), made in `dir`.
    pub fn speak(&mut self, text: &str, dir: &Path) -> Result<Vec<f32>, String> {
        if let Some(voice) = &mut self.own {
            // (A sentence it could not say is said by the system's voice: nothing is left unsaid.)
            if let Ok((samples, rate)) = voice.say(text)
                && !samples.is_empty()
            {
                return Ok(at_rate(&samples, rate));
            }
        }
        speak(text, dir, self.lang)
    }
}

/// Said when the microphone's app is gone (it is the speakers too): by the system itself.
pub fn last_words(text: &str, lang: &str) {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut cmd = Command::new("say");
        cmd.args(["-v", if lang == "ru" { "Milena" } else { "Samantha" }, text]);
        cmd
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut cmd = Command::new("espeak-ng");
        cmd.args(["-v", if lang == "ru" { "ru" } else { "en" }, "--", text]);
        cmd
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", SAY]).env("KLEENE_SAY_TEXT", text);
        cmd
    };
    let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_said_a_sentence_at_a_time() {
        assert_eq!(sentences("Починил скидку. Запустить тесты? Да…"), ["Починил скидку.", "Запустить тесты?", "Да…"]);
        assert_eq!(sentences("Файл a.rs готов"), ["Файл a.rs готов"], "a dot inside a name ends nothing");
        assert!(sentences(" ... ").is_empty());
    }

    #[test]
    fn a_wav_of_16_bit_numbers_is_read_and_brought_to_the_rate() {
        // What espeak-ng writes to its output: a header that does not know the length, then the samples.
        let mut wav = b"RIFF\xff\xff\xff\xffWAVEfmt ".to_vec();
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 1, 0]);
        wav.extend(24_000u32.to_le_bytes());
        wav.extend([0; 8]);
        wav.extend(b"data\xff\xff\xff\x7f");
        for sample in [0i16, 16384, -16384, 32767] {
            wav.extend(sample.to_le_bytes());
        }
        let (samples, rate) = wav_i16(&wav).unwrap();
        assert_eq!(rate, 24_000);
        assert_eq!(samples[..3], [0.0, 0.5, -0.5]);
        assert_eq!(at_rate(&samples, rate).len(), 8);
        assert_eq!(at_rate(&samples, RATE as u32), samples);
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
