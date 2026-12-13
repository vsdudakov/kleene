//! The fix context: the source the model needs, gathered before it is asked.
//! Files the failing output names, the definitions those files call (through
//! the code index), and the check's entry point with what it imports.

use super::imports;
use crate::code_index::CodeIndex;
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

const DEFINITIONS: &[&str] = &["function", "method", "class", "struct", "interface", "type", "enum", "trait"];
const MOST_NAMES: usize = 15;
/// Files shown by their words alone, where nothing names one.
const LOCATED: usize = 3;

const PATH_PATTERN: &str = r"[\w./-]+\.\w+)(?::(\d+))?";
static PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("({PATH_PATTERN}")).expect("valid regex"));

/// The pattern of a path in a check's output, and its line. A root the plain
/// pattern would cut (`/tmp/My Project`) is matched whole where a path begins with it.
fn path_pattern(root: &Path) -> std::borrow::Cow<'static, Regex> {
    let plain = |root: &Path| root.to_string_lossy().chars().all(|c| c.is_alphanumeric() || "_./-".contains(c));
    let mut roots = vec![root.to_path_buf()];
    roots.extend(root.canonicalize().ok().filter(|r| r != root));
    roots.retain(|r| !plain(r));
    if roots.is_empty() {
        return std::borrow::Cow::Borrowed(&PATH);
    }
    // The longer root first: one may begin with the other (`/private/tmp/x` and `/tmp/x` do not, `/a b` and `/a b/c` do).
    roots.sort_by_key(|r| std::cmp::Reverse(r.as_os_str().len()));
    let roots: Vec<String> = roots.iter().map(|r| regex::escape(r.to_string_lossy().trim_end_matches('/'))).collect();
    Regex::new(&format!("((?:(?:{})/)?{PATH_PATTERN}", roots.join("|")))
        .map_or(std::borrow::Cow::Borrowed(&PATH), std::borrow::Cow::Owned)
}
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
    named_files_with(&crate::languages::Registry::default(), root, output)
}

pub fn named_files_with(languages: &crate::languages::Registry, root: &Path, output: &str) -> Vec<String> {
    let mut files = Vec::new();
    for c in path_pattern(root).captures_iter(output) {
        if let Some(path) = source_path(languages, root, &c[1])
            && !files.contains(&path)
        {
            files.push(path);
        }
    }
    files
}

/// Stack traces may use absolute paths or generated files. Keep only contained
/// project sources, then ask the language adapter for their original source.
fn source_path(languages: &crate::languages::Registry, root: &Path, file: &str) -> Option<String> {
    let base = root.canonicalize().ok()?;
    let full = root.join(file).canonicalize().ok()?;
    let path = full.strip_prefix(&base).ok()?.to_str()?;
    if path.split('/').any(|part| matches!(part, "node_modules" | ".git" | ".venv" | "target")) {
        return None;
    }
    let source = languages.source_for_output(root, path).unwrap_or_else(|| path.into());
    let (source, full) = crate::workspace::paths::contained(root, &source).ok()?;
    (full.is_file() && languages.for_path(&source).is_some()).then_some(source)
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
    Gatherer { root, index, languages: &crate::languages::Registry::default(), whole_lines, max_chars }
        .gather(task, output, check)
}

/// Shared source-context construction; language behavior is supplied by registry.
pub struct Gatherer<'a> {
    pub root: &'a Path,
    pub index: &'a dyn CodeIndex,
    pub languages: &'a crate::languages::Registry,
    pub whole_lines: usize,
    pub max_chars: usize,
}
impl Gatherer<'_> {
    pub fn gather(&self, task: &str, output: &str, check: &str) -> Gathered {
        let Self { root, index, languages, whole_lines, max_chars } = *self;
        let mut focus = Focus::default();
        // What the task itself names comes first: a check that passes names nothing.
        let asked = super::context::mentions(root, task);
        for path in &asked.paths {
            focus.add(path, None);
        }
        for c in path_pattern(root).captures_iter(output) {
            if let Some(path) = source_path(languages, root, &c[1]) {
                // Generated line numbers do not identify lines in the source.
                let same_file = root.join(&path).canonicalize().ok() == root.join(&c[1]).canonicalize().ok();
                let line = same_file.then(|| c.get(2).and_then(|l| l.as_str().parse::<usize>().ok())).flatten();
                focus.add(&path, line.map(|l| (l.saturating_sub(WINDOW), l + WINDOW)));
            }
        }
        // Nothing names a place (a check that passes, a feature): the files whose
        // words the task uses.
        if focus.files.is_empty() {
            let files = crate::code_index::project_files(root);
            for path in super::locate::locate_with(languages, root, &files, task, LOCATED) {
                focus.add(&path, None);
            }
        }
        for path in imports::closure_with(languages, root, focus.files.clone()) {
            focus.add(&path, None);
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
        let crates = languages.source_scope(root, &named);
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
                if !is_definition || source_path(languages, root, &hit.path).is_none() {
                    continue;
                }
                let line = hit.line as usize;
                let range = Some((line.saturating_sub(3), line + BODY));
                if crates.is_empty() || crates.iter().any(|c| hit.path.starts_with(&format!("{c}/"))) {
                    focus.add(&hit.path, range);
                }
            }
        }
        for f in imports::entry_closure_with(languages, root, check) {
            focus.add(&f, None);
        }
        focus.render(root, whole_lines, max_chars)
    }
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
        if total == 0 {
            return Vec::new();
        }
        let mut ranges = self.ranges.get(path).cloned().unwrap_or_default();
        if total <= whole_lines || ranges.is_empty() {
            return vec![(1, total.min(whole_lines.max(1)))];
        }
        ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (a, b) in ranges {
            let (a, b) = (a.max(1).min(total), b.min(total));
            if a > b {
                continue;
            }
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
            let mut windows: Vec<String> = Vec::new();
            for &(a, b) in &spans {
                let body = lines[a - 1..b.min(lines.len())].join("\n");
                let head = if whole {
                    format!("### {path}")
                } else {
                    format!("### {path}, lines {a}–{b} of {}", lines.len())
                };
                windows.push(format!("{head}\n```\n{}\n```", body.trim_end()));
            }
            // A file's windows are taken one at a time, the one asked for first
            // before the others, while they fit; they are shown in the file's order.
            let asked = self.ranges.get(path).map_or(&[][..], Vec::as_slice);
            let first_asked =
                |&(a, b): &(usize, usize)| asked.iter().position(|&(x, y)| x <= b && a <= y).unwrap_or(usize::MAX);
            let mut order: Vec<usize> = (0..windows.len()).collect();
            order.sort_by_key(|&i| first_asked(&spans[i]));
            let mut fits = vec![false; windows.len()];
            for i in order {
                // Every block after the first is parted from the one before it.
                let cost = windows[i].len() + if size == 0 { 0 } else { SEPARATOR.len() };
                if size + cost <= max_chars {
                    size += cost;
                    fits[i] = true;
                }
            }
            let shown: Vec<String> = windows.into_iter().zip(fits).filter(|(_, fit)| *fit).map(|(w, _)| w).collect();
            if !shown.is_empty() {
                blocks.extend(shown);
                out.files.push(path.clone());
            }
        }
        out.source = blocks.join(SEPARATOR);
        out
    }
}

/// What parts one block of source from the next; it counts toward the budget.
const SEPARATOR: &str = "\n\n";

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
        let cost = block.len() + if blocks.is_empty() { 0 } else { SEPARATOR.len() };
        if size + cost > max_chars {
            break;
        }
        size += cost;
        blocks.push(block);
        out.files.push(path);
    }
    out.source = blocks.join(SEPARATOR);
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
                vec![
                    Hit { path: "src/pricing.rs".into(), line: 2, kind: Some("function".into()), text: String::new() },
                    Hit {
                        path: "node_modules/example/index.ts".into(),
                        line: 1,
                        kind: Some("function".into()),
                        text: String::new(),
                    },
                ]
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
        fs::create_dir_all(tmp.path().join("node_modules/example")).unwrap();
        fs::write(tmp.path().join("node_modules/example/index.ts"), "function discounted() {}").unwrap();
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
        fs::write(tmp.path().join("Cargo.toml"), "[workspace]\nmembers = [\"core\", \"shared\"]\n").unwrap();
        assert_eq!(
            crate::languages::Registry::default().source_scope(tmp.path(), &["core/src/a.rs".into()]),
            ["core", "shared"]
        );
    }

    #[test]
    fn root_integration_tests_do_not_hide_the_package_implementation() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("src")).unwrap();
        fs::create_dir(tmp.path().join("tests")).unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "[package]\nname=\"example\"\n[workspace]\n").unwrap();
        fs::write(tmp.path().join("tests/pricing.rs"), "fn check() { discounted(1, 2); }").unwrap();
        fs::write(
            tmp.path().join("src/pricing.rs"),
            "// Keep the original rounding behavior.\npub fn discounted(a: u64, b: u64) -> u64 { a - b }",
        )
        .unwrap();
        let g = gather(
            tmp.path(),
            "Fix discounted(1, 2)",
            "failed at tests/pricing.rs:1",
            "cargo test -q",
            &Index,
            250,
            40_000,
        );
        assert_eq!(g.files, ["tests/pricing.rs", "src/pricing.rs"]);
        assert!(g.source.contains("Keep the original rounding behavior"));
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
    #[test]
    fn a_generated_stack_trace_leads_to_source_imports_without_vendor_or_external_files() {
        let tmp = tempfile::tempdir().unwrap();
        for (path, text) in [
            ("tsconfig.json", r#"{"compilerOptions":{"outDir":"dist","rootDir":"."}}"#),
            ("dist/tests/case.test.js", "assert.equal(calculate(), 2);"),
            ("tests/case.test.ts", "import { calculate } from '../src/calculation.js';"),
            ("src/calculation.ts", "// The contract lives here.\nexport function calculate() { return 1; }"),
            ("node_modules/dependency/index.js", "vendor implementation"),
        ] {
            let path = tmp.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("outside.py"), "external text").unwrap();
        let output = format!(
            "dist/tests/case.test.js:99\n{}:99\nnode_modules/dependency/index.js:1\n{}:1",
            tmp.path().join("dist/tests/case.test.js").display(),
            outside.path().join("outside.py").display()
        );
        let g = gather(tmp.path(), "", &output, "node --test 'dist/tests/*.js'", &Index, 250, 40000);
        assert_eq!(g.files, ["tests/case.test.ts", "src/calculation.ts"]);
        assert!(g.source.contains("The contract lives here"));
        assert_eq!(named_files(tmp.path(), &output), ["tests/case.test.ts"]);
    }

    #[test]
    fn empty_sources_and_stale_line_numbers_do_not_panic() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("empty.py"), "").unwrap();
        fs::write(tmp.path().join("short.py"), "pass\npass\n").unwrap();
        let g = gather(tmp.path(), "", "empty.py:1 short.py:999", "", &Index, 1, 40000);
        assert!(g.files.contains(&"short.py".into()));
    }

    #[test]
    fn a_root_with_a_space_in_its_name_is_matched_whole_in_the_output() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("My Project (v1.2)");
        fs::create_dir_all(root.join("src")).unwrap();
        // A namesake the cut path (`Project/src/big.rs`) must not be taken for.
        let mut text: Vec<String> = (1..=400).map(|i| format!("// filler {i}")).collect();
        text[299] = "fn broken() { wrong() }".into();
        fs::write(root.join("src/big.rs"), text.join("\n")).unwrap();
        fs::write(root.join("src/small.rs"), "fn small() {}").unwrap();
        let output = format!(
            "panicked at {}:300:5\nalso {}:1 and src/small.rs:1",
            root.join("src/big.rs").display(),
            root.canonicalize().unwrap().join("src/small.rs").display()
        );
        assert_eq!(named_files(&root, &output), ["src/big.rs", "src/small.rs"]);
        let g = gather(&root, "", &output, "cargo test -q", &Index, 250, 40_000);
        assert!(g.source.starts_with("### src/big.rs, lines 275–325 of 400"), "{}", &g.source[..80]);
        assert_eq!(named_files(tmp.path(), "at src/none.rs:1"), Vec::<String>::new());
    }

    #[test]
    fn windows_of_one_file_are_added_one_at_a_time_while_they_fit() {
        let tmp = tempfile::tempdir().unwrap();
        let text: Vec<String> = (1..=400).map(|i| format!("// filler {i}")).collect();
        fs::write(tmp.path().join("big.rs"), text.join("\n")).unwrap();
        let mut focus = Focus::default();
        // Asked for first: the window around line 300; then one near the top.
        focus.add("big.rs", Some((290, 310)));
        focus.add("big.rs", Some((10, 30)));
        let all = focus.render(tmp.path(), 250, 40_000);
        let late = all.source.find("### big.rs, lines 290–310").unwrap();
        assert!(all.source.find("lines 10–30").unwrap() < late, "shown in the file's order");
        let one = all.source.len() - late;
        let tight = focus.render(tmp.path(), 250, one);
        assert_eq!(tight.files, ["big.rs"]);
        assert!(tight.source.starts_with("### big.rs, lines 290–310 of 400") && !tight.source.contains("lines 10–30"));
        // What does not fit is passed over for the next that does.
        let tighter = focus.render(tmp.path(), 250, one - 1);
        assert!(tighter.source.starts_with("### big.rs, lines 10–30 of 400") && !tighter.source.contains("290–310"));
        assert_eq!(focus.render(tmp.path(), 250, 20), Gathered::default());
    }

    #[test]
    fn the_separators_between_blocks_count_toward_the_budget() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.py"), "a = 1").unwrap();
        fs::write(tmp.path().join("b.py"), "b = 2").unwrap();
        let files = || vec!["a.py".to_string(), "b.py".to_string()];
        let both = shown(tmp.path(), files(), 250, 40_000);
        let block = "### a.py\n```\na = 1\n```".len();
        assert_eq!(both.source.len(), 2 * block + 2);
        for budget in [2 * block, 2 * block + 1] {
            let tight = shown(tmp.path(), files(), 250, budget);
            assert_eq!((tight.files, tight.source.len()), (vec!["a.py".to_string()], block));
        }
        assert_eq!(shown(tmp.path(), files(), 250, 2 * block + 2), both);
        let mut focus = Focus::default();
        focus.add("a.py", None);
        focus.add("b.py", None);
        assert_eq!(focus.render(tmp.path(), 250, 2 * block + 1).files, ["a.py"]);
        assert_eq!(focus.render(tmp.path(), 250, 2 * block + 2), both);
    }
}
