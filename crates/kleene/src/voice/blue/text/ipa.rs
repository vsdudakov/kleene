//! From a phrase to token ids (bluetts-text.js): `phonemize` (TextProcessor.phonemize with
//! the release's G2Ps), `normalizeIpa` and `encodeTagged` (`blue_onnx/ipa_text.py`).

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;

use super::js::{self, re};
use super::prepare::{remove_emoji, strip_emoji};
use super::russian::russian;
use super::spans::{canonical_lang, has_inline_lang, inline_pairs, replace_lang_tags};
use super::{Say, Vocab};

re!(HEBREW_CHAR_RE, "[\u{590}-\u{5ff}]", "");
re!(CYRILLIC_CHAR_RE, "[Ѐ-ӿ]", "");
// polyg2p's English model stops after about 20 letters of an unknown word: a Latin word of
// 21+ letters is read in equal pieces of at most 14 letters.
re!(LONG_WORD_RE, r"[A-Za-z]{21,}", "g");
re!(BRACKETED, r"\s*\[[^\]]*\]\s*", "g");
re!(PY_ALNUM_RE, r"[\p{L}\p{N}]", "u");
re!(PY_WORD_END_RE, r"[\p{L}\p{N}_]$", "u");

/// `PY_WORD_END_RE.test(src)`, as V8 answers it: a letter or digit outside the Basic
/// Multilingual Plane at the end is not seen. (For a class and `$` alone V8 looks at the
/// last UTF-16 unit only, half of such a character: `/[\p{L}]$/u.test("\u{1D49C}")` is
/// false there, `/\p{L}$/u.test(...)` true.)
fn ends_in_word(src: &str) -> bool {
    src.chars().next_back().is_some_and(|c| c.len_utf16() == 1) && PY_WORD_END_RE.test(src)
}

/// `split_long_words`
fn split_long_words(text: &str) -> String {
    LONG_WORD_RE.replace_all_with(text, |m| {
        let w = m.whole();
        let n = w.len().div_ceil(14);
        let size = w.len().div_ceil(n);
        w.as_bytes().chunks(size).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
    })
}

/// `_phonemize_segment` with the release G2Ps: text with Cyrillic, or in Russian, goes to
/// the worker's `russian()`; text in a language polyg2p reads goes to the engine as it is.
/// (Text with Hebrew letters goes to the engine as "he", as the worker's `native` sends it.)
fn phonemize_segment(content: &str, lang: &str, say: &mut dyn Say) -> String {
    let content = strip_emoji(js::trim(&replace_lang_tags(content, "")));
    if content.is_empty() {
        return String::new();
    }
    let lang = canonical_alias(lang);
    let has_hebrew = HEBREW_CHAR_RE.test(&content);
    if has_hebrew || lang == "he" {
        if !has_hebrew {
            return content;
        }
        return say.say(&content, "he");
    }
    if lang == "ru" || CYRILLIC_CHAR_RE.test(&content) {
        return russian(&content, say);
    }
    if ["en", "de", "es", "it"].contains(&lang) {
        // _release_g2p: bracketed tags out; a piece with no letters or digits passes as its marks.
        let t = js::trim(&BRACKETED.replace_all(&content, " ")).to_owned();
        if !PY_ALNUM_RE.test(&t) {
            return t;
        }
        return if lang == "en" { say.say(&split_long_words(&t), lang) } else { say.say(&t, lang) };
    }
    content
}

/// `LANG_CODE_ALIASES[lang] || lang` (no lower-casing here).
fn canonical_alias(lang: &str) -> &str {
    match lang {
        "ge" => "de",
        "en-us" => "en",
        "ru-ru" => "ru",
        other => other,
    }
}

/// `phonemize`: one tag-free IPA string. With inline `<xx>…</xx>` spans each span is read
/// by its own language's G2P and given the IPA view without a final '.'; a span's '.' goes
/// too when its source does not end the text and ends in a letter or digit; pieces with no
/// letter or digit stay as written, without double quotes.
pub fn phonemize(text: &str, lang: &str, say: &mut dyn Say) -> String {
    let lang = canonical_lang(lang);
    let clean = |s: &str| js::collapse_trim(&replace_lang_tags(s, " "));
    if !has_inline_lang(text) {
        return clean(&phonemize_segment(text, &lang, say));
    }
    let mut segs: Vec<(String, &str)> = Vec::new();
    let mut last = 0;
    for m in inline_pairs(text) {
        segs.push((lang.clone(), &text[last..m.start()]));
        segs.push((canonical_lang(m.group(1)), m.group(2)));
        last = m.end();
    }
    segs.push((lang.clone(), &text[last..]));
    let live: Vec<(String, &str)> =
        segs.into_iter().map(|(lg, t)| (lg, js::trim(t))).filter(|(_, t)| !t.is_empty()).collect();
    let mut parts: Vec<String> = Vec::new();
    for (k, (lg, src)) in live.iter().enumerate() {
        if !PY_ALNUM_RE.test(src) {
            parts.push(src.replace(['"', '“', '”', '„'], ""));
            continue;
        }
        let said = phonemize_segment(src, lg, say);
        let mut ipa = normalize_ipa(&replace_lang_tags(&said, ""), false);
        if k < live.len() - 1 && ipa.ends_with('.') && !ipa.ends_with("..") && ends_in_word(src) {
            ipa.pop();
            ipa.truncate(js::trim_end(&ipa).len());
        }
        parts.push(ipa);
    }
    parts.retain(|p| !js::trim(p).is_empty());
    clean(&parts.join(" "))
}

const IPA_REPLACE: [(char, &str); 15] = [
    ('“', "\""),
    ('”', "\""),
    ('‘', "'"),
    ('’', "'"),
    ('´', "'"),
    ('`', "'"),
    ('–', "-"),
    ('‑', "-"),
    ('—', "-"),
    ('_', " "),
    ('[', " "),
    (']', " "),
    ('|', " "),
    ('^', " "),
    ('$', " "),
];
re!(AFFRICATE_TS, r"t͡s|ts(?=[^\p{L}\p{N}_]|$)", "giu");
re!(AFFRICATE_TSH, r"t͡ʃ|tʃ", "giu");
re!(AFFRICATE_DZH, r"d͡ʒ|dʒ", "giu");
re!(AFFRICATE_DZ, r"d͡z|dz", "giu");
re!(HEARTS, r"[♥☆♡©]", "g");
re!(TERMINAL_RE, r#"[.!?;:,'"')\]}…。\\』】〉》›»]$"#, "");

/// `normalize_ipa`: the training labels' view of a G2P output string.
pub fn normalize_ipa(text: &str, final_period: bool) -> String {
    let mut text: String = js::trim(text).nfd().collect();
    text = remove_emoji(&text);
    for (from, to) in IPA_REPLACE {
        text = text.replace(from, to);
    }
    text = HEARTS.replace_all(&text, "");
    for p in [",", ".", "!", "?", ";", ":", "'"] {
        text = text.replace(&format!(" {p}"), p);
    }
    for q in ["\"\"", "''", "``"] {
        while text.contains(q) {
            text = text.replace(q, &q[..1]);
        }
    }
    text = AFFRICATE_TS.replace_all(&text, "ʦ");
    text = AFFRICATE_TSH.replace_all(&text, "ʧ");
    text = AFFRICATE_DZH.replace_all(&text, "ʤ");
    text = AFFRICATE_DZ.replace_all(&text, "ʣ");
    text = js::collapse_trim(&text);
    if final_period && !TERMINAL_RE.test(&text) {
        text.push('.');
    }
    text
}

#[derive(serde::Deserialize)]
struct LangTag {
    open: String,
    close: String,
    slash: String,
}

#[derive(serde::Deserialize)]
struct VocabFile {
    char_to_id: HashMap<String, i64>,
    pad_id: Option<i64>,
    lang_tag: Option<LangTag>,
}

impl Vocab {
    /// The bundle's vocab.json: `char_to_id`, `pad_id` (0 when absent) and `lang_tag`
    /// (`<`, `>`, `/` when absent).
    ///
    /// # Errors
    /// When the JSON is not a vocab.
    pub fn parse(json: &str) -> Result<Vocab, String> {
        let file: VocabFile = serde_json::from_str(json).map_err(|e| format!("vocab.json: {e}"))?;
        let tag =
            file.lang_tag.unwrap_or(LangTag { open: "<".to_owned(), close: ">".to_owned(), slash: "/".to_owned() });
        Ok(Vocab {
            char_to_id: file.char_to_id,
            pad_id: file.pad_id.unwrap_or(0),
            open: tag.open,
            close: tag.close,
            slash: tag.slash,
        })
    }

    /// The id of a language tag's symbol in the vocabulary.
    ///
    /// # Errors
    ///
    /// `vocab.json` has no such symbol.
    fn tag_id(&self, symbol: &str) -> Result<i64, String> {
        self.char_to_id.get(symbol).copied().ok_or_else(|| format!("vocab.json has no '{symbol}' for the language tag"))
    }
}

/// `encode_tagged`: ids of `<lang>` + `normalize_ipa(ipa)` + `</lang>` (unknown symbols are
/// the pad id).
///
/// # Errors
/// When the vocab has no id for a symbol of the language tag.
pub fn encode_tagged(ipa: &str, lang: &str, vocab: &Vocab) -> Result<Vec<i64>, String> {
    let text = normalize_ipa(&replace_lang_tags(ipa, ""), true);
    let lower = lang.to_lowercase();
    let code: String = lower.split('-').next().unwrap_or("").chars().filter(char::is_ascii_lowercase).collect();
    let mut buf = [0u8; 4];
    let code_ids = code.chars().map(|c| vocab.tag_id(c.encode_utf8(&mut buf))).collect::<Result<Vec<_>, _>>();
    // (The JavaScript looks the tag's "<" up first, then the text, then the code.)
    let open = vocab.tag_id(&vocab.open)?;
    let code_ids = code_ids?;
    let close = vocab.tag_id(&vocab.close)?;
    let mut ids = vec![open];
    ids.extend(&code_ids);
    ids.push(close);
    for ch in text.chars() {
        let id = vocab.char_to_id.get(ch.encode_utf8(&mut buf)).copied();
        ids.push(id.unwrap_or(vocab.pad_id));
    }
    ids.push(open);
    ids.push(vocab.tag_id(&vocab.slash)?);
    ids.extend(&code_ids);
    ids.push(close);
    Ok(ids)
}
