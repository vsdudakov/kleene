//! Candidates an audit judges, found by the harness rather than by regexes
//! a model writes: string literals with where they are (skipping those
//! inside the calls named, such as `t(…)` or `tr!(…)`), and the lines that
//! match a pattern. Results come in pages.

use regex::Regex;
use std::path::Path;

/// A place a search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub path: String,
    pub line: usize,
    /// The literal's text, or the matching line.
    pub text: String,
}

/// Files of `files` whose path matches one of `globs` (all when empty).
pub fn select<'a>(files: &'a [String], globs: &[String]) -> Vec<&'a String> {
    files.iter().filter(|f| globs.is_empty() || globs.iter().any(|g| search_glob(g, f))).collect()
}

/// Search masks support **/ matching zero directories as well as nested ones.
/// Permission globs retain their existing semantics.
fn search_glob(pattern: &str, path: &str) -> bool {
    if crate::workspace::paths::glob_match(pattern, path) {
        return true;
    }
    if let Some(at) = pattern.find("**/") {
        let without = format!("{}{}", &pattern[..at], &pattern[at + 3..]);
        return search_glob(&without, path);
    }
    false
}

pub use crate::languages::literals::literals_in;

/// Literals of the files `globs` select, outside `exclude_calls`, with at
/// least `min_letters` letters (so `"a"`, `"/"`, `"%d"` are left out).
pub fn literals(
    root: &Path,
    files: &[String],
    globs: &[String],
    exclude_calls: &[String],
    min_letters: usize,
) -> Vec<Candidate> {
    literals_with(&crate::languages::Registry::default(), root, files, globs, exclude_calls, min_letters)
}

pub fn literals_with(
    languages: &crate::languages::Registry,
    root: &Path,
    files: &[String],
    globs: &[String],
    exclude_calls: &[String],
    min_letters: usize,
) -> Vec<Candidate> {
    let mut out = Vec::new();
    for path in select(files, globs) {
        let Ok(text) = std::fs::read_to_string(root.join(path)) else { continue };
        let found = languages.for_path(path).map_or_else(
            || literals_in(&text, exclude_calls, false),
            |language| language.literals(&text, exclude_calls),
        );
        for (line, value) in found {
            if value.chars().filter(|c| c.is_alphabetic()).count() >= min_letters {
                out.push(Candidate { path: path.clone(), line, text: value });
            }
        }
    }
    out
}

/// Lines of the files `globs` select that match `pattern` (a regex, or
/// the exact text when `literal`).
pub fn matches(
    root: &Path,
    files: &[String],
    globs: &[String],
    pattern: &str,
    literal: bool,
) -> Result<Vec<Candidate>, String> {
    let re =
        Regex::new(&if literal { regex::escape(pattern) } else { pattern.to_string() }).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for path in select(files, globs) {
        let Ok(text) = std::fs::read_to_string(root.join(path)) else { continue };
        for (i, l) in text.lines().enumerate().filter(|(_, l)| re.is_match(l)) {
            out.push(Candidate { path: path.clone(), line: i + 1, text: l.trim().to_string() });
        }
    }
    Ok(out)
}

/// One page of candidates as text: `path:line: text`, and how to get more.
pub fn page(found: &[Candidate], offset: usize, limit: usize) -> String {
    let shown: Vec<String> =
        found.iter().skip(offset).take(limit).map(|c| format!("{}:{}: {}", c.path, c.line, c.text)).collect();
    let mut text = format!("{} found", found.len());
    if found.is_empty() {
        return text;
    }
    text.push_str(&format!(", {}–{}:\n{}", offset + 1, offset + shown.len(), shown.join("\n")));
    if offset + shown.len() < found.len() {
        text.push_str(&format!("\n(more: offset {})", offset + shown.len()));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_outside_the_named_calls_are_found_with_their_lines() {
        let rust = "// a \"comment\" string\nfn view() {\n    label(t!(\"menu.save\"));\n    label(\"Save changes\");\n    let x: &'static str = tr(\"ok\");\n    #[derive(Debug)]\n    log(format!(\"id {}\", 3));\n}\n";
        let found = literals_in(rust, &["t!".into(), "tr".into()], true);
        assert_eq!(found, [(4, "Save changes".to_string()), (7, "id {}".to_string())], "{found:?}");
        let python =
            "# Save\nprint(_(\"Translated\"))\nprint('Plain text')  # a 'comment'\nx = \"\"\"multi\nline\"\"\"\n";
        let found = literals_in(python, &["_".into()], false);
        assert_eq!(found, [(3, "Plain text".to_string()), (4, "multi\nline".to_string())], "{found:?}");
        let tsx = "<button onClick={() => go()}>{t(\"go\")}</button>;\nconst title = `Welcome back`;\n";
        assert_eq!(literals_in(tsx, &["t".into()], false), [(2, "Welcome back".to_string())]);
    }

    #[test]
    fn searches_select_files_and_come_in_pages() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::write(tmp.path().join("src/a.rs"), "f(\"Hello there\");\nf(t(\"x\"));\nf(\"/\");\n").unwrap();
        std::fs::write(tmp.path().join("README.md"), "\"Not code\"\n").unwrap();
        let files: Vec<String> = vec!["src/a.rs".into(), "README.md".into()];
        let found = literals(tmp.path(), &files, &["*.rs".into()], &["t".into()], 2);
        assert_eq!(found, [Candidate { path: "src/a.rs".into(), line: 1, text: "Hello there".into() }]);
        let m = matches(tmp.path(), &files, &[], "f(t(", true).unwrap();
        assert_eq!(m.len(), 1);
        assert!(matches(tmp.path(), &files, &[], "(", false).is_err(), "a bad regex is said, not run");
        let many: Vec<Candidate> = (1..=5).map(|i| Candidate { path: "a".into(), line: i, text: "x".into() }).collect();
        let p = page(&many, 0, 2);
        assert!(p.starts_with("5 found, 1–2:") && p.ends_with("(more: offset 2)"), "{p}");
        assert_eq!(page(&[], 0, 2), "0 found");
    }
}

#[cfg(test)]
mod recursive_glob_tests {
    #[test]
    fn recursive_search_includes_zero_directories() {
        assert!(super::search_glob("src/**/*.py", "src/a.py"));
        assert!(super::search_glob("src/**/*.py", "src/deep/a.py"));
        assert!(!super::search_glob("src/**/*.py", "other/a.py"));
    }
}
