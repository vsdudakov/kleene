//! Following a check's entry point: the source files a check command runs
//! (`node dist/check.js` → `src/check.ts`), and what they import, for a
//! failure whose output names no source file.

use regex::Regex;
use serde_json::Value;
use std::collections::VecDeque;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

const DEPTH: usize = 3;
const MOST_FILES: usize = 12;

/// The entry files of `command` and everything they import, nearest first.
pub fn entry_closure(root: &Path, command: &str) -> Vec<String> {
    entry_closure_with(&crate::languages::Registry::default(), root, command)
}
pub fn entry_closure_with(languages: &crate::languages::Registry, root: &Path, command: &str) -> Vec<String> {
    closure_with(languages, root, entry_files_with(languages, root, command))
}

/// Follow a bounded import closure from explicit source files as well as commands.
pub fn closure_with(languages: &crate::languages::Registry, root: &Path, entries: Vec<String>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut queue: VecDeque<(String, usize)> = entries.into_iter().map(|f| (f, 0)).collect();
    while let Some((file, depth)) = queue.pop_front() {
        if found.contains(&file) || found.len() == MOST_FILES {
            continue;
        }
        if depth < DEPTH {
            let text = std::fs::read_to_string(root.join(&file)).unwrap_or_default();
            queue.extend(imports_with(languages, root, &file, &text).into_iter().map(|f| (f, depth + 1)));
        }
        found.push(file);
    }
    found
}

/// Source files a command names, mapped from a build's output to its source.
pub fn entry_files(root: &Path, command: &str) -> Vec<String> {
    entry_files_with(&crate::languages::Registry::default(), root, command)
}
pub fn entry_files_with(languages: &crate::languages::Registry, root: &Path, command: &str) -> Vec<String> {
    let words = command.split(|c: char| c.is_whitespace() || matches!(c, '&' | '|' | ';' | '(' | ')'));
    let mut files = Vec::new();
    for word in words.map(|w| w.trim_matches(['"', '\'']).trim_start_matches("./")) {
        let is_source = languages.for_path(word).is_some();
        if !is_source {
            continue;
        }
        let file =
            languages.source_for_output(root, word).or_else(|| root.join(word).is_file().then(|| word.to_string()));
        if let Some(f) = file.filter(|f| !files.contains(f)) {
            files.push(f);
        }
    }
    files
}

/// `dist/check.js` → `src/check.ts`, by the tsconfig's `outDir` and `rootDir`.
pub(super) fn from_build_output(root: &Path, file: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join("tsconfig.json")).ok()?;
    let without_comments: String =
        text.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    let config: Value = serde_json::from_str(&without_comments).ok()?;
    let options = &config["compilerOptions"];
    let out_dir = options["outDir"].as_str()?.trim_start_matches("./").trim_end_matches('/');
    let root_dir = options["rootDir"].as_str().unwrap_or(".").trim_start_matches("./").trim_end_matches('/');
    let inner = file.strip_prefix(out_dir)?.strip_prefix('/')?;
    let stem = inner.rsplit_once('.').map_or(inner, |(s, _)| s);
    let base = if root_dir.is_empty() || root_dir == "." { String::new() } else { format!("{root_dir}/") };
    ["ts", "tsx", "mts", "js"].iter().map(|e| format!("{base}{stem}.{e}")).find(|c| root.join(c).is_file())
}

static JS_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:from\s*|import\s*\(\s*|require\s*\(\s*|^\s*import\s+)['"](\.{1,2}/[^'"]+)['"]"#)
        .expect("valid regex")
});
static PY_IMPORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(?:from\s+(\.*[\w.]*)\s+import|import\s+([\w.]+))").expect("valid regex"));
static RS_MOD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;").expect("valid regex"));
static RS_USE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\buse\s+crate::(\w+)").expect("valid regex"));

/// The project files `file` imports, as paths from the root that exist.
pub fn imports_of(root: &Path, file: &str, text: &str) -> Vec<String> {
    imports_with(&crate::languages::Registry::default(), root, file, text)
}

pub fn imports_with(languages: &crate::languages::Registry, root: &Path, file: &str, text: &str) -> Vec<String> {
    let candidates = languages.for_path(file).map_or_else(Vec::new, |l| l.import_candidates(file, text));
    let mut found = Vec::new();
    for options in candidates {
        let hit = options.into_iter().map(|p| normal(&p)).find(|p| root.join(p).is_file());
        if let Some(p) = hit.filter(|p| p != file && !found.contains(p)) {
            found.push(p);
        }
    }
    found
}

pub(crate) fn scripts(file: &str, text: &str) -> Vec<Vec<PathBuf>> {
    let dir = Path::new(file).parent().unwrap_or(Path::new(""));
    text.lines()
        .flat_map(|l| JS_IMPORT.captures_iter(l).map(|c| c[1].to_string()).collect::<Vec<_>>())
        .map(|spec| script(dir, &spec))
        .collect()
}

fn script(dir: &Path, spec: &str) -> Vec<PathBuf> {
    let base = dir.join(spec);
    let stem = base.with_extension("");
    let mut out: Vec<PathBuf> = ["ts", "tsx", "js", "jsx", "mts"].iter().map(|e| stem.with_extension(e)).collect();
    out.push(base.clone());
    out.extend(["index.ts", "index.tsx", "index.js"].iter().map(|i| base.join(i)));
    out
}

pub(crate) fn python(dir: &Path, text: &str) -> Vec<Vec<PathBuf>> {
    PY_IMPORT
        .captures_iter(text)
        .filter_map(|c| c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_string()))
        .map(|module| {
            let dots = module.chars().take_while(|&c| c == '.').count();
            let mut base = if dots == 0 { PathBuf::new() } else { dir.to_path_buf() };
            for _ in 1..dots {
                base.push("..");
            }
            let path = base.join(module[dots..].replace('.', "/"));
            let mut candidates = vec![path.with_extension("py"), path.join("__init__.py")];
            if dots == 0 {
                // Monorepos commonly place a Python package under backend/ or
                // services/api/, rather than at the Git repository root.
                for ancestor in dir.ancestors().filter(|p| !p.as_os_str().is_empty()) {
                    let nested = ancestor.join(&path);
                    candidates.extend([nested.with_extension("py"), nested.join("__init__.py")]);
                }
            }
            candidates
        })
        .collect()
}

pub(crate) fn rust(file: &str, text: &str) -> Vec<Vec<PathBuf>> {
    let path = Path::new(file);
    let dir = path.parent().unwrap_or(Path::new(""));
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mod_dir = if matches!(stem.as_str(), "lib" | "main" | "mod") { dir.to_path_buf() } else { dir.join(&stem) };
    let crate_root = crate_dir(path);
    let modules = RS_MOD.captures_iter(text).map(|c| (mod_dir.clone(), c[1].to_string()));
    let uses = RS_USE.captures_iter(text).map(|c| (crate_root.clone(), c[1].to_string()));
    modules.chain(uses).map(|(d, name)| vec![d.join(format!("{name}.rs")), d.join(&name).join("mod.rs")]).collect()
}

/// The `src` directory a Rust file is under.
fn crate_dir(file: &Path) -> PathBuf {
    file.ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "src"))
        .map_or_else(|| PathBuf::from("src"), Path::to_path_buf)
}

/// `a/./b/../c` → `a/c`.
fn normal(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
            _ => {}
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let full = tmp.path().join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        tmp
    }

    #[test]
    fn python_absolute_imports_resolve_from_nested_application_roots() {
        let tmp = project(&[
            ("backend/orderdesk/api/routes.py", "from orderdesk.services.orders import create\n"),
            ("backend/orderdesk/services/orders.py", "from orderdesk.domain.pricing import total\n"),
            ("backend/orderdesk/domain/pricing.py", "def total(): return 1\n"),
        ]);
        assert_eq!(
            closure_with(
                &crate::languages::Registry::default(),
                tmp.path(),
                vec!["backend/orderdesk/api/routes.py".into()]
            ),
            [
                "backend/orderdesk/api/routes.py",
                "backend/orderdesk/services/orders.py",
                "backend/orderdesk/domain/pricing.py"
            ]
        );
    }

    #[test]
    fn a_built_entry_point_leads_to_its_source_and_imports() {
        let tmp = project(&[
            ("tsconfig.json", r#"{"compilerOptions": {"outDir": "dist", "rootDir": "src"}}"#),
            ("src/check.ts", "import { line } from \"./report.js\";\n"),
            ("src/report.ts", "import { format } from './money.js';\nimport fs from \"node:fs\";\n"),
            ("src/money.ts", "export function format() {}\n"),
        ]);
        let files = entry_closure(tmp.path(), "npx tsc --noEmit && npx tsc && node dist/check.js");
        assert_eq!(files, ["src/check.ts", "src/report.ts", "src/money.ts"]);
    }

    #[test]
    fn python_and_rust_imports_resolve_inside_the_project() {
        let tmp = project(&[
            ("check.py", "from timeparse import parse\nimport os\nfrom .util import x\n"),
            ("timeparse/__init__.py", "from .duration import parse_duration\n"),
            ("timeparse/duration.py", "import re\n"),
            ("util.py", ""),
            ("src/lib.rs", "pub mod cart;\nmod pricing;\n"),
            ("src/cart.rs", "use crate::pricing::discounted;\n"),
            ("src/pricing.rs", ""),
        ]);
        assert_eq!(
            entry_closure(tmp.path(), "python3 check.py"),
            ["check.py", "timeparse/__init__.py", "util.py", "timeparse/duration.py"]
        );
        assert_eq!(
            imports_of(tmp.path(), "src/lib.rs", "pub mod cart;\nmod pricing;\n"),
            ["src/cart.rs", "src/pricing.rs"]
        );
        assert_eq!(imports_of(tmp.path(), "src/cart.rs", "use crate::pricing::discounted;"), ["src/pricing.rs"]);
        assert!(entry_files(tmp.path(), "cargo test -q").is_empty());
    }
}
