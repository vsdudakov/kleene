//! The bot rules (bluetts-text.js, from `site_flow.py` of `BlueV3`): what is done to the raw text
//! before a language's own normaliser (`normalize_before`) and after it (`normalize_after`).
//! Every regex and the order of the steps are the JavaScript's.

use super::Lang;
use super::js::{self, re};
use super::prepare::email_to_spoken_english;
use super::ru_rules;
use super::spans::{outside_spans, py_strip, sub_outside, sub_outside_str, tagged};

// What EMOJI_RE misses: the emoji variation selector, the zero-width joiner, pictographs
// outside its ranges, keycap marks, the tag characters of subdivision flags and © ® ™.
re!(
    PICTOGRAPH_RE,
    r"[ \t]*(?:\p{Emoji_Presentation}|\p{Extended_Pictographic}(?=\uFE0F)|[\uFE0E\uFE0F\u200D\u20E3]|[\u{E0020}-\u{E007F}]|[©®™])(?:[ \t]*(?:\p{Emoji_Presentation}|\p{Extended_Pictographic}(?=\uFE0F)|[\uFE0E\uFE0F\u200D\u20E3]|[\u{E0020}-\u{E007F}]|[©®™]))*[ \t]*",
    "gu"
);
const PICTO_CLOSE: &str = ".,!?;:…)]}»\"'”’\n";
re!(KEYCAP_SYMBOL_RE, r"[#*]\uFE0F?\u20E3", "gu");

/// `strip_pictographs`: the keycaps of "#" and "*" go whole (a digit keycap keeps its digit). A pictograph
/// run, with the spaces and tabs around it, becomes one space, or nothing at the start of
/// the text or a line, at its end, or before a newline or closing punctuation.
pub fn strip_pictographs(text: &str) -> String {
    let text = KEYCAP_SYMBOL_RE.replace_all(text, "");
    PICTOGRAPH_RE.replace_all_with(&text, |m| {
        let closes = m.after().chars().next().is_none_or(|c| PICTO_CLOSE.contains(c));
        if m.start() == 0 || m.before().ends_with('\n') || closes { String::new() } else { " ".to_owned() }
    })
}

// Bidi marks and isolates, zero-width spaces and joiners, word joiners, the BOM and the
// soft hyphen are removed; C0 controls other than tab, newline and CR, and DEL, become a space.
re!(INVISIBLE_RE, r"[\u00AD\u200B-\u200F\u202A-\u202E\u2060-\u2064\u2066-\u2069\uFEFF]", "g");
re!(CONTROL_RE, r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]", "g");

/// `strip_invisible`
pub fn strip_invisible(text: &str) -> String {
    CONTROL_RE.replace_all(&INVISIBLE_RE.replace_all(text, ""), " ")
}

/// The word of `lang` in a `[ru, en]` table.
fn word(table: [&'static str; 2], lang: Lang) -> &'static str {
    match lang {
        Lang::Ru => table[0],
        Lang::En => table[1],
    }
}

// ── phone numbers ───────────────────────────────────────────────────────────

// 7-15 digits in groups split by "-", spaces or "( )"; phone_groups decides.
re!(
    PHONE_RE,
    r"(?<![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}+.,/:-])(\+[ ]?)?(?:\([0-9]{1,5}\)[ -]?|[0-9]{1,5}[ -])(?:\([0-9]{1,5}\)[ -]?|[0-9]{1,5}[ -]){0,5}[0-9]{2,8}(?![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}/:-]|[.,][0-9])",
    "gu"
);

/// `_phone_groups`: `(plus, groups)` when `raw` is a phone number. A "(0)" after a leading
/// "+" is dropped; 7-15 digits, starting with "+", "(" or "0" or in three groups or more;
/// a thousands-grouped number under nine digits and an ISO date are not.
fn phone_groups(raw: &str) -> Option<(bool, Vec<String>)> {
    re!(TRUNK_ZERO, r"\(0\)[ -]?", "g");
    re!(DIGITS, r"[0-9]+", "g");
    re!(ISO, r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$", "");
    let plus = raw.starts_with('+');
    let paren = raw.contains('(');
    let raw = if plus { TRUNK_ZERO.replace_all(raw, "") } else { raw.to_owned() };
    let groups: Vec<String> = DIGITS.match_all(&raw).iter().map(|m| m.whole().to_owned()).collect();
    let digits: usize = groups.iter().map(String::len).sum();
    if !(7..=15).contains(&digits) {
        return None;
    }
    if !(plus || paren || groups.len() >= 3 || groups[0].starts_with('0')) {
        return None;
    }
    if !plus
        && !paren
        && !raw.contains('-')
        && digits < 9
        && groups[0].len() <= 3
        && groups[1..].iter().all(|g| g.len() == 3)
    {
        return None;
    }
    if ISO.test(&py_strip(&raw)) {
        return None;
    }
    Some((plus, groups))
}

/// `spell_phone_numbers` (English): a phone number read digit by digit, a short pause
/// between its groups ("555-123-4567" as "5 5 5, 1 2 3, 4 5 6 7").
fn spell_phone_numbers(text: &str) -> String {
    sub_outside(&PHONE_RE, text, |m| {
        let Some((plus, groups)) = phone_groups(m.whole()) else {
            return m.whole().to_owned();
        };
        let spoken = groups.iter().map(|g| js::join_chars(g, " ")).collect::<Vec<_>>().join(", ");
        if plus { format!("plus {spoken}") } else { spoken }
    })
}

/// `spell_he_ru_phones` (Russian): group by group ("плюс 7, 495, 123, 45, 67").
fn spell_ru_phones(text: &str) -> String {
    sub_outside(&PHONE_RE, text, |m| {
        let Some((plus, groups)) = phone_groups(m.whole()) else {
            return m.whole().to_owned();
        };
        let spoken = groups
            .iter()
            .map(|g| if g.starts_with('0') && g.len() > 1 { js::join_chars(g, " ") } else { g.clone() })
            .collect::<Vec<_>>()
            .join(", ");
        if plus { format!("плюс {spoken}") } else { spoken }
    })
}

// ── e-mail addresses ────────────────────────────────────────────────────────

re!(
    BOT_EMAIL_RE,
    r"(?<![A-Za-z0-9._%+])(?<![A-Za-z0-9]-)[A-Za-z0-9][A-Za-z0-9._%+-]*@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}(?![A-Za-z0-9])",
    "g"
);
re!(DIGIT_EDGE_RE, r"(?<=[0-9])(?=[0-9A-Za-z])|(?<=[A-Za-z])(?=[0-9])", "g");

/// `tag_emails` (English): an e-mail address read whole, digits one by one
/// ("<en>test 1 2 3 at gmail dot com</en>"). Russian keeps `prepare`'s own reading.
fn tag_emails(text: &str) -> String {
    sub_outside(&BOT_EMAIL_RE, text, |m| {
        let spoken = email_to_spoken_english(m.whole());
        tagged("en", &DIGIT_EDGE_RE.replace_all(&spoken, " "))
    })
}

// ── numbers, dates, units, handles, URLs, Markdown ──────────────────────────

const MINUS_WORDS: [&str; 2] = ["минус", "minus"];
const POINT_WORDS: [&str; 2] = ["точка", "point"];
const RANGE_WORDS: [&str; 2] = ["до", "to"];

/// The word for an arithmetic sign; any other is the equals.
fn math_word(op: &str, lang: Lang) -> &'static str {
    match op {
        "+" => word(["плюс", "plus"], lang),
        "−" => word(["минус", "minus"], lang),
        "×" => word(["умножить на", "times"], lang),
        "÷" => word(["разделить на", "divided by"], lang),
        _ => word(["равно", "equals"], lang),
    }
}

// Arithmetic between numbers: "2 + 2 = 4", "3 × 4", "8 ÷ 2", "5 − 3" (U+2212).
re!(MATH_RE, r"(?<=[0-9])[ \t]*([+=×÷−])[ \t]*(?=[0-9(−])", "g");
/// Arithmetic signs between numbers, as words.
fn expand_math(text: &str, lang: Lang) -> String {
    sub_outside(&MATH_RE, text, |m| format!(" {} ", math_word(m.group(1), lang)))
}

// A minus sign glued to a number at a word start: "-5", "−5", "(-3" (and, in Hebrew, after
// a prefix letter).
re!(
    UNARY_MINUS_RE,
    "(?:(?:(?<![\\s\\S])|(?<=\\n))|(?<=[\\t\\n\\v\\f\\r \\x85\\xa0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000(\\[])|(?<=(?:(?<![\\s\\S])|[\\t\\n\\v\\f\\r \\x85\\xa0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000])[\u{5d5}\u{5d4}\u{5d1}\u{5dc}\u{5de}\u{5e9}\u{5db}]{1,3}-))[-−](?=[0-9])",
    "gu"
);
/// A minus before a number, as the word.
fn expand_unary_minus(text: &str, lang: Lang) -> String {
    sub_outside_str(&UNARY_MINUS_RE, text, &format!("{} ", word(MINUS_WORDS, lang)))
}

// Fractions with a one-digit numerator below a denominator of 2-10: "1/2", "3/4".
re!(FRACTION_RE, r"(?<![0-9/.,:])([1-9])\/([1-9]|10)(?![0-9]|\/|[.,:][0-9])", "g");
const EN_NUM: [&str; 10] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"];
const EN_DEN: [&str; 11] =
    ["", "", "half", "third", "quarter", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"];
const RU_NUM_F: [&str; 10] = ["ноль", "одна", "две", "три", "четыре", "пять", "шесть", "семь", "восемь", "девять"];
const RU_DEN: [[&str; 2]; 11] = [
    ["", ""],
    ["", ""],
    ["вторая", "вторых"],
    ["третья", "третьих"],
    ["четвёртая", "четвёртых"],
    ["пятая", "пятых"],
    ["шестая", "шестых"],
    ["седьмая", "седьмых"],
    ["восьмая", "восьмых"],
    ["девятая", "девятых"],
    ["десятая", "десятых"],
];

/// `fraction_words`: n/d (1 <= n < d <= 10) in words.
fn fraction_words(n: usize, d: usize, lang: Lang) -> Option<String> {
    if !(n >= 1 && n < d && d <= 10) {
        return None;
    }
    Some(match lang {
        Lang::En => {
            let den = match (n > 1, d) {
                (true, 2) => "halves".to_owned(),
                (true, _) => format!("{}s", EN_DEN[d]),
                (false, _) => EN_DEN[d].to_owned(),
            };
            format!("{} {den}", EN_NUM[n])
        }
        Lang::Ru => format!("{} {}", RU_NUM_F[n], RU_DEN[d][usize::from(n != 1)]),
    })
}
/// Simple fractions as words; one with no words is left.
fn expand_fractions(text: &str, lang: Lang) -> String {
    sub_outside(&FRACTION_RE, text, |m| {
        let (n, d) = (m.group(1).parse().unwrap_or(0), m.group(2).parse().unwrap_or(0));
        fraction_words(n, d, lang).unwrap_or_else(|| m.whole().to_owned())
    })
}

// Scores and ratios with a one-digit right side ("3:1"); a time has two-digit minutes.
re!(SCORE_RE, r"(?<![0-9:.,])([0-9]{1,2})[ \t]*:[ \t]*([0-9])(?![0-9:])", "g");
/// Scores («3:1») as «3 to 1».
fn expand_scores(text: &str) -> String {
    sub_outside(&SCORE_RE, text, |m| format!("{} to {}", m.group(1), m.group(2)))
}

// Dotted versions and addresses with three parts or more ("1.5.2", "192.168.1.1"), unless
// the parts read as a date.
re!(VERSION_RE, r"(?<![0-9.,])[0-9]+(?:\.[0-9]+){2,}(?![0-9]|\.[0-9])", "g");
/// `Number(digits)` where only its place among small numbers matters.
fn number(digits: &str) -> f64 {
    digits.parse().unwrap_or(f64::NAN)
}
/// Whether three dotted numbers are a day, a month and a year of two or four digits.
fn looks_like_date(parts: &[&str]) -> bool {
    parts.len() == 3
        && (1.0..=31.0).contains(&number(parts[0]))
        && (1.0..=12.0).contains(&number(parts[1]))
        && (parts[2].len() == 2 || parts[2].len() == 4)
}
/// Dotted versions with the word for the point between the numbers; a date is left.
fn expand_versions(text: &str, lang: Lang) -> String {
    sub_outside(&VERSION_RE, text, |m| {
        let parts: Vec<&str> = m.whole().split('.').collect();
        if looks_like_date(&parts) {
            m.whole().to_owned()
        } else {
            parts.join(&format!(" {} ", word(POINT_WORDS, lang)))
        }
    })
}

// Time ranges "14:30-16:00" (any dash).
re!(TIME_RANGE_RE, r"(?<![0-9:])([0-9]{1,2}:[0-9]{2})[ \t]*[-–—][ \t]*([0-9]{1,2}:[0-9]{2})(?![0-9:])", "g");
/// A range of times with the word «to» for the dash.
fn expand_time_ranges(text: &str, lang: Lang) -> String {
    let to = word(RANGE_WORDS, lang);
    sub_outside(&TIME_RANGE_RE, text, |m| format!("{} {to} {}", m.group(1), m.group(2)))
}

// Number ranges "10-20", "2020-2024" (English).
re!(
    NUM_RANGE_RE,
    r"(?<![0-9+\-–]|[0-9][.,:/]|[0-9][ \t])([0-9]{1,4})[ \t]*[-–][ \t]*([0-9]{1,4})(?![0-9]|[.,:/][0-9]|[ \t]?[-–][0-9])",
    "g"
);
/// A range of numbers with the word «to» for the dash.
fn expand_number_ranges(text: &str, lang: Lang) -> String {
    let to = word(RANGE_WORDS, lang);
    sub_outside(&NUM_RANGE_RE, text, |m| format!("{} {to} {}", m.group(1), m.group(2)))
}

// ISO dates "2026-11-15".
re!(ISO_DATE_RE, r"(?<![0-9.\-/])([0-9]{4})-([0-9]{2})-([0-9]{2})(?![0-9-])", "g");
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
/// ISO dates (`2024-05-01`) as the language writes a date; one that is no date is left.
fn expand_iso_dates(text: &str, lang: Lang) -> String {
    sub_outside(&ISO_DATE_RE, text, |m| {
        let part = |i| m.group(i).parse::<usize>().unwrap_or(0);
        let (y, mo, d) = (part(1), part(2), part(3));
        if !((1..=12).contains(&mo) && (1..=31).contains(&d)) {
            return m.whole().to_owned();
        }
        match lang {
            Lang::En => format!("{} {d}, {y}", EN_MONTHS[mo - 1]),
            Lang::Ru => format!("{d:02}.{mo:02}.{y}"),
        }
    })
}

// Degrees "25°C", "25 °F", "30°".
re!(DEGREES_RE, r"([0-9]+(?:[.,][0-9]+)?)[ \t]?°[ \t]?([CF](?![A-Za-z]))?", "g");
/// Degrees as words, with the scale's name where it is given.
fn expand_degrees(text: &str, lang: Lang) -> String {
    sub_outside(&DEGREES_RE, text, |m| {
        let num = m.group(1);
        let scale = m.group(2);
        let (unit, name) = match lang {
            Lang::En => (
                if num == "1" { "degree" } else { "degrees" },
                match scale {
                    "C" => " Celsius",
                    "F" => " Fahrenheit",
                    _ => "",
                },
            ),
            Lang::Ru => (
                ru_rules::count_form(num, ["градус", "градуса", "градусов"]),
                match scale {
                    "C" => " Цельсия",
                    "F" => " по Фаренгейту",
                    _ => "",
                },
            ),
        };
        format!("{num} {unit}{name}")
    })
}

// Units after a number (English). [singular, plural]
re!(
    UNIT_RE,
    r"([0-9]+(?:[.,][0-9]+)?)[ \t]?(km\/h|km|kg|cm|mm|mg|ml|m|g|l)(?![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}/])",
    "gu"
);
/// An English unit's name, one and many; any other is the liter.
fn en_unit(unit: &str) -> [&'static str; 2] {
    match unit {
        "km/h" => ["kilometer per hour", "kilometers per hour"],
        "km" => ["kilometer", "kilometers"],
        "kg" => ["kilogram", "kilograms"],
        "cm" => ["centimeter", "centimeters"],
        "mm" => ["millimeter", "millimeters"],
        "mg" => ["milligram", "milligrams"],
        "ml" => ["milliliter", "milliliters"],
        "m" => ["meter", "meters"],
        "g" => ["gram", "grams"],
        _ => ["liter", "liters"],
    }
}
/// Metric units after a number as English words.
fn expand_en_units(text: &str) -> String {
    sub_outside(&UNIT_RE, text, |m| {
        let num = m.group(1);
        format!("{num} {}", en_unit(m.group(2))[usize::from(num != "1")])
    })
}

// Card numbers (four groups of four) are read digit by digit, group by group.
re!(CARD_RE, r"(?<![0-9-])[0-9]{4}([ -])[0-9]{4}\1[0-9]{4}\1[0-9]{4}(?![0-9-])", "g");
/// Card numbers digit by digit, a comma between the groups.
fn spell_cards(text: &str) -> String {
    re!(FOUR, r"[0-9]{4}", "g");
    sub_outside(&CARD_RE, text, |m| {
        FOUR.match_all(m.whole()).iter().map(|g| js::join_chars(g.whole(), " ")).collect::<Vec<_>>().join(", ")
    })
}

// Handles: "@name" is read as the name, "#tag" as the tag.
re!(
    MENTION_RE,
    r"(?<![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}@.])@([A-Za-z0-9_]{2,})(?![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}@])",
    "gu"
);
re!(HASHTAG_RE, r"(?<![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}&#])#(?=\p{L})", "gu");
/// Takes the `@` off mentions and the `#` off hashtags.
fn strip_handles(text: &str) -> String {
    sub_outside_str(&HASHTAG_RE, &sub_outside_str(&MENTION_RE, text, "$1"), "")
}

// URLs: "https://www.example.co.il/path?x=1" as "w w w dot example dot co dot i l slash
// path" in English (scheme, query and fragment dropped, digits as words).
re!(
    URL_RE,
    r"(?<![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}@./])(?:(?:https?:\/\/|www\.)[^\t\n\v\f\r \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000<>]+|[A-Za-z0-9][A-Za-z0-9-]*(?:\.[A-Za-z0-9-]+)*\.(?:com|org|net|io|ai|co|il|ru|de|es|it|uk|fr|eu|info|app|dev|me|tv|edu|gov)(?:\.[a-z]{2})?(?:\/[^\t\n\v\f\r \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000<>]*)?)(?![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}@])",
    "giu"
);
re!(URL_TRAIL_RE, "[.,;:!?)\\]}»\"'”’]+$", "u");

/// `spoken_url`
fn spoken_url(url: &str) -> String {
    // (/^https?:\/\//i. Without the u flag JavaScript's "s" is not U+017F, regress's is:
    // the cases are written out.)
    re!(SCHEME, r"^[Hh][Tt][Tt][Pp][Ss]?:\/\/", "");
    re!(QUERY, r"[?#]", "");
    re!(END_SLASHES, r"\/+$", "");
    re!(DOTS, r"[._]+", "g");
    re!(DASHES, r"-+", "g");
    re!(LETTERS, r"^\p{L}+$", "u");
    re!(DIGIT, r"[0-9]", "g");
    let url = SCHEME.replace_first(url, "");
    let url = END_SLASHES.replace_first(&QUERY.split(&url).swap_remove(0), "");
    let (host, path) = url.split_once('/').unwrap_or((&url, ""));
    let spell = |label: &str| {
        if label.to_lowercase() == "www" {
            "w w w".to_owned()
        } else if label.chars().count() <= 2 && LETTERS.test(label) {
            js::join_chars(label, " ")
        } else {
            label.replace('-', " dash ")
        }
    };
    let mut words = host.split('.').filter(|l| !l.is_empty()).map(spell).collect::<Vec<_>>().join(" dot ");
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        let seg = DASHES.replace_all(&DOTS.replace_all(seg, " dot "), " dash ");
        words.push_str(" slash ");
        words.push_str(&seg);
    }
    let words = DIGIT_EDGE_RE.replace_all(&js::collapse_trim(&words), " ");
    let digit_words = |m: &js::Caps| {
        let d = usize::from(m.whole().as_bytes()[0] - b'0');
        format!(" {} ", EN_NUM[d])
    };
    py_strip(&js::collapse(&DIGIT.replace_all_with(&words, digit_words)))
}

/// URLs as spoken English in an `<en>` tag, the marks after them kept; a word with no dot is left.
fn tag_urls(text: &str) -> String {
    sub_outside(&URL_RE, text, |m| {
        let whole = m.whole();
        let tail = URL_TRAIL_RE.find(whole).map_or("", |t| t.whole());
        let url = &whole[..whole.len() - tail.len()];
        if !url.contains('.') && !url.to_lowercase().starts_with("http") {
            return whole.to_owned();
        }
        let spoken = spoken_url(url);
        if spoken.is_empty() { tail.to_owned() } else { tagged("en", &spoken) + tail }
    })
}

// English: "ext. 12" is "extension 12".
re!(EXT_RE, r"(?<![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}])ext\.?[ \t]*(?=[0-9])", "giu");

// Markdown and list bullets.
re!(MD_LINK_RE, r"\[([^\]\n]+)\]\([^)\t\n\v\f\r \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]*\)", "gu");
re!(
    MD_EMPH_RE,
    r"(\*\*|__|`)(?=[^\t\n\v\f\r \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000])([^\n]*?[^\t\n\v\f\r \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000])\1",
    "gu"
);
re!(
    MD_ITALIC_RE,
    r"(?<![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}*])\*(?=[^\t\n\v\f\r \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000])([^*\n]*?[^\t\n\v\f\r \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000])\*(?![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}*])",
    "gu"
);
re!(MD_HEADING_RE, r"(?:(?<![\s\S])|(?<=\n))[ \t]*#{1,6}[ \t]+", "gu");
re!(BULLET_RE, r"(?:(?<![\s\S])|(?<=\n))[ \t]*[•·▪◦●‣∙][ \t]*", "gu");

/// Takes Markdown's marks off: links to their text, emphasis, headings, bullets.
fn strip_markdown(text: &str) -> String {
    let text = MD_LINK_RE.replace_all(text, "$1");
    let text = MD_EMPH_RE.replace_all(&text, "$2");
    let text = MD_ITALIC_RE.replace_all(&text, "$1");
    let text = MD_HEADING_RE.replace_all(&text, "");
    BULLET_RE.replace_all(&text, "")
}

/// `normalize_before`: the bot rules on the raw text (tags already flat), before the
/// language's own normaliser.
pub fn normalize_before(text: &str, lang: Lang) -> String {
    let mut text = outside_spans(text, strip_markdown);
    text = tag_urls(&text);
    text = strip_handles(&text);
    if lang == Lang::En {
        text = spell_phone_numbers(&text);
    }
    text = expand_time_ranges(&text, lang);
    if lang != Lang::Ru {
        text = expand_scores(&text);
    }
    text = expand_versions(&text, lang);
    text = expand_math(&text, lang);
    text = expand_unary_minus(&text, lang);
    text = expand_fractions(&text, lang);
    text = spell_cards(&text);
    text = expand_iso_dates(&text, lang);
    text = expand_degrees(&text, lang);
    if lang == Lang::Ru {
        text = spell_ru_phones(&text);
        return ru_rules::normalize_before(&text);
    }
    text = expand_number_ranges(&text, lang);
    text = expand_en_units(&text);
    sub_outside_str(&EXT_RE, &text, "extension ")
}

re!(RU_SPACED_PERIOD_RE, r"[ \t]+\.(?=[ \t]*[.!?…])", "g");

/// `normalize_after`: the bot rules on the prepared text.
pub fn normalize_after(text: &str, lang: Lang) -> String {
    match lang {
        Lang::Ru => RU_SPACED_PERIOD_RE.replace_all(text, ""),
        Lang::En => tag_emails(text),
    }
}
