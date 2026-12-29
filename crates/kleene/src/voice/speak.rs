//! Local `BlueTTS` speech and short feedback tones for the microphone.
use super::talk::Sound;

pub const RATE: usize = 48_000;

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

/// The samples of a feedback tone.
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
    }
}

#[cfg(test)]
pub(super) fn wav_i16(bytes: &[u8]) -> Option<(Vec<f32>, u32)> {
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

pub struct Mouth(super::blue::Voice);

impl Mouth {
    pub fn new(
        setup: &super::Setup,
        active: impl Fn() -> bool,
        log: &mut dyn FnMut(&'static str, String),
    ) -> Result<Self, String> {
        let lang = setup.language;
        let print = setup.print.as_ref().map_err(Clone::clone)?;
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
            active()
        })?;
        Ok(Self(loaded))
    }

    pub fn sentences(&self, text: &str) -> Vec<String> {
        self.0.sentences(text)
    }

    pub fn speak(&mut self, text: &str) -> Result<Vec<f32>, String> {
        let (samples, rate) = self.0.say(text)?;
        if samples.is_empty() {
            return Err("BlueTTS produced no audio".into());
        }
        Ok(at_rate(&samples, rate))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_of_16_bit_numbers_is_read_and_brought_to_the_rate() {
        // A streaming WAV header that does not know the length, then the samples.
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
    fn the_tones_are_short_and_quiet() {
        for s in [Sound::Heard, Sound::Sent, Sound::Off, Sound::Error, Sound::Ask, Sound::Ready] {
            let samples = sound(s);
            assert!(samples.len() > RATE / 20 && samples.len() < RATE, "{s:?}");
            assert!(samples.iter().all(|x| x.abs() <= 0.13), "{s:?}");
            assert!(
                samples[0].abs() < 0.01 && samples[samples.len() - 1].abs() < 0.01,
                "{s:?} begins and ends at nothing"
            );
        }
    }
}
