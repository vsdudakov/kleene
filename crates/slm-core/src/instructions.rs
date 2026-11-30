//! Project instructions: `CLAUDE.md` and `AGENTS.md` files, put into the
//! system prompt within a budget. A file that does not fit is condensed to
//! its headings and the start of each section, with a note to read the rest.

use std::fs;
use std::path::{Path, PathBuf};

const NAMES: &[&str] = &["CLAUDE.md", "AGENTS.md"];
/// The least of a section's text kept when condensing.
const SECTION_FLOOR: usize = 80;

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
            fs::read_to_string(f).ok().map(|t| (shown, t))
        })
        .filter(|(_, t)| !t.trim().is_empty())
        .collect();
    if texts.is_empty() || budget == 0 {
        return String::new();
    }
    let share = budget / texts.len();
    let parts: Vec<String> = texts.iter().map(|(name, text)| file_part(name, text, share)).collect();
    format!("# Project instructions\n\n{}", parts.join("\n\n"))
}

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
