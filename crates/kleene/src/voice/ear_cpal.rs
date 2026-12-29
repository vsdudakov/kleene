//! The microphone and the speakers where there is no app of the system's to
//! ask (Linux, Windows): the default devices, opened here (ALSA or
//! `PulseAudio` through ALSA; WASAPI). Nothing takes the played sound out of
//! what the microphone hears, so while the voice sounds, and a moment after,
//! the microphone is given silence: the voice does not hear itself, and
//! cannot be spoken over while it speaks.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the microphone hears is given as: mono, this many a second, in pieces of 20 ms.
const HEARD: u32 = 16_000;
const PIECE: usize = 320;
/// What is given to play is: mono, this many a second.
const PLAYED: u32 = 48_000;
/// How long after the voice sounded the microphone still hears the room ring with it.
const RING: Duration = Duration::from_millis(350);

/// What the microphone and the speakers say.
pub enum FromEar {
    /// The microphone: mono 16 kHz, every 20 ms.
    Mic(Vec<f32>),
    /// All that was given to play has been played: so many sounds, counted since it was opened.
    Played(u64),
    Gone(String),
}

#[derive(Default)]
struct Playing {
    /// What waits to be played, at the speakers' own rate.
    waiting: VecDeque<f32>,
    /// How many sounds were given to play.
    given: u64,
    sounding: bool,
    quiet_until: Option<Instant>,
}

type On = Arc<Mutex<Box<dyn FnMut(FromEar) + Send>>>;

pub struct Ear {
    playing: Arc<Mutex<Playing>>,
    /// The speakers' own rate.
    rate: u32,
    /// Dropped with the ear: the thread that holds the devices ends.
    _open: mpsc::Sender<()>,
}

/// Nothing is built here: the devices are the system's.
#[allow(clippy::unnecessary_wraps)]
pub fn built(dir: &Path) -> Result<PathBuf, String> {
    Ok(dir.to_path_buf())
}

/// Sound brought from one rate to another, each new sample between the two it lies between.
fn resampled(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || samples.is_empty() {
        return samples.to_vec();
    }
    let count = (samples.len() as u64 * u64::from(to) / u64::from(from)) as usize;
    (0..count)
        .map(|i| {
            let at = i as f64 * f64::from(from) / f64::from(to);
            let (a, part) = (at as usize, (at - at.floor()) as f32);
            let (first, second) = (samples[a.min(samples.len() - 1)], samples[(a + 1).min(samples.len() - 1)]);
            first + (second - first) * part
        })
        .collect()
}

/// The microphone's sound made mono at [`HEARD`]: every sample the mean of those it stands for, or, of a
/// microphone slower than that, the one it falls in.
struct Down {
    rate: u32,
    phase: u32,
    sum: f32,
    count: u32,
    piece: Vec<f32>,
}

impl Down {
    /// Takes one sample at the microphone's rate; `full` gets each piece of `PIECE` samples at `HEARD`.
    fn take(&mut self, sample: f32, mut full: impl FnMut(Vec<f32>)) {
        self.sum += sample;
        self.count += 1;
        self.phase += HEARD;
        if self.phase < self.rate {
            return;
        }
        let mean = self.sum / self.count as f32;
        (self.sum, self.count) = (0.0, 0);
        // (A microphone slower than `HEARD` gives each of its samples more than once: the sound keeps its length.)
        while self.phase >= self.rate {
            self.phase -= self.rate;
            self.piece.push(mean);
            if self.piece.len() == PIECE {
                full(std::mem::replace(&mut self.piece, Vec::with_capacity(PIECE)));
            }
        }
    }
}

/// Opens the microphone and the speakers on a thread that holds them until the ear is dropped.
fn devices(playing: Arc<Mutex<Playing>>, on: On) -> Result<(cpal::Stream, cpal::Stream, u32), String> {
    let host = cpal::default_host();
    let microphone = host.default_input_device().ok_or("no microphone was found")?;
    let speakers = host.default_output_device().ok_or("no speakers were found")?;
    let hears = microphone.default_input_config().map_err(|e| format!("the microphone: {e}"))?;
    let plays = speakers.default_output_config().map_err(|e| format!("the speakers: {e}"))?;
    let (in_channels, out_channels) = (usize::from(hears.channels()).max(1), usize::from(plays.channels()).max(1));
    let out_rate = plays.sample_rate().0;
    let gone = |on: &On, why: String| {
        if let Ok(mut on) = on.lock() {
            on(FromEar::Gone(why));
        }
    };

    let mut down = Down { rate: hears.sample_rate().0.max(1), phase: 0, sum: 0.0, count: 0, piece: Vec::new() };
    let (heard_by, quiet) = (on.clone(), playing.clone());
    let mut heard = move |frames: &mut dyn Iterator<Item = f32>| {
        // (While the voice sounds the microphone hears the voice: it is given silence.)
        let silent =
            quiet.lock().is_ok_and(|p| p.sounding || p.quiet_until.is_some_and(|until| Instant::now() < until));
        for sample in frames {
            down.take(if silent { 0.0 } else { sample }, |piece| {
                if let Ok(mut on) = heard_by.lock() {
                    on(FromEar::Mic(piece));
                }
            });
        }
    };
    let lost = on.clone();
    let failed = move |e: cpal::StreamError| gone(&lost, format!("the microphone: {e}"));
    let input = match hears.sample_format() {
        cpal::SampleFormat::F32 => microphone.build_input_stream(
            &hears.config(),
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                heard(&mut data.chunks(in_channels).map(|f| f.iter().sum::<f32>() / in_channels as f32));
            },
            failed,
            None,
        ),
        cpal::SampleFormat::I16 => microphone.build_input_stream(
            &hears.config(),
            move |data: &[i16], _: &cpal::InputCallbackInfo| {
                heard(
                    &mut data
                        .chunks(in_channels)
                        .map(|f| f.iter().map(|s| f32::from(*s) / 32768.0).sum::<f32>() / in_channels as f32),
                );
            },
            failed,
            None,
        ),
        other => return Err(format!("the microphone gives its sound as {other:?}, which is not read here")),
    }
    .map_err(|e| format!("the microphone: {e}"))?;

    let (played_by, from) = (on.clone(), playing);
    let next = move || -> f32 {
        let Ok(mut playing) = from.lock() else { return 0.0 };
        let sample = playing.waiting.pop_front();
        // (How many sounds have ended is read with the queue: one given a moment later is not among them.)
        let ended = (sample.is_some() && playing.waiting.is_empty()).then_some(playing.given);
        if ended.is_some() {
            playing.sounding = false;
            playing.quiet_until = Some(Instant::now() + RING);
        }
        drop(playing);
        if let Some(given) = ended
            && let Ok(mut on) = played_by.lock()
        {
            on(FromEar::Played(given));
        }
        sample.unwrap_or(0.0)
    };
    let lost = on;
    let failed = move |e: cpal::StreamError| gone(&lost, format!("the speakers: {e}"));
    let output = match plays.sample_format() {
        cpal::SampleFormat::F32 => speakers.build_output_stream(
            &plays.config(),
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                for frame in data.chunks_mut(out_channels) {
                    frame.fill(next());
                }
            },
            failed,
            None,
        ),
        cpal::SampleFormat::I16 => speakers.build_output_stream(
            &plays.config(),
            move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                for frame in data.chunks_mut(out_channels) {
                    frame.fill((next().clamp(-1.0, 1.0) * 32767.0) as i16);
                }
            },
            failed,
            None,
        ),
        other => return Err(format!("the speakers take their sound as {other:?}, which is not written here")),
    }
    .map_err(|e| format!("the speakers: {e}"))?;
    input.play().map_err(|e| format!("the microphone: {e}"))?;
    output.play().map_err(|e| format!("the speakers: {e}"))?;
    Ok((input, output, out_rate))
}

/// Opens the microphone and the speakers; `on` is called with what they
/// say, from threads of the sound's own. Returns once the microphone hears.
pub fn open(_app: &Path, on: impl FnMut(FromEar) + Send + 'static) -> Result<Ear, String> {
    let playing = Arc::new(Mutex::new(Playing::default()));
    let on: On = Arc::new(Mutex::new(Box::new(on)));
    let (open, closed) = mpsc::channel::<()>();
    let (ready, opened) = mpsc::channel();
    let held = playing.clone();
    // (A device's stream stays on the thread that opened it.)
    std::thread::spawn(move || match devices(held, on) {
        Ok((input, output, rate)) => {
            let _ = ready.send(Ok(rate));
            let _ = closed.recv();
            drop((input, output));
        }
        Err(why) => {
            let _ = ready.send(Err(why));
        }
    });
    let rate =
        opened.recv_timeout(Duration::from_secs(30)).map_err(|_| "the sound did not open in 30 s".to_string())??;
    Ok(Ear { playing, rate, _open: open })
}

impl Ear {
    /// Sound (mono, 48 kHz) after what is waiting.
    pub fn play(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let own = resampled(samples, PLAYED, self.rate);
        if let Ok(mut playing) = self.playing.lock() {
            playing.waiting.extend(own);
            playing.given += 1;
            playing.sounding = true;
        }
    }

    /// Silence now: what is waiting is dropped.
    pub fn hush(&self) {
        if let Ok(mut playing) = self.playing.lock() {
            playing.waiting.clear();
            playing.sounding = false;
            playing.quiet_until = Some(Instant::now() + RING);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_is_brought_to_the_rate_asked() {
        let ramp: Vec<f32> = (0..480).map(|i| i as f32).collect();
        let half = resampled(&ramp, 48_000, 24_000);
        assert_eq!(half.len(), 240);
        assert!((half[10] - 20.0).abs() < 1e-3);
        assert_eq!(resampled(&ramp, 48_000, 48_000), ramp);
        // Three seconds of a 48 kHz microphone are 150 pieces of 20 ms at 16 kHz, each the mean of three samples.
        let mut down = Down { rate: 48_000, phase: 0, sum: 0.0, count: 0, piece: Vec::new() };
        let mut pieces = Vec::new();
        for i in 0..144_000 {
            down.take((i % 3) as f32, |piece| pieces.push(piece));
        }
        assert_eq!(pieces.len(), 150);
        assert!(pieces.iter().all(|p| p.len() == PIECE && p.iter().all(|s| (*s - 1.0).abs() < 1e-6)));
        // One second of an 8 kHz microphone is one second at 16 kHz too: 50 pieces, each sample given twice.
        let mut down = Down { rate: 8_000, phase: 0, sum: 0.0, count: 0, piece: Vec::new() };
        let mut pieces = Vec::new();
        for i in 0..8_000 {
            down.take((i % 2) as f32, |piece| pieces.push(piece));
        }
        assert_eq!(pieces.len(), 50);
        assert_eq!(pieces[0][..4], [0.0, 0.0, 1.0, 1.0]);
    }
}
