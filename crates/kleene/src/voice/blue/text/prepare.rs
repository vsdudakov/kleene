//! `prepareTextForSynthesis` (bluetts-text.js, from `blue_onnx/text_norm.py`): numbers, dates,
//! times, codes, e-mails and punctuation in words. Only Russian text is given to it (English
//! goes to its G2P as written); English is the language inside the `<en>` spans it makes.

use super::Lang;
use super::js::{self, re};
use super::numbers::{digits_words, int_words, num2words};

const SLOW_OPEN: char = '【';
const SLOW_CLOSE: char = '】';

re!(INLINE_EN_BLOCK_RE, r"(<en>[\s\S]*?<\/en>)", "i");
re!(INLINE_EN_FULL_RE, r"^<en>[\s\S]*?<\/en>$", "i");
re!(PROTECTED_SPAN_RE, r"(<en>[\s\S]*?<\/en>|【[^】]*】)", "i");
re!(PROTECTED_FULL_RE, r"^(?:<en>[\s\S]*?<\/en>|【[^】]*】)$", "i");

re!(
    EMOJI_RE,
    r"[\u{1f600}-\u{1f64f}\u{1f300}-\u{1f5ff}\u{1f680}-\u{1f6ff}\u{1f700}-\u{1f77f}\u{1f780}-\u{1f7ff}\u{1f800}-\u{1f8ff}\u{1f900}-\u{1f9ff}\u{1fa00}-\u{1fa6f}\u{1fa70}-\u{1faff}☀-⛿✀-➿\u{1f1e6}-\u{1f1ff}]+",
    "gu"
);
re!(EMAIL_RE, r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}", "g");
re!(ALNUM_MIX_TOKEN_RE, r"(?<![A-Za-z0-9])[A-Za-z0-9]+(?:[-_/][A-Za-z0-9]+)*(?![A-Za-z0-9])", "g");
re!(DATE_RE, r"(?<!\d)([0-3]?\d)[/.]([01]?\d)[/.](\d{2}|\d{4})(?!\d)", "g");
re!(TIME_RE, r"(?<!\d)([01]?\d|2[0-3]):([0-5]\d)(?!\d)", "g");
re!(GROUPED_INT_COMMA_RE, r"(?<![\p{L}\p{N}_.,])\d{1,3}(?:,\d{3})+(?![\p{L}\p{N}_.,])", "gu");
re!(PLAIN_NUMBER_RE, r"(?<![\p{L}\p{N}_])\d+(?:[.,]\d+)?(?![\p{L}\p{N}_])", "gu");
re!(LIST_MARKER_RE, "(?<![\\d/])(\\d{1,2})\\.\\s+(?=[\u{590}-\u{5ff}A-Za-z\"'(<])", "g");

const PERCENT_WORDS: [&str; 2] = ["процентов", "percent"];
const RATIO_WORDS: [&str; 2] = ["к", "to"];
const PLUS_WORDS: [&str; 2] = ["плюс", "plus"];
const EN_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
/// `num2words(day, to="ordinal", lang="en")` for days 1-31.
const EN_DAY_ORDINALS: [&str; 31] = [
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
    "twentieth",
    "twenty-first",
    "twenty-second",
    "twenty-third",
    "twenty-fourth",
    "twenty-fifth",
    "twenty-sixth",
    "twenty-seventh",
    "twenty-eighth",
    "twenty-ninth",
    "thirtieth",
    "thirty-first",
];

/// The word of `lang` in a `[ru, en]` table.
fn word(table: [&'static str; 2], lang: Lang) -> &'static str {
    match lang {
        Lang::Ru => table[0],
        Lang::En => table[1],
    }
}

/// Marks `inner` to be said slowly.
fn mark_slow(inner: &str) -> String {
    format!("{SLOW_OPEN}{inner}{SLOW_CLOSE}")
}

/// Marks `inner` slow, unless it is inside an English span already.
fn maybe_slow(inner: String, inside_en: bool) -> String {
    if inside_en { inner } else { mark_slow(&inner) }
}

/// `spokenDigits`: the digits of `digits` one by one, in words.
fn spoken_digits(digits: &str, lang: Lang) -> String {
    digits
        .chars()
        .filter_map(|d| d.to_digit(10).filter(|_| d.is_ascii_digit()))
        .filter_map(|d| int_words(u64::from(d), lang))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `strip_emoji`: drop pictographs (G2P would read them aloud), collapse whitespace.
pub fn strip_emoji(text: &str) -> String {
    js::collapse_trim(&EMOJI_RE.replace_all(text, " "))
}

/// Removes every match of `EMOJI_RE` (`normalizeIpa`).
pub fn remove_emoji(text: &str) -> String {
    EMOJI_RE.replace_all(text, "")
}

/// `_map_en_spans`: `f(segment, lang, insideEn)` over the parts of `text`, `<en>…</en>` spans
/// with their own language.
fn map_en_spans(text: &str, lang: Lang, f: impl Fn(&str, Lang, bool) -> String) -> String {
    INLINE_EN_BLOCK_RE
        .split(text)
        .iter()
        .map(|part| {
            if INLINE_EN_FULL_RE.test(part) {
                format!("<en>{}</en>", f(&part[4..part.len() - 5], Lang::En, true))
            } else {
                f(part, lang, false)
            }
        })
        .collect()
}

/// Dashes and colons that stand between words, not inside Latin words or numbers, become spaces.
fn strip_silent_separator_tokens(text: &str) -> String {
    re!(HE_THEN_LATIN, "(?<=[\u{590}-\u{5ff}])[-–—‑]+(?=[A-Za-z0-9])", "g");
    re!(LATIN_THEN_HE, "(?<=[A-Za-z0-9])[-–—‑]+(?=[\u{590}-\u{5ff}])", "g");
    re!(DASHES, r"(?<![A-Za-z])\s*[-–—‑]+\s*(?![A-Za-z])", "g");
    re!(COLONS, r"(?<!\d)\s*:+\s*(?!\d)", "g");
    let text = HE_THEN_LATIN.replace_all(text, " ");
    let text = LATIN_THEN_HE.replace_all(&text, " ");
    let text = DASHES.replace_all(&text, " ");
    let text = COLONS.replace_all(&text, " ");
    js::collapse_trim(&text)
}

/// Repeated marks become one, an ellipsis a comma, and a mark beside a sentence's end is dropped.
fn normalize_repeated_punctuation(text: &str) -> String {
    re!(DOTS, r"(?<!\d)\.{2,}(?!\d)", "g");
    re!(BANGS, r"!+", "g");
    re!(QUESTIONS, r"\?+", "g");
    re!(COMMAS, r",(?:\s*,)+", "g");
    re!(MARKS_BEFORE_END, r"\s*[,;:]+\s*(?=[.!?])", "g");
    re!(MARKS_AFTER_END, r"(?<=[.!?])\s*[,;:]+\s*", "g");
    let text = text.replace('…', ",");
    let text = DOTS.replace_all(&text, ",");
    let text = BANGS.replace_all(&text, "!");
    let text = QUESTIONS.replace_all(&text, "?");
    let text = COMMAS.replace_all(&text, ",");
    let text = MARKS_BEFORE_END.replace_all(&text, "");
    MARKS_AFTER_END.replace_all(&text, " ")
}

/// Takes headings off, turns brackets into commas, tidies repeated marks and says «anymore» as two words.
fn normalize_common_text(text: &str) -> String {
    re!(HEADING, r"(^|\s)#{1,6}\s*", "g");
    re!(OPEN_BRACKET, r"\s*[(\[{]\s*", "g");
    re!(CLOSE_BRACKET, r"\s*[)\]}]\s*", "g");
    re!(ANYMORE, r"(?<![\p{L}\p{N}_])anymore(?![\p{L}\p{N}_])", "giu");
    let text = HEADING.replace_all(text, "$1");
    // strip_brackets: an aside in brackets becomes a comma-set-off pause.
    let text = OPEN_BRACKET.replace_all(&text, ", ");
    let text = CLOSE_BRACKET.replace_all(&text, ", ");
    let text = normalize_repeated_punctuation(&text);
    ANYMORE.replace_all_with(&text, |m| {
        if m.whole().starts_with(char::is_uppercase) { "Any more".to_owned() } else { "any more".to_owned() }
    })
}

/// Quotation marks as pauses: a comma, or a full stop for the one that ends the text.
fn expand_dialogue_quotes(text: &str) -> String {
    re!(CLOSING, "(?<=\\S)\\s*[\"“„”]\\s*$", "");
    re!(OPENING, "\\s*:?\\s*[\"“„”]\\s*(?=\\S)", "g");
    re!(AFTER_WORD, "(?<=\\S)\\s*[\"“„”]", "g");
    let text = CLOSING.replace_first(text, ".");
    let text = OPENING.replace_all(&text, ", ");
    AFTER_WORD.replace_all(&text, ", ")
}

/// `emailToSpokenEnglish`: "a.b@c.com" as "a dot b at c dot com".
pub fn email_to_spoken_english(email: &str) -> String {
    re!(DOTS, r"[._]+", "g");
    re!(DASHES, r"-+", "g");
    re!(PLUSES, r"\++", "g");
    re!(LETTERS, r"^\p{L}+$", "u");
    let (local, domain) = email.split_once('@').unwrap_or(("", email));
    // (label.length <= 2 counts UTF-16 units: the same for the ASCII an address is made of)
    let spell = |label: &str| {
        if label.encode_utf16().count() <= 2 && LETTERS.test(label) {
            js::join_chars(label, " ")
        } else {
            label.to_owned()
        }
    };
    let local = PLUSES.replace_all(&DASHES.replace_all(&DOTS.replace_all(local, " dot "), " dash "), " plus ");
    let parts: Vec<String> = domain.split('.').filter(|p| !p.is_empty()).map(spell).collect();
    js::collapse_trim(&format!("{local} at {}", parts.join(" dot ")))
}

/// E-mail addresses as spoken English, outside `<en>` spans.
fn expand_emails(text: &str, lang: Lang) -> String {
    map_en_spans(text, lang, |seg, _, in_en| {
        if in_en {
            seg.to_owned()
        } else {
            EMAIL_RE.replace_all_with(seg, |m| format!("<en>{}</en>", email_to_spoken_english(m.whole())))
        }
    })
}

/// Whether a token is a code to spell: letters and digits mixed, three or more, two of one kind.
fn should_spell_alphanumeric_token(token: &str) -> bool {
    re!(SHAPE, r"^[A-Za-z0-9][A-Za-z0-9\-_/]*$", "");
    if token.is_empty() || token.contains('@') || !SHAPE.test(token) {
        return false;
    }
    let letters = token.chars().filter(char::is_ascii_alphabetic).count();
    let digits = token.chars().filter(char::is_ascii_digit).count();
    if letters == 0 || digits == 0 || (letters < 2 && digits < 2) {
        return false;
    }
    token.chars().filter(|c| !matches!(c, '-' | '_' | '/')).count() >= 3
}

/// A code said slowly: its letters in English, then its groups of digits.
fn spell_alphanumeric_code(code: &str, lang: Lang) -> String {
    let mut letters: Vec<String> = Vec::new();
    let mut groups: Vec<String> = Vec::new();
    for seg in code.split(['-', '_', '/']).filter(|s| !s.is_empty()) {
        letters.extend(seg.chars().filter(char::is_ascii_alphabetic).map(|c| c.to_ascii_uppercase().to_string()));
        let digits: String = seg.chars().filter(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            groups.push(digits);
        }
    }
    let digit_parts: Vec<String> = groups.iter().map(|g| spoken_digits(g, lang)).filter(|s| !s.is_empty()).collect();
    if letters.is_empty() && digit_parts.is_empty() {
        return String::new();
    }
    let mut blocks = Vec::new();
    if !letters.is_empty() {
        blocks.push(format!("<en>{}</en>", letters.join(" ")));
    }
    if !digit_parts.is_empty() {
        blocks.push(format!("{} .", digit_parts.join(" , ")));
    }
    mark_slow(&blocks.join(" "))
}

/// Spells the codes of letters and digits, outside `<en>` spans.
fn expand_alphanumeric_codes(text: &str, lang: Lang) -> String {
    map_en_spans(text, lang, |seg, l, in_en| {
        if in_en {
            return seg.to_owned();
        }
        ALNUM_MIX_TOKEN_RE.replace_all_with(seg, |m| {
            let token = m.whole();
            if !should_spell_alphanumeric_token(token) {
                return token.to_owned();
            }
            let spelled = spell_alphanumeric_code(token, l);
            if spelled.is_empty() { token.to_owned() } else { spelled }
        })
    })
}

/// A list's number («1.») as a word with its stop, outside `<en>` spans.
fn expand_list_markers(text: &str, lang: Lang) -> String {
    map_en_spans(text, lang, |seg, l, in_en| {
        if in_en {
            return seg.to_owned();
        }
        LIST_MARKER_RE.replace_all_with(seg, |m| match digits_words(m.group(1), l) {
            Some(word) => format!("{word}. "),
            None => m.whole().to_owned(),
        })
    })
}

/// A plus between spaces as the word, outside `<en>` spans.
fn expand_plus_sign(text: &str, lang: Lang) -> String {
    re!(PLUS, r"\s+\+\s+", "g");
    map_en_spans(text, lang, |seg, l, in_en| {
        if in_en {
            seg.to_owned()
        } else {
            let plus = word(PLUS_WORDS, l);
            PLUS.replace_all_with(seg, |_| format!(" {plus} "))
        }
    })
}

/// Times («14:30») as the hour and the minutes in words; a whole hour is the hour alone.
fn expand_times(text: &str, lang: Lang) -> String {
    map_en_spans(text, lang, |seg, l, in_en| {
        TIME_RE.replace_all_with(seg, |m| {
            let Some(hour) = digits_words(m.group(1), l) else {
                return m.whole().to_owned();
            };
            if m.group(2) == "00" {
                return maybe_slow(hour, in_en);
            }
            let Some(minute) = digits_words(m.group(2), l) else {
                return m.whole().to_owned();
            };
            maybe_slow(format!("{hour} {minute}"), in_en)
        })
    })
}

/// Numeric dates in words; a two-digit year below 70 is of the 2000s, else of the 1900s.
fn expand_dates(text: &str, lang: Lang) -> String {
    map_en_spans(text, lang, |seg, l, in_en| {
        DATE_RE.replace_all_with(seg, |m| {
            let keep = || m.whole().to_owned();
            let (Ok(day), Ok(month), Ok(mut year)) =
                (m.group(1).parse::<u64>(), m.group(2).parse::<usize>(), m.group(3).parse::<u64>())
            else {
                return keep();
            };
            if !((1..=31).contains(&day) && (1..=12).contains(&month)) {
                return keep();
            }
            if m.group(3).len() == 2 {
                year += if year < 70 { 2000 } else { 1900 };
            }
            let Some(year_word) = int_words(year, l) else {
                return keep();
            };
            match l {
                // Russian is not in text_norm.py: day, month and year as cardinals.
                Lang::Ru => {
                    let (Some(d), Some(mo)) = (int_words(day, l), int_words(month as u64, l)) else {
                        return keep();
                    };
                    maybe_slow(format!("{d} {mo} {year_word}"), in_en)
                }
                Lang::En => {
                    let day_word = EN_DAY_ORDINALS[usize::try_from(day).unwrap_or(1) - 1];
                    maybe_slow(format!("{day_word} of {} {year_word}", EN_MONTHS[month - 1]), in_en)
                }
            }
        })
    })
}

/// The percent sign as its word.
fn expand_percent_symbols(text: &str, lang: Lang) -> String {
    re!(NUMBER_PERCENT, r"(\d+(?:[.,]\d+)?)\s*%", "g");
    map_en_spans(text, lang, |seg, l, _| {
        let percent = word(PERCENT_WORDS, l);
        let seg = NUMBER_PERCENT.replace_all_with(seg, |m| format!("{} {percent}", m.group(1)));
        seg.replace('%', &format!(" {percent} "))
    })
}

/// Ratios («16:9») with the language's word for the colon.
fn expand_ratios(text: &str, lang: Lang) -> String {
    re!(RATIO, r"(?<!\d)(\d+)\s*:\s*(\d+)(?!\d)", "g");
    map_en_spans(text, lang, |seg, l, _| {
        let to = word(RATIO_WORDS, l);
        RATIO.replace_all_with(seg, |m| format!("{} {to} {}", m.group(1), m.group(2)))
    })
}

/// Numbers as words, outside protected spans; one with no words is left.
fn expand_numbers(text: &str, lang: Lang) -> String {
    let grouped =
        |m: &js::Caps| digits_words(&m.whole().replace(',', ""), lang).unwrap_or_else(|| m.whole().to_owned());
    let plain = |m: &js::Caps| {
        let raw = m.whole();
        let is_float = raw.contains('.') || raw.contains(',');
        let value = raw.replacen(',', ".", 1).parse::<f64>().ok();
        value.and_then(|v| num2words(v, lang, is_float)).unwrap_or_else(|| raw.to_owned())
    };
    PROTECTED_SPAN_RE
        .split(text)
        .iter()
        .map(|p| {
            if PROTECTED_FULL_RE.test(p) {
                p.clone()
            } else {
                PLAIN_NUMBER_RE.replace_all_with(&GROUPED_INT_COMMA_RE.replace_all_with(p, grouped), plain)
            }
        })
        .collect()
}

/// `prepare_text_for_synthesis` (`text_norm.py`) for Russian, plus one step of the release's
/// G2P input rule moved first: bracketed stage directions ("[laughs]") are removed rather
/// than read as an aside.
pub fn prepare_text_for_synthesis(text: &str) -> String {
    re!(STAGE_DIRECTION, r"\s*\[[^\]]*\]\s*", "g");
    let lang = Lang::Ru;
    let text = STAGE_DIRECTION.replace_all(text, " ");
    let text = strip_emoji(&text);
    let text = normalize_common_text(&text);
    let text = expand_dialogue_quotes(&text);
    let text = expand_emails(&text, lang);
    let text = expand_alphanumeric_codes(&text, lang);
    let text = expand_list_markers(&text, lang);
    let text = expand_plus_sign(&text, lang);
    let text = expand_times(&text, lang);
    let text = expand_dates(&text, lang);
    let text = expand_percent_symbols(&text, lang);
    let text = expand_ratios(&text, lang);
    let text = expand_numbers(&text, lang);
    strip_silent_separator_tokens(&text)
}
