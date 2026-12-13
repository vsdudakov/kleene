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
        // A link may lead out of the project: such a file is neither read nor listed.
        let Ok((_, full)) = crate::workspace::paths::contained(root, &file) else { continue };
        if depth < DEPTH {
            let text = std::fs::read_to_string(full).unwrap_or_default();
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
    let mut files = Vec::new();
    for word in commands(command).iter().flatten().map(|w| w.trim_start_matches("./")) {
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

/// The simple commands of a shell line, each as its words. Quotes and
/// backslashes keep an argument whole (`node "scripts/smoke check.js"` is two
/// words); `&`, `|`, `;`, parentheses and line ends part one command from the next.
pub(crate) fn commands(line: &str) -> Vec<Vec<String>> {
    let mut all: Vec<Vec<String>> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            // Inside double quotes a backslash escapes only what stays special there.
            (Some('"'), '\\') if chars.peek().is_some_and(|n| matches!(n, '"' | '\\' | '$' | '`')) => {
                word.get_or_insert_default().extend(chars.next());
            }
            (None, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, '\\') => word.get_or_insert_default().extend(chars.next()),
            (None, '&' | '|' | ';' | '(' | ')' | '\n') => {
                words.extend(word.take());
                if !words.is_empty() {
                    all.push(std::mem::take(&mut words));
                }
            }
            (None, _) if c.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    if !words.is_empty() {
        all.push(words);
    }
    all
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
static PY_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*(?:from\s+(\.*[\w.]*)\s+import[ \t]*(\([^)]*\)|[^\n#]*)|import\s+([\w.]+))")
        .expect("valid regex")
});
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
        let hit = options.into_iter().filter_map(|p| normal(&p)).find(|p| root.join(p).is_file());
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

const SCRIPT_EXTENSIONS: &[&str] = &["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts"];

fn script(dir: &Path, spec: &str) -> Vec<PathBuf> {
    let base = dir.join(spec);
    // Only a script's own extension is replaced: `./report.test.js` is
    // `report.test.ts`, never `report.ts`, and `./report.test` gains one.
    let written = base.extension().is_some_and(|e| SCRIPT_EXTENSIONS.iter().any(|s| e == *s));
    let stem = if written { base.with_extension("") } else { base.clone() };
    let with = |e: &str| {
        let mut name = stem.clone().into_os_string();
        name.push(".");
        name.push(e);
        PathBuf::from(name)
    };
    let mut out: Vec<PathBuf> = ["ts", "tsx", "js", "jsx", "mts"].iter().map(|e| with(e)).collect();
    out.push(base.clone());
    out.extend(["index.ts", "index.tsx", "index.js"].iter().map(|i| base.join(i)));
    out
}

pub(crate) fn python(dir: &Path, text: &str) -> Vec<Vec<PathBuf>> {
    let mut all = Vec::new();
    for c in PY_IMPORT.captures_iter(text) {
        let Some(module) = c.get(1).or_else(|| c.get(3)).map(|m| m.as_str()) else { continue };
        let dots = module.chars().take_while(|&c| c == '.').count();
        let mut base = if dots == 0 { PathBuf::new() } else { dir.to_path_buf() };
        for _ in 1..dots {
            base.push("..");
        }
        let package = base.join(module[dots..].replace('.', "/"));
        let candidates = |path: &Path| {
            let mut candidates = vec![path.with_extension("py"), path.join("__init__.py")];
            if dots == 0 {
                // Monorepos commonly place a Python package under backend/ or
                // services/api/, rather than at the Git repository root.
                for ancestor in dir.ancestors().filter(|p| !p.as_os_str().is_empty()) {
                    let nested = ancestor.join(path);
                    candidates.extend([nested.with_extension("py"), nested.join("__init__.py")]);
                }
            }
            candidates
        };
        if module.len() == dots {
            // `from . import pricing` names the package by its directory alone.
            all.push(vec![package.join("__init__.py")]);
        } else {
            all.push(candidates(&package));
        }
        // What is imported from a package may be its submodule (`from . import pricing`).
        let names = c.get(2).map_or("", |m| m.as_str());
        for name in
            names.split(',').filter_map(|n| n.trim_matches(['(', ')', ' ', '\t', '\n', '\r']).split_whitespace().next())
        {
            if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                all.push(candidates(&package.join(name)));
            }
        }
    }
    all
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

/// `a/./b/../c` → `a/c`; nothing when a `..` climbs above the project's root.
fn normal(path: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
            _ => {}
        }
    }
    Some(parts.join("/"))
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

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_outside_the_project_is_neither_read_nor_listed() {
        let outside = project(&[("check.py", "import secret\n"), ("secret.py", "")]);
        let tmp = project(&[("secret.py", ""), ("inner.py", "import secret\n")]);
        std::os::unix::fs::symlink(outside.path().join("check.py"), tmp.path().join("check.py")).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("inner.py"), tmp.path().join("linked.py")).unwrap();
        assert!(entry_closure(tmp.path(), "python3 check.py").is_empty());
        assert_eq!(entry_closure(tmp.path(), "python3 linked.py"), ["linked.py", "secret.py"]);
    }

    #[test]
    fn a_quoted_argument_with_a_space_is_one_entry_file() {
        let tmp = project(&[("scripts/smoke check.js", ""), ("check.js", ""), ("a b.py", ""), ("it's.py", "")]);
        assert_eq!(entry_files(tmp.path(), r#"node "scripts/smoke check.js""#), ["scripts/smoke check.js"]);
        assert_eq!(entry_files(tmp.path(), r"python3 a\ b.py && python3 'it'\''s.py'"), ["a b.py", "it's.py"]);
        assert_eq!(
            commands(r#"A=1 npx tsc --noEmit&&(node "./dist/a b.js" 'x;y' | tee "say \"hi\" \n");ls"#),
            [
                vec!["A=1", "npx", "tsc", "--noEmit"],
                vec!["node", "./dist/a b.js", "x;y"],
                vec!["tee", r#"say "hi" \n"#],
                vec!["ls"]
            ]
        );
        assert_eq!(commands("printf '' \"\""), [vec!["printf", "", ""]]);
    }

    #[test]
    fn a_script_import_keeps_the_dotted_part_of_its_name() {
        let tmp = project(&[("report.ts", ""), ("report.test.js", ""), ("money.spec.ts", ""), ("data.json", "")]);
        let text = "import './report.test.js';\nimport './money.spec';\nimport './money.spec.js';\nimport d from './data.json';\nimport './report.js';\n";
        assert_eq!(
            imports_of(tmp.path(), "check.js", text),
            ["report.test.js", "money.spec.ts", "data.json", "report.ts"]
        );
    }

    #[test]
    fn names_imported_from_a_python_package_are_tried_as_its_submodules() {
        let tmp = project(&[
            ("pkg/__init__.py", ""),
            ("pkg/pricing.py", ""),
            ("pkg/tax.py", ""),
            ("pkg/rates/__init__.py", ""),
            ("pkg/sub/deep.py", ""),
            ("pkg.py", ""),
            ("app/orders.py", ""),
            ("app/__init__.py", ""),
        ]);
        let text = "from . import pricing, tax as t  # both\nfrom . import (\n    rates,\n    missing,\n)\nfrom .sub import deep\nfrom app import orders, create\n";
        assert_eq!(
            imports_of(tmp.path(), "pkg/check.py", text),
            [
                "pkg/__init__.py",
                "pkg/pricing.py",
                "pkg/tax.py",
                "pkg/rates/__init__.py",
                "pkg/sub/deep.py",
                "app/__init__.py",
                "app/orders.py"
            ]
        );
    }

    #[test]
    fn an_import_from_above_the_root_is_not_a_local_file_of_the_same_name() {
        let tmp = project(&[("shared.js", ""), ("src/util.js", ""), ("shared.py", "")]);
        assert!(imports_of(tmp.path(), "check.js", "import '../shared.js';\nimport '../../src/util.js';").is_empty());
        assert_eq!(imports_of(tmp.path(), "src/check.js", "import '../shared.js';"), ["shared.js"]);
        assert!(imports_of(tmp.path(), "check.py", "from ..shared import x\n").is_empty());
    }
}
