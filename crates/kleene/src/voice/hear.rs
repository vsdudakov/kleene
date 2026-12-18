//! Speech to words, on this computer alone. Two can hear it:
//!
//! - Parakeet TDT 0.6B v3 (NVIDIA, CC BY 4.0), run here with ONNX Runtime as the voice that speaks is: Russian,
//!   English and 23 languages more, told apart by itself;
//! - what macOS hears itself (its dictation, from macOS 26 on), through a small program of kleene's own
//!   (`words.swift`, built once): nothing to fetch, and English terms in Russian speech heard worse.

use super::blue::{self, File, environment, model, session};
use super::{Setup, Who};
use ort::session::Session;
use ort::value::Tensor;
use std::path::{Path, PathBuf};

/// A file of the model at Hugging Face.
macro_rules! published {
    ($name:literal, $size:literal, $sum:literal) => {
        model(
            $name,
            concat!(
                "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/",
                "36f28a2de19134f6ff12d6fe9da639041b92ae7f/",
                $name
            ),
            $size,
            $sum,
        )
    };
}

/// Parakeet's files, at the revision this was made with: the sound's features, the two graphs and the pieces of words.
const FILES: &[File] = &[
    published!("nemo128.onnx", 139_764, "a9fde1486ebfcc08f328d75ad4610c67835fea58c73ba57e3209a6f6cf019e9f"),
    published!(
        "encoder-model.int8.onnx",
        652_183_999,
        "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09"
    ),
    published!(
        "decoder_joint-model.int8.onnx",
        18_202_004,
        "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70"
    ),
    published!("vocab.txt", 93_939, "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
];

fn folder(setup: &Setup) -> PathBuf {
    setup.dir.join("parakeet")
}

/// Whether the system hears for `setup`: its voice was chosen, and it can.
fn by_the_system(setup: &Setup) -> bool {
    setup.who == Who::System && system_hears()
}

/// Whether this system makes words of speech itself: macOS from 26 on. (Linux has nothing of the kind; Windows's
/// is not tried.)
pub fn system_hears() -> bool {
    #[cfg(target_os = "macos")]
    {
        static HEARS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *HEARS.get_or_init(|| {
            let version = std::process::Command::new("sw_vers").arg("-productVersion").output();
            let version = version.map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default();
            version.split('.').next().and_then(|major| major.trim().parse::<u32>().ok()).is_some_and(|v| v >= 26)
        })
    }
    #[cfg(not(target_os = "macos"))]
    false
}

/// What of the recognition is still to be fetched, in bytes.
pub fn missing(setup: &Setup) -> u64 {
    if by_the_system(setup) { 0 } else { blue::missing_of(FILES, &folder(setup)) }
}

/// [`missing`] by the files' sizes alone (quick: their checksums are taken when the voice starts).
pub fn absent(setup: &Setup) -> u64 {
    if by_the_system(setup) { 0 } else { blue::absent_of(FILES, &folder(setup)) }
}

/// Fetches what is [`missing`]; `progress` is told how much has come (0 to 1), and the fetch stops when it answers
/// false.
///
/// # Errors
/// It could not be fetched, or it is not the one expected.
pub fn fetch(setup: &Setup, progress: &mut dyn FnMut(f32) -> bool) -> Result<(), String> {
    if by_the_system(setup) { Ok(()) } else { blue::ensure_all(FILES, &folder(setup), progress) }
}

pub enum Hearing {
    Parakeet(Box<Parakeet>),
    #[cfg(target_os = "macos")]
    System(system::Words),
}

impl Hearing {
    /// Loads what hears for `setup`.
    ///
    /// # Errors
    /// It could not be loaded, or the system cannot hear the language.
    pub fn start(setup: &Setup) -> Result<Hearing, String> {
        #[cfg(target_os = "macos")]
        if by_the_system(setup) {
            return system::Words::start(&setup.dir, setup.language, &setup.word().0).map(Hearing::System);
        }
        Ok(Hearing::Parakeet(Box::new(Parakeet::load(&folder(setup))?)))
    }

    /// Mono 16 kHz to the text said ("" when nothing was).
    ///
    /// # Errors
    /// What hears stopped.
    pub fn words(&mut self, samples: &[f32]) -> Result<String, String> {
        match self {
            Hearing::Parakeet(parakeet) => parakeet.words(samples),
            #[cfg(target_os = "macos")]
            Hearing::System(words) => words.words(samples),
        }
    }

    /// The sound of the piece last made words of, as the recognition holds it: none where the system hears, or the
    /// piece was longer than a word.
    pub fn sound(&self) -> Option<&Vec<Vec<f32>>> {
        match self {
            Hearing::Parakeet(parakeet) => Some(&parakeet.sound).filter(|sound| !sound.is_empty()),
            #[cfg(target_os = "macos")]
            Hearing::System(_) => None,
        }
    }
}

/// How many pieces of words one step of sound (80 ms) may give at most.
const MOST: usize = 10;
/// A piece of speech shorter than this (samples) is filled up with quiet: the model says nothing of less.
const SHORTEST: usize = 8_000;
/// The decoder's memory: two states of this shape.
const STATE: [usize; 3] = [2, 1, 640];

/// Parakeet, loaded: a transducer. The encoder makes a vector of each 80 ms of sound; the decoder, at each, says the
/// next piece of a word or that there is none, and how many steps to go on by.
pub struct Parakeet {
    features: Session,
    encoder: Session,
    decoder: Session,
    /// The pieces of words, by number; the last is "nothing".
    pieces: Vec<String>,
    /// The encoder's vectors of the last piece heard, each of length one, where it was short enough to be one word
    /// ([`super::bysound`]).
    sound: Vec<Vec<f32>>,
}

fn failed(e: impl std::fmt::Display) -> String {
    format!("the speech recognition: {e}")
}

/// The pieces of words of `vocab.txt`: a line each, the piece and its number, in order.
fn pieces(vocab: &str) -> Option<Vec<String>> {
    let pieces: Vec<String> = vocab
        .lines()
        .enumerate()
        .map(|(at, line)| {
            let (piece, number) = line.rsplit_once(' ')?;
            (number.parse() == Ok(at)).then(|| piece.replace('\u{2581}', " "))
        })
        .collect::<Option<_>>()?;
    pieces.last().is_some_and(|last| last == "<blk>").then_some(pieces)
}

fn largest(scores: &[f32]) -> usize {
    scores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(at, _)| at)
}

impl Parakeet {
    fn load(dir: &Path) -> Result<Parakeet, String> {
        let env = environment()?;
        let vocab = std::fs::read_to_string(dir.join("vocab.txt")).map_err(failed)?;
        Ok(Parakeet {
            features: session(env, &dir.join("nemo128.onnx"))?,
            encoder: session(env, &dir.join("encoder-model.int8.onnx"))?,
            decoder: session(env, &dir.join("decoder_joint-model.int8.onnx"))?,
            pieces: pieces(&vocab).ok_or("the speech recognition: its words cannot be read")?,
            sound: Vec::new(),
        })
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)]
    fn words(&mut self, samples: &[f32]) -> Result<String, String> {
        if samples.is_empty() {
            return Ok(String::new());
        }
        let mut sound = samples.to_vec();
        sound.resize(sound.len().max(SHORTEST), 0.0);
        let floats = |shape: Vec<usize>, data: Vec<f32>| Tensor::from_array((shape, data)).map_err(failed);
        let length = |n: i64| Tensor::from_array((vec![1usize], vec![n])).map_err(failed);

        let (shape, features, frames) = {
            let count = sound.len();
            let given =
                ort::inputs!["waveforms" => floats(vec![1, count], sound)?, "waveforms_lens" => length(count as i64)?];
            let out = self.features.run(given).map_err(failed)?;
            let (shape, data) = out["features"].try_extract_tensor::<f32>().map_err(failed)?;
            let frames = out["features_lens"].try_extract_tensor::<i64>().map_err(failed)?.1[0];
            (shape.iter().map(|&d| d as usize).collect::<Vec<_>>(), data.to_vec(), frames)
        };
        // (The encoder gives its vectors lying across: [1, width, steps].)
        let (width, steps, encoded, heard) = {
            let given = ort::inputs!["audio_signal" => floats(shape, features)?, "length" => length(frames)?];
            let out = self.encoder.run(given).map_err(failed)?;
            let (shape, data) = out["outputs"].try_extract_tensor::<f32>().map_err(failed)?;
            let heard = out["encoded_lengths"].try_extract_tensor::<i64>().map_err(failed)?.1[0];
            (shape[1] as usize, shape[2] as usize, data.to_vec(), heard as usize)
        };

        self.sound.clear();
        if heard.min(steps) <= super::bysound::LONGEST {
            for at in 0..heard.min(steps) {
                let vector: Vec<f32> = (0..width).map(|i| encoded[i * steps + at]).collect();
                let length = vector.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
                self.sound.push(vector.iter().map(|v| v / length).collect());
            }
        }

        let nothing = self.pieces.len() - 1;
        let room = STATE.iter().product();
        let mut states = (vec![0.0f32; room], vec![0.0f32; room]);
        let (mut last, mut text) = (nothing, String::new());
        let (mut at, mut given_here) = (0, 0);
        while at < heard.min(steps) {
            let step: Vec<f32> = (0..width).map(|i| encoded[i * steps + at]).collect();
            let number = |n: usize, shape: Vec<usize>| Tensor::from_array((shape, vec![n as i32])).map_err(failed);
            let out = self
                .decoder
                .run(ort::inputs![
                    "encoder_outputs" => floats(vec![1, width, 1], step)?,
                    "targets" => number(last, vec![1, 1])?,
                    "target_length" => number(1, vec![1])?,
                    "input_states_1" => floats(STATE.to_vec(), states.0.clone())?,
                    "input_states_2" => floats(STATE.to_vec(), states.1.clone())?,
                ])
                .map_err(failed)?;
            let scores = out["outputs"].try_extract_tensor::<f32>().map_err(failed)?.1;
            let (words, skips) = scores.split_at(self.pieces.len());
            let (piece, skip) = (largest(words), largest(skips));
            if piece != nothing {
                let state =
                    |name: &str| Ok::<_, String>(out[name].try_extract_tensor::<f32>().map_err(failed)?.1.to_vec());
                states = (state("output_states_1")?, state("output_states_2")?);
                last = piece;
                given_here += 1;
                // (`<unk>` and the marks of other uses of the model are no words.)
                if !self.pieces[piece].starts_with('<') {
                    text.push_str(&self.pieces[piece]);
                }
            }
            if skip > 0 || piece == nothing || given_here == MOST {
                at += skip.max(1);
                given_here = 0;
            }
        }
        Ok(text.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

/// What macOS hears itself.
#[cfg(target_os = "macos")]
mod system {
    use crate::voice::{ear, talk};
    use std::io::{BufRead, BufReader, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    const SOURCE: &str = include_str!("words.swift");

    /// The program in `dir`, built when it is not there or its source has changed.
    fn built(dir: &Path) -> Result<PathBuf, String> {
        let (program, stamp) = (dir.join("words"), dir.join("words.built.swift"));
        if program.is_file() && std::fs::read_to_string(&stamp).is_ok_and(|kept| kept == SOURCE) {
            return Ok(program);
        }
        let io = |e: std::io::Error| format!("cannot build what asks macOS for the words: {e}");
        // (In a folder of its own and then put in place: another kleene may be building it, or using the one there.)
        let work = dir.join(format!(".words-{}", std::process::id()));
        std::fs::create_dir_all(&work).map_err(io)?;
        let (source, made) = (work.join("words.swift"), work.join("words"));
        std::fs::write(&source, SOURCE).map_err(io)?;
        let mut swiftc = Command::new("swiftc");
        swiftc.args(["-O", "-suppress-warnings"]).arg(&source).arg("-o").arg(&made);
        ear::run(&mut swiftc, "swiftc (xcode-select --install)")?;
        let _ = std::fs::remove_file(&stamp);
        std::fs::rename(&made, &program).map_err(io)?;
        let _ = std::fs::remove_dir_all(&work);
        // (Written last: a build cut short is built again.)
        std::fs::write(&stamp, SOURCE).map_err(io)?;
        Ok(program)
    }

    pub struct Words {
        child: Child,
        input: Option<ChildStdin>,
        lines: Receiver<String>,
    }

    impl Words {
        pub fn start(dir: &Path, language: &str, word: &super::super::keywords::Keyword) -> Result<Words, String> {
            let (send, dont) =
                if language == "ru" { ("отправь", "не отправляй") } else { ("send", "don't send") };
            let mut child = Command::new(built(dir)?)
                .arg(if language == "ru" { "ru-RU" } else { "en-US" })
                .args(talk::terms(language))
                .args([word.written(language), send, dont])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("what asks macOS for the words: {e}"))?;
            let (said, lines) = mpsc::channel();
            let output = child.stdout.take();
            std::thread::spawn(move || {
                for line in output.into_iter().flat_map(|out| BufReader::new(out).lines()).map_while(Result::ok) {
                    if said.send(line).is_err() {
                        return;
                    }
                }
            });
            let mut words = Words { input: child.stdin.take(), child, lines };
            // (macOS may be fetching the language's own files.)
            words.answer(Duration::from_secs(300))?;
            Ok(words)
        }

        fn answer(&mut self, within: Duration) -> Result<String, String> {
            let line = self.lines.recv_timeout(within).map_err(|_| "macOS's speech recognition stopped".to_string())?;
            match line.split_once(' ').unwrap_or((&line, "")) {
                ("E", why) => Err(format!("macOS's speech recognition: {why}")),
                (_, text) => Ok(text.trim().to_string()),
            }
        }

        pub fn words(&mut self, samples: &[f32]) -> Result<String, String> {
            let count = u32::try_from(samples.len()).map_err(|_| "too long a piece of speech".to_string())?;
            let mut piece = count.to_le_bytes().to_vec();
            piece.extend(samples.iter().flat_map(|x| x.to_le_bytes()));
            let sent = self.input.as_mut().map(|input| input.write_all(&piece).and_then(|()| input.flush()));
            if !matches!(sent, Some(Ok(()))) {
                return Err("macOS's speech recognition stopped".into());
            }
            self.answer(Duration::from_secs(60))
        }
    }

    impl Drop for Words {
        fn drop(&mut self) {
            // (Its input closed, it ends; stopped all the same where it is at work.)
            self.input.take();
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pieces_of_words_are_read_in_their_order_and_end_with_nothing() {
        assert_eq!(
            pieces("<unk> 0\n\u{2581}при 1\nвет 2\n<blk> 3"),
            Some(["<unk>", " при", "вет", "<blk>"].map(String::from).into())
        );
        assert_eq!(pieces("a 0\nb 2\n<blk> 1"), None, "out of order");
        assert_eq!(pieces("a 0\nb 1"), None, "another model's");
        assert_eq!(largest(&[0.1, 3.0, -1.0]), 1);
    }

    #[test]
    fn the_system_s_voice_needs_nothing_fetched_where_the_system_hears() {
        let tmp = tempfile::tempdir().unwrap();
        let mut setup = crate::settings::voice(&[]);
        setup.dir = tmp.path().to_path_buf();
        setup.who = Who::Human;
        assert!(absent(&setup) > 600_000_000 && missing(&setup) == absent(&setup));
        setup.who = Who::System;
        assert_eq!(absent(&setup) == 0, system_hears());
    }
}
