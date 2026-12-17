//! Files of a merge or a rebase that are put right and not yet staged: Git counts them as in conflict until `git add`.

use std::collections::BTreeMap;
use std::path::Path;

/// At most this many files are named.
const MOST: usize = 5;

/// What the model is told after a step that may have changed files, while Git holds a file in conflict that has no
/// conflict marker left. (Told once in its prompt, a model resolved the conflict, checked it for ten steps more and
/// left the file unstaged.)
pub fn unstaged(root: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        // (A program the repository's settings name, which a command in the sandbox may have written there.)
        .args(["-c", "core.fsmonitor=false"])
        .args(["ls-files", "--unmerged", "-z"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    // (`<mode> <hash> <stage>\t<path>`: stage 2 is ours, 3 is theirs.)
    let listed = String::from_utf8_lossy(&out.stdout);
    let mut sides: BTreeMap<&str, usize> = BTreeMap::new();
    for (about, path) in listed.split('\0').filter_map(|entry| entry.split_once('\t')) {
        *sides.entry(path).or_default() += usize::from(about.ends_with(" 2") || about.ends_with(" 3"));
    }
    // (Deleted on one side: there never was a marker, so that none is left says nothing.)
    let files: Vec<&str> = sides
        .into_iter()
        .filter(|(path, both)| *both == 2 && is_clean(&root.join(path)))
        .map(|(path, _)| path)
        .collect();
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
    fn outside_git_nothing_is_said() {
        assert_eq!(unstaged(tempfile::tempdir().unwrap().path()), None);
    }
}
