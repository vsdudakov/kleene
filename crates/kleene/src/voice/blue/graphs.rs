//! The voice's graphs (`BlueV3`, ONNX): the duration predictor, the text encoder, the vector estimator (run 8
//! steps with CFG) and the vocoder, and a sentence's ids made its sound with them, as the site makes it.

use std::path::Path;

use ort::session::{Session, builder::GraphOptimizationLevel};
use ort::value::Tensor;

use super::noise::standard_normal;
use super::pace::{End, marks_at, paced, voice_end};

const STEPS: usize = 8;
const CFG: f64 = 4.0;
const SEED: u64 = 42;
/// A statement's voice comes down at least this far (semitones) at its end, or it is said again.
const FALLS: f64 = -1.5;
/// A question that is asked goes up at least this far.
const RISES: f64 = 2.5;

/// A voice: what a recording of someone speaking was made into.
pub struct Print {
    pub ttl: Vec<f32>,
    pub dp: Vec<f32>,
    /// The voice's own pace in a language, where it has one.
    pub scale: Vec<(String, f64)>,
}

impl Print {
    /// A voice's file: `{ style_ttl: { data }, style_dp: { data }, speed_scale? }`.
    ///
    /// # Errors
    /// A file that is not a voice.
    pub fn parse(json: &str) -> Result<Self, String> {
        /// Every number of a nested array, in order.
        fn flat(v: &serde_json::Value, out: &mut Vec<f32>) {
            match v {
                serde_json::Value::Array(a) => a.iter().for_each(|x| flat(x, out)),
                #[allow(clippy::cast_possible_truncation)]
                other => out.push(other.as_f64().unwrap_or(0.0) as f32),
            }
        }
        let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("the voice's file: {e}"))?;
        let part = |name: &str| {
            let mut out = Vec::new();
            flat(&v[name]["data"], &mut out);
            out
        };
        let (ttl, dp) = (part("style_ttl"), part("style_dp"));
        if ttl.is_empty() || ttl.len() % 256 != 0 || dp.is_empty() || dp.len() % 16 != 0 {
            return Err("the voice's file has no voice in it (style_ttl, style_dp)".into());
        }
        let scale = v["speed_scale"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, f)| Some((k.clone(), f.as_f64().filter(|f| f.is_finite() && *f > 0.0)?)))
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self { ttl, dp, scale })
    }

    /// The voice's own pace in `lang`; 1 where none is given.
    fn pace(&self, lang: &str) -> f64 {
        self.scale.iter().find(|(l, _)| l == lang).map_or(1.0, |(_, f)| *f)
    }
}

/// The four graphs, loaded.
pub struct Graphs {
    duration: Session,
    text: Session,
    flow: Session,
    vocoder: Session,
    /// The sound's samples a second.
    pub rate: u32,
    dim: usize,
    frame: u32,
}

/// Names the voice's model in an error of its runtime.
fn failed(e: impl std::fmt::Display) -> String {
    format!("the voice's model: {e}")
}

/// ONNX Runtime's environment: one is allowed in a process, and the voice is loaded again each time it
/// is turned on (the second time it was refused, and the system's voice spoke).
pub fn environment() -> Result<&'static ort::environment::Environment, String> {
    static ENV: std::sync::OnceLock<Result<ort::environment::Environment, String>> = std::sync::OnceLock::new();
    ENV.get_or_init(|| ort::init().build().map_err(failed)).as_ref().map_err(Clone::clone)
}

/// The graph in `path`, loaded.
pub fn session(env: &ort::environment::Environment, path: &Path) -> Result<Session, String> {
    let builder = Session::builder(env).map_err(failed)?;
    let mut builder = builder.with_optimization_level(GraphOptimizationLevel::All).map_err(failed)?;
    builder.commit_from_file(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// A graph this program carries, loaded.
pub fn session_of(env: &ort::environment::Environment, graph: &[u8]) -> Result<Session, String> {
    Session::builder(env).map_err(failed)?.commit_from_memory(graph).map_err(failed)
}

/// A tensor of `data` in `shape`.
///
/// # Errors
///
/// The data does not fit the shape.
fn tensor(data: Vec<f32>, shape: &[usize]) -> Result<Tensor<f32>, String> {
    Tensor::from_array((shape.to_vec(), data)).map_err(failed)
}

/// A tensor of one number.
///
/// # Errors
///
/// What the runtime says, if it cannot make one.
fn one(v: f64) -> Result<Tensor<f32>, String> {
    #[allow(clippy::cast_possible_truncation)]
    tensor(vec![v as f32], &[1])
}

/// JavaScript's `\s`.
fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// The first of `marks` among what a phrase ends with after its last letter or digit.
fn last_mark(phrase: &str, marks: &[char]) -> Option<char> {
    let phrase = phrase.trim_matches(is_space);
    let from = phrase
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_alphabetic() || c.is_ascii_digit())
        .map_or(0, |(i, c)| i + c.len_utf8());
    phrase[from..].chars().find(|c| marks.contains(c))
}

/// A phrase's last sentence: what follows its last full stop (or `!`, `?`, `…`) and the space after it.
fn last_sentence(phrase: &str) -> &str {
    let phrase = phrase.trim_matches(is_space);
    let chars: Vec<(usize, char)> = phrase.char_indices().collect();
    let mut from = 0;
    for w in 0..chars.len().saturating_sub(1) {
        if matches!(chars[w].1, '.' | '!' | '?' | '…') && is_space(chars[w + 1].1) {
            let mut k = w + 1;
            while k < chars.len() && is_space(chars[k].1) {
                k += 1;
            }
            from = chars.get(k).map_or(phrase.len(), |c| c.0);
        }
    }
    &phrase[from..]
}

/// Whether a question begins with a word that asks («Какой…», "What…"): it comes down then, as a statement.
pub fn asks_by_word(sentence: &str) -> bool {
    const WORDS: &[&str] = &[
        "кто",
        "что",
        "чтё",
        "чем",
        "чего",
        "кого",
        "кому",
        "кем",
        "как",
        "какой",
        "какая",
        "какое",
        "какие",
        "каков",
        "какого",
        "какую",
        "каким",
        "чей",
        "чья",
        "чьё",
        "где",
        "куда",
        "откуда",
        "когда",
        "почему",
        "зачем",
        "отчего",
        "сколько",
        "о чем",
        "о чём",
        "в чем",
        "в чём",
        "на чем",
        "на чём",
        "с кем",
        "who",
        "whom",
        "whose",
        "what",
        "which",
        "where",
        "when",
        "why",
        "how",
    ];
    let lower = sentence.to_lowercase();
    let mut rest = lower.as_str();
    for lead in ["and", "so", "ну", "а", "и"] {
        if let Some(after) = rest.strip_prefix(lead) {
            rest = after;
            break;
        }
    }
    let rest = rest.trim_start_matches(|c: char| c == ',' || is_space(c));
    let starts = |from: &str| {
        WORDS
            .iter()
            .any(|w| from.strip_prefix(w).is_some_and(|after| !after.chars().next().is_some_and(char::is_alphabetic)))
    };
    // (The word that leads may be the asking word's own beginning: «и» of nothing, «а» of nothing; "so" of nothing.)
    starts(rest) || starts(lower.trim_start_matches(|c: char| c == ',' || is_space(c)))
}

/// Whether a phrase ends by asking for a yes or a no («Запустить тесты?»): the voice goes up there. It comes down
/// where a word asks («Какой вариант?») and where there is a choice («Починить или удалить?»).
pub fn asks_yes_or_no(phrase: &str) -> bool {
    let sentence = last_sentence(phrase);
    let lower = sentence.to_lowercase();
    last_mark(phrase, &['.', '…', '?']) == Some('?')
        && !asks_by_word(sentence)
        && ![" или ", " or "].iter().any(|word| lower.contains(word))
}

/// What a sentence is said with: its ids, its text (for its marks), the language, the voice, how fast, how lively.
pub struct Said<'a> {
    pub ids: &'a [i64],
    /// What `ids` are of: where its commas are due.
    pub phonemes: &'a str,
    pub phrase: &'a str,
    pub lang: &'a str,
    pub speed: f64,
    pub live: f64,
}

impl Graphs {
    /// The graphs in `dir` by the names given, and the model's `tts.json`.
    ///
    /// # Errors
    /// A graph or the settings that cannot be read.
    pub fn load(duration: &Path, text: &Path, flow: &Path, vocoder: &Path, settings: &Path) -> Result<Self, String> {
        let cfg: serde_json::Value = std::fs::read_to_string(settings)
            .map_err(|e| format!("{}: {e}", settings.display()))
            .and_then(|t| serde_json::from_str(&t).map_err(|e| format!("{}: {e}", settings.display())))?;
        let number = |v: &serde_json::Value, what: &str| {
            v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| format!("the voice's tts.json has no {what}"))
        };
        let rate = number(&cfg["ae"]["sample_rate"], "ae.sample_rate")?;
        let compress = number(&cfg["ttl"]["chunk_compress_factor"], "ttl.chunk_compress_factor")?;
        let dim = number(&cfg["ttl"]["latent_dim"], "ttl.latent_dim")? * compress;
        let frame = number(&cfg["ae"]["base_chunk_size"], "ae.base_chunk_size")? * compress;
        let env = environment()?;
        Ok(Self {
            duration: session(env, duration)?,
            text: session(env, text)?,
            flow: session(env, flow)?,
            vocoder: session(env, vocoder)?,
            rate,
            dim: dim as usize,
            frame,
        })
    }

    /// A sentence's sound, paced, or nothing where there is nothing to say (the tags alone, a duration that is none).
    ///
    /// # Errors
    /// What the runtime says of a graph it could not run.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss,
        clippy::too_many_lines
    )]
    pub fn sentence(&mut self, said: &Said<'_>, voice: &Print) -> Result<Vec<f32>, String> {
        let Said { ids, phonemes, phrase, lang, speed, live } = *said;
        if ids.len() < 6 {
            return Ok(Vec::new());
        }
        let (follow, wide) = (CFG + 4.0 * live, 1.0 + 0.2 * live);
        let n = ids.len();
        let ttl_shape = [1, voice.ttl.len() / 256, 256];
        let text_ids = || Tensor::from_array((vec![1usize, n], ids.to_vec())).map_err(failed);
        let text_mask = || tensor(vec![1.0; n], &[1, 1, n]);
        let raw = {
            let out = self
                .duration
                .run(ort::inputs!["text_ids" => text_ids()?, "text_mask" => text_mask()?, "style_dp" => tensor(voice.dp.clone(), &[1, voice.dp.len() / 16, 16])?])
                .map_err(failed)?;
            out[0].try_extract_tensor::<f32>().map_err(failed)?.1.first().copied().unwrap_or(0.0)
        };
        // (Slower than its own pace the model says it itself; faster is `faster`, once the sound is made.)
        let divisor = (speed.min(1.0) * voice.pace(lang)).max(1e-6) as f32;
        let seconds = raw / divisor;
        if !(seconds > 0.0 && seconds < 40.0) {
            return Ok(Vec::new());
        }
        let (emb_shape, emb) = {
            let out = self
                .text
                .run(ort::inputs!["text_ids" => text_ids()?, "text_mask" => text_mask()?, "style_ttl" => tensor(voice.ttl.clone(), &ttl_shape)?])
                .map_err(failed)?;
            let (shape, data) = out[0].try_extract_tensor::<f32>().map_err(failed)?;
            (shape.iter().map(|&d| d as usize).collect::<Vec<_>>(), data.to_vec())
        };
        // The latent's width from the seconds in f64, its live part from the f32 product, as numpy has them.
        let frame = f64::from(self.frame);
        let frames =
            (((f64::from(seconds) * f64::from(self.rate)).trunc() + frame - 1.0) / frame).floor().max(1.0) as usize;
        let live_frames =
            ((f64::from(seconds * self.rate as f32).trunc() + frame - 1.0) / frame).floor().max(0.0) as usize;
        let live_frames = live_frames.min(frames);
        let dim = self.dim;
        let mut sound = |seed: u64| -> Result<Vec<f32>, String> {
            let mut noise = standard_normal(seed, dim * frames);
            if (wide - 1.0).abs() > f64::EPSILON {
                for v in &mut noise {
                    *v = (f64::from(*v) * wide) as f32;
                }
            }
            let mut mask = vec![0f32; frames];
            for t in 0..frames {
                if t < live_frames {
                    mask[t] = 1.0;
                } else {
                    (0..dim).for_each(|c| noise[c * frames + t] = 0.0);
                }
            }
            let mut latent = noise;
            for step in 0..STEPS {
                let out = self
                    .flow
                    .run(ort::inputs![
                        "text_emb" => tensor(emb.clone(), &emb_shape)?,
                        "text_mask" => text_mask()?,
                        "style_ttl" => tensor(voice.ttl.clone(), &ttl_shape)?,
                        "latent_mask" => tensor(mask.clone(), &[1, 1, frames])?,
                        "cfg_scale" => one(follow)?,
                        "total_step" => one(STEPS as f64)?,
                        "noisy_latent" => tensor(latent, &[1, dim, frames])?,
                        "current_step" => one(step as f64)?,
                    ])
                    .map_err(failed)?;
                latent = out[0].try_extract_tensor::<f32>().map_err(failed)?.1.to_vec();
            }
            let out = self.vocoder.run(ort::inputs!["latent" => tensor(latent, &[1, dim, frames])?]).map_err(failed)?;
            Ok(out[0].try_extract_tensor::<f32>().map_err(failed)?.1.to_vec())
        };
        let mut wav = sound(SEED)?;
        let end_at = |w: &[f32]| w.len().min((f64::from(seconds) * f64::from(self.rate) + 0.5).floor() as usize);
        // A sentence that ends with a full stop is said with the voice coming down at its end; one in seven came
        // out level or going up (as if it went on). Such a one is said again, from other noise, five times at most, and
        // the one that comes down most is kept. And a question without a word that asks, whose voice does not go
        // up near its end: again, and the one that goes up most is kept.
        let rises = match last_mark(phrase, &['.', '…', '?']) {
            Some('?') => asks_yes_or_no(phrase).then_some(true),
            Some(_) => Some(false),
            None => None,
        };
        if let Some(rises) = rises {
            let good = |e: &End| if rises { e.rise >= RISES } else { e.fall <= FALLS };
            let better = |a: &End, b: &End| if rises { a.rise > b.rise } else { a.fall < b.fall };
            let mut end = voice_end(&wav[..end_at(&wav)], self.rate);
            for seed in (SEED + 1)..=(SEED + if rises { 4 } else { 5 }) {
                let Some(now) = end.filter(|e| !good(e)) else { break };
                let other = sound(seed)?;
                if let Some(its) = voice_end(&other[..end_at(&other)], self.rate).filter(|its| better(its, &now)) {
                    wav = other;
                    end = Some(its);
                }
            }
        }
        let peak = wav.iter().fold(0f64, |p, v| p.max(f64::from(v.abs())));
        let gain = if peak > 0.95 { 0.95 / peak } else { 1.0 };
        let cut: Vec<f32> = wav[..end_at(&wav)].iter().map(|&v| (f64::from(v) * gain) as f32).collect();
        Ok(paced(&cut, speed, self.rate, last_mark(phrase, &['.', '!', '?', '…']), &marks_at(phonemes), lang == "en"))
    }
}
