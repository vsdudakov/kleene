//! Where a task is likely to be done, when nothing names the place: the
//! project's source files ranked by BM25 over their identifiers (split at
//! case changes and underscores) against the task's words.

use std::collections::HashMap;
use std::path::Path;

const MOST_FILES: usize = 2_000;
const MOST_BYTES: u64 = 200_000;
const STOP: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "into", "when", "what", "make", "fix", "add", "use", "not",
    "are", "its", "it's", "should", "must", "does", "find", "cause", "instead", "show", "shows", "file", "files",
    "code", "test", "tests", "function", "change", "write", "new", "old", "all", "one", "two", "has", "have",
    "returns", "return", "let", "const", "def", "self", "pub", "import", "export", "src",
];
const K1: f64 = 1.2;
const B: f64 = 0.75;

/// Lowercased words of a text: identifiers split at underscores and case
/// changes, three letters or more, common words left out.
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| !c.is_alphanumeric()) {
        let mut part = String::new();
        let mut last_lower = false;
        for c in raw.chars() {
            if c.is_uppercase() && last_lower {
                push_word(&mut out, &part);
                part.clear();
            }
            last_lower = c.is_lowercase() || c.is_ascii_digit();
            part.extend(c.to_lowercase());
        }
        push_word(&mut out, &part);
    }
    out
}

fn push_word(out: &mut Vec<String>, word: &str) {
    if word.chars().count() >= 3 && !word.chars().all(|c| c.is_ascii_digit()) && !STOP.contains(&word) {
        // Plurals meet their singulars: `invoices` finds `invoice`.
        let stem = match word.strip_suffix('s') {
            Some(w) if w.len() >= 4 && !w.ends_with('s') => w,
            _ => word,
        };
        out.push(stem.to_string());
    }
}

/// The source files of `files` (paths under `root`) best matching `task`,
/// most likely first, at most `most`; tests last, since a task's code is
/// rarely in them.
pub fn locate(root: &Path, files: &[String], task: &str, most: usize) -> Vec<String> {
    locate_with(&crate::languages::Registry::default(), root, files, task, most)
}

pub fn locate_with(
    languages: &crate::languages::Registry,
    root: &Path,
    files: &[String],
    task: &str,
    most: usize,
) -> Vec<String> {
    let query: Vec<String> = {
        let mut q = words(task);
        q.sort();
        q.dedup();
        q
    };
    if query.is_empty() {
        return Vec::new();
    }
    let mut docs: Vec<(String, HashMap<String, usize>, usize)> = Vec::new();
    for path in files.iter().filter(|p| languages.for_path(p).is_some()).take(MOST_FILES) {
        let full = root.join(path);
        if std::fs::metadata(&full).map_or(true, |m| m.len() > MOST_BYTES) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&full) else { continue };
        let mut counts: HashMap<String, usize> = HashMap::new();
        let all = words(&format!("{path} {text}"));
        for w in &all {
            *counts.entry(w.clone()).or_default() += 1;
        }
        docs.push((path.clone(), counts, all.len()));
    }
    if docs.is_empty() {
        return Vec::new();
    }
    let n = docs.len() as f64;
    let average = docs.iter().map(|d| d.2 as f64).sum::<f64>() / n;
    let mut scored: Vec<(f64, &String)> = docs
        .iter()
        .map(|(path, counts, length)| {
            let score: f64 = query
                .iter()
                .map(|q| {
                    let f = *counts.get(q).unwrap_or(&0) as f64;
                    if f == 0.0 {
                        return 0.0;
                    }
                    let having = docs.iter().filter(|d| d.1.contains_key(q)).count() as f64;
                    let idf = ((n - having + 0.5) / (having + 0.5) + 1.0).ln();
                    idf * f * (K1 + 1.0) / (f + K1 * (1.0 - B + B * *length as f64 / average))
                })
                .sum();
            let is_test = path.contains("test") || path.contains("spec");
            (if is_test { score * 0.5 } else { score }, path)
        })
        .filter(|(s, _)| *s > 0.0)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    scored.into_iter().take(most).map(|(_, p)| p.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn identifiers_split_into_words() {
        assert_eq!(words("formatMoney total_cents HTTPServer x1"), ["format", "money", "total", "cent", "httpserver"]);
        assert_eq!(words("Invoices show `$12.5` class"), ["invoice", "class"]);
    }

    #[test]
    fn the_file_whose_words_the_task_uses_comes_first() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("src")).unwrap();
        fs::write(tmp.path().join("src/money.py"), "def format_money(cents):\n    return f'${cents / 100}'\n").unwrap();
        fs::write(tmp.path().join("src/stock.py"), "def reorder(level, minimum):\n    return level <= minimum\n")
            .unwrap();
        fs::write(
            tmp.path().join("src/invoice.py"),
            "from money import format_money\ndef invoice_line(item):\n    return format_money(item.cents)\n",
        )
        .unwrap();
        fs::write(tmp.path().join("notes.txt"), "money money money").unwrap();
        let files: Vec<String> =
            ["src/money.py", "src/stock.py", "src/invoice.py", "notes.txt"].iter().map(|s| (*s).to_string()).collect();
        let found = locate(tmp.path(), &files, "Invoices show the money with one decimal; format it right.", 2);
        assert_eq!(found.len(), 2);
        assert!(found.contains(&"src/money.py".to_string()) && found.contains(&"src/invoice.py".to_string()));
        assert!(locate(tmp.path(), &files, "the and for", 2).is_empty());
    }
}
