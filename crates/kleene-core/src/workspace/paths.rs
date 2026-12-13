//! Shared containment and protection rules, independent of tools or the engine.
use std::{
    fs,
    path::{Component, Path, PathBuf},
};
/// Test files no edit may touch: the fix is in the code.
pub const PROTECTED_TESTS: &[&str] =
    &["tests/*", "*/tests/*", "test_*.py", "*_test.py", "*.test.ts", "*.test.tsx", "*.spec.ts"];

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
fn resolve_existing(full: &Path) -> Option<PathBuf> {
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

pub fn is_protected(path: &str, globs: &[String]) -> bool {
    crate::authority::control_path(path)
        || PROTECTED_TESTS.iter().any(|g| glob_match(g, path))
        || globs.iter().any(|g| glob_match(g, path))
}
