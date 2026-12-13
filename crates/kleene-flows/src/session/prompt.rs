//! The system prompt of a conversation: the flow's fragment, a map of the
//! repository and the memory blocks. Built once when the conversation starts,
//! so every request of it shares one cached prefix.

use crate::flow::{ContextPart, Flow, Library};
use crate::memory::MemoryStore;
use std::fs;
use std::path::Path;

const SKIPPED_DIRS: &[&str] = &["target", "node_modules", "dist", "build", "__pycache__", "venv", "vendor"];
const MOST_ENTRIES: usize = 40;
const COUNT_LIMIT: usize = 5_000;

/// The repository map's share of the prompt.
const MAP_CHARS: usize = 5_000;

/// The parts read from disk once per session, in the order flows name them.
pub struct Stable<'a> {
    pub repo_map: &'a str,
    pub instructions: &'a str,
}

pub fn system_prompt(flow: &Flow, library: &Library, memory: &MemoryStore, stable: &Stable<'_>) -> String {
    let mut parts = vec![library.fragment(&flow.system).unwrap_or_default().trim().to_string()];
    for part in &flow.context {
        match part {
            ContextPart::Instructions if stable.instructions.is_empty() => {}
            ContextPart::Instructions => parts.push(stable.instructions.to_string()),
            ContextPart::RepoMap => parts.push(stable.repo_map.to_string()),
            ContextPart::Memory => parts.push(memory.prompt_section()),
        }
    }
    parts.join("\n\n")
}

/// The project's shape from its manifests, then the top of the repository:
/// directories with how many files they hold, then files.
#[cfg(test)]
pub fn repo_map(root: &Path) -> String {
    repo_map_with(&crate::languages::Registry::default(), root)
}

pub fn repo_map_with(languages: &crate::languages::Registry, root: &Path) -> String {
    let shape = languages.describe_project(root);
    let listing = listing(root);
    let text = if shape.is_empty() { listing } else { format!("{}\n{listing}", shape.join("\n")) };
    let text = crate::budget::clip(&text, usize::MAX, MAP_CHARS, "`outline` and `search`");
    format!("# Repository\n{text}")
}

fn listing(root: &Path) -> String {
    let Ok(entries) = fs::read_dir(root) else { return String::new() };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if e.path().is_dir() {
            if !SKIPPED_DIRS.contains(&name.as_str()) {
                dirs.push(format!("{name}/ ({} files)", count_files(&e.path(), 0)));
            }
        } else {
            files.push(name);
        }
    }
    dirs.sort();
    files.sort();
    let mut lines: Vec<String> = dirs.into_iter().chain(files).take(MOST_ENTRIES).collect();
    if lines.is_empty() {
        lines.push("(empty)".into());
    }
    lines.join("\n")
}

fn count_files(dir: &Path, depth: usize) -> usize {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || SKIPPED_DIRS.contains(&name.as_ref()) {
            continue;
        }
        n += if e.path().is_dir() && depth < 8 { count_files(&e.path(), depth + 1) } else { 1 };
        if n > COUNT_LIMIT {
            break;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_lists_directories_with_counts_and_skips_build_output() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("src/ui")).unwrap();
        fs::create_dir_all(tmp.path().join("target")).unwrap();
        fs::write(tmp.path().join("src/a.rs"), "").unwrap();
        fs::write(tmp.path().join("src/ui/b.rs"), "").unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "").unwrap();
        assert_eq!(repo_map(tmp.path()), "# Repository\nCheck: `cargo test -q`\nsrc/ (2 files)\nCargo.toml");
    }
}
