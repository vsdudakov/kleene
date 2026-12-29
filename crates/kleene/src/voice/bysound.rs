//! The three words of a dictation known by their sound, in the person's own voice.
//!
//! The recognition writes a short word as it likes: «старт» comes as «стар», "kleene" as "clean" or as nothing known.
//! What it hears before it writes is steadier: the encoder's vectors of a word said alone lie near those of the same
//! word said before by the same person (measured over twenty voices: under 0.15 apart, where any other speech is
//! over 0.36), and far from those of a recording in another kind of voice, which is why nothing is shipped to
//! compare with. So each time one of the words is written right and was said alone, its sound is kept; from the
//! third time on, a piece of speech that sounds as the kept ones do is that word, whatever was written. How near is
//! near is taken from how far the person's own sayings of it lie from one another.
//!
//! Only a word said alone, after a pause, is known this way: inside a sentence its vectors are bent by the words
//! around it. Only with kleene's own recognition: what the system hears gives no vectors.

use super::keywords::{Ending, Keyword};
use std::path::{Path, PathBuf};

/// A piece of speech longer than this (steps of 80 ms) is no single word.
pub const LONGEST: usize = 24;
/// How many sayings of a word are kept: the newest.
const KEPT: usize = 8;
/// From how many sayings on a word is known by its sound.
const ENOUGH: usize = 3;
/// How far apart two sayings of one word may lie at most, and at least are allowed to, whatever the person's own
/// are; and by how much another word must be farther.
const FARTHEST: f32 = 0.24;
const NEAREST: f32 = 0.10;
const CLEARLY: f32 = 0.06;
/// A saying this far from those kept is not kept: the writing was wrong, or the sound was.
const NOT_IT: f32 = 0.40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Start,
    Stop,
    Cancel,
}

const ALL: [Which; 3] = [Which::Start, Which::Stop, Which::Cancel];

/// A saying: the encoder's vectors of it, each of length one.
type Saying = Vec<Vec<f32>>;

struct Kept {
    which: Which,
    /// The word as it was shown when this was kept: another word in the settings, and it is forgotten.
    word: String,
    saying: Saying,
}

pub struct Sounds {
    file: Option<PathBuf>,
    kept: Vec<Kept>,
}

/// How far two sayings lie apart: the mean distance of their vectors (1 less their cosine), the one stretched over
/// the other in time.
fn apart(a: &Saying, b: &Saying) -> f32 {
    if a.is_empty() || b.is_empty() {
        return f32::MAX;
    }
    let far = |x: &[f32], y: &[f32]| 1.0 - x.iter().zip(y).map(|(p, q)| p * q).sum::<f32>();
    let mut row = vec![f32::MAX; b.len() + 1];
    row[0] = 0.0;
    for x in a {
        let mut next = vec![f32::MAX; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            let least = row[j].min(row[j + 1]).min(next[j]);
            if least < f32::MAX {
                next[j + 1] = far(x, y) + least;
            }
        }
        row = next;
    }
    row[b.len()] / a.len().max(b.len()) as f32
}

/// The middle one of `values` (the lower of two).
fn middle(mut values: Vec<f32>) -> Option<f32> {
    values.sort_by(f32::total_cmp);
    values.get(values.len().saturating_sub(1) / 2).copied()
}

impl Sounds {
    /// What was kept in `dir` for `lang`; nothing where nothing was, or it cannot be read.
    pub fn load(dir: &Path, lang: &str) -> Sounds {
        let file = dir.join(format!("words-{lang}.bin"));
        let kept = std::fs::read(&file).ok().and_then(|bytes| read(&bytes)).unwrap_or_default();
        Sounds { file: Some(file), kept }
    }

    /// No sayings kept and no file to keep them in: for tests.
    #[cfg(test)]
    pub fn new() -> Sounds {
        Sounds { file: None, kept: Vec::new() }
    }

    /// The sayings kept of `word` for `which`.
    fn of(&self, which: Which, word: &str) -> Vec<&Saying> {
        self.kept.iter().filter(|k| k.which == which && k.word == word).map(|k| &k.saying).collect()
    }

    /// How near a saying must lie to those kept of a word to be it: a little over how far they lie from one another.
    fn near(sayings: &[&Saying]) -> Option<f32> {
        if sayings.len() < ENOUGH {
            return None;
        }
        let mut between = Vec::new();
        for (i, a) in sayings.iter().enumerate() {
            for b in &sayings[i + 1..] {
                between.push(apart(a, b));
            }
        }
        Some((middle(between)? * 1.6 + 0.02).clamp(NEAREST, FARTHEST))
    }

    /// How far `saying` lies from those kept of a word: from the second nearest, so that one odd saying kept makes
    /// no word of anything.
    fn from(sayings: &[&Saying], saying: &Saying) -> Option<f32> {
        let mut far: Vec<f32> = sayings
            .iter()
            .filter(|kept| {
                let (a, b) = (kept.len() as f32, saying.len() as f32);
                a.min(b) / a.max(b) >= 0.55
            })
            .map(|kept| apart(kept, saying))
            .collect();
        far.sort_by(f32::total_cmp);
        far.get(1).copied()
    }

    /// The word `saying` sounds as, when it sounds as one and clearly as no other.
    pub fn heard(&self, saying: &Saying, words: [&str; 3]) -> Option<Which> {
        if saying.is_empty() || saying.len() > LONGEST {
            return None;
        }
        let far: Vec<(Which, f32, f32)> = ALL
            .iter()
            .zip(words)
            .filter_map(|(which, word)| {
                let sayings = self.of(*which, word);
                Some((*which, Self::from(&sayings, saying)?, Self::near(&sayings)?))
            })
            .collect();
        let (which, least, near) = far.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1))?;
        let clearly = far.iter().all(|(other, at, _)| *other == which || *at >= least + CLEARLY);
        (least <= near && clearly).then_some(which)
    }

    /// Keeps `saying` as one of `which` (written right, and said alone), and writes all down.
    pub fn learn(&mut self, which: Which, word: &str, saying: &Saying) {
        if saying.len() < 2 || saying.len() > LONGEST {
            return;
        }
        // (Another word in the settings: what was kept of the old one is of no use.)
        self.kept.retain(|k| k.which != which || k.word == word);
        let sayings = self.of(which, word);
        if sayings.len() >= ENOUGH && Self::from(&sayings, saying).is_none_or(|far| far > NOT_IT) {
            return;
        }
        let mine = |k: &Kept| k.which == which;
        if self.kept.iter().filter(|k| mine(k)).count() >= KEPT
            && let Some(oldest) = self.kept.iter().position(mine)
        {
            self.kept.remove(oldest);
        }
        self.kept.push(Kept { which, word: word.to_string(), saying: saying.clone() });
        if let Some(file) = &self.file {
            // (Whole or not at all: another kleene may be reading it, or writing its own.)
            let temp = file.with_extension(format!("{}.tmp", std::process::id()));
            if std::fs::write(&temp, written(&self.kept)).and_then(|()| std::fs::rename(&temp, file)).is_err() {
                let _ = std::fs::remove_file(&temp);
            }
        }
    }

    /// The words of a piece of speech, as written or, where the writing is none of the three words and the sound is
    /// one of them, that word; a word written right and said alone is learnt on the way. The second: the word the
    /// sound gave, where it did.
    pub fn settle(
        &mut self,
        word: &Keyword,
        lang: &str,
        text: &str,
        saying: &Saying,
        learn: bool,
    ) -> (String, Option<Which>) {
        let words = [word.written(lang), word.stop(lang), word.cancel(lang)];
        let written = if word.begins(text) == Some(text.len()) {
            Some(Which::Start)
        } else {
            word.alone(text).map(|ending| match ending {
                Ending::Start | Ending::Send => Which::Stop,
                Ending::Drop => Which::Cancel,
            })
        };
        if let Some(which) = written {
            if learn {
                self.learn(which, words[ALL.iter().position(|w| *w == which).unwrap_or(0)], saying);
            }
            return (text.to_string(), None);
        }
        match self.heard(saying, words) {
            Some(which) => (words[ALL.iter().position(|w| *w == which).unwrap_or(0)].to_string(), Some(which)),
            None => (text.to_string(), None),
        }
    }
}

const MARK: &[u8; 4] = b"KWS1";

/// The kept sayings as the bytes of their file: the mark, then each word with its vectors.
fn written(kept: &[Kept]) -> Vec<u8> {
    let mut bytes = MARK.to_vec();
    for k in kept {
        let width = k.saying.first().map_or(0, Vec::len);
        bytes.push(ALL.iter().position(|w| *w == k.which).unwrap_or(0) as u8);
        bytes.extend((k.word.len() as u16).to_le_bytes());
        bytes.extend(k.word.as_bytes());
        bytes.extend((k.saying.len() as u16).to_le_bytes());
        bytes.extend((width as u16).to_le_bytes());
        for vector in &k.saying {
            bytes.extend(vector.iter().flat_map(|v| v.to_le_bytes()));
        }
    }
    bytes
}

/// The kept sayings of a file's bytes; none when it is not such a file or is cut short.
fn read(bytes: &[u8]) -> Option<Vec<Kept>> {
    let mut rest = bytes.strip_prefix(MARK)?;
    let mut take = |n: usize| -> Option<&[u8]> {
        let (taken, left) = rest.split_at_checked(n)?;
        rest = left;
        Some(taken)
    };
    let mut kept = Vec::new();
    while let Some(which) = take(1) {
        let which = *ALL.get(usize::from(which[0]))?;
        let short = |bytes: &[u8]| usize::from(u16::from_le_bytes([bytes[0], bytes[1]]));
        let length = short(take(2)?);
        let word = String::from_utf8(take(length)?.to_vec()).ok()?;
        let (steps, width) = (short(take(2)?), short(take(2)?));
        if steps > LONGEST || width == 0 || width > 4096 {
            return None;
        }
        let mut saying = Vec::with_capacity(steps);
        for _ in 0..steps {
            let vector = take(width * 4)?.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
            saying.push(vector);
        }
        kept.push(Kept { which, word, saying });
    }
    Some(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A saying of `steps` vectors that turn from one direction to another, a little off by `off`.
    fn saying(from: usize, steps: usize, off: f32) -> Saying {
        (0..steps)
            .map(|at| {
                let mut vector = [0.0f32; 8];
                vector[(from + at) % 8] = 1.0;
                vector[(from + at + 3) % 8] = off;
                let length = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
                vector.iter().map(|v| v / length).collect()
            })
            .collect()
    }

    #[test]
    fn a_word_is_known_by_its_sound_from_the_third_saying_and_another_sound_is_not_it() {
        let words = ["клини", "старт", "отмена"];
        let mut sounds = Sounds::new();
        sounds.learn(Which::Stop, "старт", &saying(0, 6, 0.05));
        sounds.learn(Which::Stop, "старт", &saying(0, 7, 0.10));
        assert_eq!(sounds.heard(&saying(0, 6, 0.08), words), None, "two sayings are not enough");
        sounds.learn(Which::Stop, "старт", &saying(0, 6, 0.15));
        assert_eq!(sounds.heard(&saying(0, 6, 0.08), words), Some(Which::Stop));
        assert_eq!(sounds.heard(&saying(0, 7, 0.12), words), Some(Which::Stop), "said slower");
        assert_eq!(sounds.heard(&saying(4, 6, 0.08), words), None, "another sound");
        assert_eq!(sounds.heard(&saying(0, 14, 0.08), words), None, "twice as long is not the word");
        assert_eq!(sounds.heard(&saying(0, LONGEST + 1, 0.08), words), None);
        // (Another word in the settings: what was kept is not that word's.)
        assert_eq!(sounds.heard(&saying(0, 6, 0.08), ["клини", "поехали", "отмена"]), None);
        // (A saying far from those kept is not kept with them.)
        let before = sounds.kept.len();
        sounds.learn(Which::Stop, "старт", &saying(4, 6, 0.05));
        assert_eq!(sounds.kept.len(), before);
    }

    #[test]
    fn what_is_written_right_is_learnt_and_what_only_sounds_right_is_given_as_the_word() {
        let word = super::super::keywords::legacy_test_keywords();
        let mut sounds = Sounds::new();
        for off in [0.05, 0.10, 0.15] {
            assert_eq!(sounds.settle(&word, "ru", "Старт.", &saying(0, 6, off), true), ("Старт.".to_string(), None));
            assert_eq!(sounds.settle(&word, "ru", "Клини", &saying(3, 6, off), true), ("Клини".to_string(), None));
        }
        assert_eq!(
            sounds.settle(&word, "ru", "Спор.", &saying(0, 6, 0.07), true),
            ("старт".to_string(), Some(Which::Stop))
        );
        assert_eq!(
            sounds.settle(&word, "ru", "Глина", &saying(3, 6, 0.07), false),
            ("клини".to_string(), Some(Which::Start))
        );
        assert_eq!(sounds.settle(&word, "ru", "Привет", &saying(6, 6, 0.07), true), ("Привет".to_string(), None));
        // (A sentence that has the word in it is not the word said alone, and teaches nothing.)
        let kept = sounds.kept.len();
        sounds.settle(&word, "ru", "Клини, поправь футер", &saying(3, 12, 0.07), true);
        assert_eq!(sounds.kept.len(), kept);
    }

    #[test]
    fn what_is_kept_is_written_down_and_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut sounds = Sounds::load(dir.path(), "ru");
        for off in [0.05, 0.10, 0.15] {
            sounds.learn(Which::Cancel, "отмена", &saying(2, 5, off));
        }
        let again = Sounds::load(dir.path(), "ru");
        assert_eq!(again.kept.len(), 3);
        assert_eq!(again.heard(&saying(2, 5, 0.08), ["клини", "старт", "отмена"]), Some(Which::Cancel));
        assert!(Sounds::load(dir.path(), "en").kept.is_empty(), "each language has its own");
        std::fs::write(dir.path().join("words-ru.bin"), b"KWS1\x09").unwrap();
        assert!(Sounds::load(dir.path(), "ru").kept.is_empty(), "a file cut short is nothing kept");
    }

    /// How well the words are known by their sound, measured with the real recognition on recordings of many
    /// voices: `KLEENE_KWS_DIR` holds `items.json` (file, lang, voice, label kleene|start|cancel|none, alone) and
    /// 16 kHz recordings. For each voice, the words are learnt from four other voices and looked for in all that
    /// voice says. (Other voices are farther from one another than a person is from themselves: it counts low.)
    #[test]
    #[ignore = "needs the recognition's model and KLEENE_KWS_DIR"]
    fn measured_on_recordings() {
        use crate::voice::{hear, speak, vad};
        let dir = std::env::var("KLEENE_KWS_DIR").expect("KLEENE_KWS_DIR");
        let items: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(format!("{dir}/items.json")).unwrap()).unwrap();
        let mut hearing = hear::Hearing::start(&crate::settings::voice(&[])).expect("the recognition");
        let mut sound_of = |file: &str| -> Vec<(String, Saying)> {
            let (wav, rate) = speak::wav_i16(&std::fs::read(file).unwrap()).unwrap();
            assert_eq!(rate, 16_000);
            let mut mic = vec![0.0005f32; 16_000];
            mic.extend(wav);
            mic.extend(vec![0.0005f32; 24_000]);
            let mut seg = vad::Segmenter::default();
            let mut pieces = Vec::new();
            for (audio, _) in seg.feed(&mic) {
                let text = hearing.words(&audio).unwrap();
                pieces.push((text, hearing.sound().cloned().unwrap_or_default()));
            }
            pieces
        };
        let heard: Vec<(usize, Vec<(String, Saying)>)> =
            items.iter().enumerate().map(|(at, item)| (at, sound_of(item["file"].as_str().unwrap()))).collect();
        // (What the recognition wrote of each word said alone: the spellings the word must be known by.)
        for (at, pieces) in &heard {
            let item = &items[*at];
            if item["label"] != "none" && item["alone"] == true {
                let wrote: Vec<&str> = pieces.iter().map(|(text, _)| text.as_str()).collect();
                println!("wrote {} {} {wrote:?}", item["lang"], item["label"]);
            }
        }
        let which_of = |label: &str| match label {
            "kleene" => Some(Which::Start),
            "start" => Some(Which::Stop),
            "cancel" => Some(Which::Cancel),
            _ => None,
        };
        let word = super::super::keywords::legacy_test_keywords();
        for lang in ["en", "ru"] {
            let words = [word.written(lang), word.stop(lang), word.cancel(lang)];
            let of_lang: Vec<usize> = (0..items.len()).filter(|at| items[*at]["lang"] == lang).collect();
            let mut voices: Vec<&str> = of_lang.iter().filter_map(|at| items[*at]["voice"].as_str()).collect();
            voices.sort_unstable();
            voices.dedup();
            let (mut said, mut known, mut by_text, mut others, mut taken) = (0, 0, 0, 0, Vec::new());
            for (nth, voice) in voices.iter().enumerate() {
                let mut sounds = Sounds::new();
                let teachers: Vec<&str> =
                    (1..=4).map(|k| voices[(nth + k) % voices.len()]).filter(|v| v != voice).collect();
                for at in &of_lang {
                    let item = &items[*at];
                    if let (Some(which), true, true) = (
                        which_of(item["label"].as_str().unwrap()),
                        item["alone"] == true,
                        teachers.contains(&item["voice"].as_str().unwrap()),
                    ) && let Some((_, saying)) = heard[*at].1.first()
                    {
                        sounds.learn(which, words[ALL.iter().position(|w| *w == which).unwrap()], saying);
                    }
                }
                for at in &of_lang {
                    let item = &items[*at];
                    if item["voice"] != *voice {
                        continue;
                    }
                    let is = which_of(item["label"].as_str().unwrap()).filter(|_| item["alone"] == true);
                    for (text, saying) in &heard[*at].1 {
                        let got = sounds.heard(saying, words);
                        if let Some(which) = is {
                            said += 1;
                            known += usize::from(got == Some(which));
                            let written = word.begins(text) == Some(text.len()) || word.alone(text).is_some();
                            by_text += usize::from(written);
                            if got.is_some_and(|g| g != which) {
                                taken.push(format!("{text} ({voice}) as {got:?}"));
                            }
                        } else {
                            others += 1;
                            if let Some(got) = got {
                                taken.push(format!("{text} ({voice}) as {got:?}"));
                            }
                        }
                    }
                }
            }
            eprintln!(
                "{lang}: of {said} words said alone, {known} known by sound, {by_text} by the writing; of {others} other pieces, {} taken for a word: {taken:?}",
                taken.len()
            );
        }
    }
}
