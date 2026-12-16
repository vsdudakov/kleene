//! Whether a piece of sound is someone speaking: Silero VAD (MIT, `voices/silero_vad.onnx`, 2.2 MB), which tells for
//! each 32 ms how likely it is speech. [`super::vad`] cuts the pieces by loudness alone, so a knock, a cough, a keyboard
//! or music is a piece too, and the recognition makes words of it: they would stand in the middle of a request.

use super::blue::{environment, session_of};
use ort::session::Session;
use ort::value::Tensor;

const MODEL: &[u8] = include_bytes!("../../voices/silero_vad.onnx");
/// Samples a frame has (32 ms at 16 kHz), and those before it that the model is given with it.
const FRAME: usize = 512;
const CONTEXT: usize = 64;
/// The model's memory from frame to frame.
const STATE: [usize; 3] = [2, 1, 128];
/// A frame as likely as this is speech, and so many of them in a piece are someone speaking. (Of 132 pieces of speech
/// said by synthetic voices, «да» and «стоп» made 30 dB quieter among them, the least had 8; knocks, a cough and
/// steady noise had none. Music may have many: it is the loudness and the first word that keep it out.)
const LIKELY: f32 = 0.5;
const ENOUGH: usize = 4;

pub struct Detector(Session);

impl Detector {
    /// # Errors
    /// The runtime would not load it.
    pub fn load() -> Result<Detector, String> {
        session_of(environment()?, MODEL).map(Detector)
    }

    /// Whether someone speaks in `samples` (mono, 16 kHz).
    ///
    /// # Errors
    /// The runtime stopped.
    pub fn speaks(&mut self, samples: &[f32]) -> Result<bool, String> {
        Ok(self.likely(samples)? >= ENOUGH)
    }

    /// How many frames are likely speech; no more are counted than decide it.
    fn likely(&mut self, samples: &[f32]) -> Result<usize, String> {
        let failed = |e: ort::Error| format!("what tells speech from noise: {e}");
        let (mut state, mut sound, mut found) = (vec![0f32; STATE.iter().product()], vec![0f32; CONTEXT], 0);
        for frame in samples.chunks(FRAME) {
            sound.extend_from_slice(frame);
            sound.resize(CONTEXT + FRAME, 0.0);
            let out = self
                .0
                .run(ort::inputs![
                    "input" => Tensor::from_array((vec![1, sound.len()], sound.clone())).map_err(failed)?,
                    "state" => Tensor::from_array((STATE.to_vec(), state)).map_err(failed)?,
                    "sr" => Tensor::from_array((Vec::<usize>::new(), vec![16_000i64])).map_err(failed)?,
                ])
                .map_err(failed)?;
            found += usize::from(out["output"].try_extract_tensor::<f32>().map_err(failed)?.1[0] > LIKELY);
            if found >= ENOUGH {
                break;
            }
            state = out["stateN"].try_extract_tensor::<f32>().map_err(failed)?.1.to_vec();
            sound.drain(..FRAME);
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_no_speech() {
        let mut detector = Detector::load().unwrap();
        // (Numbers from a generator of its own, the same at every run.)
        let mut seed = 1u32;
        let mut random = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 8_388_608.0 - 1.0
        };
        let hiss: Vec<f32> = (0..32_000).map(|_| 0.3 * random()).collect();
        // (A knock every quarter of a second, as a keyboard's.)
        let knocks: Vec<f32> = (0..32_000).map(|i| random() * 0.5 * (-((i % 4_000) as f32) / 90.0).exp()).collect();
        for (name, sound) in [("hiss", hiss), ("knocks", knocks), ("silence", vec![0.0; 16_000]), ("nothing", vec![])] {
            assert!(!detector.speaks(&sound).unwrap(), "{name}");
        }
    }
}
