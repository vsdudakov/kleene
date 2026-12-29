//! Memory: markdown blocks on disk that outlive a conversation. The person's in their kleene folder
//! (`~/.kleene/memory/human.md`, `persona.md`), the project's in `~/.kleene/projects/<project>/memory/project.md`
//! ([`MemoryDirs`]). Nothing is written anywhere
//! else. The blocks are read into the system prompt when a conversation starts; a change is on disk at once and in
//! the prompt from the next conversation. The agent keeps a line with `remember`, the person with `/remember`.
//! What was learned of the project is kept as notes ([`notes`]), read when needed.

pub mod notes;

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
    #[error("a note needs a title with a word in it")]
    NoTitle,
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

/// When the memory is written and read, as the agent is told.
const HOW: &str = include_str!("../prompts/memory.md");

/// Where the blocks live.
#[derive(Clone, Debug)]
pub struct MemoryDirs {
    pub global: PathBuf,
    pub project: PathBuf,
}

impl MemoryDirs {
    /// All memory lives in `base` (`~/.kleene`), as Claude Code's does in `~/.claude`: the person's blocks in
    /// `memory`, the project's in `projects/<its path, with all but letters and digits as '-'>/memory`.
    pub fn new(base: &Path, root: &Path) -> MemoryDirs {
        MemoryDirs { global: base.join("memory"), project: project_dir(base, root).join("memory") }
    }
}

/// What kleene keeps of the project at `root`, all of it in `base` (`~/.kleene`): `projects/<its path, with all but
/// letters and digits as '-'>`. The project itself holds only its configuration.
pub fn project_dir(base: &Path, root: &Path) -> PathBuf {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let name: String =
        root.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    base.join("projects").join(name)
}

/// The memory of a chat: read from disk each time, so that what another kleene, an agent or the person wrote is
/// seen; a change reads the block just before it writes, one at a time in this program.
#[derive(Clone, Debug)]
pub struct Memory {
    dirs: MemoryDirs,
    writing: std::sync::Arc<std::sync::Mutex<()>>,
}

impl Memory {
    /// Memory in `dirs`, with nobody writing.
    pub fn new(dirs: MemoryDirs) -> Memory {
        Memory { dirs, writing: std::sync::Arc::default() }
    }

    /// The project's notes.
    pub fn notes(&self) -> notes::Notes {
        notes::Notes { dir: self.dirs.project.join("notes") }
    }

    /// What a conversation's prompt has of the memory: how it is used, the blocks, and the notes' titles.
    pub fn prompt_section(&self) -> String {
        let titles = self.notes().index();
        let titles = if titles.is_empty() { "(none yet)\n" } else { &titles };
        format!("{}\n{HOW}\n\n## notes (their titles; `recall` reads them)\n{titles}", self.read().prompt_section())
    }

    /// The blocks as they are on disk now.
    pub fn read(&self) -> MemoryStore {
        MemoryStore::open(&self.dirs)
    }

    /// Changes the blocks as they are on disk now.
    pub fn change<T>(&self, change: impl FnOnce(&mut MemoryStore) -> T) -> T {
        let _one_at_a_time = self.writing.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // (And one kleene at a time: two that remember at once would each write the block without the other's line.
        // Where the file cannot be locked the change is still made.)
        let _one_kleene = fs::create_dir_all(&self.dirs.global)
            .and_then(|()| {
                fs::OpenOptions::new().create(true).truncate(false).write(true).open(self.dirs.global.join(".lock"))
            })
            .and_then(|file| file.lock().map(|()| file));
        change(&mut MemoryStore::open(&self.dirs))
    }
}

impl MemoryStore {
    /// The three blocks as their files hold them now; a file missing is an empty block.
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

    /// Every block, in the order the prompt shows them.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// The text of block `name`.
    ///
    /// # Errors
    ///
    /// When there is no such block.
    pub fn get(&self, name: &str) -> Result<&str, MemoryError> {
        Ok(&self.find(name)?.text)
    }

    /// Replaces block `name` with `text`, on disk first.
    ///
    /// # Errors
    ///
    /// When there is no such block, the text is over its limit, or the file cannot be written.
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

    /// Replaces `old` by `new` in block `name`, as its file holds it now.
    ///
    /// # Errors
    ///
    /// When `old` is not there exactly once, or the block cannot be read or written.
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

    /// The block named `name`.
    ///
    /// # Errors
    ///
    /// When there is no such block.
    fn find(&self, name: &str) -> Result<&Block, MemoryError> {
        self.blocks.iter().find(|b| b.name == name).ok_or_else(|| MemoryError::Unknown(name.into()))
    }

    /// A block as its file is now: another kleene may have changed it since this one read it.
    fn fresh(&mut self, name: &str) -> Result<String, MemoryError> {
        let block = self.find_mut(name)?;
        // (One that is there and cannot be read is not an empty one: written anew, what it holds would be lost.)
        block.text = match fs::read_to_string(&block.path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(MemoryError::Write(format!("its file cannot be read: {e}"))),
        };
        Ok(block.text.clone())
    }

    /// The block named `name`, to change.
    ///
    /// # Errors
    ///
    /// When there is no such block.
    fn find_mut(&mut self, name: &str) -> Result<&mut Block, MemoryError> {
        self.blocks.iter_mut().find(|b| b.name == name).ok_or_else(|| MemoryError::Unknown(name.into()))
    }
}

/// Writes a block's file whole.
///
/// # Errors
///
/// When the file cannot be written.
fn write(path: &Path, text: &str) -> io::Result<()> {
    crate::paths::write_whole(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(tmp: &Path) -> MemoryStore {
        MemoryStore::open(&MemoryDirs::new(&tmp.join("home/.kleene"), &tmp.join("repo")))
    }

    fn memory_project_dir(tmp: &Path) -> PathBuf {
        MemoryDirs::new(&tmp.join("home/.kleene"), &tmp.join("repo")).project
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
        assert_eq!(memory.add("nowhere", "x"), Err(MemoryError::Unknown("nowhere".into())));
    }

    #[test]
    fn blocks_persist_where_they_belong() {
        let tmp = tempfile::tempdir().unwrap();
        let mut memory = store(tmp.path());
        memory.set("project", "Check: `cargo test -q`").unwrap();
        memory.set("human", "Prefers Russian.").unwrap();
        assert!(memory_project_dir(tmp.path()).join("project.md").exists());
        assert!(tmp.path().join("home/.kleene/memory/human.md").exists());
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
