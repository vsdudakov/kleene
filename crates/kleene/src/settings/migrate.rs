//! What an older kleene kept elsewhere, moved once to where it is kept now: the folders of its old name
//! (`~/.config/slm`, `<project>/.slm`), and the memory and the conversations a project used to hold itself.

use super::{memory_base, variable};
use std::path::{Path, PathBuf};

/// Moves what kleene kept under its old name (`~/.config/slm`, `<project>/.slm`)
/// to the new one, where only the old one exists; says what it moved, and
/// what it could not move (from where, to where, and why).
pub fn migrate(root: &Path) -> Vec<String> {
    let home = kleene_core::home().map(PathBuf::from);
    let (mut said, failed) = migrate_in(home.as_deref(), root);
    said.extend(failed);
    said.extend(migrate_kept(root));
    said
}

/// What was moved, and the moves that failed.
fn migrate_in(home: Option<&Path>, root: &Path) -> (Vec<String>, Vec<String>) {
    let mut pairs = vec![(root.join(".slm"), root.join(".kleene"))];
    if let Some(home) = home {
        pairs.push((home.join(".config/slm"), home.join(".config/kleene")));
    }
    let (mut said, mut failed) = (Vec::new(), Vec::new());
    for (old, new) in pairs {
        if !old.is_dir() || new.exists() {
            continue;
        }
        match std::fs::rename(&old, &new) {
            Ok(()) => said.push(format!("Moved {} to {} (slm is now kleene).", old.display(), new.display())),
            Err(e) => failed.push(format!(
                "Could not move {} to {} ({e}): what it holds is not read until it is moved.",
                old.display(),
                new.display()
            )),
        }
    }
    (said, failed)
}

/// Moves what was kept the old way into `memory_base()`, where nothing is yet: the memory (`~/.config/kleene/memory`,
/// `<project>/.kleene/memory`) and the conversations with the flows' runs (`<project>/.kleene/sessions`); says what
/// it moved and what it could not.
pub fn migrate_kept(root: &Path) -> Vec<String> {
    // (A kleene whose folder is named for it, as the bench's, is to leave the person's memory where it is: moved
    // into that folder, it would be removed with it.)
    if variable("CONFIG_DIR").is_some_and(|dir| !dir.trim().is_empty()) {
        return Vec::new();
    }
    let dirs = kleene_core::memory::MemoryDirs::new(&memory_base(), root);
    let sessions = kleene_core::sessions::Kept::of_project(&memory_base(), root).dir().to_path_buf();
    let mut old = vec![(root.join(".kleene/memory"), dirs.project), (root.join(".kleene/sessions"), sessions)];
    if let Some(home) = kleene_core::home() {
        old.push((PathBuf::from(home).join(".config/kleene/memory"), dirs.global));
    }
    let mut said = Vec::new();
    for (from, to) in old {
        if !from.is_dir() || to.exists() || from == to {
            continue;
        }
        let moved = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::rename(&from, &to));
        said.push(match moved {
            Ok(()) => format!("Moved {} to {}.", from.display(), to.display()),
            Err(e) => format!("Could not move {} to {} ({e}).", from.display(), to.display()),
        });
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_folders_move_once_and_a_new_one_is_never_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, root) = (tmp.path().join("home"), tmp.path().join("p"));
        std::fs::create_dir_all(home.join(".config/slm")).unwrap();
        std::fs::create_dir_all(root.join(".slm/memory")).unwrap();
        let (moved, failed) = migrate_in(Some(&home), &root);
        assert_eq!((moved.len(), failed.len()), (2, 0));
        assert!(root.join(".kleene/memory").is_dir() && home.join(".config/kleene").is_dir());
        assert_eq!(migrate_in(Some(&home), &root), (Vec::new(), Vec::new()));
        std::fs::create_dir_all(root.join(".slm")).unwrap();
        assert_eq!(migrate_in(None, &root), (Vec::new(), Vec::new()));
        assert!(root.join(".slm").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_could_not_be_moved_is_said_with_its_source_and_target_beside_the_one_that_was() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, root) = (tmp.path().join("home"), tmp.path().join("p"));
        std::fs::create_dir_all(home.join(".config/slm")).unwrap();
        std::fs::create_dir_all(root.join(".slm")).unwrap();
        // A link to nothing is not there to `exists`, and a folder cannot be moved onto it.
        std::os::unix::fs::symlink(tmp.path().join("nowhere"), root.join(".kleene")).unwrap();
        let (moved, failed) = migrate_in(Some(&home), &root);
        assert_eq!((moved.len(), failed.len()), (1, 1), "{moved:?} {failed:?}");
        assert!(moved[0].contains(&home.join(".config/kleene").display().to_string()));
        let (old, new) = (root.join(".slm"), root.join(".kleene"));
        assert!(failed[0].starts_with("Could not move "), "{failed:?}");
        assert!(failed[0].contains(&old.display().to_string()) && failed[0].contains(&new.display().to_string()));
        assert!(old.is_dir(), "the folder that could not be moved is where it was");
    }
}
