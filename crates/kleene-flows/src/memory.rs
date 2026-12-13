//! Memory: markdown blocks on disk that outlive a session. Global ones in
//! `~/.config/kleene/memory/` (`human.md`, `persona.md`), the project's in
//! `<repo>/.kleene/memory/project.md`. Nothing is written anywhere else.
//! Blocks are read once at start into the system prompt; a change made in a
//! session is on disk at once and in the prompt from the next session.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MemoryError {
    #[error("no memory block `{0}`: human, persona or project")]
    Unknown(String),
    #[error("`{block}` would be {size} characters; its budget is {limit}. Shorten it.")]
    OverBudget { block: String, size: usize, limit: usize },
    #[error("`old` occurs {0} times in the block; copy it exactly, enough to be unique")]
    NotUnique(usize),
    #[error("could not write the block: {0}")]
    Write(String),
}

#[derive(Clone, Debug)]
pub struct Block {
    pub name: &'static str,
    pub about: &'static str,
    pub path: PathBuf,
    pub limit: usize,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct MemoryStore {
    blocks: Vec<Block>,
}

/// Where the blocks live.
#[derive(Clone, Debug)]
pub struct MemoryDirs {
    pub global: PathBuf,
    pub project: PathBuf,
}

impl MemoryDirs {
    pub fn for_project(home: &Path, root: &Path) -> MemoryDirs {
        MemoryDirs { global: home.join(".config/kleene/memory"), project: root.join(".kleene/memory") }
    }
}

impl MemoryStore {
    pub fn open(dirs: &MemoryDirs) -> MemoryStore {
        let block = |name, about, dir: &Path, limit| Block {
            name,
            about,
            path: dir.join(format!("{name}.md")),
            limit,
            text: fs::read_to_string(dir.join(format!("{name}.md"))).unwrap_or_default(),
        };
        MemoryStore {
            blocks: vec![
                block("human", "who the user is and how they like to work", &dirs.global, 2000),
                block("persona", "how you should behave", &dirs.global, 2000),
                block("project", "this repository: commands, conventions, where things are", &dirs.project, 4000),
            ],
        }
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn get(&self, name: &str) -> Result<&str, MemoryError> {
        Ok(&self.find(name)?.text)
    }

    pub fn set(&mut self, name: &str, text: &str) -> Result<(), MemoryError> {
        let block = self.find_mut(name)?;
        let size = text.chars().count();
        if size > block.limit {
            return Err(MemoryError::OverBudget { block: block.name.into(), size, limit: block.limit });
        }
        write(&block.path, text).map_err(|e| MemoryError::Write(e.to_string()))?;
        block.text = text.to_string();
        Ok(())
    }

    pub fn replace(&mut self, name: &str, old: &str, new: &str) -> Result<(), MemoryError> {
        let current = self.fresh(name)?;
        let count = if old.is_empty() { 0 } else { current.matches(old).count() };
        if count != 1 {
            return Err(MemoryError::NotUnique(count));
        }
        let changed = current.replacen(old, new, 1);
        self.set(name, &changed)
    }

    /// One more line in a block, the rest kept: what a person said to
    /// remember, or what was learned. A line already there is not added twice.
    pub fn add(&mut self, name: &str, line: &str) -> Result<(), MemoryError> {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        let line = line.trim_start_matches(['-', '*', ' ']);
        let current = self.fresh(name)?;
        if line.is_empty() || current.lines().any(|l| l.trim().trim_start_matches(['-', '*', ' ']) == line) {
            return Ok(());
        }
        let mut text = current.trim_end().to_string();
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("- {line}\n"));
        self.set(name, &text)
    }

    /// The blocks as a section of the system prompt.
    pub fn prompt_section(&self) -> String {
        let mut out = String::from("# Memory\n");
        for b in &self.blocks {
            let text = if b.text.trim().is_empty() { "(empty)" } else { b.text.trim() };
            out.push_str(&format!("\n## {} ({})\n{text}\n", b.name, b.about));
        }
        out
    }

    /// Memory lines that share words with `question`, best first: what a
    /// small model should see next to the question rather than go looking for.
    pub fn recall(&self, question: &str) -> Vec<String> {
        let asked = stems(question);
        if asked.is_empty() {
            return Vec::new();
        }
        let needed = if asked.len() <= 3 { 1 } else { 2 };
        let mut scored: Vec<(usize, String)> = self
            .blocks
            .iter()
            .flat_map(|b| b.text.lines())
            .map(|l| l.trim().trim_start_matches(['-', '*', ' ']).to_string())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| (stems(&l).intersection(&asked).count(), l))
            .filter(|(score, _)| *score >= needed)
            .collect();
        scored.sort_by_key(|s| std::cmp::Reverse(s.0));
        scored.into_iter().take(RECALLED_LINES).map(|(_, l)| l).collect()
    }

    /// What the person and the project blocks hold, for one who only needs
    /// to know how this person's requests are meant. Empty when they are.
    pub fn remembered(&self) -> String {
        self.blocks
            .iter()
            .filter(|b| b.name != "persona" && !b.text.trim().is_empty())
            .map(|b| b.text.trim())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn find(&self, name: &str) -> Result<&Block, MemoryError> {
        self.blocks.iter().find(|b| b.name == name).ok_or_else(|| MemoryError::Unknown(name.into()))
    }

    /// A block as its file is now: another kleene may have changed it since this one read it.
    fn fresh(&mut self, name: &str) -> Result<String, MemoryError> {
        let block = self.find_mut(name)?;
        block.text = fs::read_to_string(&block.path).unwrap_or_default();
        Ok(block.text.clone())
    }

    fn find_mut(&mut self, name: &str) -> Result<&mut Block, MemoryError> {
        self.blocks.iter_mut().find(|b| b.name == name).ok_or_else(|| MemoryError::Unknown(name.into()))
    }
}

const RECALLED_LINES: usize = 5;
const STEM: usize = 5;
const COMMON: &[&str] = &[
    "the", "and", "this", "that", "what", "how", "with", "from", "for", "does", "into", "about", "your", "you", "are",
    "was", "one", "line", "как", "что", "это", "для", "где", "или", "его", "все",
];

/// The words of a text that carry meaning, cut to a common stem so that
/// `tests` meets `test` and `тесты` meets `тестов`.
fn stems(text: &str) -> std::collections::BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 3 && !COMMON.contains(&w.as_str()))
        .map(|w| w.chars().take(STEM).collect())
        .collect()
}

fn write(path: &Path, text: &str) -> io::Result<()> {
    crate::config::write_whole(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(tmp: &Path) -> MemoryStore {
        MemoryStore::open(&MemoryDirs::for_project(&tmp.join("home"), &tmp.join("repo")))
    }

    #[test]
    fn a_line_is_added_once_and_the_rest_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let mut memory = store(tmp.path());
        memory.set("project", "Check: `cargo test -q`").unwrap();
        memory.add("project", "  \"review and find\" means a search,\n not a review ").unwrap();
        memory.add("project", "- \"review and find\" means a search, not a review").unwrap();
        let kept = "Check: `cargo test -q`\n- \"review and find\" means a search, not a review\n";
        assert_eq!(store(tmp.path()).get("project").unwrap(), kept);
        assert_eq!(memory.remembered(), kept.trim());
        assert_eq!(memory.add("nowhere", "x"), Err(MemoryError::Unknown("nowhere".into())));
    }

    #[test]
    fn blocks_persist_where_they_belong() {
        let tmp = tempfile::tempdir().unwrap();
        let mut memory = store(tmp.path());
        memory.set("project", "Check: `cargo test -q`").unwrap();
        memory.set("human", "Prefers Russian.").unwrap();
        assert!(tmp.path().join("repo/.kleene/memory/project.md").exists());
        assert!(tmp.path().join("home/.config/kleene/memory/human.md").exists());
        let again = store(tmp.path());
        assert_eq!(again.get("project").unwrap(), "Check: `cargo test -q`");
        assert!(again.prompt_section().contains("## persona (how you should behave)\n(empty)"));
    }

    #[test]
    fn recall_finds_lines_that_share_words_with_the_question() {
        let tmp = tempfile::tempdir().unwrap();
        let mut memory = store(tmp.path());
        memory
            .set("project", "# Project\n- Run the tests of this crate with `cargo test -q`.\n- Prices are in cents.")
            .unwrap();
        assert_eq!(
            memory.recall("How do I run the tests of this crate? One line."),
            ["Run the tests of this crate with `cargo test -q`."]
        );
        assert_eq!(memory.recall("What is in cents?"), ["Prices are in cents."]);
        assert!(memory.recall("Почини парсер").is_empty());
        assert!(memory.recall("?").is_empty());
    }

    #[test]
    fn replace_needs_a_unique_old_and_the_budget_holds() {
        let tmp = tempfile::tempdir().unwrap();
        let mut memory = store(tmp.path());
        memory.set("project", "a a b").unwrap();
        assert_eq!(memory.replace("project", "a", "c"), Err(MemoryError::NotUnique(2)));
        memory.replace("project", "b", "d").unwrap();
        assert_eq!(memory.get("project").unwrap(), "a a d");
        let long = "x".repeat(2001);
        assert!(matches!(memory.set("human", &long), Err(MemoryError::OverBudget { .. })));
        assert_eq!(memory.get("nope"), Err(MemoryError::Unknown("nope".into())));
    }
}
