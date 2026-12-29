//! Terms put right in what was heard. A Russian speaker says English terms in Russian sounds, and the speech
//! recognition writes those sounds down: «Обнови Ридми Чейнджлок», «запуш в Мэйн», «докер компауз». Here each is
//! written as the project has it (README, changelog, main, docker compose) before the model reads the request.
//!
//! A term is known by how it is said (`voices/terms.toml`, and the person's own `terms.toml`). What was heard is held
//! against that twice: as it is spelled, and, for longer ones, by its sounds (which vowels and consonants Russian
//! does not tell apart without stress or at a word's end are the same: «компауз» is «компоуз»), one sound wrong in a
//! long one forgiven. Short ones are taken only as spelled: «мин» is not `main`.

use regress::Regex;

/// A term as it is written, and the ways it is said.
struct Term {
    write: String,
    /// Written in Cyrillic: it takes the ending it was heard with («коммита»).
    russian: bool,
    said: Vec<Said>,
}

struct Said {
    /// As it is spelled, small, with no spaces.
    letters: String,
    /// Its sounds, for one that is known by them.
    sounds: Option<Vec<char>>,
}

/// The terms the voice knows.
pub struct Terms(Vec<Term>);

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    term: Vec<Raw>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    write: String,
    #[serde(default)]
    said: Vec<String>,
    /// Only as `said` has it, no sound heard wrong: it is too like a plain word.
    #[serde(default)]
    exact: bool,
}

/// The terms this program carries.
const TEMPLATE: &str = include_str!("../../voices/terms.toml");

/// How many heard words one term can be («си ай», «эйч ти эм эль», «пул реквест»).
const WORDS: usize = 4;
/// From how many sounds on a term is known by them, and from how many on one of them may be wrong (shorter, «делай»
/// was `deploy` and «поэтому» Python), in a word heard as one («дай скрипт» is not TypeScript).
const BY_SOUND: usize = 5;
const ONE_WRONG: usize = 7;

/// Little words that stand beside a term and are no part of it: «Ридми и Чейнджлог», «в докер». With one of them at
/// its edge, only what is spelled as a term is one («по этой» sounds much as «пайтон» does).
const BESIDE: [&str; 20] = [
    "и", "в", "на", "с", "по", "для", "к", "у", "о", "из", "от", "до", "а", "не", "за", "со", "во", "но", "или", "без",
];

/// Endings a term is declined with in Russian speech («в Роллбаре», «на Кодексе», «эффортом»).
const ENDINGS: [&str; 17] =
    ["ами", "ям", "ях", "ам", "ах", "ов", "ев", "ом", "ем", "ой", "а", "у", "е", "ы", "и", "я", "ю"];

/// Lowercase with «ё» and «э» as «е»: how words are compared.
pub(super) fn small(text: &str) -> String {
    text.to_lowercase().replace(['ё', 'э'], "е")
}

/// Whether a character is of the Cyrillic block.
pub(super) fn is_cyrillic(c: char) -> bool {
    ('\u{400}'..='\u{4ff}').contains(&c)
}

/// The sounds of Russian letters, those that are heard one for another as one: vowels with no stress, and a voiced
/// consonant at a word's end or before a voiceless one (anywhere else it is told from its pair: «бетон» is no Python).
pub(super) fn sounds(letters: &str) -> Vec<char> {
    let letters: Vec<char> = letters.replace('щ', "сч").chars().filter(|c| !matches!(c, 'ь' | 'ъ')).collect();
    let mut out: Vec<char> = Vec::new();
    for (i, &c) in letters.iter().enumerate() {
        let dulled = letters.get(i + 1).is_none_or(|next| "кпстфхцчш".contains(*next));
        let sound = match c {
            'о' | 'я' => 'а',
            'е' | 'ё' | 'э' | 'ы' | 'й' => 'и',
            'ю' => 'у',
            'б' if dulled => 'п',
            'в' if dulled => 'ф',
            'г' if dulled => 'к',
            'д' if dulled => 'т',
            'ж' if dulled => 'ш',
            'з' if dulled => 'с',
            other => other,
        };
        if out.last() != Some(&sound) {
            out.push(sound);
        }
    }
    out
}

/// How many sounds of `a` are to be changed, added or left out to make `b`.
pub(super) fn apart(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut before = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let change = before + usize::from(x != y);
            before = row[j + 1];
            row[j + 1] = change.min(row[j] + 1).min(before + 1);
        }
    }
    row[b.len()]
}

impl Terms {
    /// The terms of this program, and before them those of `theirs`, the person's own file; what is wrong in it.
    pub fn new(theirs: Option<&str>) -> (Terms, Option<String>) {
        let read = |toml: &str| toml::from_str::<File>(toml).map(|f| f.term).map_err(|e| e.to_string());
        let (mut all, wrong) = match theirs.map(read) {
            Some(Ok(terms)) => (terms, None),
            Some(Err(why)) => (Vec::new(), Some(why)),
            None => (Vec::new(), None),
        };
        all.extend(read(TEMPLATE).unwrap_or_default());
        let terms = all.into_iter().map(|raw| {
            let russian = raw.write.chars().any(is_cyrillic);
            // (Nor is a short one with its ending: «кладу» is not «клоду».)
            let short =
                |said: &str| raw.said.iter().any(|s| s.chars().count() < BY_SOUND && said.starts_with(s.as_str()));
            let said = raw.said.iter().map(|said| {
                let letters: String = small(said).split_whitespace().collect();
                // (Names of letters make any word there is: «си эл ай» is «силой».)
                let spelled_out = said.split_whitespace().all(|word| word.chars().count() <= 3);
                let sounds = Some(sounds(&letters))
                    .filter(|s| s.len() >= BY_SOUND && !spelled_out && !short(said) && !russian && !raw.exact);
                Said { letters, sounds }
            });
            Term { russian, said: said.collect(), write: raw.write }
        });
        (Terms(terms.collect()), wrong)
    }

    /// `heard` with the terms in it written as they are written.
    pub fn put_right(&self, heard: &str) -> String {
        let words = Regex::with_flags(r"[\p{L}\p{N}]+", "u").expect("a regular expression");
        let words: Vec<std::ops::Range<usize>> = words.find_iter(heard).map(|m| m.range()).collect();
        let (mut out, mut at, mut i) = (String::with_capacity(heard.len()), 0, 0);
        while i < words.len() {
            // The words from here on that may be one term: nothing but a space or a hyphen between them.
            let most = (1..WORDS.min(words.len() - i))
                .find(|&n| !matches!(&heard[words[i + n - 1].end..words[i + n].start], " " | "-"))
                .unwrap_or(WORDS.min(words.len() - i));
            let found = (1..=most)
                .rev()
                .filter_map(|n| {
                    let whole: String = words[i..i + n].iter().map(|w| &heard[w.clone()]).collect();
                    let little = |w: &std::ops::Range<usize>| BESIDE.contains(&small(&heard[w.clone()]).as_str());
                    let spelled = n > 1 && (little(&words[i]) || little(&words[i + n - 1]));
                    self.term(&whole, n == 1, spelled).map(|(off, text)| (off, n, text))
                })
                .min_by_key(|(off, n, _)| (*off, WORDS - n));
            // (Inside a file's name or an address it is written as it should be: `index.html`.)
            // (A hyphen joins a name in Latin letters, `my-main`; «докер-контейнер» is docker all the same.)
            let inside = |n: usize| {
                let latin = !heard[words[i].start..words[i + n - 1].end].chars().any(is_cyrillic);
                let joined = |c: Option<char>| c.is_some_and(|c| "/_.@".contains(c) || (latin && c == '-'));
                let mut after = heard[words[i + n - 1].end..].chars();
                joined(heard[..words[i].start].chars().next_back())
                    || (joined(after.next()) && after.next().is_some_and(char::is_alphanumeric))
            };
            let Some((_, n, text)) = found.filter(|(_, n, _)| !inside(*n)) else {
                i += 1;
                continue;
            };
            out.push_str(&heard[at..words[i].start]);
            out.push_str(&text);
            at = words[i + n - 1].end;
            i += n;
        }
        out.push_str(&heard[at..]);
        out
    }

    /// The term that `heard` (its words with no spaces) is, and how many sounds of it were wrong; only by its
    /// letters, with no ending, where it is to be `spelled`; `one`: it was heard as one word.
    fn term(&self, heard: &str, one: bool, spelled: bool) -> Option<(usize, String)> {
        if !heard.chars().any(is_cyrillic) {
            // (Heard in its own letters: README for "readme", NPM for "Npm"; a word that is an English one too,
            // `main` or React, is left as it was heard. One word only: "read me the error" is no README.)
            let term = self.0.iter().find(|t| one && t.write.eq_ignore_ascii_case(heard))?;
            let own_case = term.write.chars().skip(1).any(char::is_uppercase);
            return own_case.then(|| (0, term.write.clone()));
        }
        let heard = small(heard);
        // As it was heard, then without each ending it may have been declined with.
        let forms = std::iter::once((heard.as_str(), ""))
            .chain(ENDINGS.iter().filter(|_| !spelled).filter_map(|end| Some((heard.strip_suffix(end)?, *end))));
        let mut best: Option<(usize, String)> = None;
        for (form, ending) in forms {
            let sounded = sounds(form);
            for term in &self.0 {
                for said in &term.said {
                    // (A short one takes an ending only where `said` has it: «расти» is not Rust.)
                    let declined = !ending.is_empty() && said.letters.chars().count() < BY_SOUND;
                    let (off, long) = match &said.sounds {
                        _ if said.letters == form && !declined => (0, false),
                        // (The first sound is heard right: «перепеки» is no cherry-pick.)
                        Some(its) if !spelled && sounded.first() == its.first() => {
                            (apart(&sounded, its), its.len().min(sounded.len()) >= ONE_WRONG)
                        }
                        _ => continue,
                    };
                    let forgiven = usize::from(one && long);
                    if off <= forgiven && best.as_ref().is_none_or(|(b, _)| off < *b) {
                        let ending = if term.russian { ending } else { "" };
                        best = Some((off, format!("{}{ending}", term.write)));
                    }
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::Terms;

    #[test]
    fn the_terms_this_program_carries_are_read() {
        let (terms, wrong) = Terms::new(None);
        assert!(wrong.is_none() && terms.0.len() > 50, "{wrong:?}");
    }

    #[test]
    fn english_terms_said_in_russian_are_written_as_the_project_has_them() {
        let (terms, _) = Terms::new(None);
        for (heard, right) in [
            ("Обнови Ридми Чейнджлок.", "Обнови README changelog."),
            ("запуш в Мэйн", "запушь в main"),
            ("Посмотри логи в докер компауз.", "Посмотри логи в docker compose."),
            ("Почему упал Сиай на этой ветке?", "Почему упал CI на этой ветке?"),
            ("Сделай ревью последнего камита.", "Сделай ревью последнего коммита."),
            ("Поправь все в этом пиаре.", "Поправь все в этом PR."),
            ("Поставь пакет через Npm инсталл.", "Поставь пакет через npm install."),
            ("update the readme", "update the README"),
        ] {
            assert_eq!(terms.put_right(heard), right);
        }
    }

    #[test]
    fn plain_words_are_left_alone() {
        let (terms, _) = Terms::new(None);
        for plain in [
            "подожди пять мин, я смотрю",
            "перепиши этот компонент и добавь кнопку",
            "возьми пример из комментария",
            "react to this and go to the main page",
            "read me the error message and check out the rest",
            "открой index.html и делай дальше, поэтому при ошибке дай скрипт",
            "что осталось по этой задаче",
            "я поправила развёртку, перепеки, и в квесте три двери, а драконы грызли брокколи",
            "число ошибок не должно расти, бетон и принтер не трогай силой",
            "да, всегда",
        ] {
            assert_eq!(terms.put_right(plain), plain);
        }
    }

    #[test]
    fn a_person_s_own_terms_come_first_and_a_file_that_is_wrong_is_said() {
        let (terms, wrong) = Terms::new(Some("[[term]]\nwrite = \"Kubrick\"\nsaid = [\"кубрик\"]\n"));
        assert!(wrong.is_none());
        assert_eq!(terms.put_right("открой Кубрик и ридми"), "открой Kubrick и README");
        let (terms, wrong) = Terms::new(Some("term = 3"));
        assert!(wrong.is_some());
        assert_eq!(terms.put_right("ридми"), "README", "this program's are still known");
    }

    #[test]
    fn a_3d_artist_s_terms_are_put_right() {
        let (terms, _) = Terms::new(None);
        for (heard, meant) in [
            ("запеки эй о в два ка", "запеки AO в 2K"),
            ("экспортируй в эф би икс для анрила", "экспортируй в FBX для Unreal"),
            ("поправь ю ви-развёртку и лод-группу", "поправь UV-развёртку и LOD-группу"),
            ("собери билд под квест 3", "собери билд под Quest 3"),
        ] {
            assert_eq!(terms.put_right(heard), meant);
        }
    }
}
