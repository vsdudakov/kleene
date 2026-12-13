//! Searching the project's files for exact text: `git grep -F` where it is
//! a git repository, a walk of its files otherwise. What the code index
//! cannot find — string literals, keys of tables, messages — is found here.

use crate::interrupt::Interrupt;
use crate::process;
use std::path::Path;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(30);
const MOST_BYTES: u64 = 1 << 20;
const SKIP: &[&str] = &[".git", ".kleene", "target", "node_modules", "dist", ".venv", "venv", "__pycache__"];

/// A line holding the text: its file, 1-based line number and the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub path: String,
    pub line: usize,
    pub text: String,
}

/// Where `text` occurs, exactly, in the project's files (tracked ones in a
/// git repository), at most `most`.
pub fn text(root: &Path, needle: &str, most: usize) -> Vec<Match> {
    if needle.is_empty() {
        return Vec::new();
    }
    let grep = process::program("git", &["grep", "-n", "-I", "-F", "--no-color", "-e", needle, "--"], root);
    match process::run(grep, TIMEOUT, &Interrupt::default()) {
        // 0: matches; 1: none. Anything else: not a repository, so walk.
        Ok(out) if out.success() => out.text.lines().filter_map(parse).take(most).collect(),
        Ok(out) if out.ended == process::Ended::Exited(1) && out.text.trim().is_empty() => Vec::new(),
        _ => walk(root, root, needle, most),
    }
}

fn parse(line: &str) -> Option<Match> {
    let (path, rest) = line.split_once(':')?;
    let (number, text) = rest.split_once(':')?;
    Some(Match { path: path.to_string(), line: number.parse().ok()?, text: text.trim().to_string() })
}

fn walk(root: &Path, dir: &Path, needle: &str, most: usize) -> Vec<Match> {
    let mut found = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        if found.len() >= most {
            break;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if !SKIP.contains(&name.as_str()) {
                found.extend(walk(root, &path, needle, most - found.len()));
            }
            continue;
        }
        if std::fs::metadata(&path).map_or(true, |m| m.len() > MOST_BYTES) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().to_string();
        for (i, line) in text.lines().enumerate().filter(|(_, l)| l.contains(needle)) {
            if found.len() >= most {
                break;
            }
            found.push(Match { path: relative.clone(), line: i + 1, text: line.trim().to_string() });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_found_with_git_and_without() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::write(tmp.path().join("src/a.rs"), "x\nsay(\"Send the answers to {name}\")\n").unwrap();
        let walked = text(tmp.path(), "Send the answers to {name}", 10);
        assert_eq!(
            walked,
            [Match { path: "src/a.rs".into(), line: 2, text: "say(\"Send the answers to {name}\")".into() }]
        );
        let git = |args: &[&str]| {
            std::process::Command::new("git").args(args).current_dir(tmp.path()).output().unwrap();
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        assert_eq!(text(tmp.path(), "Send the answers to {name}", 10), walked);
        assert!(text(tmp.path(), "nowhere", 10).is_empty());
    }
}
