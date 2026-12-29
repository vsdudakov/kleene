//! Cardinal numbers in words (num2words.js: Python's num2words 0.5.x), Russian and English.

use super::Lang;

/// Values from here up have no spelling (`None`): the caller leaves the digits.
const LIMIT: f64 = 1e15;

// ── generic engine (num2words/base.py), with English's cards and merge ─────

const EN_CARDS: [(u64, &str); 33] = [
    (1_000_000_000_000, "trillion"),
    (1_000_000_000, "billion"),
    (1_000_000, "million"),
    (1000, "thousand"),
    (100, "hundred"),
    (90, "ninety"),
    (80, "eighty"),
    (70, "seventy"),
    (60, "sixty"),
    (50, "fifty"),
    (40, "forty"),
    (30, "thirty"),
    (20, "twenty"),
    (19, "nineteen"),
    (18, "eighteen"),
    (17, "seventeen"),
    (16, "sixteen"),
    (15, "fifteen"),
    (14, "fourteen"),
    (13, "thirteen"),
    (12, "twelve"),
    (11, "eleven"),
    (10, "ten"),
    (9, "nine"),
    (8, "eight"),
    (7, "seven"),
    (6, "six"),
    (5, "five"),
    (4, "four"),
    (3, "three"),
    (2, "two"),
    (1, "one"),
    (0, "zero"),
];

/// A word with its value, or a list of them still to be merged.
#[derive(Clone)]
enum Node {
    Pair(String, u64),
    List(Vec<Node>),
}

/// `num2words`' split of a number by its largest card: how many of it, the card, the rest.
fn splitnum(value: u64) -> Vec<Node> {
    for (elem, word) in EN_CARDS {
        if elem > value {
            continue;
        }
        let mut out = Vec::new();
        let (div, rest) = if value == 0 { (1, 0) } else { (value / elem, value % elem) };
        if div == 1 {
            out.push(Node::Pair("one".to_owned(), 1));
        } else {
            out.push(Node::List(splitnum(div)));
        }
        out.push(Node::Pair(word.to_owned(), elem));
        if rest != 0 {
            out.push(Node::List(splitnum(rest)));
        }
        return out;
    }
    unreachable!("the cards end with zero")
}

/// Joins two neighbouring English number words as `num2words` does: a hyphen, «and», a product or a comma.
fn en_merge(ltext: &str, lnum: u64, rtext: &str, rnum: u64) -> Node {
    if lnum == 1 && rnum < 100 {
        Node::Pair(rtext.to_owned(), rnum)
    } else if 100 > lnum && lnum > rnum {
        Node::Pair(format!("{ltext}-{rtext}"), lnum + rnum)
    } else if lnum >= 100 && 100 > rnum {
        Node::Pair(format!("{ltext} and {rtext}"), lnum + rnum)
    } else if rnum > lnum {
        Node::Pair(format!("{ltext} {rtext}"), lnum * rnum)
    } else {
        Node::Pair(format!("{ltext}, {rtext}"), lnum + rnum)
    }
}

/// Merges a split number's nodes pair by pair until one is left.
fn clean(mut val: Vec<Node>) -> Node {
    while val.len() != 1 {
        let mut out = Vec::new();
        if let (Node::Pair(lt, ln), Node::Pair(rt, rn)) = (&val[0], &val[1]) {
            out.push(en_merge(lt, *ln, rt, *rn));
            if val.len() > 2 {
                out.push(Node::List(val[2..].to_vec()));
            }
        } else {
            for elem in val {
                match elem {
                    Node::List(mut list) if list.len() == 1 => out.push(list.remove(0)),
                    Node::List(list) => out.push(clean(list)),
                    pair @ Node::Pair(..) => out.push(pair),
                }
            }
        }
        val = out;
    }
    val.remove(0)
}

/// A whole number in English words.
fn en_int(value: u64) -> String {
    match clean(splitnum(value)) {
        Node::Pair(text, _) => text,
        // (clean() of a list of one list: the JavaScript would read `.t` of an array.)
        Node::List(_) => String::new(),
    }
}

/// A number as positional digits, never exponent form (`plainDecimal(value)`, which is
/// `String(value)` with any exponent written out): the fewest digits that read back as the
/// same double, and of those the nearest to it; where two are as near («999999999999999.25»
/// is as far from «…9.2» as from «…9.3»), the even one, as ECMAScript says. Rust's `Display`
/// has the same digits except in that tie, so the digits are rounded here from the double's
/// exact expansion.
pub fn plain_decimal(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return format!("{value}");
    }
    // The number of significant digits of the shortest form.
    let shortest = format!("{value:e}");
    let (mantissa, _) = shortest.split_once('e').unwrap_or((&shortest, "0"));
    let count = mantissa.bytes().filter(u8::is_ascii_digit).count();
    // The exact expansion (no double has more than 767 significant digits).
    let exact = format!("{value:.800e}");
    let (mantissa, exponent) = exact.split_once('e').unwrap_or((&exact, "0"));
    let negative = mantissa.starts_with('-');
    let all: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).map(|b| b - b'0').collect();
    let mut exponent: i32 = exponent.parse().unwrap_or(0);
    let (mut digits, rest) = (all[..count].to_vec(), &all[count..]);
    let half = rest.first().map_or(std::cmp::Ordering::Less, |&d| {
        d.cmp(&5).then(if rest[1..].iter().any(|&r| r != 0) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        })
    });
    let up = match half {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Equal => digits[count - 1] % 2 == 1,
        std::cmp::Ordering::Less => false,
    };
    if up {
        let mut i = count;
        loop {
            if i == 0 {
                digits.insert(0, 1);
                digits.pop();
                exponent += 1;
                break;
            }
            i -= 1;
            if digits[i] == 9 {
                digits[i] = 0;
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    while digits.len() > 1 && digits.last() == Some(&0) {
        digits.pop();
    }
    let text: String = digits.iter().map(|d| char::from(b'0' + d)).collect();
    let sign = if negative { "-" } else { "" };
    let point = exponent + 1;
    match usize::try_from(point) {
        Ok(0) | Err(_) => {
            let zeros = "0".repeat(usize::try_from(-point).unwrap_or(0));
            format!("{sign}0.{zeros}{text}")
        }
        Ok(p) if p >= text.len() => format!("{sign}{text}{}", "0".repeat(p - text.len())),
        Ok(p) => format!("{sign}{}.{}", &text[..p], &text[p..]),
    }
}

/// A whole `f64` as `u64`.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "the value is a whole number in [0, 1e15)")]
fn whole(value: f64) -> u64 {
    value as u64
}

/// base.py `float2tuple` + `to_cardinal_float`, the precision from the shortest repr.
fn en_cardinal(value: f64) -> String {
    if value.fract() == 0.0 {
        return en_int(whole(value));
    }
    let pre = value.trunc();
    let repr = plain_decimal(value);
    let precision = repr.split_once('.').map_or(0, |(_, frac)| frac.len());
    let mut post = (value - pre).abs() * 10f64.powi(i32::try_from(precision).unwrap_or(i32::MAX));
    // (Math.round: halves go up.)
    let rounded = (post + 0.5).floor();
    post = if (rounded - post).abs() < 0.01 { rounded } else { post.floor() };
    let digits = format!("{:0>precision$}", plain_decimal(post));
    let mut out = vec![en_int(whole(pre))];
    if precision > 0 {
        out.push("point".to_owned());
    }
    for d in digits.chars().take(precision) {
        // (Number(digit): a character that is no digit is NaN, and has no card.)
        out.push(en_int(u64::from(d.to_digit(10).unwrap_or(0))));
    }
    out.join(" ")
}

// ── Russian (lang_RU.py, nominative cardinals) ──────────────────────────────

const RU_ONES: [(&str, &str); 10] = [
    ("ноль", "ноль"),
    ("один", "одна"),
    ("два", "две"),
    ("три", "три"),
    ("четыре", "четыре"),
    ("пять", "пять"),
    ("шесть", "шесть"),
    ("семь", "семь"),
    ("восемь", "восемь"),
    ("девять", "девять"),
];
const RU_TENS: [&str; 10] = [
    "десять",
    "одиннадцать",
    "двенадцать",
    "тринадцать",
    "четырнадцать",
    "пятнадцать",
    "шестнадцать",
    "семнадцать",
    "восемнадцать",
    "девятнадцать",
];
const RU_TWENTIES: [&str; 10] =
    ["", "", "двадцать", "тридцать", "сорок", "пятьдесят", "шестьдесят", "семьдесят", "восемьдесят", "девяносто"];
const RU_HUNDREDS: [&str; 10] =
    ["", "сто", "двести", "триста", "четыреста", "пятьсот", "шестьсот", "семьсот", "восемьсот", "девятьсот"];
/// The names of the thousands' powers, from 10^3 (the JavaScript's table ends here too).
const RU_THOUSANDS: [[&str; 3]; 5] = [
    ["тысяча", "тысячи", "тысяч"],
    ["миллион", "миллиона", "миллионов"],
    ["миллиард", "миллиарда", "миллиардов"],
    ["триллион", "триллиона", "триллионов"],
    ["квадриллион", "квадриллиона", "квадриллионов"],
];
const RU_BITNESS: [[&str; 2]; 9] = [
    ["десятая", "десятых"],
    ["сотая", "сотых"],
    ["тысячная", "тысячных"],
    ["десятитысячная", "десятитысячных"],
    ["стотысячная", "стотысячных"],
    ["миллионная", "миллионных"],
    ["десятимиллионная", "десятимиллионных"],
    ["стомиллионная", "стомиллионных"],
    ["миллиардная", "миллиардных"],
];

/// The Russian form of a noun for `n`: one, a few, many.
fn ru_pluralize<'a>(n: u64, forms: &[&'a str; 3]) -> &'a str {
    if (11..=14).contains(&(n % 100)) {
        forms[2]
    } else if n % 10 == 1 {
        forms[0]
    } else if (2..=4).contains(&(n % 10)) {
        forms[1]
    } else {
        forms[2]
    }
}

/// `ruInt`: a whole number below 10^18 in words; its units feminine («одна», «две») when asked.
pub fn ru_int(n: u64, feminine: bool) -> String {
    if n == 0 {
        return "ноль".to_owned();
    }
    // (utils.splitbyx(str(n), 3), from the top)
    let mut chunks = Vec::new();
    let mut rest = n;
    while rest > 0 {
        chunks.push(rest % 1000);
        rest /= 1000;
    }
    let mut words: Vec<&str> = Vec::new();
    for (i, &x) in chunks.iter().enumerate().rev() {
        if x == 0 {
            continue;
        }
        let (ones, tens, hundreds) = (to_index(x % 10), to_index(x / 10 % 10), to_index(x / 100));
        if hundreds > 0 {
            words.push(RU_HUNDREDS[hundreds]);
        }
        if tens > 1 {
            words.push(RU_TWENTIES[tens]);
        }
        if tens == 1 {
            words.push(RU_TENS[ones]);
        } else if ones > 0 {
            // (thousands are feminine)
            let f = if i == 1 { true } else { i == 0 && feminine };
            words.push(if f { RU_ONES[ones].1 } else { RU_ONES[ones].0 });
        }
        if i > 0 {
            words.push(ru_pluralize(x, &RU_THOUSANDS[i - 1]));
        }
    }
    words.join(" ")
}

/// A digit as an index.
#[expect(clippy::cast_possible_truncation, reason = "a digit")]
fn to_index(digit: u64) -> usize {
    digit as usize
}

/// A number in Russian words, a decimal as «целых» and its fraction; none where the fraction is too long to name.
fn ru_cardinal(value: f64, is_float: bool) -> Option<String> {
    let mut n = plain_decimal(value);
    // (str(float) always has a point)
    if is_float && !n.contains('.') {
        n.push_str(".0");
    }
    let Some((left, right)) = n.split_once('.') else {
        return Some(ru_int(whole(value), false));
    };
    let bits = RU_BITNESS.get(right.len().checked_sub(1)?)?;
    let l: u64 = left.parse().ok()?;
    let bit = if right.ends_with('1') && !right.ends_with("11") { bits[0] } else { bits[1] };
    Some(format!(
        "{} {} {} {bit}",
        ru_int(l, true),
        ru_pluralize(l, &["целая", "целых", "целых"]),
        ru_int(right.parse().ok()?, true),
    ))
}

/// `num2words(value, lang)`, or `None` when the magnitude is not covered. `is_float` says
/// whether the token was written with a `.` or `,`.
pub fn num2words(value: f64, lang: Lang, is_float: bool) -> Option<String> {
    if !value.is_finite() || value < 0.0 || value >= LIMIT {
        return None;
    }
    match lang {
        Lang::Ru => ru_cardinal(value, is_float),
        Lang::En => Some(en_cardinal(value)),
    }
}

/// `num2words` of a whole number.
pub fn int_words(n: u64, lang: Lang) -> Option<String> {
    #[expect(clippy::cast_precision_loss, reason = "as Number(): the JavaScript has it in a double")]
    num2words(n as f64, lang, false)
}

/// `num2words` of a string of ASCII digits (`parseInt(s, 10)`: any length, as a double).
pub fn digits_words(digits: &str, lang: Lang) -> Option<String> {
    num2words(digits.parse::<f64>().ok()?, lang, false)
}
