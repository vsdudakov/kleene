//! The microphone's sound cut into pieces of speech, by its loudness over
//! the room's own: a piece begins when a few frames stand out of the quiet,
//! and ends after half a second that does not. (The microphone comes through
//! macOS's voice processing, which has taken the steady noise out already.)
//! Quiet never reaches the recognition, which makes words up out of it.

const RATE: usize = 16_000;
pub const FRAME: usize = 320;
const FRAME_MS: u64 = 20;
/// dB over the room's quiet that is speech beginning, and that it stays speech at.
const BEGINS: f32 = 12.0;
const STAYS: f32 = 7.0;
/// Nothing quieter than this is speech, however quiet the room.
const FLOOR: f32 = -58.0;
/// Frames of speech that begin a piece.
const BEGIN: u32 = 3;
/// Quiet that ends one.
const END_MS: u64 = 500;
/// Frames kept from before it began (a word's first sound is quiet).
const BEFORE: usize = 14;
/// A piece is cut here (the recognition takes 30 s at a time).
const LONGEST_MS: u64 = 28_000;
/// Less speech than this in a piece: a knock, not a word.
const SHORTEST_MS: u64 = 200;
/// Of the quiet that ended a piece, this much stays on it.
const KEPT_QUIET_MS: u64 = 200;

/// Energy in dB; silence is -120, not minus infinity.
fn db(energy: f32) -> f32 {
    10.0 * (energy + 1e-12).log10()
}

struct Piece {
    frames: Vec<Vec<f32>>,
    quiet_ms: u64,
    voiced: u32,
    power: f32,
}

#[derive(Default)]
pub struct Segmenter {
    held: Vec<f32>,
    before: std::collections::VecDeque<Vec<f32>>,
    piece: Option<Piece>,
    hot: u32,
    hot_power: f32,
    /// The room's quiet, dB: follows the quietest it hears at once and rises slowly.
    room: Option<f32>,
}

impl Segmenter {
    /// How loud the piece being heard is so far.
    pub fn loud(&self) -> Option<f32> {
        self.piece.as_ref().filter(|p| p.voiced > 0).map(|p| db(p.power / p.voiced as f32))
    }

    /// Whether the last frame taken was speech in a piece.
    pub fn voiced_now(&self) -> bool {
        self.piece.as_ref().is_some_and(|p| p.quiet_ms == 0)
    }

    /// Takes the microphone (mono 16 kHz, any length at a time); gives each
    /// piece that ended, with how loud its speech was (dB, 0 the loudest there is).
    pub fn feed(&mut self, samples: &[f32]) -> Vec<(Vec<f32>, f32)> {
        let mut ended = Vec::new();
        self.held.extend_from_slice(samples);
        let mut at = 0;
        while self.held.len() - at >= FRAME {
            let frame = self.held[at..at + FRAME].to_vec();
            at += FRAME;
            if let Some(piece) = self.frame(frame) {
                ended.push(piece);
            }
        }
        self.held.drain(..at);
        ended
    }

    /// Takes one frame: follows the room's level, begins a piece on speech, and gives the piece once quiet or its
    /// length ends it.
    fn frame(&mut self, frame: Vec<f32>) -> Option<(Vec<f32>, f32)> {
        let energy = frame.iter().map(|x| x * x).sum::<f32>() / FRAME as f32;
        let level = db(energy);
        let room = self.room.get_or_insert(level);
        let over = level - *room;
        let Some(piece) = &mut self.piece else {
            *room = if level < *room { level * 0.5 + *room * 0.5 } else { (*room + 0.02).min(level) };
            let speech = over >= BEGINS && level >= FLOOR;
            self.hot = if speech { self.hot + 1 } else { 0 };
            self.hot_power = if speech { self.hot_power + energy } else { 0.0 };
            self.before.push_back(frame);
            if self.hot >= BEGIN {
                let frames: Vec<Vec<f32>> = self.before.drain(..).collect();
                self.piece = Some(Piece { frames, quiet_ms: 0, voiced: self.hot, power: self.hot_power });
                self.hot = 0;
                self.hot_power = 0.0;
            } else if self.before.len() > BEFORE {
                self.before.pop_front();
            }
            return None;
        };
        piece.frames.push(frame);
        if over >= STAYS && level >= FLOOR {
            piece.voiced += 1;
            piece.power += energy;
            piece.quiet_ms = 0;
        } else {
            piece.quiet_ms += FRAME_MS;
        }
        if piece.quiet_ms < END_MS && (piece.frames.len() as u64) * FRAME_MS < LONGEST_MS {
            return None;
        }
        let piece = self.piece.take()?;
        if u64::from(piece.voiced) * FRAME_MS < SHORTEST_MS {
            return None;
        }
        let drop = (piece.quiet_ms.saturating_sub(KEPT_QUIET_MS) / FRAME_MS) as usize;
        let kept = piece.frames.len().saturating_sub(drop).max(1);
        let all: Vec<f32> = piece.frames[..kept].concat();
        debug_assert!(all.len() <= (LONGEST_MS as usize + 1000) * RATE / 1000);
        Some((all, db(piece.power / piece.voiced as f32)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(ms: usize, loud: f32) -> Vec<f32> {
        (0..ms * RATE / 1000).map(|i| loud * (i as f32 * 0.2).sin()).collect()
    }

    #[test]
    fn speech_over_the_room_s_quiet_is_a_piece_and_a_knock_is_not() {
        let mut seg = Segmenter::default();
        assert!(seg.feed(&sound(1000, 0.001)).is_empty());
        assert!(seg.feed(&sound(600, 0.2)).is_empty(), "not ended yet");
        assert!(seg.voiced_now() && seg.loud().is_some_and(|db| (-20.0..-14.0).contains(&db)));
        let pieces = seg.feed(&sound(700, 0.001));
        assert_eq!(pieces.len(), 1);
        let (audio, loud) = &pieces[0];
        let ms = audio.len() * 1000 / RATE;
        assert!((900..=1200).contains(&ms), "the speech, what came before it and a little quiet: {ms} ms");
        assert!((-20.0..-14.0).contains(loud), "{loud}");
        assert!(!seg.voiced_now());
        // A knock: too short to be a word.
        seg.feed(&sound(100, 0.3));
        assert!(seg.feed(&sound(800, 0.001)).is_empty());
        // The room's own steady noise is not speech.
        let mut noisy = Segmenter::default();
        assert!(noisy.feed(&sound(3000, 0.05)).is_empty());
    }

    #[test]
    fn a_piece_is_cut_where_the_recognition_takes_no_more() {
        let mut seg = Segmenter::default();
        seg.feed(&sound(500, 0.001));
        let pieces = seg.feed(&sound(30_000, 0.2));
        assert_eq!(pieces.len(), 1);
        assert!(pieces[0].0.len() <= 28 * RATE + RATE / 2);
    }
}
