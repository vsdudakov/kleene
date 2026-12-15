//! The text front end of the Blue voice, Russian and English: a port of the site's
//! JavaScript (`blue/bluetts-text.js`, `blue/num2words.js` and the worker's respelling and
//! Russian reading in `blue-worker.js`) that gives the same strings and token ids.
//!
//! `phrases()` takes a text to the phrases that are said one by one; `phonemes()` takes a
//! phrase to its IPA through the G2P engine the caller gives; `encode_tagged()` takes the
//! IPA to the model's ids. Every regex and the order of the steps are the JavaScript's,
//! quirks included.
//!
//! Scope: languages "ru" and "en". A language is "en" when its code is (in any case, or
//! "en-us"), and Russian otherwise, as the worker's `speak()` has it. Inline `<en>…</en>`
//! and `<ru>…</ru>` spans work; a tag naming any other language is dropped like any other
//! tag (`<b>`), its content read in the language around it.

#![allow(clippy::must_use_candidate)]

mod acronyms;
mod ipa;
mod js;
mod normalize;
mod numbers;
#[cfg(test)]
mod numbers_tests;
mod prepare;
#[cfg(test)]
mod reference_tests;
mod ru_rules;
mod russian;
mod spans;
mod stress;
mod trade;

use std::collections::HashMap;

use js::re;
pub use russian::{Rules, set_rules};
pub use stress::at_ease;
pub use trade::spelled;

/// The G2P engine: polyg2p's `phonemize(text, lang)`.
///
/// `lang` is "ru" or "en" for every text `phrases()` makes. (As in the JavaScript, text
/// with Hebrew letters is sent as "he", and a phrase given to `phonemes()` with a span
/// tagged `<de>`, `<es>` or `<it>` is sent in that language.)
pub trait Say {
    /// The phonemes of `text` in `lang`.
    fn say(&mut self, text: &str, lang: &str) -> String;
}

/// The bundle's vocab.json: the ids of the IPA symbols and of the language tag's marks.
pub struct Vocab {
    char_to_id: HashMap<String, i64>,
    pad_id: i64,
    open: String,
    close: String,
    slash: String,
}

/// One of the two languages of this port.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Lang {
    Ru,
    En,
}

impl Lang {
    /// English when the code names it, Russian otherwise.
    fn of(lang: &str) -> Lang {
        spans::model_lang(lang).unwrap_or(Lang::Ru)
    }

    fn code(self) -> &'static str {
        match self {
            Lang::Ru => "ru",
            Lang::En => "en",
        }
    }
}

/// Names the pronunciation reads wrong as they are written, written as they are said
/// (the worker's `respell`). A rule of one language applies when `lang` is exactly its code.
pub fn respell(text: &str, lang: &str) -> String {
    russian::respell(text, lang)
}

re!(SLOW_MARKS, r"[【】]", "g");
re!(BLANKS, r"[ \t]+", "g");

/// `prepareOne`: one language's normaliser on text without spans.
fn prepare_one(text: &str, lang: Lang) -> String {
    match lang {
        Lang::Ru => {
            let text = prepare::prepare_text_for_synthesis(text);
            let text = BLANKS.replace_all(&SLOW_MARKS.replace_all(&text, " "), " ");
            js::trim(&text).to_owned()
        }
        Lang::En => js::trim(text).to_owned(),
    }
}

/// `prepareSpans`: the text outside inline spans in the base language, each span's content
/// in its own. A piece's leading or trailing whitespace becomes one space.
fn prepare_spans(text: &str, lang: Lang) -> String {
    if !spans::has_inline_lang(text) {
        return prepare_one(text, lang);
    }
    let keep_ws = |piece: &str, lg: Lang| {
        if !spans::has_py_non_space(piece) {
            return piece.to_owned();
        }
        let core = prepare_one(piece, lg);
        let lead = if spans::has_py_lead(piece) { " " } else { "" };
        let trail = if spans::has_py_trail(piece) { " " } else { "" };
        format!("{lead}{core}{trail}")
    };
    let mut out = String::new();
    let mut last = 0;
    for m in spans::inline_pairs(text) {
        out.push_str(&keep_ws(&text[last..m.start()], lang));
        let name = m.group(1);
        let inner = match spans::model_lang(name) {
            Some(lg) => keep_ws(m.group(2), lg),
            None => m.group(2).to_owned(),
        };
        out.push_str(&spans::tagged(name, &inner));
        last = m.end();
    }
    out.push_str(&keep_ws(&text[last..], lang));
    js::trim(&out).to_owned()
}

/// The text a language's G2P reads (`prepareText`): pictographs and invisible marks out,
/// inline tags flattened; the bot rules before (span by span, each in its language); the
/// language's own normaliser (Russian numbers in words; English as written); the bot rules
/// after; then Latin all-caps acronyms read as letters.
pub fn prepare_text(text: &str, lang: &str) -> String {
    let lang = Lang::of(lang);
    let raw = spans::flatten_tags(&normalize::strip_invisible(&normalize::strip_pictographs(text)));
    let before = spans::per_span(&raw, lang, normalize::normalize_before);
    let prepared = spans::per_span(&prepare_spans(&before, lang), lang, normalize::normalize_after);
    acronyms::spell_acronyms(&prepared, lang)
}

// blue_onnx chunk_text's sentence split. Python's \b is Unicode-aware, JS's is ASCII-only,
// so the boundary before a one-letter initial is spelled out.
re!(
    SENTENCE_SPLIT_RE,
    r"(?<!Mr\.)(?<!Mrs\.)(?<!Ms\.)(?<!Dr\.)(?<!Prof\.)(?<!Sr\.)(?<!Jr\.)(?<!Ph\.D\.)(?<!etc\.)(?<!e\.g\.)(?<!i\.e\.)(?<!vs\.)(?<!Inc\.)(?<!Ltd\.)(?<!Co\.)(?<!Corp\.)(?<!St\.)(?<!Ave\.)(?<!Blvd\.)(?<!(?<![\p{L}\p{N}_])[A-Z]\.)(?<=[.!?])\s+",
    "u"
);

/// The sentences of a prepared text (`splitSentences`).
pub fn split_sentences(text: &str) -> Vec<String> {
    let mut out = SENTENCE_SPLIT_RE.split(js::trim(text));
    out.retain(|s| !s.is_empty());
    out
}

/// A sentence of a word or two is said with the one after it, as one piece; the last one
/// goes with the one before (the worker's `whole`).
pub fn whole(sentences: Vec<String>) -> Vec<String> {
    russian::whole(sentences)
}

/// A sentence longer than `max` characters in pieces (`splitLong`): cut after the last
/// comma, else at the last space, past a quarter of the window, else at the window.
/// (`max` 0 never ends in the JavaScript; it is taken as 1.)
pub fn split_long(s: &str, max: usize) -> Vec<String> {
    let max = max.max(1);
    let mut out = Vec::new();
    let mut cps: Vec<char> = js::trim(s).chars().collect();
    while cps.len() > max {
        // (k from max - 1 down while k > max / 4)
        let last = |mark: char| (0..max).rev().take_while(|k| 4 * k > max).find(|&k| cps[k] == mark);
        let cut = last(',').map(|k| k + 1).or_else(|| last(' ')).unwrap_or(max);
        let piece: String = cps[..cut].iter().collect();
        let piece = js::trim(&piece);
        if !piece.is_empty() {
            out.push(piece.to_owned());
        }
        let rest: String = cps[cut..].iter().collect();
        cps = js::trim(&rest).chars().collect();
    }
    let rest: String = cps.iter().collect();
    let rest = js::trim(&rest);
    if !rest.is_empty() {
        out.push(rest.to_owned());
    }
    out
}

/// A text to the phrases said one by one, as the worker's `speak()` chains them:
/// `respell` → `prepare_text` → `split_sentences` → `whole` → `split_long(200)`.
pub fn phrases(text: &str, lang: &str) -> Vec<String> {
    let lang = Lang::of(lang).code();
    let prepared = prepare_text(&respell(text, lang), lang);
    whole(split_sentences(&prepared)).iter().flat_map(|x| split_long(x, 200)).collect()
}

re!(SPACE_BEFORE_MARK, r"[ \t]+([.,!?;:…])", "g");

/// A phrase's phonemes: `phonemize` (the worker's `russian()` for Russian text) with the
/// space before a mark removed.
pub fn phonemes(phrase: &str, lang: &str, say: &mut dyn Say) -> String {
    SPACE_BEFORE_MARK.replace_all(&ipa::phonemize(phrase, lang, say), "$1")
}

/// The ids of `<lang>` + the normalised IPA + `</lang>` (`encodeTagged`); a symbol the
/// vocab does not have is its pad id.
///
/// # Errors
/// When the vocab has no id for a symbol of the language tag.
pub fn encode_tagged(ipa: &str, lang: &str, vocab: &Vocab) -> Result<Vec<i64>, String> {
    ipa::encode_tagged(ipa, lang, vocab)
}
