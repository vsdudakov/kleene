//! Memory: markdown blocks on disk that outlive a session. Global ones in
//! `~/.config/slm/memory/` (`human.md`, `persona.md`), the project's in
//! `<repo>/.slm/memory/project.md`. Nothing is written anywhere else.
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
        MemoryDirs { global: home.join(".config/slm/memory"), project: root.join(".slm/memory") }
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
        let current = self.get(name)?;
        let count = if old.is_empty() { 0 } else { current.matches(old).count() };
        if count != 1 {
            return Err(MemoryError::NotUnique(count));
        }
        let changed = current.replacen(old, new, 1);
        self.set(name, &changed)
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

    fn find(&self, name: &str) -> Result<&Block, MemoryError> {
        self.blocks.iter().find(|b| b.name == name).ok_or_else(|| MemoryError::Unknown(name.into()))
    }

    fn find_mut(&mut self, name: &str) -> Result<&mut Block, MemoryError> {
        self.blocks.iter_mut().find(|b| b.name == name).ok_or_else(|| MemoryError::Unknown(name.into()))
    }
}

fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(tmp: &Path) -> MemoryStore {
        MemoryStore::open(&MemoryDirs::for_project(&tmp.join("home"), &tmp.join("repo")))
    }

    #[test]
    fn blocks_persist_where_they_belong() {
        let tmp = tempfile::tempdir().unwrap();
        let mut memory = store(tmp.path());
        memory.set("project", "Check: `cargo test -q`").unwrap();
        memory.set("human", "Prefers Russian.").unwrap();
        assert!(tmp.path().join("repo/.slm/memory/project.md").exists());
        assert!(tmp.path().join("home/.config/slm/memory/human.md").exists());
        let again = store(tmp.path());
        assert_eq!(again.get("project").unwrap(), "Check: `cargo test -q`");
        assert!(again.prompt_section().contains("## persona (how you should behave)\n(empty)"));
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
