//! The word a dictation begins with. Said again with "send" right after it, the request is sent; with "don't send",
//! it is dropped. Nothing is listened to before the word, and nothing is sent before "send", however long the speaker
//! thinks.
//!
//! The recognition writes a word as it likes («Kleene» is «Клини», «Клине» or "Clean"), so each is known in several
//! spellings, and a longer one by its sounds too.

use super::talk::{plain, reserved};
use super::terms::{apart, small, sounds};

/// "kleene" and «клини», and how the recognition writes them.
const START: &str = "kleene, клини, клине, клин, клиня, клині, клін, клейни, клейн, clean, kleen, klini";
/// What, said right after the word, sends the request, and what drops it (as they are after [`plain`]).
const SEND: [&str; 4] = ["send", "sand", "отправь", "сенд"];
const DONT_SEND: [&str; 4] = ["don t send", "dont send", "не отправляй", "не отправляйте"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Send,
    Drop,
}

/// What `p` (plain), said right after the word, asks of the request.
pub fn asked(p: &str) -> Option<Ending> {
    if SEND.contains(&p) {
        return Some(Ending::Send);
    }
    DONT_SEND.contains(&p).then_some(Ending::Drop)
}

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

    /// The word given in the settings, kleene's own where none is; why it cannot be used, when it cannot (kleene's
    /// own is, then).
    pub fn new(given: Option<&str>) -> (Keyword, Option<String>) {
        let kleenes = || Keyword::of(START).expect("kleene's own word has letters");
        // (kleene's own word, given by its name, is known in all its spellings.)
        let given = given.filter(|g| !START.split(", ").any(|own| own == small(g.trim())));
        match given.map(Keyword::of) {
            None => (kleenes(), None),
            Some(None) => (kleenes(), Some("a word needs letters".into())),
            Some(Some(word)) if word.taken() => {
                (kleenes(), Some("a word that is a command of the voice, a yes or a no cannot be it".into()))
            }
            Some(Some(word)) => (word, None),
        }
    }

    /// Whether the voice already takes the word for something else: a command, a yes or a no.
    fn taken(&self) -> bool {
        self.spellings.iter().map(|s| plain(s)).any(|p| reserved(&p) || asked(&p).is_some())
    }

    /// Where the word begins and what it asks, when `text` ends with the word and "send" or "don't send".
    pub fn ending(&self, text: &str) -> Option<(usize, Ending)> {
        ranges(text).iter().rev().find_map(|word| {
            let rest = &text[word.start..];
            let ending = asked(&plain(&rest[self.begins(rest)?..]))?;
            Some((word.start, ending))
        })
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

    /// Whether the word is anywhere in `text`.
    pub fn within(&self, text: &str) -> bool {
        ranges(text).iter().any(|word| self.begins(&text[word.start..]).is_some())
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
        let word = Keyword::new(None).0;
        for said in ["Клини, запусти тесты.", "Kleene, Запусти тесты.", "Эй, клини, запусти тесты."]
        {
            let at = word.begins(said).unwrap_or_else(|| panic!("{said}"));
            assert!(said[at..].to_lowercase().starts_with("запусти"), "{said}");
        }
        for alone in ["Клини", "Kleene!", "клини.", "Clean", "Клин.", "Клейн", "Kleen"] {
            assert_eq!(word.begins(alone), Some(alone.len()), "{alone}");
        }
        for other in [
            "",
            "...",
            "Клиника открыта",
            "Запусти клини",
            "Клиент ждёт",
            "Ну что там",
            "Линии ровные",
            "Блин, опять упало",
            "Привет всем",
            "Please run it",
        ] {
            assert_eq!(word.begins(other), None, "{other}");
        }
    }

    #[test]
    fn the_word_with_send_right_after_it_ends_what_is_said() {
        let word = Keyword::new(None).0;
        for (end, asks) in [
            ("Kleene send.", Ending::Send),
            ("клини, отправь", Ending::Send),
            ("Clean Sand", Ending::Send),
            ("Kleene, don't send.", Ending::Drop),
            ("клин не отправляй", Ending::Drop),
        ] {
            let said = format!("Поправь футер, {end}");
            assert_eq!(word.ending(&said), Some(("Поправь футер, ".len(), asks)), "{said}");
        }
        for other in [
            "Поправь футер и отправь",
            "Напиши, что не отправляй",
            "kleene send это команда",
            "Поправь футер, kleene",
            "Скажи клини и отправь",
            "Engage.",
        ] {
            assert_eq!(word.ending(other), None, "{other}");
        }
    }

    #[test]
    fn the_word_is_told_to_the_recognition_as_its_language_is_written() {
        assert_eq!((Keyword::new(None).0.written("ru"), Keyword::new(None).0.written("en")), ("клини", "kleene"));
        assert_eq!(Keyword::new(Some("jarvis")).0.written("ru"), "jarvis");
    }

    #[test]
    fn the_person_s_own_word_takes_its_place() {
        let (word, wrong) = Keyword::new(Some("джарвис, jarvis"));
        assert!(wrong.is_none() && word.shown == "джарвис");
        assert!(word.begins("Jarvis, привет").is_some() && word.begins("Клини, привет").is_none());
        assert_eq!(word.ending("Запусти. Джарвис, отправь."), Some(("Запусти. ".len(), Ending::Send)));
        assert!(Keyword::new(Some("Kleene")).0.begins("Клини, привет").is_some(), "kleene's own, named");
        for given in ["!", "123", "cancel", "да", "send", "отправь"] {
            let (word, wrong) = Keyword::new(Some(given));
            assert!(wrong.is_some(), "{given}");
            assert_eq!(word.shown, "kleene");
        }
    }
}
