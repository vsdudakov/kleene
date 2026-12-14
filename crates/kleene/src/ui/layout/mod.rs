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

/// The word in the other layout, if it surely was typed in the wrong one: its letters read as nonsense, the other
/// layout's as a word. Only plain words are judged: no digits, no `/ _ - @ = ( )`, no `camelCase`, three letters
/// or more.
pub fn mistyped(word: &str) -> Option<String> {
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    if letters < 3 || word.chars().any(|c| c.is_ascii_digit() || "/\\_-@#$%^&*=+()|!?".contains(c)) {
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
        ] {
            assert_eq!(mistyped(typed).as_deref(), Some(meant), "{typed}");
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
        ] {
            assert_eq!(mistyped(right), None, "{right}");
        }
    }
}
