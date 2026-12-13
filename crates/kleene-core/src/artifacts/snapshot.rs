//! Recoverable input snapshots. Content is kept in memory and can be materialized
//! in an empty directory; identities are SHA-256, not file modification times.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Entry {
    pub bytes: Vec<u8>,
    pub mode: u32,
    pub link: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Snapshot {
    pub id: String,
    pub files: BTreeMap<String, Entry>,
}

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Snapshot {
    pub fn capture(root: &Path) -> io::Result<Self> {
        Self::capture_with_inputs(root, std::iter::empty())
    }
    pub(crate) fn capture_with_inputs<'a>(root: &Path, inputs: impl Iterator<Item = &'a String>) -> io::Result<Self> {
        let mut files = BTreeMap::new();
        let mut paths = source_paths(root)?;
        paths.extend(inputs.cloned());
        for name in paths {
            if !generated_path(&name) {
                capture_file(root, &name, &mut files)?;
            }
        }
        let id = digest(&serde_json::to_vec(&files)?);
        Ok(Self { id, files })
    }
    /// Only writes into an empty directory; never restores over the user's tree.
    pub fn materialize(&self, dir: &Path) -> io::Result<()> {
        if dir.exists() && fs::read_dir(dir)?.next().is_some() {
            return Err(io::Error::other("snapshot destination must be empty"));
        }
        if digest(&serde_json::to_vec(&self.files)?) != self.id {
            return Err(io::Error::other("snapshot content does not match its identity"));
        }
        for (name, entry) in &self.files {
            if name.is_empty()
                || entry.link
                || Path::new(name).components().any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err(io::Error::other("unsupported snapshot input"));
            }
        }
        fs::create_dir_all(dir)?;
        for (name, entry) in &self.files {
            let path = Path::new(name);
            if path.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
                return Err(io::Error::other("invalid snapshot path"));
            }
            let full = dir.join(path);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&full, &entry.bytes)?;
            crate::process::set_mode(&full, entry.mode)?;
        }
        Ok(())
    }
}
const OUTPUTS: &[&str] = &[
    ".git",
    ".kleene",
    "target",
    "node_modules",
    "dist",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
];
/// Generated trees are not source inputs, even if the project forgot to ignore them.
pub fn generated_path(path: &str) -> bool {
    !own_settings(path) && path.split('/').any(|part| OUTPUTS.contains(&part) || part == ".slm")
}

/// What a person writes in a project's `.kleene` folder: its workflows, its commands and its settings.
/// The rest of the folder is kleene's (runs, sessions, caches). A project's own workflows, asked to be
/// checked, were refused as "generated output".
fn own_settings(path: &str) -> bool {
    let path = path.trim_start_matches("./");
    let Some(at) = path.split('/').position(|part| part == ".kleene") else { return false };
    let mut parts = path.split('/');
    // (Nothing above it is an output folder, and what follows is one of the person's own.)
    if parts.by_ref().take(at).any(|part| OUTPUTS.contains(&part)) {
        return false;
    }
    parts.next();
    matches!(parts.next(), Some("flows" | "commands" | "settings.json")) && !parts.any(|part| OUTPUTS.contains(&part))
}
/// Ask Git rather than approximate gitignore patterns. Includes tracked inputs
/// even when an ignore rule matches them, plus non-ignored untracked files.
fn source_paths(root: &Path) -> io::Result<BTreeSet<String>> {
    let root = root.canonicalize()?;
    let inside =
        std::process::Command::new("git").current_dir(&root).args(["rev-parse", "--is-inside-work-tree"]).output()?;
    let mut command = std::process::Command::new("git");
    command.current_dir(&root);
    // Materialized snapshots have no repository. An empty temporary Git index
    // still applies nested .gitignore files and global excludes exactly.
    let temporary;
    if !inside.status.success() || inside.stdout != b"true\n" {
        temporary = tempfile::tempdir()?;
        let initialized =
            std::process::Command::new("git").args(["init", "--bare", "--quiet"]).arg(temporary.path()).output()?;
        if !initialized.status.success() {
            return Err(io::Error::other(String::from_utf8_lossy(&initialized.stderr).into_owned()));
        }
        command.arg("--git-dir").arg(temporary.path()).arg("--work-tree").arg(&root);
    }
    let output = command.args(["ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", "."]).output()?;
    if !output.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&output.stderr).into_owned()));
    }
    output
        .stdout
        .split(|b| *b == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8(name.to_vec()).map_err(io::Error::other))
        .collect()
}

fn capture_file(root: &Path, name: &str, files: &mut BTreeMap<String, Entry>) -> io::Result<()> {
    let relative = Path::new(name);
    if relative.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err(io::Error::other("invalid snapshot input path"));
    }
    let mut path = root.to_path_buf();
    let mut components = relative.components().peekable();
    // Never followed: a link is kept as the link it is (its target, never what it points to), and what lies
    // under a linked directory is not the project's. A snapshot with a link is never made into a copy
    // (`materialize` refuses it); it still says what a run changed.
    while let Some(component) = components.next() {
        path.push(component);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        if meta.file_type().is_symlink() {
            if components.peek().is_none() {
                let target = fs::read_link(&path)?.to_string_lossy().into_owned().into_bytes();
                files.insert(name.into(), Entry { bytes: target, mode: 0o120_000, link: true });
            }
            return Ok(());
        }
    }
    let meta = fs::symlink_metadata(&path)?;
    // (A socket, a pipe or a device the repository lists is no source: left out.)
    if !meta.is_file() {
        return Ok(());
    }
    files.insert(name.into(), Entry { bytes: fs::read(&path)?, mode: crate::process::mode_of(&meta), link: false });
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_project_s_own_workflows_and_settings_are_source_and_the_rest_of_its_folder_is_not() {
        for own in [
            ".kleene/flows/callbear/review.toml",
            ".kleene/flows",
            "cb/.kleene/flows/a.toml",
            ".kleene/settings.json",
            "./.kleene/commands/ship.md",
        ] {
            assert!(!super::generated_path(own), "{own}");
        }
        for made in [
            ".kleene/",
            ".kleene/runs/1/events.jsonl",
            ".kleene/sessions",
            "target/.kleene/flows/a.toml",
            ".kleene/flows/node_modules/x.js",
            "node_modules/a.js",
        ] {
            assert!(super::generated_path(made), "{made}");
        }
    }

    use super::*;

    fn git(root: &Path, args: &[&str]) {
        let output = std::process::Command::new("git").current_dir(root).args(args).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }

    #[test]
    fn ignored_cache_symlinks_are_skipped_before_inspection() {
        let tmp = tempfile::tempdir().unwrap();
        git(tmp.path(), &["init", "-q"]);
        fs::write(tmp.path().join(".gitignore"), "workspaces/\n*.log\n!important.log\n").unwrap();
        fs::create_dir_all(tmp.path().join("workspaces/.cache/uv")).unwrap();
        std::os::unix::fs::symlink("/missing/wheel", tmp.path().join("workspaces/.cache/uv/wheel")).unwrap();
        fs::write(tmp.path().join("ignored.log"), "cache").unwrap();
        fs::write(tmp.path().join("important.log"), "source").unwrap();
        fs::write(tmp.path().join("source with\nnewline.rs"), "source").unwrap();
        fs::create_dir(tmp.path().join("src")).unwrap();
        fs::write(tmp.path().join("src/.gitignore"), "ignored.rs\n").unwrap();
        fs::write(tmp.path().join("src/ignored.rs"), "ignored").unwrap();
        fs::write(tmp.path().join("local.rs"), "ignored locally").unwrap();
        fs::write(tmp.path().join(".git/info/exclude"), "local.rs\n").unwrap();
        let snapshot = Snapshot::capture(tmp.path()).unwrap();
        assert!(snapshot.files.contains_key("important.log"));
        assert!(snapshot.files.contains_key("source with\nnewline.rs"));
        for excluded in ["ignored.log", "src/ignored.rs", "local.rs", "workspaces/.cache/uv/wheel"] {
            assert!(!snapshot.files.contains_key(excluded));
        }
    }

    #[test]
    fn tracked_ignored_inputs_survive_scratch_capture_and_deleted_inputs_do_not() {
        use crate::workspace::isolated::{ScratchCopy, Workspace};
        let tmp = tempfile::tempdir().unwrap();
        git(tmp.path(), &["init", "-q"]);
        fs::write(tmp.path().join(".gitignore"), "*.rs\n.cache/\n").unwrap();
        fs::write(tmp.path().join("tracked.rs"), "source").unwrap();
        fs::write(tmp.path().join("deleted.rs"), "source").unwrap();
        git(tmp.path(), &["add", "-f", "tracked.rs", "deleted.rs"]);
        fs::remove_file(tmp.path().join("deleted.rs")).unwrap();
        let snapshot = Snapshot::capture(tmp.path()).unwrap();
        assert!(snapshot.files.contains_key("tracked.rs"));
        assert!(!snapshot.files.contains_key("deleted.rs"));
        let scratch = ScratchCopy::from_snapshot(&snapshot).unwrap();
        fs::create_dir(scratch.root().join(".cache")).unwrap();
        std::os::unix::fs::symlink("/missing", scratch.root().join(".cache/link")).unwrap();
        assert_eq!(scratch.snapshot().unwrap(), snapshot);
    }

    #[test]
    fn a_folder_of_repositories_is_captured_without_them() {
        // (kleene started in ~/Projects/br, holding three repositories: git lists each as `cb/`, and the
        // snapshot failed, so a request read as no workflow's ended "no flow `agent`".)
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("cb")).unwrap();
        git(&tmp.path().join("cb"), &["init", "-q"]);
        fs::write(tmp.path().join("cb/a.rs"), "a").unwrap();
        fs::write(tmp.path().join("notes.md"), "notes").unwrap();
        let snapshot = Snapshot::capture(tmp.path()).unwrap();
        assert!(snapshot.files.contains_key("notes.md"), "{:?}", snapshot.files.keys());
    }

    #[test]
    fn a_link_is_kept_as_a_link_never_followed_and_never_made_into_a_copy() {
        let tmp = tempfile::tempdir().unwrap();
        git(tmp.path(), &["init", "-q"]);
        fs::create_dir(tmp.path().join("src")).unwrap();
        fs::write(tmp.path().join("outside.rs"), "outside").unwrap();
        fs::write(tmp.path().join("src/inside.rs"), "inside").unwrap();
        git(tmp.path(), &["add", "."]);
        let snapshot = Snapshot::capture(&tmp.path().join("src")).unwrap();
        assert_eq!(snapshot.files.keys().collect::<Vec<_>>(), ["inside.rs"]);
        std::os::unix::fs::symlink("/missing", tmp.path().join("src/link.rs")).unwrap();
        std::os::unix::fs::symlink(tmp.path(), tmp.path().join("src/up")).unwrap();
        fs::write(tmp.path().join("inside-up.rs"), "reached through the link").unwrap();
        let snapshot = Snapshot::capture(&tmp.path().join("src")).unwrap();
        let link = &snapshot.files["link.rs"];
        assert!(link.link && link.bytes == b"/missing");
        assert!(snapshot.files.keys().all(|k| !k.starts_with("up/")), "{:?}", snapshot.files.keys());
        assert!(snapshot.materialize(&tmp.path().join("copy")).is_err(), "a copy is never made with a link in it");
    }
}
