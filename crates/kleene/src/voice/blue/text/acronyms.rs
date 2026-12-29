//! Latin all-caps acronyms read as letters (`spellAcronyms`, bluetts-text.js;
//! `site_flow.spell_acronyms` of `BlueV3`), run on the prepared text outside every span and tag.

use super::Lang;
use super::js::{Caps, re};
use super::spans::outside_spans;

const ACR_SAY_AS_WORD: [&str; 6] = ["COVID", "RAM", "ROM", "PIN", "SIM", "GIF"];
const ACR_WORDS: [&str; 14] =
    ["NASA", "NATO", "UNESCO", "UNICEF", "LASER", "RADAR", "FIFA", "IKEA", "COVID", "RAM", "ROM", "PIN", "SIM", "GIF"];
const ACR_CODES: [&str; 14] =
    ["USD", "EUR", "GBP", "ILS", "NIS", "RUB", "CHF", "JPY", "CNY", "KB", "MB", "GB", "TB", "PB"];
const ACR_EN_FUNCTION: [&str; 2] = ["US", "IT"];

re!(ACR_DOTTED_RE, r"(?<![\p{L}\p{N}_.])((?:[A-Z]\.)+[A-Z])(\.)?(?![\p{L}\p{N}_])", "gu");
re!(ACR_DOT_KEEP_RE, r"[ \t]*(?:$|\n)|[ \t]+\p{Lu}", "u");
re!(
    ACR_TOKEN_RE,
    r"(?<![\p{L}\p{N}_])(?<![\p{L}\p{N}][.'’])(?<![A-Za-z0-9Ѐ-ӿ]-)([A-Z]{2,})(s['’]|['’]s|s)?(?![\p{L}\p{N}_])(?![.'’][\p{L}\p{N}])(?!-[A-Za-z0-9])",
    "gu"
);
re!(ACR_AFTER_NUMBER_RE, r"\p{Nd}[ \t]?$", "u");
re!(ACR_RU_CODE_RE, r"<en>([A-Z](?: [A-Z])+)<\/en>", "g");
re!(ACR_RU_SPAN_MARK_RE, r"(<en>[^<]*)<\/en>([,;:]+)", "g");
re!(ACR_RU_QUOTED_RE, "[«»„“”\"]?(<en>[^<]*<\\/en>)[«»„“”\"]?", "g");
re!(ACR_SENTENCE_SPLIT_RE, r"((?<=[.!?…])[ \t]+|\n)", "");
re!(ACR_WORD_RE, r"\p{L}+(?:['’-]\p{L}+)*", "gu");
re!(ROMAN_RE, r"^(?=[MDCLXVI])M{0,3}(?:CM|CD|D?C{0,3})(?:XC|XL|L?X{0,3})(?:IX|IV|V?I{0,3})$", "");
re!(RU_CENTURY_AFTER_RE, r"^[ \t]+(?:век|столети)", "iu");
re!(LETTER, r"\p{L}", "gu");
re!(UPPER, r"\p{Lu}", "u");
re!(LOWER, r"\p{Ll}", "u");
re!(CDM, r"[CDM]", "");

/// `t.split(ACR_SENTENCE_SPLIT_RE)`: sentences at the even places, what parted them at the odd.
pub fn split_sentences_kept(text: &str) -> Vec<String> {
    ACR_SENTENCE_SPLIT_RE.split(text)
}

/// `is_caps_text`: at least three all-caps words (2+ letters), two of 4+, and over 2/3 of the words.
pub fn is_caps_text(sentence: &str) -> bool {
    let words = ACR_WORD_RE.match_all(sentence);
    let caps: Vec<usize> = words
        .iter()
        .map(Caps::whole)
        .filter(|w| UPPER.test(w) && !LOWER.test(w))
        .map(|w| LETTER.count(w))
        .filter(|&n| n >= 2)
        .collect();
    let long_caps = caps.iter().filter(|&&n| n >= 4).count();
    caps.len() >= 3 && long_caps >= 2 && 3 * caps.len() > 2 * words.len()
}

/// `acronym_letters`: English letter names, forced ("GPU" -> "G-P-U"); over 5 letters,
/// near-equal groups of at most 5. (`letters` is ASCII.)
fn acronym_letters(letters: &str) -> String {
    let n = letters.len();
    let groups = n.div_ceil(5).max(1);
    let size = n / groups;
    let extra = n % groups;
    let mut out = Vec::new();
    let mut i = 0;
    for g in 0..groups {
        let k = size + usize::from(g < extra);
        out.push(super::js::join_chars(&letters[i..i + k], "-"));
        i += k;
    }
    out.join(" ")
}

/// `acronym_plural`: "GPUs" -> "G-P U's"; a lone "A" is the article, so "AIs" stays "A-I".
fn acronym_plural(base: &str) -> String {
    let (head, last) = base.split_at(base.len() - 1);
    if base.len() >= 3 {
        format!("{} {last}'s", acronym_letters(head))
    } else if !base.starts_with('A') {
        format!("{head} {last}'s")
    } else {
        acronym_letters(base)
    }
}

/// Whether a capital token is a Roman numeral; a short one with C, D or M only before a Russian word for a century.
fn is_roman_numeral(token: &str, after: &str) -> bool {
    ROMAN_RE.test(token) && (!CDM.test(token) || token.len() >= 3 || RU_CENTURY_AFTER_RE.test(after))
}

/// A dotted acronym («U.S.A.») as its letters; its last stop is kept where it ends the sentence.
fn dotted(m: &Caps, lang: Lang) -> String {
    let letters = m.group(1).replace('.', "");
    let keep = if m.get(2).is_some() && ACR_DOT_KEEP_RE.test_at(m.text(), m.end()) { "." } else { "" };
    match lang {
        Lang::Ru => format!("<en>{}</en>{keep}", acronym_letters(&letters)),
        Lang::En => format!("{}{keep}", acronym_letters(&letters)),
    }
}

/// The acronyms of one sentence as they are said: spelled, as a word, or left, by the lists and the language.
fn sentence(s: &str, lang: Lang) -> String {
    let caps_text = is_caps_text(s);
    ACR_TOKEN_RE.replace_all_with(s, |m| {
        let whole = m.whole();
        let base = m.group(1);
        let suffix = m.get(2).is_some_and(|x| !x.is_empty());
        if ACR_CODES.contains(&base) {
            return whole.to_owned();
        }
        if ACR_SAY_AS_WORD.contains(&base) && lang == Lang::En && !suffix {
            return format!("{}{}", &base[..1], base[1..].to_lowercase());
        }
        if caps_text || ACR_WORDS.contains(&base) {
            return whole.to_owned();
        }
        if suffix {
            return match lang {
                Lang::Ru => format!("<en>{}</en>", acronym_plural(base)),
                Lang::En => acronym_plural(base),
            };
        }
        match lang {
            Lang::Ru => {
                if is_roman_numeral(base, m.after()) {
                    return whole.to_owned();
                }
                if base.len() <= 3 { format!("<en>{}</en>", acronym_letters(base)) } else { format!("<en>{base}</en>") }
            }
            Lang::En => {
                if ACR_EN_FUNCTION.contains(&base) || (base == "AM" && ACR_AFTER_NUMBER_RE.test(m.before())) {
                    acronym_letters(base)
                } else {
                    whole.to_owned()
                }
            }
        }
    })
}

/// `spell_acronyms`: dotted initialisms, plurals and possessives, Russian (whose G2P
/// lower-cases Latin), English US/IT/AM-after-a-number, acronyms said as words, and the
/// Russian code speller's `<en>A B</en>`. A sentence written in capitals is not touched.
pub fn spell_acronyms(text: &str, lang: Lang) -> String {
    let piece = |t: &str| {
        let t = ACR_DOTTED_RE.replace_all_with(t, |m| dotted(m, lang));
        let t: String = split_sentences_kept(&t)
            .iter()
            .enumerate()
            .map(|(k, p)| if k % 2 == 1 { p.clone() } else { sentence(p, lang) })
            .collect();
        // ru: a ",;:" right after a new span goes inside it (the Russian G2P drops a mark
        // that starts its piece)
        match lang {
            Lang::Ru => ACR_RU_SPAN_MARK_RE.replace_all(&t, "$1$2</en>"),
            Lang::En => t,
        }
    };
    match lang {
        Lang::Ru => {
            let text = ACR_RU_CODE_RE
                .replace_all_with(text, |m| format!("<en>{}</en>", acronym_letters(&m.group(1).replace(' ', ""))));
            // a quote mark touching an <en> span is removed
            ACR_RU_QUOTED_RE.replace_all(&outside_spans(&text, piece), "$1")
        }
        Lang::En => outside_spans(text, piece),
    }
}
