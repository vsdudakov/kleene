//! Diagnostics after an edit: the fastest check for the edited file's
//! language, and only the errors about that file.

use std::path::Path;

/// The command that checks `path`, run in the project root.
pub fn command_for(root: &Path, path: &str, has: &dyn Fn(&str) -> bool) -> Option<String> {
    let ext = Path::new(path).extension()?.to_string_lossy().into_owned();
    match ext.as_str() {
        "rs" => {
            let dir = nearest(root, path, "Cargo.toml")?;
            let manifest = std::fs::read_to_string(root.join(&dir).join("Cargo.toml")).ok()?;
            let name = manifest.parse::<toml::Table>().ok()?.get("package")?.get("name")?.as_str()?.to_string();
            Some(format!("cargo check -q --message-format short -p {name}"))
        }
        "ts" | "tsx" => {
            let dir = nearest(root, path, "tsconfig.json")?;
            let project = if dir.is_empty() { ".".to_string() } else { dir };
            Some(format!("npx tsc --noEmit -p {project}"))
        }
        "py" if has("ruff") => Some(format!("ruff check --output-format concise {path}")),
        "py" => Some(format!("python3 -m py_compile {path}")),
        _ => None,
    }
}

/// The directory (relative to the root) nearest above `path` that holds `file`.
fn nearest(root: &Path, path: &str, file: &str) -> Option<String> {
    let mut dir = Path::new(path).parent();
    while let Some(d) = dir {
        if root.join(d).join(file).is_file() {
            return Some(d.to_string_lossy().into_owned());
        }
        dir = d.parent();
    }
    None
}

/// The lines of a check's output about `path`: errors and the lines that follow them.
pub fn about(output: &str, path: &str, most: usize) -> Vec<String> {
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    output
        .lines()
        .filter(|l| (l.contains(path) || (!name.is_empty() && l.contains(&name))) && !l.trim().is_empty())
        .take(most)
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn each_language_gets_its_fastest_check() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("crates/core/src")).unwrap();
        fs::write(root.join("crates/core/Cargo.toml"), "[package]\nname = \"my-core\"\n").unwrap();
        fs::create_dir_all(root.join("web/src")).unwrap();
        fs::write(root.join("web/tsconfig.json"), "{}").unwrap();
        let none = |_: &str| false;
        assert_eq!(
            command_for(root, "crates/core/src/a.rs", &none).unwrap(),
            "cargo check -q --message-format short -p my-core"
        );
        assert_eq!(command_for(root, "web/src/x.ts", &none).unwrap(), "npx tsc --noEmit -p web");
        assert_eq!(
            command_for(root, "tool/a.py", &|c| c == "ruff").unwrap(),
            "ruff check --output-format concise tool/a.py"
        );
        assert_eq!(command_for(root, "tool/a.py", &none).unwrap(), "python3 -m py_compile tool/a.py");
        assert_eq!(command_for(root, "README.md", &none), None);
    }

    #[test]
    fn only_the_edited_file_is_reported() {
        let out =
            "src/a.rs:3:5: error[E0308]: mismatched types\nsrc/b.rs:1:1: error: other file\nerror: could not compile";
        assert_eq!(about(out, "src/a.rs", 10), ["src/a.rs:3:5: error[E0308]: mismatched types"]);
    }
}
