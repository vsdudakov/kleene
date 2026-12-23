//! A person's own voice: `BlueTTS` (`BlueV3`, MIT), which speaks Russian and English with a voice made from a
//! recording of someone speaking (their voice's file: `~/.config/kleene/voice.json`, as the site that records
//! one writes it). All of it runs here, on the CPU: the text made ready to be read (numbers in words, stresses,
//! names respelled: [`text`]; what of it is said at all, and in which sentences: [`spoken`]), its phonemes ([`g2p`]), the model's four graphs ([`graphs`]) and the pacing of
//! what they make ([`pace`]). The same text gives the sound the site gives, up to the arithmetic of the two
//! builds of the runtime.

mod files;
mod g2p;
mod graphs;
mod noise;
// (The names are the JavaScript's; a rate that is not a number is no rate: `!(rate > 1.01)`.)
#[allow(clippy::many_single_char_names, clippy::neg_cmp_op_on_partial_ord)]
mod pace;
mod spoken;
mod text;
mod ziggurat;

use std::path::Path;

pub use files::{File, STOPPED, absent, absent_of, ensure_all, missing, missing_of, model};
pub use graphs::{environment, session, session_of};

/// The voice, loaded: about three seconds, and 600 MB of memory.
pub struct Voice {
    reader: Reader,
    graphs: graphs::Graphs,
    vocab: text::Vocab,
    print: graphs::Print,
    speed: f64,
    live: f64,
    /// The language it says (`en`, `ru`), chosen in the settings: never guessed from the text.
    lang: &'static str,
}

/// The reader as the text's side knows it; what it could not read is kept, to be said once.
struct Reader {
    inner: g2p::Reader,
    failed: Option<String>,
}

impl text::Say for Reader {
    fn say(&mut self, text: &str, lang: &str) -> String {
        self.inner.say(text, lang).unwrap_or_else(|e| {
            self.failed.get_or_insert(e);
            String::new()
        })
    }
}

impl Voice {
    /// The voice of the file `print`, its model in `dir` (fetched there the first time: `progress` is told how
    /// much of it has come, 0 to 1). `speed`: 0.5 to 2; `live`: 0 (the voice as it is) to 1.
    ///
    /// # Errors
    /// The voice's file is not one, the model could not be fetched or loaded.
    pub fn load(
        dir: &Path,
        print: &str,
        speed: f64,
        live: f64,
        lang: &'static str,
        progress: &mut dyn FnMut(f32) -> bool,
    ) -> Result<Self, String> {
        let print = graphs::Print::parse(print).map_err(|e| format!("the voice: {e}"))?;
        files::ensure(dir, progress)?;
        let named = |names: &[&str]| names.iter().map(|n| ((*n).to_string(), dir.join(n))).collect::<Vec<_>>();
        let reader = g2p::Reader::load(
            &dir.join("polyg2p_bg.wasm"),
            &[("ru", named(files::RUSSIAN)), ("en", named(files::ENGLISH))],
        )?;
        let vocab = std::fs::read_to_string(dir.join("vocab.json"))
            .map_err(|e| format!("the voice's vocab.json: {e}"))
            .and_then(|json| text::Vocab::parse(&json))?;
        let graphs = graphs::Graphs::load(
            &dir.join("duration_predictor_style.onnx"),
            &dir.join("text_encoder.onnx"),
            &dir.join("vector_estimator.int8.onnx"),
            &dir.join("vocoder.onnx"),
            &dir.join("tts.json"),
        )?;
        Ok(Self {
            reader: Reader { inner: reader, failed: None },
            graphs,
            vocab,
            print,
            speed: speed.clamp(0.5, 2.0),
            live: live.clamp(0.0, 1.0),
            lang: if lang == "ru" { "ru" } else { "en" },
        })
    }

    /// A text as the sentences this voice says one after another (no signs read aloud, a dash or a colon a
    /// breath, a word or two joined to their neighbour).
    pub fn sentences(&self, text: &str) -> Vec<String> {
        // (Names are written as they are said first: «Node.js» is not two sentences.)
        let lang = self.lang;
        spoken::sentences(&text::respell(&text::spelled(text, lang), lang), lang)
    }

    /// A text said: its sound (mono) and the samples a second it has.
    ///
    /// # Errors
    /// What the reader or the model says of a text it could not say.
    pub fn say(&mut self, said: &str) -> Result<(Vec<f32>, u32), String> {
        let lang = self.lang;
        let mut sound = Vec::new();
        for phrase in text::phrases(said, lang) {
            let phonemes = text::phonemes(&phrase, lang, &mut self.reader);
            if let Some(why) = self.reader.failed.take() {
                return Err(why);
            }
            let phonemes = if lang == "ru" { text::at_ease(&phonemes) } else { phonemes };
            // A Russian question with no word that asks is one by its tune alone, and the model gives it that tune
            // seldom. With «?!» at its end, and said a little livelier, twice as often.
            let (phonemes, live) = match phonemes.strip_suffix('?') {
                Some(asked) if lang == "ru" && graphs::asks_yes_or_no(&phrase) => {
                    (format!("{asked}?!"), self.live.max(0.5))
                }
                _ => (phonemes, self.live),
            };
            let ids = text::encode_tagged(&phonemes, lang, &self.vocab)?;
            let piece = graphs::Said { ids: &ids, phonemes: &phonemes, phrase: &phrase, lang, speed: self.speed, live };
            sound.extend(self.graphs.sentence(&piece, &self.print)?);
        }
        Ok((sound, self.graphs.rate))
    }
}

/// From now on words are said by the rules of this file (the template's, if it is not there or is not one).
/// What is wrong in it, to be said.
pub fn rules(file: &Path) -> Vec<String> {
    let Ok(toml) = std::fs::read_to_string(file) else { return Vec::new() };
    match text::Rules::parse(&toml) {
        Ok((rules, wrong)) => {
            text::set_rules(rules);
            wrong.into_iter().map(|w| format!("{}: {w}; that rule is left out.", file.display())).collect()
        }
        Err(e) => {
            // (Not those of the file as it was before: the voice turned off and on again says what this says.)
            text::set_rules(text::Rules::template());
            vec![format!("{}: {e}; the rules this program came with are used.", file.display())]
        }
    }
}

#[cfg(test)]
mod twice {
    /// The voice is turned off and on in one run of kleene: it loads again and speaks again. Needs the
    /// voice's model in `~/.cache/kleene/voice/blue`: `cargo test -p kleene loaded_twice -- --ignored`.
    #[test]
    #[ignore = "needs the voice's model"]
    fn the_voice_is_loaded_twice_in_one_process_and_speaks_both_times() {
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        let dir = home.join(".cache/kleene/voice/blue");
        let print = include_str!("../../../voices/default.json");
        for round in 0..2 {
            let handle = std::thread::spawn({
                let dir = dir.clone();
                move || {
                    let mut voice = super::Voice::load(&dir, print, 1.1, 0.0, "ru", &mut |_| true)
                        .unwrap_or_else(|why| panic!("round {round}: {why}"));
                    let (samples, _) = voice.say("Привет.").unwrap_or_else(|why| panic!("round {round}: {why}"));
                    assert!(samples.len() > 1000, "round {round}");
                }
            });
            handle.join().unwrap();
        }
    }

    /// A stress the person's rules name is the one said, whatever the reader itself would say: twenty words, each
    /// stressed on a vowel the reader does not choose, in a sentence. Needs the voice's files:
    /// `cargo test -p kleene the_stress_a_rule_names -- --ignored`.
    #[test]
    #[ignore = "needs the voice's model"]
    fn the_stress_a_rule_names_is_the_one_said() {
        const WORDS: &[(&str, usize)] = &[
            ("рогоза", 1),
            ("омутах", 0),
            ("проперченных", 1),
            ("табелями", 2),
            ("погибу", 1),
            ("тропам", 1),
            ("кучеров", 2),
            ("бангор", 0),
            ("хаята", 1),
            ("запаривший", 1),
            ("обегаем", 1),
            ("посыпаем", 1),
            ("отжили", 0),
            ("приказной", 1),
            ("кореннику", 2),
            ("молоко", 0),
            ("деревня", 0),
            ("машина", 0),
            ("работа", 0),
            ("погода", 2),
        ];
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        let dir = home.join(".cache/kleene/voice/blue");
        let named = |names: &[&str]| names.iter().map(|n| ((*n).to_string(), dir.join(n))).collect::<Vec<_>>();
        let inner = super::g2p::Reader::load(
            &dir.join("polyg2p_bg.wasm"),
            &[("ru", named(super::files::RUSSIAN)), ("en", named(super::files::ENGLISH))],
        )
        .unwrap();
        let mut reader = super::Reader { inner, failed: None };
        let rule = |(word, vowel): &(&str, usize)| format!("[[stress]]\nword = '^{word}$'\nvowel = {vowel}\n");
        let toml = WORDS.iter().map(rule).collect::<Vec<_>>().concat();
        let (rules, wrong) = super::text::Rules::parse(&toml).unwrap();
        assert!(wrong.is_empty(), "{wrong:?}");
        super::text::set_rules(rules);
        let vowels = "aɐəeɛiɪɨoɵuʊʉæɑʌɔ";
        for (word, vowel) in WORDS {
            let said = super::text::phonemes(&format!("Здесь {word} было."), "ru", &mut reader);
            let it = said.split(' ').nth(1).unwrap();
            let before = it.split('ˈ').next().unwrap().chars().filter(|c| vowels.contains(*c)).count();
            println!("{word} {vowel}: {said}");
            assert!(it.contains('ˈ') && before == *vowel, "{word}: {said}");
        }
    }
}
