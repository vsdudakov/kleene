//! The bot rules that are Russian's alone (bluetts-text.js): spaced thousands, percent,
//! abbreviations, currency, units, ordinals, dates, years and initialisms.

use super::Lang;
use super::acronyms::{is_caps_text, split_sentences_kept};
use super::js::{self, re};
use super::numbers::{int_words, plain_decimal, ru_int};
use super::spans::{outside_spans, sub_outside, sub_outside_str};

type Forms = [&'static str; 3];

/// Python's `_ru_pluralize` on a digit string (only its last two digits matter).
fn plural(num: &str, forms: Forms) -> &'static str {
    // (num.slice(-2): the last two characters, digits here)
    let tail: String = {
        let chars: Vec<char> = num.chars().collect();
        chars[chars.len().saturating_sub(2)..].iter().collect()
    };
    let n: u32 = tail.parse().unwrap_or(0);
    if (11..=14).contains(&n) {
        forms[2]
    } else if n % 10 == 1 {
        forms[0]
    } else if (2..=4).contains(&(n % 10)) {
        forms[1]
    } else {
        forms[2]
    }
}

/// `ruCountForm`: the noun's form after `num`; after a fraction, the genitive singular.
pub fn count_form(num: &str, forms: Forms) -> &'static str {
    if num.contains(',') || num.contains('.') { forms[1] } else { plural(num, forms) }
}

// Russian thousands written with spaces ("1 500", "1 000 000") are one number.
re!(RU_SPACED_THOUSANDS_RE, r"(?<![0-9.,])[0-9]{1,3}(?:[ \u00A0\u202F][0-9]{3})+(?![0-9]|[.,][0-9])", "g");
/// Joins thousands written with spaces into one number.
fn join_spaced_thousands(text: &str) -> String {
    sub_outside(&RU_SPACED_THOUSANDS_RE, text, |m| m.whole().replace([' ', '\u{a0}', '\u{202f}'], ""))
}

// Percent: the noun agrees with the number ("два процента", "21 процент", "3,5 процента").
re!(RU_PERCENT_RE, r"(\d+(?:[.,]\d+)?)[ \t]*%", "g");
/// The percent sign as «процент» in the form the number asks.
fn expand_percent(text: &str) -> String {
    sub_outside(&RU_PERCENT_RE, text, |m| {
        let num = m.group(1);
        format!("{num} {}", count_form(num, ["процент", "процента", "процентов"]))
    })
}

// Abbreviations with periods ("т.е.", "и т.д.", "5 млн руб."). The final "." of one that
// can end a sentence is kept when the text, the line or a capitalised word follows, so
// the sentence splitter does not cut inside it.
re!(RU_ABBR_AFTER_RE, r"^[ \t]*(?:$|\n|\p{Lu})", "u");
re!(RU_ABBR_LINE_END_RE, r"^[ \t]*(?:$|\n)", "");
re!(ABBR_TE, r"(?<![\p{L}\p{N}])([тТ])\.[ \t]?е\.", "gu");
re!(ABBR_TK, r"(?<![\p{L}\p{N}])([тТ])\.[ \t]?к\.", "gu");
re!(ABBR_TCH, r"(?<![\p{L}\p{N}])([тТ])\.[ \t]?ч\.", "gu");
re!(ABBR_TD, r"(?<![\p{L}\p{N}])([тТ])\.[ \t]?д\.", "gu");
re!(ABBR_TP, r"(?<![\p{L}\p{N}])([тТ])\.[ \t]?п\.", "gu");
re!(ABBR_DR, r"(?<![\p{L}\p{N}])([иИ][ \t]+)др\.", "gu");
re!(ABBR_PR, r"(?<![\p{L}\p{N}])([иИ][ \t]+)пр\.", "gu");
re!(RU_COUNT_ABBR_RE, r"(\d+(?:[.,]\d+)?)[ \t]?(млн|млрд|трлн|тыс|руб|коп)(\.)?(?![\p{L}\p{N}])", "gu");
// "5 млн руб." -> "... миллионов рублей": after a multiplier the noun is genitive plural.
re!(
    RU_MULT_CURRENCY_RE,
    r"(?<!\p{L})((?:миллион|миллиард|триллион|тысяч)\p{L}*)[ \t]+(руб|коп)(\.)?(?![\p{L}\p{N}])",
    "gu"
);
re!(ALL_DIGITS, r"^\d+$", "");

/// [forms, feminine]: a feminine noun gets its number spelled here ("2 тыс." as "две тысячи").
fn count_abbr(abbr: &str) -> (Forms, bool) {
    match abbr {
        "млн" => (["миллион", "миллиона", "миллионов"], false),
        "млрд" => (["миллиард", "миллиарда", "миллиардов"], false),
        "трлн" => (["триллион", "триллиона", "триллионов"], false),
        "тыс" => (["тысяча", "тысячи", "тысяч"], true),
        "руб" => (["рубль", "рубля", "рублей"], false),
        _ => (["копейка", "копейки", "копеек"], true),
    }
}

/// `ruAbbrDot`: the "." to keep after an abbreviation that ends at `rest`.
fn abbr_dot(rest: &str, dot: bool, can_end: bool) -> &'static str {
    let keep = if !dot || !can_end { dot && RU_ABBR_LINE_END_RE.test(rest) } else { RU_ABBR_AFTER_RE.test(rest) };
    if keep { "." } else { "" }
}

/// `ruInt(Number(num), 'f')` of a string of digits. From 10^18 the JavaScript throws (its
/// table of powers ends); the digits are left here.
fn feminine_words(num: &str) -> String {
    let value: f64 = num.parse().unwrap_or(f64::INFINITY);
    if value >= 1e18 {
        return num.to_owned();
    }
    // (String(n): the double's shortest digits, which past 2^53 are not the digits written)
    match plain_decimal(value).parse::<u64>() {
        Ok(n) => ru_int(n, true),
        Err(_) => num.to_owned(),
    }
}

/// Russian abbreviations in full: those after a number in the form it asks, money, and phrases («и так далее»).
fn expand_abbreviations(text: &str) -> String {
    let mut text = sub_outside(&RU_COUNT_ABBR_RE, text, |m| {
        let num = m.group(1);
        let (forms, feminine) = count_abbr(m.group(2));
        let spoken = if feminine && ALL_DIGITS.test(num) { feminine_words(num) } else { num.to_owned() };
        let dot = abbr_dot(m.after(), m.get(3).is_some(), true);
        format!("{spoken} {}{dot}", count_form(num, forms))
    });
    text = sub_outside(&RU_MULT_CURRENCY_RE, &text, |m| {
        let noun = if m.group(2) == "руб" { "рублей" } else { "копеек" };
        let dot = abbr_dot(m.after(), m.get(3).is_some(), true);
        format!("{} {noun}{dot}", m.group(1))
    });
    let phrases: [(&js::Re, &str, bool); 7] = [
        (&ABBR_TE, "о есть", false),
        (&ABBR_TK, "ак как", false),
        (&ABBR_TCH, "ом числе", false),
        (&ABBR_TD, "ак далее", true),
        (&ABBR_TP, "ому подобное", true),
        (&ABBR_DR, "другие", true),
        (&ABBR_PR, "прочее", true),
    ];
    for (re, words, can_end) in phrases {
        text = sub_outside(re, &text, |m| format!("{}{words}{}", m.group(1), abbr_dot(m.after(), true, can_end)));
    }
    text
}

// Currency: "₽100", "100 ₽", "$5", "€5", "£5": the amount, then its word.
re!(RU_CUR_BEFORE_RE, r"([₽$€£])[ \t]?([0-9]+(?:[.,][0-9]+)?)", "g");
re!(RU_CUR_AFTER_RE, r"([0-9]+(?:[.,][0-9]+)?)[ \t]?([₽$€£])", "g");
/// A currency sign's Russian forms; any other is the pound.
fn currency(sign: &str) -> Forms {
    match sign {
        "₽" => ["рубль", "рубля", "рублей"],
        "$" => ["доллар", "доллара", "долларов"],
        "€" => ["евро", "евро", "евро"],
        _ => ["фунт", "фунта", "фунтов"],
    }
}
/// Money with a sign as the amount, then the currency's word in its form.
fn expand_currency(text: &str) -> String {
    let text = sub_outside(&RU_CUR_BEFORE_RE, text, |m| {
        let num = m.group(2);
        format!("{num} {}", count_form(num, currency(m.group(1))))
    });
    sub_outside(&RU_CUR_AFTER_RE, &text, |m| {
        let num = m.group(1);
        format!("{num} {}", count_form(num, currency(m.group(2))))
    })
}

// Units after a number.
re!(
    RU_UNIT_RE,
    r"([0-9]+(?:[.,][0-9]+)?)[ \t]?(км\/ч|км|кг|см|мм|мг|мл|м|л)(?![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}/])",
    "gu"
);
/// A metric unit's Russian forms; any other is the litre.
fn unit(unit: &str) -> Forms {
    match unit {
        "км/ч" => ["километр в час", "километра в час", "километров в час"],
        "км" => ["километр", "километра", "километров"],
        "кг" => ["килограмм", "килограмма", "килограммов"],
        "см" => ["сантиметр", "сантиметра", "сантиметров"],
        "мм" => ["миллиметр", "миллиметра", "миллиметров"],
        "мг" => ["миллиграмм", "миллиграмма", "миллиграммов"],
        "мл" => ["миллилитр", "миллилитра", "миллилитров"],
        "м" => ["метр", "метра", "метров"],
        _ => ["литр", "литра", "литров"],
    }
}
/// Metric units after a number as words in the form it asks.
fn expand_units(text: &str) -> String {
    sub_outside(&RU_UNIT_RE, text, |m| {
        let num = m.group(1);
        format!("{num} {}", count_form(num, unit(m.group(2))))
    })
}

// Ordinals ("3-й", "5-го", "1990-х"), dates ("15.11.2026") and years ("в 2024 году", "2024 г.").

/// The ordinal's stem for the last word of a cardinal.
fn ord_stem(cardinal: &str) -> Option<&'static str> {
    Some(match cardinal {
        "один" => "перв",
        "два" => "втор",
        "три" => "трет",
        "четыре" => "четвёрт",
        "пять" => "пят",
        "шесть" => "шест",
        "семь" => "седьм",
        "восемь" => "восьм",
        "девять" => "девят",
        "десять" => "десят",
        "одиннадцать" => "одиннадцат",
        "двенадцать" => "двенадцат",
        "тринадцать" => "тринадцат",
        "четырнадцать" => "четырнадцат",
        "пятнадцать" => "пятнадцат",
        "шестнадцать" => "шестнадцат",
        "семнадцать" => "семнадцат",
        "восемнадцать" => "восемнадцат",
        "девятнадцать" => "девятнадцат",
        "двадцать" => "двадцат",
        "тридцать" => "тридцат",
        "сорок" => "сороков",
        "пятьдесят" => "пятидесят",
        "шестьдесят" => "шестидесят",
        "семьдесят" => "семидесят",
        "восемьдесят" => "восьмидесят",
        "девяносто" => "девяност",
        "сто" => "сот",
        "двести" => "двухсот",
        "триста" => "трёхсот",
        "четыреста" => "четырёхсот",
        "пятьсот" => "пятисот",
        "шестьсот" => "шестисот",
        "семьсот" => "семисот",
        "восемьсот" => "восьмисот",
        "девятьсот" => "девятисот",
        "тысяча" | "тысячи" | "тысяч" => "тысячн",
        _ => return None,
    })
}
const RU_STRESSED: [&str; 5] = ["втор", "шест", "седьм", "восьм", "сороков"];

/// An ordinal's case and gender, as its written suffix names it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    M,
    F,
    N,
    G,
    D,
    P,
    X,
    A,
    I,
    S,
}

/// The form of an ordinal by the ending written after it («5-го»); an unknown one is `Case::S`.
fn ord_case(suffix: &str) -> Case {
    match suffix {
        "й" | "ый" | "ий" | "ой" => Case::M,
        "я" | "ая" => Case::F,
        "е" | "ое" => Case::N,
        "го" | "ого" => Case::G,
        "му" | "ому" => Case::D,
        "м" | "ом" => Case::P,
        "х" | "ых" => Case::X,
        "ю" | "ую" => Case::A,
        "ми" | "ыми" => Case::I,
        _ => Case::S,
    }
}

/// The endings of a case: the usual one, and «третий»'s.
fn ord_end(case: Case) -> (&'static str, &'static str) {
    match case {
        Case::M => ("ый", "ий"),
        Case::F => ("ая", "ья"),
        Case::N => ("ое", "ье"),
        Case::G => ("ого", "ьего"),
        Case::D => ("ому", "ьему"),
        Case::P => ("ом", "ьем"),
        Case::X => ("ых", "ьих"),
        Case::A => ("ую", "ью"),
        Case::I => ("ыми", "ьими"),
        Case::S => ("ым", "ьим"),
    }
}

/// `ru_ordinal`: the Russian ordinal of `n` in `case`, or `None`.
fn ordinal(n: u64, case: Case) -> Option<String> {
    if n == 0 || n >= 1_000_000 {
        return None;
    }
    if n.is_multiple_of(1000) {
        let prefix = match n / 1000 {
            1 => "",
            2 => "двух",
            3 => "трёх",
            4 => "четырёх",
            5 => "пяти",
            _ => return None,
        };
        return Some(format!("{prefix}тысячн{}", ord_end(case).0));
    }
    let cardinal = int_words(n, Lang::Ru)?;
    let mut ws: Vec<&str> = cardinal.split(' ').collect();
    if ws.len() > 1 && ws[0] == "одна" && ws[1] == "тысяча" {
        ws.remove(0);
    }
    let stem = ord_stem(ws.pop()?)?;
    let end = if stem == "трет" {
        ord_end(case).1
    } else if case == Case::M && RU_STRESSED.contains(&stem) {
        "ой"
    } else {
        ord_end(case).0
    };
    let last = format!("{stem}{end}");
    ws.push(&last);
    Some(ws.join(" "))
}

/// «пятого», «двадцать первого».
pub fn ordinal_genitive(n: u64) -> Option<String> {
    ordinal(n, Case::G)
}

const RU_MONTHS_GEN: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];
re!(
    RU_DATE_RE,
    r"(?<![0-9.,])([0-9]{1,2})\.([0-9]{1,2})\.([0-9]{4}|[0-9]{2})(?![0-9]|\.[0-9])(?:[ \t]?(?:г\.|года))?",
    "g"
);
re!(
    RU_YEAR_RE,
    r"(?<![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}.,])([0-9]{4})[ \t](годах|годов|году|года|годом|год|г\.)(?![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}])",
    "gu"
);
re!(
    RU_YEAR_PREP_RE,
    r"(?:^|[\t\n\v\f\r \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000])[вВ][\t\n\v\f\r \x85\xa0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]*$",
    "u"
);
re!(
    RU_ORDINAL_RE,
    r"(?<![0-9.,])([0-9]{1,6})[-‑](ыми|ого|ому|ый|ий|ой|ая|ое|ых|ую|ым|го|му|ми|й|я|е|м|х|ю)(?![\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}])",
    "gu"
);

/// Dates, years and numbers with an ending («5-й») as Russian ordinals.
fn expand_ordinals_dates(text: &str) -> String {
    // (pyStr: Python's str() of a missing ordinal is "None", and so it is said.)
    let py_str = |o: Option<String>| o.unwrap_or_else(|| "None".to_owned());
    let number = |s: &str| s.parse::<u64>().unwrap_or(0);
    let text = sub_outside(&RU_DATE_RE, text, |m| {
        let (d, mo) = (number(m.group(1)), number(m.group(2)));
        if !((1..=31).contains(&d) && (1..=12).contains(&mo)) {
            return m.whole().to_owned();
        }
        let y = m.group(3);
        let year = if y.len() == 4 { number(y) } else { 2000 + number(y) };
        let month = RU_MONTHS_GEN[usize::try_from(mo).unwrap_or(1) - 1];
        format!("{} {month} {} года", py_str(ordinal(d, Case::N)), py_str(ordinal(year, Case::G)))
    });
    let text = sub_outside(&RU_YEAR_RE, &text, |m| {
        let mut word = m.group(2);
        if word == "г." {
            word = if RU_YEAR_PREP_RE.test(m.before()) { "году" } else { "года" };
        }
        let case = match word {
            "году" => Case::P,
            "года" => Case::G,
            "годом" => Case::S,
            "год" => Case::M,
            _ => Case::X,
        };
        match ordinal(number(m.group(1)), case) {
            Some(o) => format!("{o} {word}"),
            None => m.whole().to_owned(),
        }
    });
    // only a hyphenated suffix makes an ordinal ("3-й", "5-го", "1990-х")
    sub_outside(&RU_ORDINAL_RE, &text, |m| {
        ordinal(number(m.group(1)), ord_case(m.group(2))).unwrap_or_else(|| m.group(1).to_owned())
    })
}

// Initialisms with no vowel to read ("ВВП", "РФ", "СССР"), or consonants then one final
// vowel ("МГУ", "ЦСКА"), are spelled with the letter names; "США" has its own reading and
// "СМИ" is read as a word.
re!(RU_INITIALISM_RE, r"(?<![\p{L}\p{N}])[БВГДЖЗКЛМНПРСТФХЦЧШЩ]{2,}[АОУИЭЕЫЮЯ]?(?![\p{L}\p{N}])", "gu");
/// The name of a Russian capital letter as an initialism says it.
fn letter_name(c: char) -> &'static str {
    match c {
        'Б' => "бэ",
        'В' => "вэ",
        'Г' => "гэ",
        'Д' => "дэ",
        'Ж' => "жэ",
        'З' => "зэ",
        'К' => "ка",
        'Л' => "эл",
        'М' => "эм",
        'Н' => "эн",
        'П' => "пэ",
        'Р' => "эр",
        'С' => "эс",
        'Т' => "тэ",
        'Ф' => "эф",
        'Х' => "ха",
        'Ц' => "цэ",
        'Ч' => "че",
        'Ш' => "ша",
        'Щ' => "ща",
        'А' => "а",
        'О' => "о",
        'У' => "у",
        'И' => "и",
        'Э' => "э",
        'Е' => "е",
        'Ы' => "ы",
        'Ю' => "ю",
        _ => "я",
    }
}
// Not in a sentence written in capitals ("ВСЕ НА ВЫБОРЫ" is words).
/// Spells Russian initialisms by the names of their letters.
fn spell_initialisms(text: &str) -> String {
    outside_spans(text, |t| {
        split_sentences_kept(t)
            .iter()
            .enumerate()
            .map(|(k, p)| {
                if k % 2 == 1 || is_caps_text(p) {
                    return p.clone();
                }
                RU_INITIALISM_RE.replace_all_with(p, |m| match m.whole() {
                    "США" => "сэ шэ а".to_owned(),
                    "СМИ" => "СМИ".to_owned(),
                    w => w.chars().map(letter_name).collect::<Vec<_>>().join(" "),
                })
            })
            .collect()
    })
}

// A word glued to a code ("BlueV3") keeps the word; only the code part is spelled.
re!(WORD_CODE_RE, r"(?<![A-Za-z0-9])([A-Z]?[a-z]{2,})([A-Z]{1,3})([0-9]+)(?![A-Za-z0-9])", "g");
// A number with leading zeros ("007") is read digit by digit.
re!(LEADING_ZERO_RE, r"(?<![0-9.,:/\-+])0[0-9]+(?![0-9]|[.,:/][0-9]|[-–][0-9])", "g");
// Digits glued to Latin letters ("1.5x", "5km", "3D") get a space.
re!(DIGIT_LATIN_RE, r"(?<=[0-9])(?=[A-Za-z])", "g");

/// The Russian steps of `normalize_before`, after the phone numbers.
pub fn normalize_before(text: &str) -> String {
    let text = join_spaced_thousands(text);
    let text = expand_percent(&text);
    let text = expand_abbreviations(&text);
    let text = expand_currency(&text);
    let text = expand_units(&text);
    let text = expand_ordinals_dates(&text);
    let text = spell_initialisms(&text);
    let text = sub_outside_str(&WORD_CODE_RE, &text, "$1 $2 $3");
    // (spacedDigits: the match is digits, each apart)
    let text = sub_outside(&LEADING_ZERO_RE, &text, |m| js::join_chars(m.whole(), " "));
    sub_outside_str(&DIGIT_LATIN_RE, &text, " ")
}
