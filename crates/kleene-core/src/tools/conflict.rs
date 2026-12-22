//! Files of a merge or a rebase that are put right and not yet staged: Git counts them as in conflict until `git add`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

/// At most this many files are named.
const MOST: usize = 5;

/// What the model is told after a step that may have changed files, while Git holds a file in conflict that has no
/// conflict marker left. (Told once in its prompt, a model resolved the conflict, checked it for ten steps more and
/// left the file unstaged.)
pub fn unstaged(root: &Path) -> Option<String> {
    let both = both_sides(root);
    // (Deleted on one side: there never was a marker, so that none is left says nothing.)
    let files: Vec<&str> = both.iter().map(String::as_str).filter(|path| is_clean(&root.join(path))).collect();
    if files.is_empty() {
        return None;
    }
    let more = if files.len() > MOST { format!(" and {} more", files.len() - MOST) } else { String::new() };
    Some(format!(
        "\n(Git still counts as in conflict, with no marker left: {}{more}. If you resolved it, `git add` it yourself \
         before you answer: that is no commit.)",
        files[..files.len().min(MOST)].join(", ")
    ))
}

/// Git's index as it was when it was last asked, for each project: when it was written and how long it is, and the
/// files it held in conflict then.
type Seen = BTreeMap<PathBuf, (Stamp, Vec<String>)>;
type Stamp = Option<(SystemTime, u64)>;
static SEEN: Mutex<Seen> = Mutex::new(BTreeMap::new());

/// The files Git holds in conflict with both sides there. Git is asked only when its index was written since the
/// last time: this follows every change and every command, and nearly none of them touches the index.
fn both_sides(root: &Path) -> Vec<String> {
    // (No index found where Git keeps one: Git is asked, as it knows where its own is.)
    let Some(index) = index_of(root) else { return asked(root) };
    let stamp = |index: &Path| std::fs::metadata(index).ok().and_then(|meta| Some((meta.modified().ok()?, meta.len())));
    let now = stamp(&index);
    let seen = |seen: &Seen| seen.get(root).filter(|(then, _)| *then == now).map(|(_, files)| files.clone());
    if let Some(files) = seen(&SEEN.lock().unwrap_or_else(PoisonError::into_inner)) {
        return files;
    }
    let files = asked(root);
    // (Written again while Git read it: what was read is of neither index for sure, and is not kept.)
    if stamp(&index) == now {
        SEEN.lock().unwrap_or_else(PoisonError::into_inner).insert(root.to_path_buf(), (now, files.clone()));
    }
    files
}

/// Where the index of the repository `root` is in is: in `.git`, or where a worktree's `.git` file says.
fn index_of(root: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let (folder, dot) = root.ancestors().map(|folder| (folder, folder.join(".git"))).find(|(_, dot)| dot.exists())?;
    if dot.is_dir() {
        return Some(dot.join("index"));
    }
    let said = std::fs::read_to_string(&dot).ok()?;
    Some(folder.join(said.lines().next()?.strip_prefix("gitdir:")?.trim()).join("index"))
}

/// The same, as Git says now.
fn asked(root: &Path) -> Vec<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        // (A program the repository's settings name, which a command in the sandbox may have written there.)
        .args(["-c", "core.fsmonitor=false"])
        .args(["ls-files", "--unmerged", "-z"])
        .stderr(std::process::Stdio::null())
        .output();
    let Ok(out) = out else { return Vec::new() };
    // (`<mode> <hash> <stage>\t<path>`: stage 2 is ours, 3 is theirs.)
    let listed = String::from_utf8_lossy(&out.stdout);
    let mut sides: BTreeMap<&str, usize> = BTreeMap::new();
    for (about, path) in listed.split('\0').filter_map(|entry| entry.split_once('\t')) {
        *sides.entry(path).or_default() += usize::from(about.ends_with(" 2") || about.ends_with(" 3"));
    }
    sides.into_iter().filter(|(_, both)| *both == 2).map(|(path, _)| path.to_string()).collect()
}

/// The largest file looked into: a bigger one in conflict is an asset, not text that markers are in.
const LARGEST: u64 = 4 << 20;

/// Whether the file is text with no conflict marker.
fn is_clean(path: &Path) -> bool {
    // (Looked at after every command: a large asset in conflict is not read each time.)
    let small = std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() <= LARGEST);
    small
        && std::fs::read_to_string(path)
            .is_ok_and(|text| !text.lines().any(|line| line.starts_with("<<<<<<<") || line.starts_with(">>>>>>>")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) -> bool {
        std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success()
    }

    /// `main` and `other` both changed `a.txt`; `other` deleted `gone.txt`, which `main` changed.
    fn in_conflict() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let write = |a: &str, gone: &str| {
            std::fs::write(root.join("a.txt"), a).unwrap();
            std::fs::write(root.join("gone.txt"), gone).unwrap();
        };
        assert!(git(root, &["init", "-q", "-b", "main"]));
        write("one\n", "one\n");
        assert!(git(root, &["add", "."]) && git(root, &["commit", "-q", "-m", "one"]));
        assert!(git(root, &["checkout", "-q", "-b", "other"]));
        write("theirs\n", "one\n");
        assert!(git(root, &["rm", "-q", "gone.txt"]) && git(root, &["commit", "-q", "-a", "-m", "theirs"]));
        assert!(git(root, &["checkout", "-q", "main"]));
        write("ours\n", "ours\n");
        assert!(git(root, &["commit", "-q", "-a", "-m", "ours"]));
        assert!(!git(root, &["merge", "-q", "other"]), "a conflict");
        tmp
    }

    #[test]
    fn a_resolved_file_is_named_until_it_is_staged() {
        let tmp = in_conflict();
        let root = tmp.path();
        assert_eq!(unstaged(root), None, "its markers are there, and the deleted one never had any");
        std::fs::write(root.join("a.txt"), "ours\ntheirs\n").unwrap();
        let said = unstaged(root).unwrap();
        assert!(said.contains("a.txt") && !said.contains("gone.txt"), "{said}");
        assert!(git(root, &["add", "a.txt"]));
        assert_eq!(unstaged(root), None);
    }

    #[test]
    fn git_is_asked_again_only_once_its_index_was_written() {
        let tmp = in_conflict();
        let root = tmp.path();
        let index = index_of(root).unwrap();
        assert_eq!(index, root.canonicalize().unwrap().join(".git/index"));
        std::fs::write(root.join("a.txt"), "ours\ntheirs\n").unwrap();
        assert!(unstaged(root).is_some());
        // (What is kept is read while the index is as it was; the file itself is looked at every time.)
        let kept = |root: &Path| SEEN.lock().unwrap().get(root).map(|(_, files)| files.clone());
        assert_eq!(kept(root), Some(vec!["a.txt".to_string()]));
        std::fs::write(root.join("a.txt"), "<<<<<<< ours\n").unwrap();
        assert_eq!(unstaged(root), None, "its markers are back");
        std::fs::write(root.join("a.txt"), "ours\ntheirs\n").unwrap();
        assert!(git(root, &["add", "a.txt"]));
        assert_eq!(unstaged(root), None, "staged: the index was written, and Git was asked again");
        assert_eq!(kept(root), Some(Vec::new()));
        // (A worktree's index is where its `.git` file says.)
        let tree = root.join("tree");
        assert!(git(root, &["add", "-A"]) && git(root, &["commit", "-q", "-m", "merged"]));
        assert!(git(root, &["worktree", "add", "-q", tree.to_str().unwrap(), "-b", "tree"]));
        let of_tree = index_of(&tree).unwrap();
        assert!(of_tree.ends_with("worktrees/tree/index") && of_tree.is_file(), "{}", of_tree.display());
    }

    #[test]
    fn outside_git_nothing_is_said() {
        assert_eq!(unstaged(tempfile::tempdir().unwrap().path()), None);
    }
}
