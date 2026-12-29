//! The worker's part (blue-worker.js): names respelled as they are said, numbers in the
//! genitive, short sentences joined to their neighbours, and the Russian reading of a
//! phrase (English runs by the English G2P, words of the trade with their stress put right).

use std::collections::HashMap;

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

/// `stressOf`: the number of the vowel a known word is stressed on (the person's rules: [`Rules`]). A rule with a
/// space in it is of two words, the one `before` (empty: none, or a mark between them) and this one («на ходу»).
impl Rules {
    /// The vowel a known word is stressed on by the person's rules; `before` is the word before it.
    fn stress_of(&self, before: &str, word: &str) -> Option<usize> {
        let low = |s: &str| s.to_lowercase().replace('ё', "е");
        let one = low(word);
        let two = format!("{} {one}", low(before));
        self.stress.iter().find(|rule| rule.word.test(if rule.two { &two } else { &one })).map(|rule| rule.vowel)
    }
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

/// Whether an IPA character is a vowel of Russian speech.
fn is_ipa_vowel(c: char) -> bool {
    "aɐəeɛiɪɨoɵuʊʉæ".contains(c)
}

/// The IPA of a Russian vowel letter under stress.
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

/// The IPA of an unstressed vowel letter; none for those that weaken by their place («а», «о»).
fn weak(letter: char) -> Option<&'static str> {
    Some(match letter {
        'ё' => "ɵ",
        'у' | 'ю' => "ʊ",
        'ы' | 'э' => "ɨ",
        'е' | 'и' | 'я' => "ɪ",
        _ => return None,
    })
}

/// A word's phonemes with the stress on its vowel number `at` instead: that vowel full, the
/// others weak, as Russian has them. One said so already is left as it is.
fn restress(word: &str, ipa: &str, at: usize) -> String {
    let is_letter = |c: char| "аеёиоуыэюя".contains(c);
    let lower = word.to_lowercase();
    let letters: Vec<char> = lower.chars().filter(|c| is_letter(*c)).collect();
    let chars: Vec<char> = ipa.chars().filter(|c| !matches!(c, 'ˈ' | 'ˌ')).collect();
    let wher: Vec<usize> = (0..chars.len()).filter(|&i| is_ipa_vowel(chars[i])).collect();
    // not one sound a vowel: left as it is
    if wher.len() != letters.len() || at >= letters.len() {
        return ipa.to_owned();
    }
    // («чем», said «чём», is put right; said right it is left.)
    if letters.len() == 1 && chars[wher[0]].to_string() == full(letters[0]) {
        return ipa.to_owned();
    }
    if ipa.split_once('ˈ').is_some_and(|(before, _)| before.chars().filter(|c| is_ipa_vowel(*c)).count() == at) {
        return ipa.to_owned();
    }
    let open = lower.chars().last().is_some_and(is_letter);
    let mut out: Vec<String> = chars.iter().map(char::to_string).collect();
    for (n, &i) in wher.iter().enumerate() {
        let l = letters[n];
        let before = chars[..i].iter().rev().find(|c| **c != 'ː');
        let hard = before.is_some_and(|c| matches!(c, 'ʂ' | 'ʐ' | 'ʦ'));
        let end = open && n + 1 == wher.len();
        out[i] = match l {
            'и' if n == at && hard => "ˈɨ".to_owned(),
            'е' if n == at && hard => "ˈɛ".to_owned(),
            'ё' if n == at && hard => "ˈo".to_owned(),
            _ if n == at => format!("ˈ{}", full(l)),
            // («копия», «поле»: the last of a word is not as weak)
            'а' | 'я' if end => "ə".to_owned(),
            'е' if end && !hard => "e".to_owned(),
            'е' | 'и' if hard => "ɨ".to_owned(),
            // «о», «а»: [ɐ] before the stress and first, else [ə]
            _ => weak(l).unwrap_or(if n + 1 == at || i == 0 { "ɐ" } else { "ə" }).to_owned(),
        };
    }
    out.concat()
}

re!(WORD_IN_MARKS, r"^[^\p{L}\d]*([А-Яа-яЁё]+)[^\p{L}\d]*$", "u");
re!(LAST_WORD, r"[А-Яа-яЁё]+$", "u");
re!(WORD_BEFORE, r"([А-Яа-яЁё]+)\s+$", "u");
re!(LETTER, r"\p{L}", "u");
re!(SOUNDS, r"[\p{L}\p{M}ˈˌːʲ]+", "u");

/// A phrase's phonemes with the words of the person's rules put right where they stand: cut out and read alone they
/// took the phrase apart, and its other words were stressed without it. `None` where its words and its sounds are
/// not one to one.
fn in_place(text: &str, said: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().filter(|w| LETTER_OR_DIGIT.test(w)).collect();
    let mut parts: Vec<String> = said.split(' ').map(str::to_owned).collect();
    let at: Vec<usize> = (0..parts.len()).filter(|&i| LETTER.test(&parts[i])).collect();
    if words.len() != at.len() {
        return None;
    }
    for (n, (w, &i)) in words.iter().zip(&at).enumerate() {
        let Some(m) = WORD_IN_MARKS.find(w) else { continue };
        let word = m.group(1);
        let before = n.checked_sub(1).and_then(|n| LAST_WORD.find(words[n]));
        let Some(vowel) = rules().stress_of(before.as_ref().map_or("", Caps::whole), word) else { continue };
        let Some(sounds) = SOUNDS.find(&parts[i]) else { continue };
        let right = restress(word, sounds.whole(), vowel);
        let (from, to) = (sounds.start(), sounds.end());
        parts[i] = format!("{}{right}{}", &parts[i][..from], &parts[i][to..]);
    }
    Some(parts.join(" "))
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
re!(LEADING_MARKS, r"^[.,!?;:…]+\s*", "");
re!(SPACE_BEFORE_MARK, r"\s+([.,!?;:…])", "g");

/// The Russian between two hard words. (The Russian G2P ends what it is given with a stop:
/// not one of the sentence's own, in a part of it.)
fn between(x: &str, say: &mut dyn Say, out: &mut Vec<String>, mend: bool) {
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
    if mend {
        ph = in_place(x, &ph).unwrap_or_else(|| {
            let hits: Vec<Caps> = SPLIT.match_all(x).into_iter().filter(|m: &Caps| stress_at(m).is_some()).collect();
            LEADING_MARKS.replace_first(&pieces(x, say, &hits, false), "")
        });
    }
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

/// What was read already, kept: a part of a phrase is never read twice.
struct Once<'a> {
    say: &'a mut dyn Say,
    known: HashMap<(String, String), String>,
}

impl Say for Once<'_> {
    fn say(&mut self, text: &str, lang: &str) -> String {
        let key = (text.to_owned(), lang.to_owned());
        self.known.entry(key).or_insert_with(|| self.say.say(text, lang)).clone()
    }
}

/// `russian(text, say)`: a Russian phrase's phonemes.
pub fn russian(text: &str, say: &mut dyn Say) -> String {
    let say = &mut Once { say, known: HashMap::new() };
    let apart = |m: &Caps| LATIN_LETTER.test(m.whole()) || compound(m.whole()).is_some();
    let hits: Vec<Caps> = SPLIT.match_all(text).into_iter().filter(apart).collect();
    if hits.is_empty()
        && let Some(whole) = in_place(text, &say.say(text, "ru"))
    {
        return whole;
    }
    pieces(text, say, &hits, true)
}

/// The vowel a word found in a text is stressed on, the word before it known.
fn stress_at(m: &Caps) -> Option<usize> {
    let before = WORD_BEFORE.find(m.before());
    rules().stress_of(before.as_ref().map_or("", |b| b.group(1)), m.whole())
}

/// A phrase with `hits` of it said apart; what is between them has its stresses put right where `mend` is.
fn pieces(text: &str, say: &mut dyn Say, hits: &[Caps], mend: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut last = 0;
    for m in hits {
        between(&text[last..m.start()], say, &mut out, mend);
        let word = m.whole();
        let said = if LATIN_LETTER.test(word) {
            say.say(word, "en")
        } else if let Some(at) = stress_at(m) {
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
    between(&text[last..], say, &mut out, mend);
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

/// A match's number in the genitive, in words; left as it is where it has none.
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
    stress: Vec<Stress>,
    compound: Vec<(String, Vec<String>)>,
    respell: Vec<Respell>,
}

struct Stress {
    word: Re,
    /// It is of two words: the one before, a space, the one stressed.
    two: bool,
    vowel: usize,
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
        let stress = raw
            .stress
            .into_iter()
            .filter_map(|s| {
                Some(Stress {
                    two: s.word.contains(' '),
                    word: kept(Re::parsed(&s.word, ""), "stress:")?,
                    vowel: s.vowel,
                })
            })
            .collect();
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

#[test]
fn template_stress_depends_on_the_preceding_word() {
    let rules = Rules::template();
    assert_eq!(rules.stress_of("", "края"), Some(1));
    assert_eq!(rules.stress_of("до", "края"), Some(0));
    assert_eq!(rules.stress_of("", "переразмечу"), Some(3));
}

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
