//! The port held against the JavaScript: every text of the reference files (written by
//! `ref.mjs text`) must give the same respelling, prepared text, sentences, phrases, and
//! for every phrase the same phonemes and ids, with the same calls to the G2P engine in
//! the same order. The engine is the reference's own log, replayed.

use std::collections::VecDeque;
use std::fmt::Debug;
use std::path::PathBuf;

use super::{Say, Vocab};
use serde::Deserialize;

#[derive(Deserialize)]
struct Said {
    phrase: String,
    g2p: Vec<(String, String, String)>,
    phonemes: String,
    ids: Vec<i64>,
}

#[derive(Deserialize)]
struct Entry {
    text: String,
    lang: String,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    respelled: String,
    #[serde(default)]
    prepared: String,
    #[serde(default)]
    sentences: Vec<String>,
    #[serde(default)]
    phrases: Vec<String>,
    #[serde(default)]
    said: Vec<Said>,
}

/// The recorded calls of one phrase, given back in order; a call that is not the next
/// recorded one is noted, and answered with nothing.
struct Replay {
    calls: VecDeque<(String, String, String)>,
    wrong: Vec<String>,
}

impl Say for Replay {
    fn say(&mut self, text: &str, lang: &str) -> String {
        match self.calls.pop_front() {
            Some((l, t, result)) if l == lang && t == text => result,
            Some((l, t, _)) => {
                self.wrong.push(format!("called say({lang:?}, {text:?}), the reference called say({l:?}, {t:?})"));
                String::new()
            }
            None => {
                self.wrong.push(format!("called say({lang:?}, {text:?}), the reference had no call left"));
                String::new()
            }
        }
    }
}

/// A file of `testdata`, beside this one.
fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/voice/blue/text/testdata").join(name)
}

fn differ<T: PartialEq + Debug>(failures: &mut Vec<String>, text: &Entry, what: &str, got: &T, want: &T) {
    if got != want {
        failures.push(format!("[{}] {:?}\n  {what}\n   rust: {got:?}\n     js: {want:?}", text.lang, text.text));
    }
}

/// Checks one reference file; returns (texts, phrases) and adds every mismatch to `failures`.
fn check(name: &str, vocab: &Vocab, failures: &mut Vec<String>) -> (usize, usize) {
    let json = std::fs::read_to_string(data(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    let texts: Vec<Entry> = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut phrases = 0;
    for text in &texts {
        if let Some(error) = &text.error {
            failures.push(format!("[{}] {:?}\n  the reference threw: {error}", text.lang, text.text));
            continue;
        }
        let respelled = super::respell(&text.text, &text.lang);
        differ(failures, text, "respelled", &respelled, &text.respelled);
        let prepared = super::prepare_text(&text.respelled, &text.lang);
        differ(failures, text, "prepared", &prepared, &text.prepared);
        let sentences = super::split_sentences(&text.prepared);
        differ(failures, text, "sentences", &sentences, &text.sentences);
        let joined: Vec<String> =
            super::whole(text.sentences.clone()).iter().flat_map(|x| super::split_long(x, 200)).collect();
        differ(failures, text, "phrases (whole, split_long)", &joined, &text.phrases);
        let all = super::phrases(&text.text, &text.lang);
        differ(failures, text, "phrases()", &all, &text.phrases);
        for said in &text.said {
            phrases += 1;
            let mut replay = Replay { calls: said.g2p.iter().cloned().collect(), wrong: Vec::new() };
            let phonemes = super::phonemes(&said.phrase, &text.lang, &mut replay);
            let of = format!("[{}] {:?}\n  phrase {:?}", text.lang, text.text, said.phrase);
            for wrong in &replay.wrong {
                failures.push(format!("{of}\n   {wrong}"));
            }
            for (l, t, _) in &replay.calls {
                failures.push(format!("{of}\n   the reference's say({l:?}, {t:?}) was not called"));
            }
            let what = format!("phonemes of {:?}", said.phrase);
            differ(failures, text, &what, &phonemes, &said.phonemes);
            let ids = super::encode_tagged(&said.phonemes, &text.lang, vocab);
            let what = format!("ids of {:?}", said.phrase);
            differ(failures, text, &what, &ids, &Ok(said.ids.clone()));
        }
    }
    (texts.len(), phrases)
}

/// How many of the mismatches of a file are printed (all of them are counted).
const SHOWN: usize = 40;

fn run(name: &str) {
    // (The rules of words the reference was made with: this program's own have grown since.)
    let rules = std::fs::read_to_string(data("ref-speech.toml")).expect("ref-speech.toml");
    super::set_rules(super::Rules::parse(&rules).expect("the reference's rules").0);
    let vocab = std::fs::read_to_string(data("vocab.json")).expect("vocab.json");
    let vocab = Vocab::parse(&vocab).expect("vocab");
    let mut failures = Vec::new();
    let (texts, phrases) = check(name, &vocab, &mut failures);
    println!("{name}: {texts} texts, {phrases} phrases, {} mismatches", failures.len());
    assert!(
        failures.is_empty(),
        "{name}: {} mismatches\n\n{}",
        failures.len(),
        failures[..failures.len().min(SHOWN)].join("\n\n")
    );
}

#[test]
fn corpus() {
    run("ref-text.json");
}

/// The rules this program carries are all read, and a rule of a person's that cannot be is said and left out.
#[test]
fn the_rules_are_a_file() {
    let (_, wrong) = super::Rules::parse(super::russian::TEMPLATE).unwrap();
    assert!(wrong.is_empty(), "{wrong:?}");
    let theirs = "[[stress]]\nword = '^кубер'\nvowel = 1\n[[stress]]\nword = '('\nvowel = 0\n";
    let (_, wrong) = super::Rules::parse(theirs).unwrap();
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(super::Rules::parse("stress = 3").is_err());
}
