//! Paths a model names: whether they are inside the project, and matching them to a pattern.
use std::{
    fs,
    path::{Component, Path, PathBuf},
};
/// A path the model named, relative to the root, or why it is refused.
pub fn relative(path: &str) -> Result<String, String> {
    let trimmed = path.trim().trim_start_matches("./");
    let p = Path::new(trimmed);
    if trimmed.is_empty() || p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!("`{path}` is not a path inside the project."));
    }
    Ok(trimmed.to_string())
}

/// `path` as a path inside `root`, and the full path: relative, no `..`,
/// and — links resolved — still under `root`. The one test every file
/// change passes, the edit tool's and a sampled edit's alike.
///
/// An absolute or `..` path is taken too when it lands in the project or in
/// another worktree of the same Git repository (`git worktree add ../x`), as
/// Claude Code lets an agent work in the worktree it made: inside the root it
/// comes back relative, in a worktree under its absolute name.
pub fn contained(root: &Path, path: &str) -> Result<(String, PathBuf), String> {
    let rel = match relative(path) {
        Ok(rel) => rel,
        Err(why) => return in_worktree(root, path).ok_or(why),
    };
    let outside = || format!("`{path}` is not a path inside the project.");
    let base = root.canonicalize().map_err(|_| outside())?;
    let full = root.join(&rel);
    // The deepest part that exists, links resolved, must stay under the root.
    let mut probe = base.join(&rel);
    while fs::symlink_metadata(&probe).is_err() {
        if !probe.pop() {
            return Err(outside());
        }
    }
    let resolved = probe.canonicalize().map_err(|_| outside())?;
    if !resolved.starts_with(&base) {
        return Err(outside());
    }
    Ok((rel, full))
}

/// An absolute or `..` path, links resolved, that lands under the root or
/// under a worktree of the root's repository.
fn in_worktree(root: &Path, path: &str) -> Option<(String, PathBuf)> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let full = root.join(trimmed);
    let resolved = resolve_existing(&full)?;
    let base = root.canonicalize().ok()?;
    if let Ok(inside) = resolved.strip_prefix(&base) {
        let rel = inside.to_string_lossy().into_owned();
        return (!rel.is_empty()).then(|| (rel.clone(), root.join(rel)));
    }
    let worktree = worktrees(root).into_iter().find(|w| resolved.starts_with(w))?;
    (resolved != worktree).then(|| (resolved.to_string_lossy().into_owned(), resolved))
}

/// `full` with its links and `..` resolved, through the deepest part that
/// exists: a new file's path resolves through its folder.
pub(crate) fn resolve_existing(full: &Path) -> Option<PathBuf> {
    let mut probe = full.to_path_buf();
    let mut rest = Vec::new();
    while fs::symlink_metadata(&probe).is_err() {
        rest.push(probe.file_name()?.to_os_string());
        probe.pop();
    }
    let mut resolved = probe.canonicalize().ok()?;
    for part in rest.iter().rev() {
        if part == ".." || part == "." {
            return None;
        }
        resolved.push(part);
    }
    Some(resolved)
}

/// The worktrees of the Git repository `root` is in, resolved; none outside Git.
fn worktrees(root: &Path) -> Vec<PathBuf> {
    let Ok(out) = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["worktree", "list", "--porcelain"])
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .filter_map(|w| Path::new(w).canonicalize().ok())
        .collect()
}

/// `fnmatch`-style matching: `*` is any run of characters (slashes too), `?` one.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// A folder of an agent's own control (`.git`, `.kleene`): no tool of the model writes there. A worktree kleene's
/// agent made, `.kleene/worktrees/<name>/`, is a checkout to work in: its files are written as the project's (its
/// own `.git` and `.kleene` are still not).
pub fn control_path(path: &str) -> bool {
    // (`.git\config` is `.git/config` on Windows.)
    let path = &path.replace('\\', "/");
    let inside = path.strip_prefix(".kleene/worktrees/").and_then(|rest| rest.split_once('/')).map(|(_, rest)| rest);
    // (In any case: `.GIT` is `.git` on a Mac's disk.)
    inside.unwrap_or(path).split('/').any(|part| [".git", ".kleene"].iter().any(|c| part.eq_ignore_ascii_case(c)))
}

/// Whether `rel`, as [`contained`] gave it, is of an agent's control by its name or by where its links lead
/// (`metadata/config` with `metadata` a link to `.git`).
pub fn controlled(root: &Path, rel: &str) -> bool {
    if control_path(rel) {
        return true;
    }
    let (Some(real), Ok(base)) = (resolve_existing(&root.join(rel)), root.canonicalize()) else { return true };
    control_path(&real.strip_prefix(&base).unwrap_or(&real).to_string_lossy())
}

/// Writes `text` as the whole of `path`, at once: a reader sees the old file or the new one, never a part.
pub fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut file, text.as_bytes())?;
    file.persist(path).map(|_| ()).map_err(|e| e.error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn paths_stay_inside_the_project() {
        assert_eq!(relative("./src/a.rs"), Ok("src/a.rs".into()));
        assert!(relative("../x").is_err() && relative("/etc/passwd").is_err() && relative("").is_err());
    }

    #[test]
    fn globs_match_like_fnmatch() {
        assert!(glob_match("tests/*", "tests/a/b.py"));
        assert!(glob_match("te?t_*.py", "test_x.py"));
        assert!(!glob_match("tests/*", "src/tests.rs"));
    }

    #[test]
    fn a_path_is_inside_only_when_its_links_resolve_inside() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        fs::create_dir_all(root.join("src")).unwrap();
        assert!(contained(&root, "src/new.rs").is_ok(), "a new file under the root");
        assert!(contained(&root, "../x").is_err() && contained(&root, "/etc/hosts").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path(), root.join("out")).unwrap();
            assert!(contained(&root, "out/x.rs").is_err(), "through a link that leaves the root");
            assert!(contained(&root, "out/p/src").is_ok(), "a link that comes back inside");
        }
    }

    #[test]
    fn the_agent_s_own_control_folders_are_known() {
        assert!(control_path(".git/config") && control_path("a/.kleene/x"));
        assert!(control_path(".GIT/config"));
        assert!(control_path(".kleene\\settings.json") && control_path("a\\.git\\config"));
        assert!(!control_path("src/git.rs"));
        // (A worktree's files are the work; its `.git` file and the folder of worktrees itself are not.)
        assert!(!control_path(".kleene/worktrees/fix-login/src/app.rs"));
        assert!(control_path(".kleene/worktrees/fix-login/.git") && control_path(".kleene/worktrees/fix-login"));
        assert!(control_path(".kleene/sessions/a.jsonl"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_control_folder_is_of_its_control() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join(".git")).unwrap();
        fs::create_dir(root.join("src")).unwrap();
        std::os::unix::fs::symlink(".git", root.join("metadata")).unwrap();
        std::os::unix::fs::symlink("src", root.join("lib")).unwrap();
        assert!(controlled(root, "metadata/config") && controlled(root, "metadata") && controlled(root, ".git/x"));
        assert!(!controlled(root, "lib/new/a.rs") && !controlled(root, "src/a.rs"));
    }
}
