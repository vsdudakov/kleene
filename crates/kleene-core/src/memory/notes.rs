//! The project's notes: one fact a file, `<the project's memory folder>/notes/<title>.md`, its title on the first line.
//! A conversation's prompt has their titles alone; a note is read when it is needed, found by its words
//! ([`Notes::find`]). Plain files: the person reads, changes and deletes them as any other.

use super::MemoryError;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

const TITLE_MOST: usize = 100;
const TEXT_MOST: usize = 2000;
/// Of the titles in the prompt, in characters: the notes changed last come first.
const INDEX_MOST: usize = 4000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub title: String,
    pub text: String,
    path: PathBuf,
    changed: SystemTime,
}

#[derive(Clone, Debug)]
pub struct Notes {
    pub dir: PathBuf,
}

impl Notes {
    /// The notes as they are on disk now, the one changed last first.
    pub fn all(&self) -> Vec<Note> {
        let files = fs::read_dir(&self.dir).into_iter().flatten().flatten().map(|f| f.path());
        let mut notes: Vec<Note> = files
            .filter(|path| path.extension().is_some_and(|e| e == "md"))
            .filter_map(|path| {
                let whole = fs::read_to_string(&path).ok()?;
                let (first, rest) = whole.trim_start().split_once('\n').unwrap_or((whole.trim(), ""));
                let changed = fs::metadata(&path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
                let title = first.trim_start_matches('#').trim().to_string();
                (!title.is_empty()).then(|| Note { title, text: rest.trim().to_string(), path, changed })
            })
            .collect();
        notes.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| a.title.cmp(&b.title)));
        notes
    }

    /// Keeps a note; one of the same title is replaced.
    pub fn keep(&self, title: &str, text: &str) -> Result<(), MemoryError> {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = file_name(&title);
        if name.is_empty() {
            return Err(MemoryError::NoTitle);
        }
        for (block, size, limit) in
            [("title", title.chars().count(), TITLE_MOST), ("text", text.chars().count(), TEXT_MOST)]
        {
            if size > limit {
                return Err(MemoryError::OverBudget { block: block.into(), size, limit });
            }
        }
        let wrong = |e: std::io::Error| MemoryError::Write(e.to_string());
        fs::create_dir_all(&self.dir).map_err(wrong)?;
        // (One writer at a time, of this kleene's agents and of any other kleene's: let go when it is closed.)
        let writing = fs::File::create(self.dir.join(".lock")).map_err(wrong)?;
        writing.lock().map_err(wrong)?;
        // (The note's own file, whatever it is called; else a free name: "C++ build" and "C# build" are two notes.)
        let same = self.all().into_iter().find(|n| n.title.to_lowercase() == title.to_lowercase()).map(|n| n.path);
        let path = same.unwrap_or_else(|| {
            let (mut path, mut i) = (self.dir.join(format!("{name}.md")), 1);
            while path.exists() {
                i += 1;
                path = self.dir.join(format!("{name}-{i}.md"));
            }
            path
        });
        super::write(&path, &format!("# {title}\n\n{}\n", text.trim())).map_err(wrong)
    }

    /// The titles, for the prompt; nothing when there are no notes.
    pub fn index(&self) -> String {
        let (notes, mut out) = (self.all(), String::new());
        for (i, note) in notes.iter().enumerate() {
            if out.chars().count() + note.title.chars().count() > INDEX_MOST {
                out.push_str(&format!("(and {} older: `recall` finds them too)\n", notes.len() - i));
                break;
            }
            out.push_str(&format!("- {}\n", note.title));
        }
        out
    }

    /// The notes `query` is about, the nearest first: those that have its words, in any of their forms. A word few
    /// notes have says more than one that many have, and a word of the title more than one of the text.
    pub fn find(&self, query: &str, most: usize) -> Vec<Note> {
        let notes: Vec<(Note, HashSet<String>, HashSet<String>)> =
            self.all().into_iter().map(|n| (n.clone(), words(&n.title), words(&n.text))).collect();
        let mut scores = vec![0.0f64; notes.len()];
        for word in words(query) {
            let has = |all: &HashSet<String>| all.iter().any(|w| same_word(w, &word));
            let found: Vec<(bool, bool)> = notes.iter().map(|(_, title, text)| (has(title), has(text))).collect();
            let with = found.iter().filter(|(title, text)| *title || *text).count();
            #[allow(clippy::cast_precision_loss)]
            let rare = (1.0 + notes.len() as f64 / with.max(1) as f64).ln();
            for (score, (title, text)) in scores.iter_mut().zip(found) {
                *score += rare * (if title { 3.0 } else { 0.0 } + if text { 1.0 } else { 0.0 });
            }
        }
        // (Asked for by its title, however short: "CI", "C".)
        for (score, (note, ..)) in scores.iter_mut().zip(&notes) {
            if note.title.to_lowercase() == query.trim().to_lowercase() {
                *score += 1000.0;
            }
        }
        let mut ranked: Vec<(f64, Note)> =
            scores.into_iter().zip(notes).filter(|(score, _)| *score > 0.0).map(|(s, (note, ..))| (s, note)).collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        ranked.into_iter().take(most).map(|(_, note)| note).collect()
    }
}

/// A title as a file's name: its letters and digits, the rest dashes, no longer than any disk takes (255 bytes).
fn file_name(title: &str) -> String {
    let dashed: String = title.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    let name = dashed.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
    name.chars().take(50).collect()
}

/// The words of a text, small; a letter alone says nothing of what it is about.
fn words(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .replace('ё', "е")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 1)
        .map(str::to_string)
        .collect()
}

/// Whether two words are one in different forms («миграция», «миграции»; "deploy", "deploys"): they begin alike,
/// for four letters at least, and only a short ending differs.
fn same_word(a: &str, b: &str) -> bool {
    let alike = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    a == b || (alike >= 4 && a.chars().count() - alike <= 3 && b.chars().count() - alike <= 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(dir: &std::path::Path) -> Notes {
        let notes = Notes { dir: dir.join("notes") };
        notes.keep("Выкладка сайта", "Команда `make ship`; миграции базы идут до неё.").unwrap();
        notes.keep("Tests need the emulator", "Start `make emulator` first, or they hang for a minute.").unwrap();
        notes.keep("Prices are in cents", "Never a float: see the decision of March.").unwrap();
        notes
    }

    #[test]
    fn a_note_is_found_by_its_words_in_any_form() {
        let tmp = tempfile::tempdir().unwrap();
        let notes = notes(tmp.path());
        let first = |query: &str| notes.find(query, 3).first().map(|n| n.title.clone()).unwrap_or_default();
        assert_eq!(first("как выложить миграцию"), "Выкладка сайта");
        assert_eq!(first("why does the test hang"), "Tests need the emulator");
        assert_eq!(first("price"), "Prices are in cents");
        assert_eq!(first("kubernetes"), "");
        assert_eq!(notes.find("the tests, the prices and make", 1).len(), 1);
    }

    #[test]
    fn a_note_of_the_same_title_is_replaced_and_the_prompt_has_the_titles_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let notes = notes(tmp.path());
        notes.keep("prices are  in cents", "And in euros.").unwrap();
        assert_eq!(notes.all().len(), 3);
        assert_eq!(notes.find("euros", 3)[0].text, "And in euros.");
        assert!(notes.index().contains("- Выкладка сайта\n") && !notes.index().contains("make ship"));
        assert_eq!(notes.keep(" ?! ", "x"), Err(MemoryError::NoTitle));
        assert!(matches!(notes.keep("Long", &"x".repeat(2001)), Err(MemoryError::OverBudget { .. })));
    }

    #[test]
    fn notes_of_like_titles_are_two_and_a_short_title_is_found() {
        let tmp = tempfile::tempdir().unwrap();
        let notes = Notes { dir: tmp.path().into() };
        for (title, text) in [("C++ build", "cmake"), ("C# build", "dotnet"), ("CI", "slow"), ("C", "old")] {
            notes.keep(title, text).unwrap();
        }
        notes.keep("c# build", "msbuild").unwrap();
        assert_eq!(notes.all().len(), 4);
        for (title, text) in [("C++ build", "cmake"), ("C# build", "msbuild"), ("ci", "slow"), ("C", "old")] {
            assert_eq!(notes.find(title, 5)[0].text, text, "{title}");
        }
        assert_eq!(notes.find("why is CI red", 5)[0].title, "CI");
    }

    #[test]
    fn agents_that_keep_notes_at_once_lose_none() {
        let tmp = tempfile::tempdir().unwrap();
        let notes = Notes { dir: tmp.path().join("notes") };
        std::thread::scope(|all| {
            for mark in ["+", "#", "-", "*", "!", "?", "%", "="] {
                let notes = &notes;
                all.spawn(move || notes.keep(&format!("C{mark} build"), mark).unwrap());
            }
        });
        assert_eq!(notes.all().len(), 8);
        std::thread::scope(|all| {
            for i in 0..8 {
                let notes = &notes;
                all.spawn(move || notes.keep("One fact", &i.to_string()).unwrap());
            }
        });
        assert_eq!(notes.all().len(), 9, "and the same title is one note");
        notes.keep(&"表".repeat(100), "a long title").unwrap();
    }

    #[test]
    fn many_notes_do_not_fill_the_prompt() {
        let tmp = tempfile::tempdir().unwrap();
        let notes = Notes { dir: tmp.path().into() };
        for i in 0..100 {
            notes.keep(&format!("{i} {}", "word ".repeat(15)), "x").unwrap();
        }
        assert!(notes.index().chars().count() < INDEX_MOST + 200 && notes.index().contains("older: `recall`"));
    }
}
