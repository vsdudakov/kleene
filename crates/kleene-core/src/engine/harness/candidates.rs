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
    files
        .iter()
        .filter(|f| globs.is_empty() || globs.iter().any(|g| crate::tools::builtin::files::glob_match(g, f)))
        .collect()
}

/// The string literals of one file's text, outside comments, with their
/// lines, leaving out those whose nearest enclosing call is one of
/// `exclude_calls` (`t`, `tr!`, `i18n.t`: the last name before the `(`).
/// `rust`: a `'` starts a char or a lifetime, not a string.
pub fn literals_in(text: &str, exclude_calls: &[String], rust: bool) -> Vec<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line) = (0usize, 1usize);
    // Open parentheses and the call each belongs to.
    let mut calls: Vec<String> = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\n' => line += 1,
            '/' if next == Some('/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '#' if is_hash_comment(&chars, i) => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '/' if next == Some('*') => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i += 2;
                continue;
            }
            '(' => calls.push(name_before(&chars, i)),
            ')' => {
                calls.pop();
            }
            '"' | '\'' | '`' => {
                // A Rust lifetime or char ('a, 'x') is no string.
                if c == '\'' && rust && is_char_or_lifetime(&chars, i) {
                    i += 1;
                    continue;
                }
                // Python's triple quotes run to the next three.
                let triple = c != '`' && chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c);
                let start_line = line;
                let mut j = if triple { i + 3 } else { i + 1 };
                let mut value = String::new();
                let ends = |j: usize| {
                    if triple {
                        chars.get(j) == Some(&c) && chars.get(j + 1) == Some(&c) && chars.get(j + 2) == Some(&c)
                    } else {
                        chars[j] == c
                    }
                };
                while j < chars.len() && !ends(j) {
                    if chars[j] == '\\' && j + 1 < chars.len() {
                        value.push(chars[j]);
                        j += 1;
                    }
                    if chars[j] == '\n' {
                        line += 1;
                    }
                    value.push(chars[j]);
                    j += 1;
                }
                let inside =
                    calls.last().is_some_and(|name| exclude_calls.iter().any(|e| e.trim_end_matches('!') == name));
                if !inside {
                    out.push((start_line, value));
                }
                i = if triple { j + 3 } else { j + 1 };
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// `#` starts a comment in Python and shell, not in Rust attributes or JS
/// private names: only at a line's start (after spaces) or after a space.
fn is_hash_comment(chars: &[char], i: usize) -> bool {
    let next = chars.get(i + 1).copied();
    if matches!(next, Some('[' | '!' | '{')) {
        return false;
    }
    i == 0 || chars[i - 1].is_whitespace()
}

fn is_char_or_lifetime(chars: &[char], i: usize) -> bool {
    // 'x' and '\n' are chars; 'a without a closing quote nearby is a lifetime.
    match (chars.get(i + 1), chars.get(i + 2), chars.get(i + 3)) {
        (Some(_), Some('\''), _) | (Some('\\'), _, Some('\'')) => false,
        (Some(c), Some(d), _) => {
            c.is_alphanumeric() && (d.is_alphanumeric() || *d == '_' || d.is_whitespace() || *d == ',' || *d == '>')
        }
        _ => false,
    }
}

/// The name a `(` at `i` calls: the identifier right before it (`t`, `tr!`
/// as `tr`, `i18n.t` as `t`); empty when none.
fn name_before(chars: &[char], i: usize) -> String {
    let mut j = i;
    if j > 0 && chars[j - 1] == '!' {
        j -= 1;
    }
    let end = j;
    while j > 0 && (chars[j - 1].is_alphanumeric() || chars[j - 1] == '_') {
        j -= 1;
    }
    chars[j..end].iter().collect()
}

/// Literals of the files `globs` select, outside `exclude_calls`, with at
/// least `min_letters` letters (so `"a"`, `"/"`, `"%d"` are left out).
pub fn literals(
    root: &Path,
    files: &[String],
    globs: &[String],
    exclude_calls: &[String],
    min_letters: usize,
) -> Vec<Candidate> {
    let mut out = Vec::new();
    for path in select(files, globs) {
        let Ok(text) = std::fs::read_to_string(root.join(path)) else { continue };
        for (line, value) in
            literals_in(&text, exclude_calls, Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("rs")))
        {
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
