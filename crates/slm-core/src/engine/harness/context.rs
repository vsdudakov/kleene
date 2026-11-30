//! The chat context: what a person's message names — files and symbols —
//! resolved before the first model call, to save the "go find it" turns.

use crate::code_index::CodeIndex;
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

const MOST_SYMBOLS: usize = 8;
const HITS_PER_SYMBOL: usize = 3;
const WHOLE_FILE_CHARS: usize = 6_000;

static PATHLIKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w./-]+\.[A-Za-z0-9]{1,5}\b").expect("valid regex"));
static IDENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"`([A-Za-z_][\w:.]*)`|\b([A-Z][a-z0-9]+(?:[A-Z][a-z0-9]*)+|[a-z][a-z0-9]*(?:_[a-z0-9]+)+|[A-Za-z_]\w*::\w+)\b|\b([A-Za-z_]\w{2,})\(")
        .expect("valid regex")
});

/// The files and identifiers a message names.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Mentions {
    pub paths: Vec<String>,
    pub names: Vec<String>,
}

pub fn mentions(root: &Path, text: &str) -> Mentions {
    let mut m = Mentions::default();
    for found in PATHLIKE.find_iter(text) {
        let path = found.as_str().trim_start_matches("./").to_string();
        if root.join(&path).is_file() && !m.paths.contains(&path) {
            m.paths.push(path);
        }
    }
    for c in IDENT.captures_iter(text) {
        let Some(raw) = c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3)) else { continue };
        let name = raw.as_str().rsplit([':', '.']).next().unwrap_or_default().to_string();
        let is_path = m.paths.iter().any(|p| p.contains(raw.as_str()));
        if name.len() > 2 && !is_path && !m.names.contains(&name) {
            m.names.push(name);
        }
    }
    m
}

/// The context block for a message, and the files shown in it whole.
pub fn attach(root: &Path, text: &str, index: &dyn CodeIndex, whole_lines: usize) -> (String, Vec<String>) {
    let m = mentions(root, text);
    let mut parts = Vec::new();
    let mut whole = Vec::new();
    for path in &m.paths {
        let content = std::fs::read_to_string(root.join(path)).unwrap_or_default();
        if content.lines().count() <= whole_lines && content.len() <= WHOLE_FILE_CHARS {
            parts.push(format!("### {path}\n```\n{}\n```", content.trim_end()));
            whole.push(path.clone());
        } else {
            let outline = index.outline(path).join("\n");
            parts.push(format!("### {path} ({} lines; outline)\n{outline}", content.lines().count()));
        }
    }
    let symbols: Vec<String> = m
        .names
        .iter()
        .take(MOST_SYMBOLS)
        .flat_map(|n| index.symbol(n).into_iter().take(HITS_PER_SYMBOL))
        .map(|h| h.describe())
        .collect();
    if !symbols.is_empty() {
        parts.push(format!("Definitions of what the message names:\n{}", symbols.join("\n")));
    }
    if parts.is_empty() {
        return (String::new(), whole);
    }
    (format!("<context>\n{}\n</context>", parts.join("\n\n")), whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_existing_paths_and_identifiers() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("src")).unwrap();
        std::fs::write(tmp.path().join("src/cart.rs"), "fn total() {}").unwrap();
        let m = mentions(tmp.path(), "Почини `total` в src/cart.rs и CartLine, parse_duration() и missing.rs");
        assert_eq!(m.paths, ["src/cart.rs"]);
        assert_eq!(m.names, ["total", "CartLine", "parse_duration"]);
    }
}
