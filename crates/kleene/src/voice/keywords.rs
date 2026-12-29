//! Say "start" to begin dictation, "stop" to send it and "cancel" to drop it.
//! A single-word command also works as the final word of the dictation.
//!
//! The recognition writes a word as it likes («Kleene» is «Клини», «Клине» or "Clean"), so each is known in several
//! spellings, and a longer one by its sounds too.

use super::talk::{plain, reserved};
use super::terms::{apart, small, sounds};

const START: &str = "start, старт";
const KLEENE: &str = "kleene, клини, клине, клин, клиня, клині, клін, клейни, клейн, клинни, клени, клинь, клиний, клинэ, кляйн, кляйни, клайн, глини, clean, kleen, klini, kleeny, kleenie, cleanie, cleany, cleen, clini, klene, kleine, klein, kline, cleene, kleen e, clee nee";
/// What sends the request and what drops it, said as a sentence of their own, and how the recognition writes them.
const STOP: &str = "stop, стоп";
const CANCEL: &str = "cancel, отмена, отмени, отменить, отмена запроса, отбой, кансел, кэнсел, кенсел, cancell, \
                      cansel, cancel it, cancel that, cadle, cadzel, cabsol, padsel, cansol, отменя, атмена, от мена, \
                      отменна, отмен";
/// What, said right after the word, sends the request, and what drops it (as they are after [`plain`]).
const SEND: [&str; 4] = ["send", "sand", "отправь", "сенд"];
const DONT_SEND: [&str; 4] = ["don t send", "dont send", "не отправляй", "не отправляйте"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Start,
    Send,
    Drop,
}

/// The spellings in `given`, parted by commas: those with letters.
fn spellings(given: &str) -> Vec<String> {
    given.split(',').map(str::trim).filter(|s| s.chars().any(char::is_alphabetic)).map(str::to_string).collect()
}

/// Whether `heard` is one of `spellings`, as written or, a longer one, by its sounds.
fn known(spellings: &[String], heard: &str) -> bool {
    let heard = letters(heard);
    spellings.iter().map(|s| letters(s)).any(|form| {
        if form == heard {
            return true;
        }
        let (a, b) = (sounds(&form), sounds(&heard));
        let wrong = match a.len().min(b.len()) {
            TWO_WRONG.. => 2,
            ONE_WRONG.. => 1,
            BY_SOUND.. => 0,
            _ => return false,
        };
        a.first() == b.first() && apart(&a, &b) <= wrong
    })
}

/// What ends a sentence, as the recognition writes it.
fn ends_a_sentence(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…' | '\n')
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
    /// How many words its longest spelling is.
    words: usize,
    /// The word that sends a request, and the one that drops it, in their spellings.
    stop: Vec<String>,
    cancel: Vec<String>,
}

impl Keyword {
    /// `given`: the word, or a few spellings of it parted by commas, the first the one shown. None without letters.
    fn of(given: &str) -> Option<Keyword> {
        let spellings = spellings(given);
        Some(Keyword {
            shown: spellings.first()?.clone(),
            words: spellings.iter().map(|s| ranges(s).len()).max()?,
            spellings,
            stop: self::spellings(STOP),
            cancel: self::spellings(CANCEL),
        })
    }

    /// With the person's own words that send and drop a request (a few spellings each, parted by commas), where
    /// they gave them; what is wrong with one that cannot be used (kleene's own is, then).
    pub fn ended_by(mut self, stop: Option<&str>, cancel: Option<&str>) -> (Keyword, Option<String>) {
        let mut wrong = None;
        for (given, own, what) in [(stop, &mut self.stop, "sends"), (cancel, &mut self.cancel, "drops")] {
            let Some(given) = given else { continue };
            let theirs = spellings(given);
            if theirs.is_empty() || theirs.iter().any(|s| known(&self.spellings, s)) {
                wrong = Some(format!("the word that {what} a request needs letters, and is not the first word"));
            } else {
                *own = theirs;
            }
        }
        if self.stop.iter().any(|s| known(&self.cancel, s)) {
            (self.stop, self.cancel) = (spellings(STOP), spellings(CANCEL));
            wrong = Some("the word that sends a request and the one that drops it are one word".into());
        }
        (self, wrong)
    }

    /// The spelling in the alphabet of `lang` (Cyrillic for `ru`); the first one where there is none.
    fn of_language<'a>(spellings: &'a [String], lang: &str) -> &'a str {
        let its = spellings.iter().find(|s| s.chars().any(super::terms::is_cyrillic) == (lang == "ru"));
        its.or(spellings.first()).map_or("", String::as_str)
    }

    /// The word that sends a request, and the one that drops it, as `lang` is written.
    pub fn stop(&self, lang: &str) -> &str {
        Self::of_language(&self.stop, lang)
    }

    /// The word that drops a request, as `lang` is written.
    pub fn cancel(&self, lang: &str) -> &str {
        Self::of_language(&self.cancel, lang)
    }

    /// What `said`, the whole of it, asks of the request: the word that sends it, or the one that drops it.
    pub fn alone(&self, said: &str) -> Option<Ending> {
        if known(&self.stop, said) {
            return Some(Ending::Start);
        }
        known(&self.cancel, said).then_some(Ending::Drop)
    }

    /// What `p` (plain), said right after the first word, asks of the request.
    pub fn asked(&self, p: &str) -> Option<Ending> {
        if SEND.contains(&p) {
            return Some(Ending::Send);
        }
        if DONT_SEND.contains(&p) {
            return Some(Ending::Drop);
        }
        self.alone(p)
    }

    /// Where the last sentence of `text` begins and what it asks, when it is the word that sends or the one that
    /// drops and nothing more ("Fix the footer. Start."); "press start" is no sentence of its own.
    fn last_sentence(&self, text: &str) -> Option<(usize, Ending)> {
        let said = text.trim_end_matches(|c: char| !c.is_alphanumeric());
        let at = said.char_indices().rev().find(|(_, c)| ends_a_sentence(*c)).map_or(0, |(i, c)| i + c.len_utf8());
        // (The whole of what is said is asked about by `alone`: here a sentence came before.)
        if at == 0 {
            return None;
        }
        Some((at, self.alone(&said[at..])?))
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
        let given = given.map(|g| if KLEENE.split(", ").any(|own| own == small(g.trim())) { KLEENE } else { g });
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
        self.spellings.iter().map(|s| plain(s)).any(|p| reserved(&p) || self.asked(&p).is_some())
    }

    /// Where what ends the request begins and what it asks, when `text` ends with it: the first word with what
    /// sends or drops right after it, or a last sentence that is the word that sends, or the one that drops.
    pub fn ending(&self, text: &str) -> Option<(usize, Ending)> {
        let with_the_word = ranges(text).iter().rev().find_map(|word| {
            let rest = &text[word.start..];
            let ending = self.asked(&plain(&rest[self.begins(rest)?..]))?;
            Some((word.start, ending))
        });
        with_the_word.or_else(|| self.last_sentence(text)).or_else(|| {
            let last = ranges(text).pop()?;
            let word = small(&text[last.clone()]);
            (STOP.split(", ").any(|stop| stop == word) && self.alone(&word) == Some(Ending::Start))
                .then_some((last.start, Ending::Start))
        })
    }

    /// Whether `heard` is the word in one of its spellings.
    fn is(&self, heard: &str) -> bool {
        known(&self.spellings, heard)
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

/// The letters and digits of `text`, small, with nothing between them.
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
pub(super) fn legacy_test_keywords() -> Keyword {
    Keyword::new(Some("kleene")).0.ended_by(Some("start, старт, стард, с тарт"), None).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_word_is_known_as_the_recognition_writes_it_and_only_first() {
        let word = legacy_test_keywords();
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
        let word = legacy_test_keywords();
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
        assert_eq!((Keyword::new(None).0.written("ru"), Keyword::new(None).0.written("en")), ("старт", "start"));
        assert_eq!(Keyword::new(Some("jarvis")).0.written("ru"), "jarvis");
    }

    #[test]
    fn the_person_s_own_word_takes_its_place() {
        let (word, wrong) = Keyword::new(Some("джарвис, jarvis"));
        assert!(wrong.is_none() && word.shown == "джарвис");
        assert!(word.begins("Jarvis, привет").is_some() && word.begins("Клини, привет").is_none());
        assert_eq!(word.ending("Запусти. Джарвис, отправь."), Some(("Запусти. ".len(), Ending::Send)));
        assert!(Keyword::new(Some("Kleene")).0.begins("Клини, привет").is_some(), "kleene's own, named");
        for given in ["!", "123", "cancel", "да", "send", "отправь", "stop", "стоп"] {
            let (word, wrong) = Keyword::new(Some(given));
            assert!(wrong.is_some(), "{given}");
            assert_eq!(word.shown, "start");
        }
    }

    #[test]
    fn a_request_is_sent_by_start_and_dropped_by_cancel_said_as_a_sentence_of_their_own() {
        let word = legacy_test_keywords();
        for (said, at, asks) in [
            ("Поправь футер. Старт.", "Поправь футер.".len(), Ending::Start),
            ("Fix the footer. Start", "Fix the footer.".len(), Ending::Start),
            ("Run the tests! start.", "Run the tests!".len(), Ending::Start),
            ("Поправь футер. Отмена.", "Поправь футер.".len(), Ending::Drop),
            ("Fix the footer. Cancel!", "Fix the footer.".len(), Ending::Drop),
            ("Поправь футер, клини, старт", "Поправь футер, ".len(), Ending::Start),
        ] {
            assert_eq!(word.ending(said), Some((at, asks)), "{said}");
        }
        // (Inside a sentence the words are the request's own.)
        for other in ["Нажми на кнопку старт", "Press start", "Add a cancel button.", "Старт сервера упал.", "Старт"]
        {
            assert_eq!(word.ending(other), None, "{other}");
        }
        for (alone, asks) in
            [("Старт.", Ending::Start), ("start", Ending::Start), ("Отмена", Ending::Drop), ("Cancel.", Ending::Drop)]
        {
            assert_eq!(word.alone(alone), Some(asks), "{alone}");
        }
        assert_eq!(word.alone("стартап"), None);
        assert_eq!(
            (word.stop("ru"), word.stop("en"), word.cancel("ru"), word.cancel("en")),
            ("старт", "start", "отмена", "cancel")
        );
    }

    #[test]
    fn stop_at_the_end_of_fast_dictation_sends_it() {
        let word = Keyword::new(None).0;
        for (said, request) in
            [("Start fix the footer stop", "fix the footer "), ("Старт поправь футер стоп!", "поправь футер ")]
        {
            let body = &said[word.begins(said).unwrap()..];
            assert_eq!(word.ending(body), Some((request.len(), Ending::Start)));
        }
        assert_eq!(word.ending("add a stop button"), None);
        assert_eq!(word.alone("cancel"), Some(Ending::Drop));
    }

    #[test]
    fn the_person_s_own_words_send_and_drop_a_request() {
        let (word, wrong) = Keyword::new(None).0.ended_by(Some("поехали, go"), Some("забудь"));
        assert_eq!(wrong, None);
        assert_eq!(word.alone("Поехали!"), Some(Ending::Start));
        assert_eq!(word.alone("забудь"), Some(Ending::Drop));
        assert_eq!(word.alone("старт"), None);
        let (word, wrong) = Keyword::new(None).0.ended_by(Some("старт"), None);
        assert!(wrong.unwrap().contains("not the first word"));
        assert_eq!(word.alone("стоп"), Some(Ending::Start));
        let (word, wrong) = Keyword::new(None).0.ended_by(Some("всё"), Some("всё"));
        assert!(wrong.unwrap().contains("one word"));
        assert_eq!(word.alone("отмена"), Some(Ending::Drop));
    }
}
