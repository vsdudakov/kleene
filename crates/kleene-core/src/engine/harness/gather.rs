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
/// Files shown by their words alone, where nothing names one.
const LOCATED: usize = 3;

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
    task: &str,
    output: &str,
    check: &str,
    index: &dyn CodeIndex,
    whole_lines: usize,
    max_chars: usize,
) -> Gathered {
    let mut focus = Focus::default();
    // What the task itself names comes first: a check that passes names nothing.
    let asked = super::context::mentions(root, task);
    for path in &asked.paths {
        focus.add(path, None);
    }
    for c in PATH.captures_iter(output) {
        let path = c[1].trim_start_matches("./").to_string();
        if root.join(&path).is_file() {
            let line = c.get(2).and_then(|l| l.as_str().parse::<usize>().ok());
            focus.add(&path, line.map(|l| (l.saturating_sub(WINDOW), l + WINDOW)));
        }
    }
    // Nothing names a place (a check that passes, a feature): the files whose
    // words the task uses.
    if focus.files.is_empty() {
        let files = crate::code_index::project_files(root);
        for path in super::locate::locate(root, &files, task, LOCATED) {
            focus.add(&path, None);
        }
    }
    let named: Vec<String> = focus.files.clone();
    for failure in crate::split::failures(output) {
        let name = failure.test.rsplit("::").next().unwrap_or(&failure.test).to_string();
        for hit in index.symbol(&name).into_iter().filter(|h| named.contains(&h.path)) {
            let line = hit.line as usize;
            focus.add(&hit.path, Some((line.saturating_sub(2), line + BODY)));
        }
    }
    // In a workspace, definitions come from the crates the failure is in, not every crate's namesakes.
    let workspace = std::fs::read_to_string(root.join("Cargo.toml")).is_ok_and(|t| t.contains("[workspace]"));
    let crates: Vec<String> = if workspace { with_path_dependencies(root, &named) } else { Vec::new() };
    let mut names: Vec<String> = asked.names.clone();
    for path in &named {
        let text = std::fs::read_to_string(root.join(path)).unwrap_or_default();
        for n in called_names(&focus.text_of(path, &text, whole_lines)) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    for name in names.iter().take(MOST_NAMES) {
        for hit in index.symbol(name) {
            let is_definition = hit.kind.as_deref().is_some_and(|k| DEFINITIONS.contains(&k));
            if !is_definition || !SOURCE.iter().any(|s| hit.path.ends_with(s)) {
                continue;
            }
            let line = hit.line as usize;
            let range = Some((line.saturating_sub(3), line + BODY));
            if crates.is_empty() || crates.iter().any(|c| hit.path.starts_with(&format!("{c}/"))) {
                focus.add(&hit.path, range);
            }
        }
    }
    for f in imports::entry_closure(root, check) {
        focus.add(&f, None);
    }
    focus.render(root, whole_lines, max_chars)
}

/// The top directories of the failing files' crates, and of the crates
/// they depend on by path (`underdy-shared = { path = "../shared" }`).
fn with_path_dependencies(root: &Path, files: &[String]) -> Vec<String> {
    let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut crates: Vec<String> = Vec::new();
    for top in files.iter().filter_map(|p| p.split('/').next()) {
        if !crates.iter().any(|c| c == top) {
            crates.push(top.to_string());
        }
    }
    let mut i = 0;
    while i < crates.len() {
        let manifest = std::fs::read_to_string(root.join(&crates[i]).join("Cargo.toml")).unwrap_or_default();
        let table: toml::Table = manifest.parse().unwrap_or_default();
        let paths: Vec<String> = ["dependencies", "dev-dependencies"]
            .iter()
            .filter_map(|s| table.get(*s).and_then(toml::Value::as_table))
            .flat_map(|deps| {
                deps.values().filter_map(|d| d.get("path").and_then(toml::Value::as_str).map(String::from))
            })
            .collect();
        for path in paths {
            let Ok(dir) = root.join(&crates[i]).join(path).canonicalize() else { continue };
            let Some(top) = dir.strip_prefix(&base).ok().and_then(|r| r.components().next()) else { continue };
            let top = top.as_os_str().to_string_lossy().into_owned();
            if !crates.contains(&top) {
                crates.push(top);
            }
        }
        i += 1;
    }
    crates
}

/// How many lines around a line the output names are shown.
const WINDOW: usize = 25;
/// How many lines of a definition are shown from its first line.
const BODY: usize = 45;

/// The files to show, and for a large file the line ranges that matter.
#[derive(Default)]
struct Focus {
    files: Vec<String>,
    ranges: std::collections::BTreeMap<String, Vec<(usize, usize)>>,
}

impl Focus {
    fn add(&mut self, path: &str, range: Option<(usize, usize)>) {
        if !self.files.iter().any(|f| f == path) {
            self.files.push(path.to_string());
        }
        if let Some(r) = range {
            self.ranges.entry(path.to_string()).or_default().push(r);
        }
    }

    /// The 1-based ranges of a file to show, merged; the whole file when it is small.
    fn spans(&self, path: &str, total: usize, whole_lines: usize) -> Vec<(usize, usize)> {
        let mut ranges = self.ranges.get(path).cloned().unwrap_or_default();
        if total <= whole_lines || ranges.is_empty() {
            return vec![(1, total.min(whole_lines.max(1)))];
        }
        ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (a, b) in ranges {
            let (a, b) = (a.max(1), b.min(total));
            match merged.last_mut() {
                Some(last) if a <= last.1 + 1 => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        merged
    }

    fn text_of(&self, path: &str, text: &str, whole_lines: usize) -> String {
        let lines: Vec<&str> = text.lines().collect();
        self.spans(path, lines.len(), whole_lines)
            .iter()
            .map(|&(a, b)| lines[a - 1..b.min(lines.len())].join("\n"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn render(&self, root: &Path, whole_lines: usize, max_chars: usize) -> Gathered {
        let mut out = Gathered::default();
        let mut blocks = Vec::new();
        let mut size = 0;
        for path in &self.files {
            let Ok(text) = std::fs::read_to_string(root.join(path)) else { continue };
            let lines: Vec<&str> = text.lines().collect();
            let spans = self.spans(path, lines.len(), whole_lines);
            let whole = spans == [(1, lines.len())];
            let mut file_blocks = Vec::new();
            for (a, b) in spans {
                let body = lines[a - 1..b.min(lines.len())].join("\n");
                let head = if whole {
                    format!("### {path}")
                } else {
                    format!("### {path}, lines {a}–{b} of {}", lines.len())
                };
                file_blocks.push(format!("{head}\n```\n{}\n```", body.trim_end()));
            }
            let block = file_blocks.join("\n\n");
            if size + block.len() > max_chars {
                continue;
            }
            size += block.len();
            blocks.push(block);
            out.files.push(path.clone());
        }
        out.source = blocks.join("\n\n");
        out
    }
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
        let g = gather(tmp.path(), "", output, "cargo test -q", &Index, 250, 40_000);
        assert_eq!(g.files, ["src/cart.rs", "src/pricing.rs"]);
        assert!(g.source.starts_with("### src/cart.rs\n```\nfn total()"));
        let tight = gather(tmp.path(), "", output, "cargo test -q", &Index, 250, 60);
        assert_eq!(tight.files, ["src/cart.rs"]);
    }

    #[test]
    fn a_workspace_crate_brings_its_path_dependencies() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("core")).unwrap();
        fs::write(
            tmp.path().join("core/Cargo.toml"),
            "[dependencies]\nshared = { path = \"../shared\" }\nserde = \"1\"\n",
        )
        .unwrap();
        fs::create_dir_all(tmp.path().join("shared")).unwrap();
        fs::write(tmp.path().join("shared/Cargo.toml"), "[package]\nname = \"shared\"\n").unwrap();
        assert_eq!(with_path_dependencies(tmp.path(), &["core/src/a.rs".into()]), ["core", "shared"]);
    }

    #[test]
    fn a_large_file_is_shown_around_the_failure_not_from_its_top() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("src")).unwrap();
        let mut text: Vec<String> = (1..=400).map(|i| format!("// filler {i}")).collect();
        text[299] = "fn broken() { wrong() }".into();
        fs::write(tmp.path().join("src/big.rs"), text.join("\n")).unwrap();
        let g = gather(tmp.path(), "", "panicked at src/big.rs:300:5", "cargo test -q", &Index, 250, 40_000);
        assert!(g.source.starts_with("### src/big.rs, lines 275–325 of 400"), "{}", &g.source[..80]);
        assert!(g.source.contains("fn broken()") && !g.source.contains("// filler 1\n"));
    }

    #[test]
    fn output_naming_no_file_falls_back_to_the_entry_point() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("check.py"), "from money import fmt\n").unwrap();
        fs::write(tmp.path().join("money.py"), "def fmt(): pass\n").unwrap();
        let g = gather(tmp.path(), "", "FAIL Tea: $12.5", "python3 check.py", &Index, 250, 40_000);
        assert_eq!(g.files, ["check.py", "money.py"]);
        assert_eq!(called_names("total(x); Some(y); fmt::<T>()"), ["total"]);
    }
}
