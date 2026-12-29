//! Project instructions: `CLAUDE.md`, `AGENTS.md` and the files other agents read for the same
//! purpose ([`NAMES`]), put into the system prompt within a budget; those that lie beside the files
//! of a review, or in the repository of a pull request reviewed by its link, go before the review. A file that does not fit is condensed to
//! its headings and the start of each section, with a note to read the rest.

use std::fs;
use std::path::{Path, PathBuf};

/// The files that hold a project's instructions for an agent, by the names agents read them under.
pub const NAMES: &[&str] =
    &["CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", "GEMINI.md", ".cursorrules", ".github/copilot-instructions.md"];
/// The least of a section's text kept when condensing.
const SECTION_FLOOR: usize = 80;
/// How deep `@path` imports are followed: an imported file's own imports count one more.
pub const IMPORT_DEPTH: usize = 5;

/// The text of the instruction file `file` with the files it imports (`@path`, as Claude Code reads
/// them: relative to the file, absolute, or from `~/`), each once, under its name, after the file's
/// own text. An `@` in code or inside a word (an e-mail) is no import, nor is a name that is no file.
pub fn with_imports(file: &Path, text: &str) -> String {
    let mut seen: std::collections::BTreeSet<PathBuf> = file.canonicalize().into_iter().collect();
    let mut out = text.trim_end().to_string();
    follow(file, text, 1, &mut seen, &mut out);
    out
}

/// Appends the files `text` imports with `@`, and theirs, each once, to `IMPORT_DEPTH` deep.
fn follow(file: &Path, text: &str, depth: usize, seen: &mut std::collections::BTreeSet<PathBuf>, out: &mut String) {
    if depth > IMPORT_DEPTH {
        return;
    }
    let dir = file.parent().unwrap_or_else(|| Path::new("."));
    for named in imports(text) {
        let path = match named.strip_prefix("~/") {
            Some(rest) => match crate::home() {
                Some(home) => PathBuf::from(home).join(rest),
                None => continue,
            },
            None => dir.join(&named),
        };
        let Ok(real) = path.canonicalize() else { continue };
        if !real.is_file() || !seen.insert(real.clone()) {
            continue;
        }
        let Ok(imported) = fs::read_to_string(&real) else { continue };
        out.push_str(&format!("\n\n### Imported from @{named}\n{}", imported.trim()));
        follow(&real, &imported, depth + 1, seen, out);
    }
}

/// The `@path` names in `text`, outside code blocks and code spans, in order.
pub fn imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        // (Code spans are left out: every other piece between backticks is one.)
        for piece in line.split('`').step_by(2) {
            let mut before = ' ';
            for (at, c) in piece.char_indices() {
                if c == '@' && (before.is_whitespace() || "([".contains(before)) {
                    let name: String = piece[at + 1..]
                        .chars()
                        .take_while(|c| !c.is_whitespace() && !"()[]<>\"',;`".contains(*c))
                        .collect();
                    let name = name.trim_end_matches(['.', ':', '!', '?']);
                    if !name.is_empty() && !out.iter().any(|n| n == name) {
                        out.push(name.to_string());
                    }
                }
                before = c;
            }
        }
    }
    out
}

/// Where instructions may be: the user's file, then the repository root, then
/// each directory from the root down to `cwd`. Only files that exist.
pub fn candidates(root: &Path, cwd: &Path, user_file: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![root.to_path_buf()];
    if let Ok(below) = cwd.strip_prefix(root) {
        let mut dir = root.to_path_buf();
        for part in below.components() {
            dir.push(part);
            dirs.push(dir.clone());
        }
    }
    let mut out: Vec<PathBuf> = user_file.filter(|f| f.is_file()).map(Path::to_path_buf).into_iter().collect();
    for dir in dirs {
        for name in NAMES {
            let path = dir.join(name);
            if path.is_file() && !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

/// The instructions section of the system prompt, at most `budget` characters.
pub fn section(files: &[PathBuf], root: &Path, budget: usize) -> String {
    let texts: Vec<(String, String)> = files
        .iter()
        .filter_map(|f| {
            let shown = f.strip_prefix(root).map_or_else(|_| f.display().to_string(), |p| p.display().to_string());
            fs::read_to_string(f).ok().map(|t| (shown, with_imports(f, &t)))
        })
        .filter(|(_, t)| !t.trim().is_empty())
        .collect();
    let parts = parts(&texts, budget);
    if parts.is_empty() {
        return String::new();
    }
    format!("# Project instructions\n\n{parts}")
}

/// `(name, text)` instruction files as one text of at most `budget` characters, each under its name;
/// one that does not fit its share is condensed.
pub fn parts(texts: &[(String, String)], budget: usize) -> String {
    let texts: Vec<&(String, String)> = texts.iter().filter(|(_, t)| !t.trim().is_empty()).collect();
    if texts.is_empty() || budget == 0 {
        return String::new();
    }
    let share = budget / texts.len();
    texts.iter().map(|(name, text)| file_part(name, text, share)).collect::<Vec<_>>().join("\n\n")
}

/// The directory an instruction file at the repository path `path` speaks for (`""` is the root), or
/// `None` when `path` is no instruction file.
pub fn governs(path: &str) -> Option<&str> {
    NAMES.iter().find_map(|name| {
        let dir = path.strip_suffix(name)?;
        (dir.is_empty() || dir.ends_with('/')).then_some(dir)
    })
}

/// Whether the instruction file at `path` speaks for `file`: it lies in the file's directory or one above it.
pub fn applies(path: &str, file: &str) -> bool {
    governs(path).is_some_and(|dir| file.starts_with(dir))
}

/// The instruction files in the checkout at `root` that lie beside `changed` files or above them,
/// the outermost first: `(path from the root, text)`. Those in `known` (already in the system
/// prompt) are left out.
pub fn beside(root: &Path, changed: &[String], known: &[PathBuf]) -> Vec<(String, String)> {
    let mut dirs = std::collections::BTreeSet::from([String::new()]);
    for file in changed {
        let mut dir = String::new();
        let mut parts: Vec<&str> = file.split('/').collect();
        parts.pop();
        for part in parts {
            dir.push_str(part);
            dir.push('/');
            dirs.insert(dir.clone());
        }
    }
    let mut out = Vec::new();
    for dir in dirs {
        for name in NAMES {
            let shown = format!("{dir}{name}");
            let full = root.join(&shown);
            if known.contains(&full) {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&full)
                && !text.trim().is_empty()
            {
                out.push((shown, with_imports(&full, &text)));
            }
        }
    }
    out
}

/// One instruction file's part of the prompt, condensed to headings and section starts when over `room`.
fn file_part(name: &str, text: &str, room: usize) -> String {
    let head = format!("## From {name}\n");
    if head.len() + text.len() <= room {
        return format!("{head}{}", text.trim());
    }
    let note = format!("\n(Condensed: headings and the start of each section. Read {name} for the rest.)");
    format!("{head}{}{note}", condense(text, room.saturating_sub(head.len() + note.len())))
}

/// Headings and the start of each section, within `room` characters.
pub fn condense(text: &str, room: usize) -> String {
    let sections = sections(text);
    let headings: usize = sections.iter().map(|(h, _)| h.chars().count() + 1).sum();
    let per = room.saturating_sub(headings) / sections.len().max(1);
    let mut out = String::new();
    for (heading, body) in &sections {
        let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
        let keep = per.max(SECTION_FLOOR.min(per.max(1)));
        let start = cut(&body, keep);
        let piece = if heading.is_empty() { start.clone() } else { format!("{heading}\n{start}") };
        if out.chars().count() + piece.chars().count() + 1 > room {
            break;
        }
        out.push_str(&piece);
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// A markdown text as (heading line, body) pairs; text before the first heading has an empty heading.
fn sections(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![(String::new(), String::new())];
    for line in text.lines() {
        if line.starts_with('#') {
            out.push((line.trim().to_string(), String::new()));
        } else if let Some((_, body)) = out.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    out.retain(|(h, b)| !h.is_empty() || !b.trim().is_empty());
    out
}

/// The start of `text`, at most `chars` characters, cut at a word.
fn cut(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars {
        return text.to_string();
    }
    let head: String = text.chars().take(chars.saturating_sub(1)).collect();
    let at = head.rfind(' ').unwrap_or(head.len());
    format!("{}…", &head[..at])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_run_from_the_user_file_through_the_root_to_cwd() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("crates/app")).unwrap();
        fs::write(root.join("CLAUDE.md"), "root").unwrap();
        fs::write(root.join("crates/app/AGENTS.md"), "app").unwrap();
        fs::write(root.join("user.md"), "user").unwrap();
        let found = candidates(root, &root.join("crates/app"), Some(&root.join("user.md")));
        let names: Vec<String> = found.iter().map(|p| p.strip_prefix(root).unwrap().display().to_string()).collect();
        assert_eq!(names, ["user.md", "CLAUDE.md", "crates/app/AGENTS.md"]);
    }

    #[test]
    fn an_instruction_file_speaks_for_its_directory_and_below_under_any_agents_name() {
        assert_eq!(governs("AGENTS.md"), Some(""));
        assert_eq!(governs("backend/CLAUDE.md"), Some("backend/"));
        assert_eq!(governs(".github/copilot-instructions.md"), Some(""));
        assert_eq!(governs("docs/NOT_AGENTS.md"), None);
        assert_eq!(governs("README.md"), None);
        assert!(applies("backend/CLAUDE.md", "backend/app/main.py"));
        assert!(applies("GEMINI.md", "backend/app/main.py"));
        assert!(!applies("frontend/AGENTS.md", "backend/app/main.py"));
        assert!(!applies("back/AGENTS.md", "backend/app/main.py"));
    }

    #[test]
    fn the_files_beside_a_change_are_found_from_the_root_down_without_those_already_known() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("backend/app")).unwrap();
        fs::create_dir_all(root.join("frontend")).unwrap();
        fs::write(root.join("CLAUDE.md"), "root").unwrap();
        fs::write(root.join(".cursorrules"), "cursor").unwrap();
        fs::write(root.join("backend/AGENTS.md"), "backend").unwrap();
        fs::write(root.join("backend/app/GEMINI.md"), " \n").unwrap();
        fs::write(root.join("frontend/AGENTS.md"), "frontend").unwrap();
        let found = beside(root, &["backend/app/main.py".into()], &[root.join("CLAUDE.md")]);
        assert_eq!(found, [(".cursorrules".into(), "cursor".into()), ("backend/AGENTS.md".into(), "backend".into())]);
        assert_eq!(parts(&found, 1_000), "## From .cursorrules\ncursor\n\n## From backend/AGENTS.md\nbackend");
        assert_eq!(parts(&[], 1_000), "");
    }

    #[test]
    fn imports_are_followed_once_each_to_their_depth_and_code_and_mail_are_not_imports() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("docs/deep")).unwrap();
        fs::write(
            root.join("CLAUDE.md"),
            "Read @docs/rules.md first (and @docs/rules.md again).\nMail me@example.com; see `@docs/code.md`.\n```\n@docs/code.md\n```\n@missing.md\n",
        )
        .unwrap();
        fs::write(root.join("docs/rules.md"), "Rules. Also @deep/more.md.").unwrap();
        fs::write(root.join("docs/deep/more.md"), "More, and back to @../rules.md").unwrap();
        fs::write(root.join("docs/code.md"), "code").unwrap();
        let text = fs::read_to_string(root.join("CLAUDE.md")).unwrap();
        assert_eq!(imports(&text), ["docs/rules.md", "missing.md"]);
        let whole = with_imports(&root.join("CLAUDE.md"), &text);
        assert!(whole.ends_with(
            "### Imported from @docs/rules.md\nRules. Also @deep/more.md.\n\n### Imported from @deep/more.md\nMore, and back to @../rules.md"
        ), "{whole}");
        assert!(!whole.contains("Imported from @docs/code.md"), "{whole}");
        // Each file imports the next: past the depth, no more is read.
        for i in 0..8 {
            fs::write(root.join(format!("c{i}.md")), format!("file {i} @c{}.md", i + 1)).unwrap();
        }
        let chain = with_imports(&root.join("c0.md"), "file 0 @c1.md");
        assert!(chain.contains("file 5") && !chain.contains("file 6"), "{chain}");
    }

    #[test]
    fn small_files_go_whole_and_large_ones_are_condensed_within_the_budget() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("AGENTS.md"), "# Rules\nUse cargo test.\n").unwrap();
        let small = section(&[root.join("AGENTS.md")], root, 2_000);
        assert_eq!(small, "# Project instructions\n\n## From AGENTS.md\n# Rules\nUse cargo test.");
        let big = (0..40).map(|i| format!("## Part {i}\n{}", "word ".repeat(200))).collect::<Vec<_>>().join("\n");
        fs::write(root.join("CLAUDE.md"), &big).unwrap();
        let condensed = section(&[root.join("CLAUDE.md")], root, 3_000);
        assert!(condensed.chars().count() <= 3_000, "{}", condensed.chars().count());
        assert!(condensed.contains("## Part 0\nword word") && condensed.contains("## Part 39"));
        assert!(condensed.ends_with("Read CLAUDE.md for the rest.)"));
        assert_eq!(section(&[], root, 100), "");
    }
}
