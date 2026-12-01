//! Recoverable input snapshots. Content is kept in memory and can be materialized
//! in an empty directory; identities are SHA-256, not file modification times.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::{collections::BTreeMap, fs, io, path::Path};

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
        let mut files = BTreeMap::new();
        walk(root, root, &mut files)?;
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
            fs::set_permissions(&full, fs::Permissions::from_mode(entry.mode))?;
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
    path.split('/').any(|part| OUTPUTS.contains(&part) || part == ".slm")
}
fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<String, Entry>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if OUTPUTS.contains(&entry.file_name().to_string_lossy().as_ref()) {
            continue;
        }
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            walk(root, &path, files)?;
            continue;
        }
        let link = meta.file_type().is_symlink();
        if !link && !meta.is_file() {
            return Err(io::Error::other("unsupported input file type"));
        }
        // Do not silently depend on input outside the recorded tree.
        if link {
            return Err(io::Error::other(format!("snapshot requires explicit symlink inputs: {}", path.display())));
        }
        let name = path
            .strip_prefix(root)
            .map_err(io::Error::other)?
            .to_str()
            .ok_or_else(|| io::Error::other("non-UTF8 input path"))?
            .to_string();
        files.insert(name, Entry { bytes: fs::read(&path)?, mode: meta.permissions().mode() & 0o777, link });
    }
    Ok(())
}
