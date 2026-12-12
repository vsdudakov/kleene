//! The worker's part (blue-worker.js): names respelled as they are said, numbers in the
//! genitive, short sentences joined to their neighbours, and the Russian reading of a
//! phrase (English runs by the English G2P, words of the trade with their stress put right).

use super::Say;
use super::js::{self, Caps, Re, re};

// English words standing together in a Russian text ("open-source", "team lead"): each such
// run is read by the English, what is around it by the Russian.
const LATIN: &str = "[A-Za-z][A-Za-z0-9+#]*(?:[.'’][A-Za-z0-9]+)*";
const RU_WORD: &str = "[А-Яа-яЁё]+";
static SPLIT: std::sync::LazyLock<Re> = std::sync::LazyLock::new(|| {
    Re::new(
        &format!(r"(?<![\p{{L}}\d-]){LATIN}(?:[ -]{LATIN})+(?![\p{{L}}\d])|(?<![\p{{L}}\d]){RU_WORD}(?![\p{{L}}\d])"),
        "gu",
    )
});

/// `stressOf`: the number of the vowel a known word is stressed on (the person's rules: [`Rules`]).
fn stress_of(word: &str) -> Option<usize> {
    let w = word.to_lowercase().replace('ё', "е");
    rules().stress.iter().find(|(re, _)| re.test(&w)).map(|&(_, at)| at)
}

/// `compound`: the two words of a compound («бэкофис», «вебразработка»: each is said as itself, and no gap
/// between them).
fn compound(word: &str) -> Option<(&str, &str)> {
    let small = word.to_lowercase();
    let first = rules()
        .compound
        .iter()
        .find(|(first, then)| {
            small.strip_prefix(first.as_str()).is_some_and(|rest| then.iter().any(|t| rest.starts_with(t.as_str())))
        })
        .map(|(first, _)| first.chars().count())?;
    // (As many letters of the word as written: a capital is as long as its small letter in these.)
    let at = word.char_indices().nth(first).map_or(word.len(), |(i, _)| i);
    Some(word.split_at(at))
}

fn is_ipa_vowel(c: char) -> bool {
    "aɐəeɛiɪɨoɵuʊʉæ".contains(c)
}

fn full(letter: char) -> &'static str {
    match letter {
        'а' | 'я' => "a",
        'о' => "o",
        'ё' => "ɵ",
        'у' | 'ю' => "u",
        'ы' => "ɨ",
        'э' => "ɛ",
        'е' => "e",
        _ => "i",
    }
}

fn weak(letter: char) -> Option<&'static str> {
    Some(match letter {
        'у' | 'ю' => "ʊ",
        'ы' | 'э' => "ɨ",
        'е' | 'и' | 'я' => "ɪ",
        _ => return None,
    })
}

/// A word's phonemes with the stress on its vowel number `at` instead: that vowel full, the
/// others weak, as Russian has them.
fn restress(word: &str, ipa: &str, at: usize) -> String {
    let letters: Vec<char> = word.to_lowercase().chars().filter(|c| "аеёиоуыэюя".contains(*c)).collect();
    let mut chars: Vec<String> = ipa.chars().filter(|c| !matches!(c, 'ˈ' | 'ˌ')).map(String::from).collect();
    let wher: Vec<usize> = (0..chars.len()).filter(|&i| chars[i].chars().next().is_some_and(is_ipa_vowel)).collect();
    // not one sound a vowel: left as it is
    if wher.len() != letters.len() || at >= letters.len() {
        return ipa.to_owned();
    }
    for (n, &i) in wher.iter().enumerate() {
        let l = letters[n];
        chars[i] = if n == at {
            format!("ˈ{}", full(l))
        } else if let Some(w) = weak(l) {
            w.to_owned()
        } else if n + 1 == at || i == 0 {
            // «о», «а»: [ɐ] before the stress and first, else [ə]
            "ɐ".to_owned()
        } else {
            "ə".to_owned()
        };
    }
    chars.concat()
}

/// The second word has the stress, marked even where it has one vowel; «фронт» before it
/// is not stressed.
fn joined(a: &str, b: &str) -> String {
    let mut a = a.replace('ˈ', "ˌ");
    if a == "front" {
        "frɐnt".clone_into(&mut a);
    }
    if b.contains('ˈ') {
        return a + b;
    }
    match b.char_indices().find(|&(_, c)| is_ipa_vowel(c)) {
        Some((i, _)) => format!("{a}{}ˈ{}", &b[..i], &b[i..]),
        None => a + b,
    }
}

re!(LATIN_LETTER, r"[A-Za-z]", "");
re!(LETTER_OR_DIGIT, r"[\p{L}\d]", "u");
re!(LEAD_MARKS, r"^\s*([.,!?;:…]+)", "");
re!(ENDS_SENTENCE, r"[.!?…]\s*$", "");
re!(ENDS_CLAUSE, r"[,;:]\s*$", "");
re!(ENDS_MARK, r"[.,!?;:…]$", "");
re!(FINAL_STOP, r"\.$", "");
re!(FINAL_STOPS, r"[.\s]+$", "");
re!(SPACE_BEFORE_MARK, r"\s+([.,!?;:…])", "g");

/// The Russian between two hard words. (The Russian G2P ends what it is given with a stop:
/// not one of the sentence's own, in a part of it.)
fn between(x: &str, say: &mut dyn Say, out: &mut Vec<String>) {
    if !LETTER_OR_DIGIT.test(x) {
        if !js::trim(x).is_empty() {
            out.push(js::trim(x).to_owned());
        }
        return;
    }
    // A mark the part begins with, the comma after the word before it, is the sentence's:
    // the Russian drops it.
    if let Some(lead) = LEAD_MARKS.find(x) {
        out.push(lead.group(1).to_owned());
    }
    let mut ph = say.say(x, "ru");
    if !ENDS_SENTENCE.test(x) {
        ph = FINAL_STOP.replace_first(&ph, "");
    }
    // And the one it ends with, before the word after it: a breath.
    if ENDS_CLAUSE.test(x) && !ENDS_MARK.test(&ph) {
        ph.push(',');
    }
    out.push(ph);
}

/// A word alone, as the Russian says it, without the stop it ends everything with.
fn bare(word: &str, say: &mut dyn Say) -> String {
    FINAL_STOPS.replace_first(&say.say(word, "ru"), "")
}

/// `russian(text, say)`: a Russian phrase's phonemes.
pub fn russian(text: &str, say: &mut dyn Say) -> String {
    let hard =
        |m: &Caps| LATIN_LETTER.test(m.whole()) || stress_of(m.whole()).is_some() || compound(m.whole()).is_some();
    let hits: Vec<Caps> = SPLIT.match_all(text).into_iter().filter(hard).collect();
    if hits.is_empty() {
        return say.say(text, "ru");
    }
    let mut out: Vec<String> = Vec::new();
    let mut last = 0;
    for m in &hits {
        between(&text[last..m.start()], say, &mut out);
        let word = m.whole();
        let said = if LATIN_LETTER.test(word) {
            say.say(word, "en")
        } else if let Some(at) = stress_of(word) {
            restress(word, &bare(word, say), at)
        } else if let Some((first, second)) = compound(word) {
            let a = bare(first, say);
            let b = bare(second, say);
            joined(&a, &b)
        } else {
            unreachable!("a hit is Latin, stressed or a compound")
        };
        out.push(said);
        last = m.end();
    }
    between(&text[last..], say, &mut out);
    SPACE_BEFORE_MARK.replace_all(&out.join(" "), "$1")
}

const GEN1: [&str; 20] = [
    "",
    "одного",
    "двух",
    "трёх",
    "четырёх",
    "пяти",
    "шести",
    "семи",
    "восьми",
    "девяти",
    "десяти",
    "одиннадцати",
    "двенадцати",
    "тринадцати",
    "четырнадцати",
    "пятнадцати",
    "шестнадцати",
    "семнадцати",
    "восемнадцати",
    "девятнадцати",
];
const GEN10: [&str; 10] =
    ["", "", "двадцати", "тридцати", "сорока", "пятидесяти", "шестидесяти", "семидесяти", "восьмидесяти", "девяноста"];
const GEN100: [&str; 10] =
    ["", "ста", "двухсот", "трёхсот", "четырёхсот", "пятисот", "шестисот", "семисот", "восьмисот", "девятисот"];

/// A number in the genitive, in words: «до 82 раз» is «до восьмидесяти двух раз».
fn genitive(n: usize) -> Option<String> {
    let below = |k: usize, one: &'static str| {
        let teens = k % 100 < 20;
        [
            GEN100[k / 100],
            if teens { GEN1[k % 100] } else { GEN10[k % 100 / 10] },
            if teens { "" } else { GEN1[k % 10] },
        ]
        .into_iter()
        .filter(|w| !w.is_empty())
        .map(|w| if w == "одного" { one } else { w })
        .collect::<Vec<_>>()
        .join(" ")
    };
    if !(n > 0 && n < 1_000_000) {
        return None;
    }
    let (th, rest) = (n / 1000, n % 1000);
    let thousands = match th {
        0 => String::new(),
        1 => "тысячи".to_owned(),
        _ => {
            let noun = if th % 10 == 1 && th % 100 != 11 { " тысячи" } else { " тысяч" };
            below(th, "одной") + noun
        }
    };
    let parts = [thousands, below(rest, "одного")];
    Some(parts.iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(" "))
}

fn genitive_number(m: &Caps) -> String {
    let digits: String = m.group(3).chars().filter(char::is_ascii_digit).collect();
    // (+digits: a number too long for usize is not below a million either)
    match digits.parse().ok().and_then(genitive) {
        Some(said) => format!("{}{}{said}", m.group(1), m.group(2)),
        None => m.whole().to_owned(),
    }
}

/// `respell(text, lang)`: `lang` is "ru" or "en"; a rule of one language is passed over in
/// any other. Names the pronunciation reads wrong as they are written, written as they are said, before
/// anything else is done to the text (the person's rules: [`Rules`]).
pub fn respell(text: &str, lang: &str) -> String {
    let mut text = text.to_owned();
    for rule in &rules().respell {
        if rule.lang.as_deref().is_some_and(|only| only != lang) {
            continue;
        }
        text = match &rule.say {
            Some(template) => rule.find.replace_all(&text, template),
            None => rule.find.replace_all_with(&text, genitive_number),
        };
    }
    text
}

/// A person's rules of how words are said: `speech.toml` (its template, `voices/speech.toml`, says what is what).
pub struct Rules {
    stress: Vec<(Re, usize)>,
    compound: Vec<(String, Vec<String>)>,
    respell: Vec<Respell>,
}

struct Respell {
    find: Re,
    /// What it becomes; `None`: its number (the third group), in the genitive.
    say: Option<String>,
    lang: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRules {
    #[serde(default)]
    stress: Vec<RawStress>,
    #[serde(default)]
    compound: Vec<RawCompound>,
    #[serde(default)]
    respell: Vec<RawRespell>,
}

#[derive(serde::Deserialize)]
struct RawStress {
    word: String,
    vowel: usize,
}

#[derive(serde::Deserialize)]
struct RawCompound {
    first: String,
    then: Vec<String>,
}

#[derive(serde::Deserialize)]
struct RawRespell {
    find: String,
    say: String,
    #[serde(default)]
    number: bool,
    case: Option<bool>,
    lang: Option<String>,
}

impl Rules {
    /// The rules a file gives, and what is wrong in it: a rule that cannot be read is left out and said, the
    /// others hold. A file that is not TOML at all gives no rules of its own.
    ///
    /// # Errors
    /// The file is not TOML, or names something no rule has.
    pub fn parse(toml: &str) -> Result<(Rules, Vec<String>), String> {
        let raw: RawRules = toml::from_str(toml).map_err(|e| e.to_string())?;
        let mut wrong = Vec::new();
        let mut kept = |re: Result<Re, String>, what: &str| re.map_err(|e| wrong.push(format!("{what} {e}"))).ok();
        let stress =
            raw.stress.into_iter().filter_map(|s| Some((kept(Re::parsed(&s.word, ""), "stress:")?, s.vowel))).collect();
        let respell = raw
            .respell
            .into_iter()
            .filter_map(|r| {
                let flags = if r.case == Some(false) { "gi" } else { "g" };
                let find = kept(Re::parsed(&r.find, flags), "respell:")?;
                Some(Respell { find, say: (!r.number).then_some(r.say), lang: r.lang })
            })
            .collect();
        let small = |s: String| s.to_lowercase();
        let compound =
            raw.compound.into_iter().map(|c| (small(c.first), c.then.into_iter().map(small).collect())).collect();
        Ok((Rules { stress, compound, respell }, wrong))
    }

    /// The rules this program carries.
    ///
    /// # Panics
    /// Never: the template is checked by a test.
    pub fn template() -> Rules {
        Rules::parse(TEMPLATE).expect("the template of the rules of speech is right").0
    }
}

/// The rules as this program carries them (`voices/speech.toml`).
pub const TEMPLATE: &str = include_str!("../../../../voices/speech.toml");

static RULES: std::sync::RwLock<Option<std::sync::Arc<Rules>>> = std::sync::RwLock::new(None);

/// The rules now: the person's, once [`set_rules`] gave them; the template's until then.
fn rules() -> std::sync::Arc<Rules> {
    if let Some(rules) = RULES.read().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
        return std::sync::Arc::clone(rules);
    }
    let mut held = RULES.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    std::sync::Arc::clone(held.get_or_insert_with(|| std::sync::Arc::new(Rules::template())))
}

/// From now on words are said by these rules.
pub fn set_rules(rules: Rules) {
    *RULES.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::sync::Arc::new(rules));
}

re!(WORD, r"[\p{L}\d]+", "gu");

/// A sentence of a word or two («Да.», "Senior.") is said with the one after it, as one
/// piece; the last one goes with the one before.
pub fn whole(sentences: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut held = String::new();
    for x in sentences {
        let all = if held.is_empty() { x.clone() } else { format!("{held} {x}") };
        if WORD.count(&x) < 3 {
            held = all;
            continue;
        }
        out.push(all);
        held = String::new();
    }
    if !held.is_empty() {
        match out.last_mut() {
            Some(last) => {
                last.push(' ');
                last.push_str(&held);
            }
            None => out.push(held),
        }
    }
    out
}
