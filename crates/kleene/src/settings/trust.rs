//! The folders the person said they trust kleene to work in, kept in `~/.config/kleene/trusted.json`: asked once
//! for a Git repository (or a folder outside one), and holding for every folder inside it.

use super::config_dir;
use std::path::{Path, PathBuf};

/// Whether `dir` is in a Git repository.
pub fn in_git(dir: &Path) -> bool {
    git_root(dir).is_some()
}

/// The folder a person's trust is asked for and kept for: the Git repository's root (one answer for all of it),
/// else the folder itself. Either covers the folders inside it.
pub fn trust_key(root: &Path) -> PathBuf {
    let key = git_root(root).unwrap_or_else(|| root.to_path_buf());
    key.canonicalize().unwrap_or(key)
}

/// The folders the person said they trust, kept in `~/.config/kleene/trusted.json`.
fn trusted_file() -> PathBuf {
    config_dir().join("trusted.json")
}

/// The folders listed in `file`; none when it is missing or does not read.
fn trusted_folders(file: &Path) -> Vec<PathBuf> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let found: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    found["folders"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(PathBuf::from).collect()
}

/// Whether the person trusts the folder kleene works in: it, or a folder it is in, is one they said yes to.
pub fn trusted(root: &Path) -> bool {
    covers(&trusted_folders(&trusted_file()), &trust_key(root))
}

/// Whether `key` is one of the trusted folders, or inside one.
fn covers(trusted: &[PathBuf], key: &Path) -> bool {
    trusted.iter().any(|folder| key.starts_with(folder))
}

/// Whether trust in this folder is kept past this run: not for the home folder, which holds everything (as Claude
/// Code, trust there is for the session only).
pub fn keeps_trust(root: &Path) -> bool {
    let home = kleene_core::home().map(PathBuf::from);
    home.is_none_or(|home| trust_key(root) != home.canonicalize().unwrap_or(home))
}

/// Keeps the person's yes for this folder. (Two kleene saying yes at once each keep theirs: the list is read and
/// written again under a lock, and the new file replaces the old whole, never seen half written.)
pub fn trust(root: &Path) -> Result<(), String> {
    let file = trusted_file();
    let dir = file.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let lock = std::fs::File::create(dir.join("trusted.json.lock")).map_err(failed)?;
    lock.lock().map_err(failed)?;
    let mut folders = trusted_folders(&file);
    let key = trust_key(root);
    if covers(&folders, &key) {
        return Ok(());
    }
    folders.push(key);
    let text = serde_json::to_string_pretty(&serde_json::json!({ "folders": folders })).map_err(|e| e.to_string())?;
    // (Under the lock, one writer at a time: the new list goes to a file of its own, then takes the old's name.)
    let new = dir.join("trusted.json.new");
    std::fs::write(&new, text + "\n").map_err(failed)?;
    std::fs::rename(&new, &file).map_err(failed)
}

/// The nearest directory at or above `dir` that holds `.git`.
pub(super) fn git_root(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trusted_folder_covers_the_folders_inside_it_and_no_other() {
        let trusted = [PathBuf::from("/work/repo")];
        assert!(covers(&trusted, Path::new("/work/repo")));
        assert!(covers(&trusted, Path::new("/work/repo/app")));
        assert!(!covers(&trusted, Path::new("/work/repo-other")));
        assert!(!covers(&trusted, Path::new("/work")));
        assert!(!covers(&[], Path::new("/work/repo")));
    }
}
