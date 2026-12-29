//! Local speech recognition with Parakeet TDT 0.6B v3 (NVIDIA, CC BY 4.0).

use super::Setup;
use super::blue::{self, File, environment, model, session};
use ort::session::Session;
use ort::value::Tensor;
use std::path::{Path, PathBuf};

/// Parakeet's files, at the revision this was made with: the sound's features, the two graphs and the pieces of words.
const FILES: &[File] = &[
    model(
        "nemo128.onnx",
        "parakeet/nemo128.onnx",
        139_764,
        "a9fde1486ebfcc08f328d75ad4610c67835fea58c73ba57e3209a6f6cf019e9f",
    ),
    model(
        "encoder-model.int8.onnx",
        "parakeet/encoder-model.int8.onnx",
        652_183_999,
        "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09",
    ),
    model(
        "decoder_joint-model.int8.onnx",
        "parakeet/decoder_joint-model.int8.onnx",
        18_202_004,
        "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70",
    ),
    model(
        "vocab.txt",
        "parakeet/vocab.txt",
        93_939,
        "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
    ),
];

/// Where the recognition's model is kept.
fn folder(setup: &Setup) -> PathBuf {
    setup.dir.join("parakeet")
}

/// What of the recognition is still to be fetched, in bytes.
pub fn missing(setup: &Setup) -> u64 {
    blue::missing_of(FILES, &folder(setup))
}

/// [`missing`] by the files' sizes alone (quick: their checksums are taken when the voice starts).
pub fn absent(setup: &Setup) -> u64 {
    blue::absent_of(FILES, &folder(setup))
}

/// Fetches what is [`missing`]; `progress` is told how much has come (0 to 1), and the fetch stops when it answers
/// false.
///
/// # Errors
/// It could not be fetched, or it is not the one expected.
pub fn fetch(setup: &Setup, progress: &mut dyn FnMut(f32) -> bool) -> Result<(), String> {
    blue::ensure_all(FILES, &folder(setup), progress)
}

pub struct Hearing(Box<Parakeet>);

impl Hearing {
    /// Loads the recognition's model, fetched before.
    ///
    /// # Errors
    ///
    /// A file of the model is missing, or the runtime cannot load it.
    pub fn start(setup: &Setup) -> Result<Self, String> {
        Parakeet::load(&folder(setup)).map(Box::new).map(Self)
    }

    /// What was said in `samples`, as text; empty for no sound.
    ///
    /// # Errors
    ///
    /// What the runtime says of a graph it could not run.
    pub fn words(&mut self, samples: &[f32]) -> Result<String, String> {
        self.0.words(samples)
    }

    /// How the last thing heard sounded, a vector a step ([`super::bysound`]); none when it was too long.
    pub fn sound(&self) -> Option<&Vec<Vec<f32>>> {
        (!self.0.sound.is_empty()).then_some(&self.0.sound)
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

/// Names the speech recognition in an error of its runtime.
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

/// The place of the largest score; 0 when there is none.
fn largest(scores: &[f32]) -> usize {
    scores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(at, _)| at)
}

impl Parakeet {
    /// Loads the three graphs and the vocabulary from `dir`.
    ///
    /// # Errors
    ///
    /// A file is missing or unreadable, or the runtime cannot load a graph.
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

    /// Recognizes `samples`: features, the encoder, then the decoder a step at a time. The encoder's vectors stay in
    /// `sound` when the sound is short enough.
    ///
    /// # Errors
    ///
    /// What the runtime says of a graph it could not run.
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
    fn a_fresh_cache_needs_parakeet() {
        let tmp = tempfile::tempdir().unwrap();
        let mut setup = crate::settings::voice(&[]);
        setup.dir = tmp.path().to_path_buf();

        assert!(absent(&setup) > 600_000_000 && missing(&setup) == absent(&setup));
        assert!(
            FILES.iter().all(|file| { file.url().starts_with("https://superseva.pro/media/kleene/voice/parakeet/") })
        );
    }
}
