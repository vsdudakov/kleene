//! The two words a dictation stands between: one begins it, the other sends it. Nothing is listened to before the
//! first, and nothing is sent before the second, however long the speaker thinks.
//!
//! The recognition writes a word as it likes («Kleene» is «Клини», «Клине» or "Clean"), so each is known in several
//! spellings, and a longer one by its sounds too.

use super::talk::{plain, reserved};
use super::terms::{apart, small, sounds};

/// "kleene", as the recognition was seen to write it (synthetic voices, Russian and English).
const START: &str = "kleene, клини, клине, клин, клиня, клині, клейни, клинэ, к лене, как лини, clean, cleany, cleeny, \
                     kleeny, kleen, klini";
/// What ends one's turn on a radio: said naturally, seldom at work, and written right by both recognitions each time
/// it was tried.
const END_RU: &str = "приём, over and out";
const END_EN: &str = "over and out, приём";

/// Said before the first word out of habit.
const CALLS: [&str; 8] = ["эй", "хей", "окей", "ок", "ну", "hey", "okay", "ok"];

/// From how many sounds on a word is known by them; from how many one, and two, may be wrong.
const BY_SOUND: usize = 5;
const ONE_WRONG: usize = 7;
const TWO_WRONG: usize = 10;

#[derive(Clone, Debug)]
pub struct Keyword {
    /// As it is shown and said to the person.
    pub shown: String,
    spellings: Vec<String>,
    /// Its spellings: small letters, no spaces; and how many words the longest is.
    forms: Vec<String>,
    words: usize,
}

impl Keyword {
    /// `given`: the word, or a few spellings of it parted by commas, the first the one shown. None without letters.
    fn of(given: &str) -> Option<Keyword> {
        let spellings: Vec<&str> =
            given.split(',').map(str::trim).filter(|s| s.chars().any(char::is_alphabetic)).collect();
        Some(Keyword {
            shown: (*spellings.first()?).to_string(),
            spellings: spellings.iter().map(ToString::to_string).collect(),
            words: spellings.iter().map(|s| ranges(s).len()).max()?,
            forms: spellings.iter().map(|s| letters(s)).collect(),
        })
    }

    /// The word as `lang` is written: what macOS's recognition is told to expect (told "kleene" for Russian speech, it
    /// wrote «Линия»).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn written(&self, lang: &str) -> &str {
        let its = self.spellings.iter().find(|s| s.chars().any(super::terms::is_cyrillic) == (lang == "ru"));
        its.unwrap_or(&self.shown)
    }

    /// Whether the voice already takes the word for something else: a command, a yes or a no.
    fn taken(&self) -> bool {
        self.spellings.iter().any(|s| reserved(&plain(s)))
    }

    /// Whether any spelling of the one could be taken for the other.
    fn like(&self, other: &Keyword) -> bool {
        other.spellings.iter().any(|s| self.is(s)) || self.spellings.iter().any(|s| other.is(s))
    }

    fn is(&self, heard: &str) -> bool {
        let heard = letters(heard);
        self.forms.iter().any(|form| {
            if *form == heard {
                return true;
            }
            let (a, b) = (sounds(form), sounds(&heard));
            let wrong = match a.len().min(b.len()) {
                TWO_WRONG.. => 2,
                ONE_WRONG.. => 1,
                BY_SOUND.. => 0,
                _ => return false,
            };
            a.first() == b.first() && apart(&a, &b) <= wrong
        })
    }

    /// Where what follows the word begins, when `text` begins with it.
    pub fn begins(&self, text: &str) -> Option<usize> {
        let words = ranges(text);
        let skip = usize::from(words.len() > 1 && CALLS.contains(&text[words[0].clone()].to_lowercase().as_str()));
        (0..=skip).rev().find_map(|from| {
            (1..=self.words + 1).filter(|n| from + n <= words.len()).find_map(|n| {
                self.is(&text[words[from].start..words[from + n - 1].end])
                    .then(|| words.get(from + n).map_or(text.len(), |next| next.start))
            })
        })
    }

    /// Where the word begins, when `text` ends with it.
    pub fn ends(&self, text: &str) -> Option<usize> {
        let words = ranges(text);
        (1..=self.words + 1).filter(|n| *n <= words.len()).find_map(|n| {
            let from = words[words.len() - n].start;
            self.is(&text[from..]).then_some(from)
        })
    }

    /// Whether the word is anywhere in `text`.
    pub fn within(&self, text: &str) -> bool {
        ranges(text).iter().any(|word| self.begins(&text[word.start..]).is_some())
    }
}

#[derive(Clone, Debug)]
pub struct Keywords {
    pub start: Keyword,
    pub end: Keyword,
}

impl Keywords {
    /// The words given in the settings, each kleene's own where none is; why they cannot be used, when they cannot
    /// (kleene's own are, then).
    pub fn new(start: Option<&str>, end: Option<&str>, lang: &str) -> (Keywords, Option<String>) {
        let own_end = if lang == "ru" { END_RU } else { END_EN };
        let own = |text: &str| Keyword::of(text).expect("kleene's own word has letters");
        // (kleene's own word, given by its name, is known in all its spellings.)
        let named = |given: Option<&str>, its: &str| {
            let given = given.filter(|g| !its.split(", ").any(|own| own == small(g.trim())));
            given.map_or_else(|| Some(own(its)), Keyword::of)
        };
        match (named(start, START), named(end, own_end)) {
            (Some(start), Some(end)) if start.taken() || end.taken() => (
                Keywords { start: own(START), end: own(own_end) },
                Some("a word that is a command of the voice, a yes or a no cannot be one of the two".into()),
            ),
            (Some(start), Some(end)) if !start.like(&end) => (Keywords { start, end }, None),
            (Some(_), Some(_)) => (
                Keywords { start: own(START), end: own(own_end) },
                Some("the word that begins and the one that sends sound the same".into()),
            ),
            _ => (Keywords { start: own(START), end: own(own_end) }, Some("a word needs letters".into())),
        }
    }
}

fn letters(text: &str) -> String {
    small(text).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The words of `text`.
fn ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut words: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, c) in text.char_indices().filter(|(_, c)| c.is_alphanumeric()) {
        match words.last_mut() {
            Some(word) if word.end == i => word.end = i + c.len_utf8(),
            _ => words.push(i..i + c.len_utf8()),
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_word_is_known_as_the_recognition_writes_it_and_only_first() {
        let words = Keywords::new(None, None, "ru").0;
        for said in
            ["Клини, запусти тесты.", "Клине, Запусти тесты.", "Clean, запусти тесты.", "Эй, клини, запусти тесты."]
        {
            let at = words.start.begins(said).unwrap_or_else(|| panic!("{said}"));
            assert!(said[at..].to_lowercase().starts_with("запусти"), "{said}");
        }
        for alone in ["Клині", "Клиня.", "Clean", "Cleany.", "Kleene!", "Клейни."] {
            assert_eq!(words.start.begins(alone), Some(alone.len()), "{alone}");
        }
        for other in ["", "...", "Клиника открыта", "Запусти клини", "Клиент ждёт", "Ну что там", "Линии ровные"]
        {
            assert_eq!(words.start.begins(other), None, "{other}");
        }
    }

    #[test]
    fn the_last_word_ends_what_is_said_and_one_sound_may_be_wrong() {
        for lang in ["ru", "en"] {
            let words = Keywords::new(None, None, lang).0;
            for word in ["Приём.", "прием", "Over and out!", "over end out"] {
                let said = format!("Поправь футер, {word}");
                assert_eq!(words.end.ends(&said), Some("Поправь футер, ".len()), "{said}");
                assert_eq!(words.end.ends(word), Some(0));
            }
            assert_eq!(words.end.ends("Приём это слово"), None);
            assert_eq!(words.end.ends("Поправь футер."), None);
        }
        assert_eq!(Keywords::new(None, None, "ru").0.end.shown, "приём");
        assert_eq!(Keywords::new(None, None, "en").0.end.shown, "over and out");
    }

    #[test]
    fn a_word_is_told_to_the_recognition_as_its_language_is_written() {
        for (lang, start, end) in [("ru", "клини", "приём"), ("en", "kleene", "over and out")] {
            let words = Keywords::new(None, None, lang).0;
            assert_eq!((words.start.written(lang), words.end.written(lang)), (start, end));
        }
        assert_eq!(Keywords::new(Some("jarvis"), None, "ru").0.start.written("ru"), "jarvis");
    }

    #[test]
    fn the_person_s_own_words_take_their_place() {
        let (words, wrong) = Keywords::new(Some("джарвис, jarvis"), Some("конец связи"), "ru");
        assert!(wrong.is_none());
        assert_eq!((words.start.shown.as_str(), words.end.shown.as_str()), ("джарвис", "конец связи"));
        assert!(words.start.begins("Jarvis, привет").is_some() && words.start.begins("Клини, привет").is_none());
        assert_eq!(words.end.ends("Запусти тесты. Конец связи."), Some("Запусти тесты. ".len()));
        let (words, _) = Keywords::new(Some("Kleene"), None, "ru");
        assert!(words.start.begins("Клини, привет").is_some(), "kleene's own, named");
        for (start, end) in [
            (Some("готово"), Some("Готово")),
            (Some("!"), None),
            (Some("123"), Some("456")),
            (Some("jarvis, sentinel"), Some("finito, sentinel")),
            (None, Some("kleene")),
            (None, Some("cancel")),
            (None, Some("конец, стоп")),
            (Some("да"), None),
        ] {
            let (words, wrong) = Keywords::new(start, end, "ru");
            assert!(wrong.is_some(), "{start:?} {end:?}");
            assert_eq!(words.end.shown, "приём");
        }
    }
}
