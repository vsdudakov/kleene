//! A word typed in the other keyboard layout: `ghbdtn` for «привет», `руддщ` for "hello". Ctrl+T turns the word
//! before the cursor into the other layout (and back, pressed again); with `"layout_switch": true` in the settings
//! a word is turned as it is finished, when it reads as nonsense in its letters and as a word in the others.
//!
//! Which reads as a word is told by two letter models (`en.bin`, `ru.bin`, written by `scripts/layout-models.py`):
//! for each three letters, how likely the third is after the first two. A word is turned only when the other
//! language's letters are far likelier than its own; code, paths and commands are never touched.

/// The keys of the two layouts, one beside the other (Russian as Windows and macOS's "Russian – PC" have it).
const EN: &str = "`qwertyuiop[]asdfghjkl;'zxcvbnm,.~QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>";
const RU: &str = "ёйцукенгшщзхъфывапролджэячсмитьбюЁЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЯЧСМИТЬБЮ";

const EN_LETTERS: &str = "abcdefghijklmnopqrstuvwxyz";
const RU_LETTERS: &str = "абвгдеёжзийклмнопрстуфхцчшщъыьэюя";

struct Model {
    letters: &'static str,
    table: &'static [u8],
}

const ENGLISH: Model = Model { letters: EN_LETTERS, table: include_bytes!("en.bin") };
const RUSSIAN: Model = Model { letters: RU_LETTERS, table: include_bytes!("ru.bin") };

impl Model {
    /// How unlikely the word is in this language, per letter (-ln p, the word's start and end counted);
    /// `None` when it holds a character that is not one of its letters.
    fn cost(&self, word: &str) -> Option<f32> {
        let n = self.letters.chars().count() + 1;
        let mut marks = vec![0, 0];
        for c in word.chars().flat_map(char::to_lowercase) {
            marks.push(self.letters.chars().position(|l| l == c)? + 1);
        }
        marks.push(0);
        let costs: Vec<f32> =
            marks.windows(3).map(|w| f32::from(self.table[(w[0] * n + w[1]) * n + w[2]]) / 16.0).collect();
        #[allow(clippy::cast_precision_loss)]
        Some(costs.iter().sum::<f32>() / costs.len() as f32)
    }
}

fn is_russian(c: char) -> bool {
    RU_LETTERS.contains(c.to_lowercase().next().unwrap_or(c))
}

/// The text as typed in the other layout: Latin keys to Russian ones, if it has no Russian letters, else back.
pub fn switch(text: &str) -> String {
    let (from, to) = if text.chars().any(is_russian) { (RU, EN) } else { (EN, RU) };
    text.chars().map(|c| from.chars().position(|k| k == c).and_then(|i| to.chars().nth(i)).unwrap_or(c)).collect()
}

/// The word `text` ends with, as a byte range: back to the whitespace before it.
pub fn last_word(text: &str) -> std::ops::Range<usize> {
    let end = text.trim_end().len();
    let start =
        text[..end].rfind(char::is_whitespace).map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
    start..end
}

/// The shortest, commonest Russian words: too short for the letter model to tell, so known by heart.
const RU_COMMON: &[&str] = &[
    "а",
    "без",
    "бы",
    "был",
    "была",
    "были",
    "было",
    "в",
    "вам",
    "вас",
    "ваш",
    "ведь",
    "вот",
    "все",
    "всё",
    "всем",
    "вы",
    "где",
    "год",
    "да",
    "даже",
    "дай",
    "для",
    "до",
    "его",
    "её",
    "ее",
    "ей",
    "ему",
    "если",
    "есть",
    "еще",
    "ещё",
    "же",
    "за",
    "здесь",
    "и",
    "из",
    "или",
    "им",
    "их",
    "к",
    "как",
    "кто",
    "ли",
    "мне",
    "мой",
    "мы",
    "на",
    "над",
    "нам",
    "нас",
    "наш",
    "не",
    "него",
    "нет",
    "ни",
    "них",
    "но",
    "ну",
    "о",
    "об",
    "он",
    "она",
    "они",
    "оно",
    "от",
    "по",
    "под",
    "пока",
    "при",
    "про",
    "раз",
    "с",
    "сам",
    "так",
    "там",
    "твой",
    "те",
    "тем",
    "то",
    "тогда",
    "той",
    "только",
    "том",
    "тот",
    "тоже",
    "ту",
    "тут",
    "ты",
    "у",
    "уже",
    "хоть",
    "чем",
    "что",
    "эта",
    "эти",
    "это",
    "эту",
    "я",
];

/// Short words, names and abbreviations of English and of the trade: kept as they are typed, in any company.
const EN_COMMON: &[&str] = &[
    "a", "add", "an", "and", "api", "app", "are", "as", "at", "be", "bin", "but", "by", "cd", "cli", "cp", "cpu", "db",
    "dev", "dir", "dns", "do", "doc", "env", "etc", "fix", "fn", "for", "get", "gh", "git", "go", "gpu", "he", "hi",
    "i", "id", "if", "in", "ios", "is", "it", "js", "let", "lib", "log", "ls", "mac", "me", "mv", "my", "net", "new",
    "no", "not", "npm", "of", "ok", "old", "on", "or", "os", "pc", "per", "pip", "pr", "py", "ram", "rm", "rs", "run",
    "sdk", "set", "sh", "so", "sql", "src", "ssh", "tcp", "the", "tmp", "to", "ts", "udp", "ui", "up", "url", "us",
    "use", "ux", "vi", "via", "vs", "we", "yes", "you", "apt", "arr", "aws", "cfg", "css", "csv", "ctx", "def", "dnf",
    "err", "gcp", "img", "jpg", "key", "len", "map", "max", "mcp", "min", "mut", "nil", "obj", "pdf", "png", "ref",
    "req", "res", "str", "svg", "val", "var", "vec", "xml",
];

/// The language of a text: `"ru"` if it has Russian letters, else `"en"`.
pub fn language(text: &str) -> &'static str {
    if text.chars().any(is_russian) { "ru" } else { "en" }
}

/// Whether `word` is a known short word of its own language, typed as it should be (`vs`, `git`, `да`).
fn known(word: &str) -> bool {
    let lower = word.to_lowercase();
    RU_COMMON.contains(&lower.as_str()) || EN_COMMON.contains(&lower.as_str())
}

/// A short word known by heart in the other layout: `lf` for «да», `z` for «я», `шы` for "is"; `None` when the
/// word is not one, or is a known word as it is (`vs`, `ok`, `ls`).
fn common(word: &str) -> Option<String> {
    let other = switch(word);
    let theirs = if word.chars().any(is_russian) { EN_COMMON } else { RU_COMMON };
    (!known(word) && theirs.contains(&other.to_lowercase().as_str())).then_some(other)
}

/// A word before one just turned (`z` before `ghjdthbk`): turned too if it is a short common word of the other
/// layout, `z ghjdthbk` → «я проверил».
pub fn mistyped_before(word: &str) -> Option<String> {
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    // (Lower-case only: `R`, `ID` are names and abbreviations, kept beside any word.)
    (letters == word.chars().count() && letters <= 3 && word.chars().all(char::is_lowercase))
        .then(|| common(word))
        .flatten()
}

/// The word in the other layout, if it surely was typed in the wrong one: its letters read as nonsense, the other
/// layout's as a word. Only plain words are judged: no digits, no `/ _ - @ = ( )`, no `camelCase`. A short word
/// (three letters or fewer) the letters cannot tell is turned when it is a common word of the other layout (`lf`
/// «да»), or when the word before it, `previous`, is of the other language («сделай nfr» → «сделай так»); a known
/// word as it is (`git`, `ls`, `ok`) is kept in any company.
pub fn mistyped(word: &str, previous: Option<&str>) -> Option<String> {
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    if letters == 0 || word.chars().any(|c| c.is_ascii_digit() || "/\\_-@#$%^&*=+()|!?".contains(c)) {
        return None;
    }
    let short = letters <= 3 && word.chars().all(char::is_alphabetic) && word.chars().skip(1).all(char::is_lowercase);
    // (A single letter is a name as often as a word, `R`, `x`: turned only lower-case and beside a word of the other
    // language, never alone.)
    let single = letters == 1;
    if single && !word.chars().all(char::is_lowercase) {
        return None;
    }
    if short {
        let russian = word.chars().any(is_russian);
        let before_other =
            previous.is_some_and(|p| p.chars().any(char::is_alphabetic) && p.chars().any(is_russian) != russian);
        if let Some(other) = common(word).filter(|_| !single || before_other) {
            return Some(other);
        }
        if known(word) {
            return None;
        }
        // (And only if it reads as a word there: «тут», not «ьсз» for `mcp`.)
        let theirs = if russian { &ENGLISH } else { &RUSSIAN };
        let other = switch(word);
        if before_other && theirs.cost(&other).is_some_and(|cost| cost <= 3.45) {
            return Some(other);
        }
    }
    if letters < 3 {
        return None;
    }
    // (An abbreviation, `HTTP`, or `camelCase`: not words to judge.)
    let upper = word.chars().filter(|c| c.is_uppercase()).count();
    let first_upper = word.chars().next().is_some_and(char::is_uppercase);
    if upper == letters || upper > usize::from(first_upper) {
        return None;
    }
    let (own, theirs) = if word.chars().any(is_russian) { (&RUSSIAN, &ENGLISH) } else { (&ENGLISH, &RUSSIAN) };
    // (Punctuation inside a Latin word is a Russian letter's key, `j,hfp` for «образ»: not English at all. At its
    // end it may be either: `ghbdtn,` is «привет,», `.,k.` is «люблю»; the likelier word of the two is taken, the
    // punctuation kept as it is when it is punctuation.)
    let bare = word.trim_end_matches(|c: char| ",.;:'\"".contains(c));
    let whole = switch(word);
    let kept = format!("{}{}", switch(bare), &word[bare.len()..]);
    let (other, there) = [(whole.clone(), theirs.cost(&whole)), (kept, theirs.cost(&switch(bare)))]
        .into_iter()
        .filter_map(|(text, cost)| Some((text, cost?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    let here = own.cost(bare).unwrap_or(f32::INFINITY);
    // (Short words are told apart less surely: `dnf` reads a little like a Russian word.)
    let margin = if letters == 3 { 1.8 } else { 1.4 };
    (there <= 3.0 && here - there >= margin).then_some(other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_switched_between_the_layouts_and_back() {
        assert_eq!(switch("ghbdtn"), "привет");
        assert_eq!(switch("j,hfp"), "образ");
        assert_eq!(switch("[jhjij"), "хорошо");
        assert_eq!(switch("Ghbdtn"), "Привет");
        assert_eq!(switch("руддщ"), "hello");
        assert_eq!(switch(&switch("ghbdtn")), "ghbdtn");
        assert_eq!(last_word("сделай ghbdtn  "), 13..19);
        assert_eq!(last_word("ghbdtn"), 0..6);
    }

    #[test]
    fn a_word_typed_in_the_wrong_layout_is_told_from_a_right_one() {
        for (typed, meant) in [
            ("ghbdtn", "привет"),
            ("ltkf", "дела"),
            ("ckjdj", "слово"),
            ("ntcn", "тест"),
            ("pfgecnb", "запусти"),
            ("ghjdthm", "проверь"),
            ("j,hfp", "образ"),
            ("[jhjij", "хорошо"),
            ("vjq", "мой"),
            ("cltkfq", "сделай"),
            ("htkbp", "релиз"),
            ("руддщ", "hello"),
            ("цщкдв", "world"),
            ("зкщоусе", "project"),
            ("ghbdtn,", "привет,"),
            ("ghjdthm.", "проверь."),
            ("nfr", "так"),
            ("lf", "да"),
            ("yt", "не"),
            ("ns", "ты"),
            ("шы", "is"),
        ] {
            assert_eq!(mistyped(typed, None).as_deref(), Some(meant), "{typed}");
        }
        for right in [
            "hello",
            "world",
            "cargo",
            "rust",
            "git",
            "npm",
            "docker",
            "kubectl",
            "json",
            "http",
            "src",
            "lib",
            "main",
            "tmp",
            "grep",
            "impl",
            "struct",
            "async",
            "await",
            "println",
            "vec",
            "mut",
            "const",
            "yaml",
            "toml",
            "readme",
            "api",
            "url",
            "sdk",
            "sql",
            "brew",
            "scoop",
            "apt",
            "dnf",
            "mcp",
            "claude",
            "codex",
            "kleene",
            "привет",
            "мир",
            "код",
            "тест",
            "сделай",
            "проверь",
            "как",
            "дела",
            "релиз",
            "hello,",
            "HTTP",
            "camelCase",
            "v1.0.2",
            "src/main.rs",
            "foo_bar",
            "ls",
            "cd",
            "vs",
            "ok",
            "go",
            "you",
            "да",
            "не",
        ] {
            assert_eq!(mistyped(right, None), None, "{right}");
        }
    }

    #[test]
    fn a_short_word_takes_the_language_of_the_word_before_it() {
        assert_eq!(mistyped("nen", Some("сделай")).as_deref(), Some("тут"), "after a Russian word");
        assert_eq!(mistyped("uht", None), None, "alone: too short to tell");
        assert_eq!(mistyped("git", Some("запусти")), None, "a known word is kept in any company");
        for kept in ["mcp", "apt", "npm", "tmp", "src", "sdk", "lib", "dnf", "vec"] {
            assert_eq!(mistyped(kept, Some("проверь")), None, "{kept}");
        }
        assert_eq!(mistyped("ls", Some("запусти")), None);
        assert_eq!(mistyped("ok", Some("сделай")), None);
        assert_eq!(mistyped("ytn", Some("run")).as_deref(), Some("нет"), "a common word in any company");
        assert_eq!(mistyped("руд", Some("say")).as_deref(), Some("hel"), "after an English word");
        assert_eq!(mistyped("R", Some("use")), None, "a name");
        assert_eq!(mistyped("C", Some("сделай")), None, "a capital letter alone: a name");
        assert_eq!(mistyped("z", None), None, "a letter alone: never");
        assert_eq!(mistyped("z", Some("x")), None, "beside a word of its own language");
        assert_eq!(mistyped("b", Some("сделай")).as_deref(), Some("и"), "beside a Russian word");
        assert_eq!(mistyped_before("z").as_deref(), Some("я"));
        assert_eq!(mistyped_before("a"), None, "an English word");
        assert_eq!(mistyped_before("R"), None, "a name");
        assert_eq!(mistyped_before("Lf"), None);
        assert_eq!((language("привет"), language("hello")), ("ru", "en"));
    }
}
