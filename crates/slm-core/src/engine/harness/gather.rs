//! The fix context: the source the model needs, gathered before it is asked.
//! Files the failing output names, the definitions those files call (through
//! the code index), and the check's entry point with what it imports.

use super::imports;
use crate::code_index::CodeIndex;
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

const SOURCE: &[&str] = &[".rs", ".py", ".ts", ".tsx", ".js", ".jsx"];
const DEFINITIONS: &[&str] = &["function", "method", "class", "struct", "interface", "type", "enum", "trait"];
const MOST_NAMES: usize = 15;

static PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([\w./-]+\.(?:rs|py|tsx?|jsx?))(?::(\d+))?").expect("valid regex"));
static CALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Za-z_]\w{2,})\s*[(<]").expect("valid regex"));
const SKIP: &[&str] = &[
    "assert",
    "assert_eq",
    "format",
    "println",
    "print",
    "len",
    "range",
    "Some",
    "None",
    "Ok",
    "Err",
    "self",
    "super",
    "return",
    "function",
    "const",
    "export",
    "import",
    "isinstance",
    "raises",
    "string",
    "Vec",
    "Option",
    "Result",
];

/// The source files to show, in the order they matter, and their text.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Gathered {
    pub files: Vec<String>,
    pub source: String,
}

/// Files of the project that `output` names, in order.
pub fn named_files(root: &Path, output: &str) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for c in PATH.captures_iter(output) {
        let path = c[1].trim_start_matches("./").to_string();
        if root.join(&path).is_file() && !files.contains(&path) {
            files.push(path);
        }
    }
    files
}

/// Names a source text calls, most likely first.
pub fn called_names(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for c in CALL.captures_iter(text) {
        let name = &c[1];
        if !SKIP.contains(&name) && !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// Everything the first model call is shown, within `max_chars`.
pub fn gather(
    root: &Path,
    output: &str,
    check: &str,
    index: &dyn CodeIndex,
    whole_lines: usize,
    max_chars: usize,
) -> Gathered {
    let mut files = named_files(root, output);
    let named = files.clone();
    let mut names = Vec::new();
    for path in &named {
        for n in called_names(&std::fs::read_to_string(root.join(path)).unwrap_or_default()) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    for name in names.iter().take(MOST_NAMES) {
        for hit in index.symbol(name) {
            let is_definition = hit.kind.as_deref().is_some_and(|k| DEFINITIONS.contains(&k));
            if is_definition && SOURCE.iter().any(|s| hit.path.ends_with(s)) && !files.contains(&hit.path) {
                files.push(hit.path);
            }
        }
    }
    for f in imports::entry_closure(root, check) {
        if !files.contains(&f) {
            files.push(f);
        }
    }
    shown(root, files, whole_lines, max_chars)
}

/// The files as one text of `### path` blocks, as many as fit.
pub fn shown(root: &Path, files: Vec<String>, whole_lines: usize, max_chars: usize) -> Gathered {
    let mut out = Gathered::default();
    let mut blocks = Vec::new();
    let mut size = 0;
    for path in files {
        let Ok(text) = std::fs::read_to_string(root.join(&path)) else { continue };
        let lines: Vec<&str> = text.lines().collect();
        let body = if lines.len() > whole_lines {
            format!("{}\n… ({} lines; read the rest)", lines[..whole_lines].join("\n"), lines.len())
        } else {
            text.trim_end().to_string()
        };
        let block = format!("### {path}\n```\n{body}\n```");
        if size + block.len() > max_chars {
            break;
        }
        size += block.len();
        blocks.push(block);
        out.files.push(path);
    }
    out.source = blocks.join("\n\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code_index::Hit;
    use std::fs;

    struct Index;

    impl CodeIndex for Index {
        fn symbol(&self, name: &str) -> Vec<Hit> {
            if name == "discounted" {
                vec![Hit { path: "src/pricing.rs".into(), line: 2, kind: Some("function".into()), text: String::new() }]
            } else {
                Vec::new()
            }
        }
        fn usages(&self, _: &str) -> Vec<Hit> {
            Vec::new()
        }
        fn implementations(&self, _: &str) -> Vec<Hit> {
            Vec::new()
        }
        fn outline(&self, _: &str) -> Vec<String> {
            Vec::new()
        }
        fn search(&self, _: &str) -> Vec<Hit> {
            Vec::new()
        }
    }

    #[test]
    fn named_files_then_definitions_they_call() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("src")).unwrap();
        fs::write(tmp.path().join("src/cart.rs"), "fn total() { discounted(1, 2) }").unwrap();
        fs::write(tmp.path().join("src/pricing.rs"), "pub fn discounted(c: u64, p: u64) -> u64 { c }").unwrap();
        let output = "thread 'x' panicked at src/cart.rs:16:9:\n left: 200";
        let g = gather(tmp.path(), output, "cargo test -q", &Index, 250, 40_000);
        assert_eq!(g.files, ["src/cart.rs", "src/pricing.rs"]);
        assert!(g.source.starts_with("### src/cart.rs\n```\nfn total()"));
        let tight = gather(tmp.path(), output, "cargo test -q", &Index, 250, 60);
        assert_eq!(tight.files, ["src/cart.rs"]);
    }

    #[test]
    fn output_naming_no_file_falls_back_to_the_entry_point() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("check.py"), "from money import fmt\n").unwrap();
        fs::write(tmp.path().join("money.py"), "def fmt(): pass\n").unwrap();
        let g = gather(tmp.path(), "FAIL Tea: $12.5", "python3 check.py", &Index, 250, 40_000);
        assert_eq!(g.files, ["check.py", "money.py"]);
        assert_eq!(called_names("total(x); Some(y); fmt::<T>()"), ["total"]);
    }
}
