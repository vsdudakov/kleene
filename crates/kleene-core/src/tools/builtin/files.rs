//! `read`, `edit` and `write`: the file tools, with their pure parts
//! (path checks, protection globs, edit apply and path inference) apart.

use super::Builtin;
use crate::tools::{CallContext, Diff, Outcome, ToolView};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub use crate::workspace::paths::{PROTECTED_TESTS, contained, glob_match, is_protected, relative};

#[derive(Debug, PartialEq, Eq)]
pub struct Applied {
    pub text: String,
    /// The 1-based line where `old` started.
    pub line: usize,
}

/// Lines shown around the closest match of a missed edit.
const EXCERPT_AROUND: usize = 6;

/// The lines of `text` around where `old`'s first line comes closest
/// (most of its words in common), numbered: a fresh copy to edit from.
pub fn nearest_excerpt(text: &str, old: &str) -> Option<String> {
    let first = old.lines().map(str::trim).find(|l| !l.is_empty())?;
    let words = |l: &str| -> Vec<String> {
        l.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).map(String::from).collect()
    };
    let wanted = words(first);
    let lines: Vec<&str> = text.lines().collect();
    let (best, score) = lines
        .iter()
        .enumerate()
        .map(|(i, l)| (i, words(l).iter().filter(|w| wanted.contains(w)).count()))
        .max_by_key(|(i, score)| (*score, std::cmp::Reverse(*i)))?;
    if score == 0 {
        return None;
    }
    let (from, to) = (best.saturating_sub(EXCERPT_AROUND), (best + EXCERPT_AROUND + 1).min(lines.len()));
    let width = to.to_string().len();
    Some((from..to).map(|i| format!("{:>width$} | {}", i + 1, lines[i])).collect::<Vec<_>>().join("\n"))
}

/// Whether `after` keeps every line of `before`, unchanged and in order:
/// the change only inserted lines.
pub fn only_adds(before: &str, after: &str) -> bool {
    let mut kept = after.lines();
    before.lines().all(|line| kept.any(|l| l == line))
}

/// `text` with `old` replaced by `new`, when `old` occurs exactly once.
pub fn apply_edit(text: &str, old: &str, new: &str) -> Result<Applied, usize> {
    let count = if old.is_empty() { 0 } else { text.matches(old).count() };
    if count != 1 {
        return Err(count);
    }
    let at = text.find(old).unwrap_or(0);
    Ok(Applied { text: text.replacen(old, new, 1), line: text[..at].matches('\n').count() + 1 })
}

/// `text` with `old` replaced by `new` where `old` matches only once
/// line by line with each line's surrounding whitespace ignored — a small
/// model's copy with the indentation or trailing spaces wrong. `new` is
/// shifted by the indentation the first line was off by.
pub fn apply_loosely(text: &str, old: &str, new: &str) -> Option<Applied> {
    let old = old.trim_end_matches(['\n', ' ', '\t']).trim_start_matches('\n');
    let wanted: Vec<&str> = old.lines().map(str::trim).collect();
    if wanted.is_empty() || wanted.iter().all(|l| l.is_empty()) {
        return None;
    }
    let lines: Vec<&str> = text.lines().collect();
    let starts: Vec<usize> = (0..lines.len().saturating_sub(wanted.len() - 1))
        .filter(|&i| wanted.iter().enumerate().all(|(k, w)| lines[i + k].trim() == *w))
        .collect();
    let [at] = starts[..] else { return None };
    let indent = |l: &str| l.len() - l.trim_start().len();
    let first_old = old.lines().next().unwrap_or_default();
    let (have, gave) = (indent(lines[at]), indent(first_old));
    let shifted: Vec<String> = new
        .lines()
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else if have >= gave {
                format!("{}{l}", &lines[at][..have - gave])
            } else {
                l.chars().skip((gave - have).min(indent(l))).collect()
            }
        })
        .collect();
    let mut out: Vec<String> = lines[..at].iter().map(|l| (*l).to_string()).collect();
    out.extend(shifted);
    out.extend(lines[at + wanted.len()..].iter().map(|l| (*l).to_string()));
    let mut joined = out.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    Some(Applied { text: joined, line: at + 1 })
}

/// The one shown file that holds `old` exactly once: the file a model meant
/// when it left the path out.
pub fn infer_path(root: &Path, shown: &[String], old: &str) -> Option<String> {
    if old.is_empty() {
        return None;
    }
    let mut holders =
        shown.iter().filter(|f| fs::read_to_string(root.join(f)).is_ok_and(|t| t.matches(old).count() == 1));
    let first = holders.next()?;
    holders.next().is_none().then(|| first.clone())
}

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn line_arg(args: &Value, key: &str) -> Result<Option<usize>, String> {
    let Some(v) = args.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        .and_then(|n| usize::try_from(n).ok())
        .filter(|&n| n > 0)
        .map(Some)
        .ok_or_else(|| format!("`{key}` must be a positive integer."))
}

/// Only complete source lines that survive the tool-result budget count as read.
fn visible_lines(rendered: &str, budget: crate::budget::Budget, headers: usize) -> usize {
    let clipped = budget.clip(rendered, "a narrower call");
    rendered.lines().zip(clipped.lines()).take_while(|(a, b)| a == b).count().saturating_sub(headers)
}

impl Builtin {
    fn existing(&self, path: &str) -> Result<(String, PathBuf), String> {
        let (path, full) = contained(&self.root, path)?;
        let meta = fs::metadata(&full).map_err(|_| format!("No file {path}."))?;
        if !meta.is_file() {
            return Err(format!("{path} is not a file."));
        }
        if meta.len() > self.limits.max_file_bytes {
            return Err(format!("{path} is {} bytes; too big to read. Use `outline` or `search`.", meta.len()));
        }
        Ok((path, full))
    }

    /// A picture, shown: a copy the model's provider takes is kept, and the
    /// result names it (see [`crate::model::images`]).
    fn look(&self, path: &str) -> Outcome {
        let (path, full) = match contained(&self.root, path) {
            Ok(found) => found,
            Err(why) => return Outcome::failed(why),
        };
        if !full.is_file() {
            return Outcome::failed(format!("No file {path}."));
        }
        match crate::model::images::keep(&self.root, &full) {
            Ok(picture) => {
                let size = if picture.width > 0 {
                    format!("{}x{}", picture.width, picture.height)
                } else {
                    "size unknown".into()
                };
                let bytes = fs::metadata(&full).map_or(0, |m| m.len());
                Outcome::done(
                    format!(
                        "{path}: a {} picture, {size} px, {bytes} bytes. It is shown to you with this result (a model that takes no pictures sees only this line).\n{}",
                        picture.format,
                        picture.marker()
                    ),
                    ToolView::Summary(format!("Looked at {path} ({size})")),
                )
            }
            Err(why) => Outcome::failed(format!("{path}: {why}")),
        }
    }

    pub(super) fn read(&self, args: &Value, context: &mut CallContext) -> Outcome {
        if crate::model::images::named(arg(args, "path")) {
            return self.look(arg(args, "path"));
        }
        let (path, full) = match self.existing(arg(args, "path")) {
            Ok(found) => found,
            Err(why) => return Outcome::failed(why),
        };
        let Ok(text) = fs::read_to_string(&full) else { return Outcome::failed(format!("{path} is not text.")) };
        context.discovered.insert(path.clone());
        let lines: Vec<&str> = text.lines().collect();
        let (start, end, count) = match (line_arg(args, "start"), line_arg(args, "end"), line_arg(args, "count")) {
            (Ok(start), Ok(end), Ok(count)) => (start, end, count),
            (Err(why), _, _) | (_, Err(why), _) | (_, _, Err(why)) => return Outcome::failed(why),
        };
        // `count` explicitly describes a length and takes precedence when a
        // provider redundantly supplies both forms. Report the chosen range.
        let both = end.is_some() && count.is_some();
        let end = end.filter(|_| count.is_none());
        if start.is_none() && end.is_none() && count.is_none() {
            if lines.len() <= self.limits.whole_file_lines {
                let shown = visible_lines(&text, self.budget, 0);
                context.new_source = (shown > 0).then(|| context.source_coverage.observe(&path, &text, 1, shown));
                context.saw(&path);
                return Outcome::done(text.clone(), ToolView::Summary(format!("Read {} lines", lines.len())));
            }
            return self.outline_instead(&path, lines.len());
        }
        let first = start.unwrap_or(1);
        if first > lines.len() {
            return Outcome::failed(format!("{path} has {} lines.", lines.len()));
        }
        if self.limits.read_lines == 0 {
            return Outcome::failed("Range reads are disabled by the configured line limit.");
        }
        // Some models put a line count in `end`. Recover only the impossible
        // absolute range, keeping the requested starting point and read cap.
        let recovered_count = end.filter(|&last| last < first);
        let count = count.or(recovered_count).unwrap_or(self.limits.read_lines);
        let last = match end {
            Some(last) if last >= first => last,
            _ => first.saturating_add(count - 1),
        }
        .min(lines.len())
        .min(first.saturating_add(self.limits.read_lines - 1));
        context.saw(&path);
        let body = lines[first - 1..last].join("\n");
        let summary = format!("Read lines {first}–{last} of {}", lines.len());
        let note = if both {
            "Both `end` and `count` were supplied; `count` determines the range and `end` is ignored.\n".into()
        } else {
            recovered_count.map_or_else(String::new, |count| format!(
                "`end` ({count}) was before `start` ({first}), so it was interpreted as a line count. Use `count` for the number of lines; `end` is the inclusive last line number.\n"
            ))
        };
        let view = if recovered_count.is_some() { format!("{summary} (used end as count)") } else { summary.clone() };
        let rendered = format!("{summary}\n{note}{body}");
        let shown = visible_lines(&rendered, self.budget, 1 + usize::from(!note.is_empty()));
        context.new_source =
            (shown > 0).then(|| context.source_coverage.observe(&path, &text, first, first + shown - 1));
        Outcome::done(rendered, ToolView::Summary(view))
    }

    fn outline_instead(&self, path: &str, total: usize) -> Outcome {
        let outline = self.index.outline(path);
        let symbols = if outline.is_empty() { "(no symbols indexed)".to_string() } else { outline.join("\n") };
        let text = format!(
            "{path} has {total} lines, too many to read whole. Its symbols (:line name [kind]):\n{symbols}\n\
             Read the part you need with `start` (1-based first line) and `count` (number of lines)."
        );
        Outcome::done(text, ToolView::Summary(format!("{total} lines: showed the outline")))
    }

    pub(super) fn edit(&self, args: &Value, context: &CallContext) -> Outcome {
        let (old, new) = (arg(args, "old"), arg(args, "new"));
        let named = arg(args, "path");
        let path = if named.is_empty() {
            match infer_path(&self.root, &context.shown, old) {
                Some(p) => p,
                None => return Outcome::failed("Name the file in `path`."),
            }
        } else {
            named.to_string()
        };
        let (path, full) = match self.existing(&path) {
            Ok(found) => found,
            Err(why) => return Outcome::failed(why),
        };
        if crate::authority::control_path(&path) {
            return Outcome::refused("Agent control files are writable only through the host.");
        }
        if context.file_policy == crate::tools::FilePolicy::Documentation && !is_documentation(&path) {
            return Outcome::refused("Documentation subprocess may only change documentation files.");
        }
        if context.file_policy == crate::tools::FilePolicy::NewTests
            && !self.languages.for_path(&path).is_some_and(|l| l.is_test_file(&path))
        {
            return Outcome::refused(
                "This subprocess may write only test modules, not implementation or shared fixtures.",
            );
        }
        if context.allow_check_proposal && !PROTECTED_TESTS.iter().any(|g| glob_match(g, &path)) {
            return Outcome::refused(
                "Reproduction may add a test, but cannot change the implementation before a failing check is accepted.",
            );
        }
        if context.pinned.contains(&path) {
            return Outcome::refused(format!(
                "{path} belongs to an accepted check; explicit re-acceptance is required."
            ));
        }
        if context.file_policy == crate::tools::FilePolicy::NewTests && !context.created.contains(&path) {
            return Outcome::refused("Keep existing tests unchanged; write a separate new test module.");
        }
        let own = context.created.contains(&path);
        if self.protect.iter().any(|g| glob_match(g, &path)) && !own {
            return Outcome::failed(format!("Refused: {path} is protected."));
        }
        let Ok(text) = fs::read_to_string(&full) else { return Outcome::failed(format!("{path} is not text.")) };
        let applied = match apply_edit(&text, old, new).or_else(|count| apply_loosely(&text, old, new).ok_or(count)) {
            Ok(applied) => applied,
            Err(count) => {
                let mut why = format!(
                    "`old` occurs {count} times in {path}; copy it exactly from the file, with enough lines to be unique."
                );
                if count == 0
                    && let Some(excerpt) = nearest_excerpt(&text, old)
                {
                    why.push_str(&format!("\nThe file where it comes closest, as it is now:\n```\n{excerpt}\n```"));
                }
                return Outcome::failed(why);
            }
        };
        // A test file may grow (new tests, imports, cases) but no line of it
        // may change, move or go: adding a test weakens none.
        // A test not yet committed is work in progress: an earlier turn's own
        // test changes with the code it tests. The named globs above still hold.
        if PROTECTED_TESTS.iter().any(|g| glob_match(g, &path))
            && !own
            && !only_adds(&text, &applied.text)
            && !uncommitted(&self.root, &path)
        {
            return Outcome::failed(format!(
                "Refused: you may add tests to {path}, not change existing ones. Keep every line as it is and only insert new ones."
            ));
        }
        if let Err(e) = fs::write(&full, &applied.text) {
            return Outcome::failed(format!("Could not write {path}: {e}"));
        }
        let diff = Diff { path: path.clone(), first_line: applied.line, removed: lines_of(old), added: lines_of(new) };
        Outcome::done(format!("Edited {path}."), ToolView::Diff(diff))
    }

    pub(super) fn write(&self, args: &Value, context: &mut CallContext) -> Outcome {
        let (path, full) = match contained(&self.root, arg(args, "path")) {
            Ok(found) => found,
            Err(why) => return Outcome::failed(why),
        };
        if full.exists() {
            return Outcome::failed(format!("{path} exists; change it with `edit`."));
        }
        if crate::authority::control_path(&path) {
            return Outcome::refused("Agent control files are writable only through the host.");
        }
        if context.file_policy == crate::tools::FilePolicy::Documentation && !is_documentation(&path) {
            return Outcome::refused("Documentation subprocess may only change documentation files.");
        }
        if context.file_policy == crate::tools::FilePolicy::NewTests
            && !self.languages.for_path(&path).is_some_and(|l| l.is_test_file(&path))
        {
            return Outcome::refused(
                "This subprocess may write only test modules, not implementation or shared fixtures.",
            );
        }
        if context.allow_check_proposal && !PROTECTED_TESTS.iter().any(|g| glob_match(g, &path)) {
            return Outcome::refused("Reproduction may write a new test file, not implementation code.");
        }
        // A new file changes no test that exists: only the named globs hold.
        if self.protect.iter().any(|g| glob_match(g, &path)) {
            return Outcome::failed(format!("Refused: {path} is protected."));
        }
        let content = arg(args, "content");
        let written = full.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(&full, content));
        if let Err(e) = written {
            return Outcome::failed(format!("Could not write {path}: {e}"));
        }
        context.saw(&path);
        let diff = Diff { path: path.clone(), first_line: 1, removed: Vec::new(), added: lines_of(content) };
        context.created.push(path.clone());
        Outcome::done(format!("Wrote {path}."), ToolView::Diff(diff))
    }
}

/// Whether `path` is a file the repository's last commit does not hold.
/// False where there is no repository or no commit: nothing says it is new.
fn uncommitted(root: &Path, path: &str) -> bool {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .current_dir(root)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    git(&["rev-parse", "--verify", "--quiet", "HEAD"]) && !git(&["cat-file", "-e", &format!("HEAD:./{path}")])
}

fn lines_of(text: &str) -> Vec<String> {
    text.lines().map(String::from).collect()
}

fn is_documentation(path: &str) -> bool {
    let path = std::path::Path::new(path);
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    let stem = name.split('.').next().unwrap_or_default();
    (["readme", "changelog", "contributing", "license", "architecture"].contains(&stem)
        && path.extension().is_none_or(|e| e.eq_ignore_ascii_case("txt")))
        || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("rst"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_test_file_can_be_written_and_edited_but_protected_paths_cannot() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), "1\n2\n3\n").unwrap();
        let index: std::sync::Arc<dyn crate::code_index::CodeIndex> = std::sync::Arc::new(NoIndex);
        let memory = std::sync::Arc::new(std::sync::Mutex::new(crate::memory::MemoryStore::open(
            &crate::memory::MemoryDirs::for_project(tmp.path(), tmp.path()),
        )));
        let b = Builtin::new(
            tmp.path().to_path_buf(),
            vec!["src/*".into()],
            crate::config::Limits::default(),
            crate::budget::Budget::default(),
            index,
            memory,
        );
        let mut cx = CallContext::new(crate::interrupt::Interrupt::default());
        // A new test file may be written (it weakens no test); a named glob still holds.
        assert!(b.write(&serde_json::json!({"path": "tests/more.test.ts", "content": "x"}), &mut cx).ok);
        assert!(!b.write(&serde_json::json!({"path": "src/new.ts", "content": "x"}), &mut cx).ok);
        // A test file this run wrote is its own to edit.
        assert!(b.edit(&serde_json::json!({"path": "tests/more.test.ts", "old": "x", "new": "y"}), &cx).ok);
    }

    #[test]
    fn a_test_not_yet_committed_may_change_and_a_committed_or_named_one_may_not() {
        let tmp = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .current_dir(tmp.path())
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        };
        fs::create_dir_all(tmp.path().join("tests")).unwrap();
        for name in ["old", "new", "named"] {
            fs::write(tmp.path().join(format!("tests/test_{name}.py")), "assert a() == 1\n").unwrap();
        }
        git(&["init", "-q"]);
        git(&["add", "tests/test_old.py"]);
        git(&["commit", "-q", "-m", "start"]);
        let b = tester(tmp.path(), vec!["tests/test_named.py".into()]);
        let cx = CallContext::new(crate::interrupt::Interrupt::default());
        let change = |name: &str| {
            b.edit(&serde_json::json!({"path": format!("tests/test_{name}.py"), "old": "== 1", "new": "== 2"}), &cx).ok
        };
        assert!(change("new"));
        assert!(!change("old"));
        assert!(!change("named"));
    }

    #[test]
    fn an_edit_with_the_indentation_wrong_still_applies_once() {
        let text = "fn a() {\n    let x = 1;\n    x + 1\n}\n";
        let applied = apply_loosely(text, "let x = 1;\nx + 1", "let x = 2;\nx + 2").unwrap();
        assert_eq!(applied.text, "fn a() {\n    let x = 2;\n    x + 2\n}\n");
        assert_eq!(applied.line, 2);
        let deeper = apply_loosely(text, "        let x = 1;", "        let x = 3;").unwrap();
        assert_eq!(deeper.text, "fn a() {\n    let x = 3;\n    x + 1\n}\n");
        assert!(apply_loosely("a\nb\na\nb\n", "a\nb", "c").is_none(), "twice");
        assert!(apply_loosely(text, "nowhere", "x").is_none());
    }

    struct NoIndex;

    impl crate::code_index::CodeIndex for NoIndex {
        fn symbol(&self, _: &str) -> Vec<crate::code_index::Hit> {
            Vec::new()
        }
        fn usages(&self, _: &str) -> Vec<crate::code_index::Hit> {
            Vec::new()
        }
        fn implementations(&self, _: &str) -> Vec<crate::code_index::Hit> {
            Vec::new()
        }
        fn outline(&self, _: &str) -> Vec<String> {
            Vec::new()
        }
        fn search(&self, _: &str) -> Vec<crate::code_index::Hit> {
            Vec::new()
        }
    }

    #[test]
    fn paths_stay_inside_the_project() {
        assert_eq!(relative("./src/a.rs"), Ok("src/a.rs".into()));
        assert!(relative("../x").is_err());
        assert!(relative("/etc/passwd").is_err());
        assert!(relative("").is_err());
    }

    #[test]
    fn globs_match_like_fnmatch() {
        assert!(glob_match("tests/*", "tests/a/b.py"));
        assert!(glob_match("*.test.ts", "src/x.test.ts"));
        assert!(glob_match("src/check.ts", "src/check.ts"));
        assert!(glob_match("te?t_*.py", "test_x.py"));
        assert!(!glob_match("tests/*", "src/tests.rs"));
        assert!(is_protected("pkg/tests/t.rs", &[]));
        assert!(is_protected("src/check.ts", &["src/check.ts".into()]));
        assert!(!is_protected("src/money.ts", &["src/check.ts".into()]));
    }

    #[test]
    fn an_edit_needs_one_occurrence_and_knows_its_line() {
        assert_eq!(apply_edit("a\nb\nc", "b", "B"), Ok(Applied { text: "a\nB\nc".into(), line: 2 }));
        assert_eq!(apply_edit("x x", "x", "y"), Err(2));
        assert_eq!(apply_edit("x", "", "y"), Err(0));
        assert_eq!(apply_edit("Цена: 1", "1", "2").unwrap().text, "Цена: 2");
    }

    #[test]
    fn the_path_is_inferred_from_the_one_shown_file_holding_old() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.rs"), "fn a() {}").unwrap();
        fs::write(tmp.path().join("b.rs"), "fn b() {} fn b2() {}").unwrap();
        let shown = vec!["a.rs".to_string(), "b.rs".to_string()];
        assert_eq!(infer_path(tmp.path(), &shown, "fn a()"), Some("a.rs".into()));
        fs::write(tmp.path().join("c.rs"), "fn a() {}").unwrap();
        let both = vec!["a.rs".to_string(), "c.rs".to_string()];
        assert_eq!(infer_path(tmp.path(), &both, "fn a()"), None, "two files hold it");
        assert_eq!(infer_path(tmp.path(), &shown, "nowhere"), None);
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

    fn tester(root: &Path, protect: Vec<String>) -> Builtin {
        let index: std::sync::Arc<dyn crate::code_index::CodeIndex> = std::sync::Arc::new(NoIndex);
        let memory = std::sync::Arc::new(std::sync::Mutex::new(crate::memory::MemoryStore::open(
            &crate::memory::MemoryDirs::for_project(root, root),
        )));
        Builtin::new(
            root.to_path_buf(),
            protect,
            crate::config::Limits::default(),
            crate::budget::Budget::default(),
            index,
            memory,
        )
    }

    #[test]
    fn clipped_lines_are_new_evidence_when_read_later() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        let mut b = tester(tmp.path(), vec![]);
        b.budget.result_lines = 3;
        let mut cx = CallContext::new(crate::Interrupt::default());
        assert!(b.read(&serde_json::json!({"path":"a.txt","start":1,"end":4}), &mut cx).ok);
        assert_eq!(cx.new_source, Some(true));
        assert!(b.read(&serde_json::json!({"path":"a.txt","start":1,"count":2}), &mut cx).ok);
        assert_eq!(cx.new_source, Some(false));
        assert!(b.read(&serde_json::json!({"path":"a.txt","start":3,"count":2}), &mut cx).ok);
        assert_eq!(cx.new_source, Some(true), "lines hidden by the result budget have not been read");
        assert_eq!(
            visible_lines(
                "one\nvery long second line\nthree",
                crate::budget::Budget { result_chars: 10, ..b.budget },
                0
            ),
            1
        );
        assert_eq!(visible_lines("very long first line", crate::budget::Budget { result_chars: 10, ..b.budget }, 0), 0);
    }

    #[test]
    fn reads_recover_line_counts_in_end_without_moving_the_start() {
        let tmp = tempfile::tempdir().unwrap();
        let source = (1..=966).map(|n| format!("source line {n}")).collect::<Vec<_>>().join("\n");
        fs::write(tmp.path().join("team.rs"), &source).unwrap();
        let b = tester(tmp.path(), vec![]);
        for (args, first, last, recovered) in [
            (serde_json::json!({"start":190,"end":80}), 190, 269, true),
            (serde_json::json!({"start":330,"end":120}), 330, 449, true),
            (serde_json::json!({"start":190,"count":80}), 190, 269, false),
            (serde_json::json!({"start":190,"end":269}), 190, 269, false),
            (serde_json::json!({"start":190,"end":345,"count":80}), 190, 269, false),
            (serde_json::json!({"start":190,"end":80,"count":50}), 190, 239, false),
            (serde_json::json!({"start":"190","end":"345","count":"80"}), 190, 269, false),
            (serde_json::json!({"end":3,"count":2}), 1, 2, false),
            (serde_json::json!({"start":"330","end":"120"}), 330, 449, true),
            (serde_json::json!({"start":"190","count":"80"}), 190, 269, false),
            (serde_json::json!({"start":190,"end":190}), 190, 190, false),
            (serde_json::json!({"count":3}), 1, 3, false),
            (serde_json::json!({"end":3}), 1, 3, false),
        ] {
            let mut args = args;
            args["path"] = serde_json::json!("team.rs");
            let mut cx = CallContext::new(crate::Interrupt::default());
            let out = b.read(&args, &mut cx);
            assert!(out.ok, "{args}: {}", out.for_model);
            assert!(out.for_model.starts_with(&format!("Read lines {first}–{last} of 966\n")));
            assert_eq!(out.for_model.contains("interpreted as a line count"), recovered);
            let body = out.for_model.lines().filter(|line| line.starts_with("source line ")).collect::<Vec<_>>();
            let expected = (first..=last).map(|n| format!("source line {n}")).collect::<Vec<_>>();
            assert_eq!(body, expected, "{args}");
            assert_eq!(
                out.for_model.contains("`count` determines the range"),
                args.get("end").is_some() && args.get("count").is_some()
            );
            assert_eq!(cx.shown, ["team.rs"]);
        }
        assert_eq!(fs::read_to_string(tmp.path().join("team.rs")).unwrap(), source);
    }

    #[test]
    fn all_read_range_forms_obey_the_line_limit_and_eof_without_overflow() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), (1..=20).map(|n| n.to_string()).collect::<Vec<_>>().join("\n")).unwrap();
        let mut b = tester(tmp.path(), vec![]);
        b.limits.read_lines = 4;
        for (range, expected) in [
            (serde_json::json!({"start":10,"count":100}), "10\n11\n12\n13"),
            (serde_json::json!({"start":10,"end":5}), "10\n11\n12\n13"),
            (serde_json::json!({"start":10,"end":20}), "10\n11\n12\n13"),
            (serde_json::json!({"start":10}), "10\n11\n12\n13"),
            (serde_json::json!({"start":18,"count":100}), "18\n19\n20"),
            (serde_json::json!({"start":18,"end":10}), "18\n19\n20"),
            (serde_json::json!({"start":18,"end":100}), "18\n19\n20"),
            (serde_json::json!({"start":18,"count":usize::MAX}), "18\n19\n20"),
            (serde_json::json!({"start":18,"end":usize::MAX}), "18\n19\n20"),
            (serde_json::json!({"start":10,"end":11,"count":100}), "10\n11\n12\n13"),
            (serde_json::json!({"start":18,"end":1,"count":usize::MAX}), "18\n19\n20"),
        ] {
            let mut args = range;
            args["path"] = serde_json::json!("a.txt");
            let out = b.read(&args, &mut CallContext::new(crate::Interrupt::default()));
            assert!(out.ok, "{args}: {}", out.for_model);
            let body =
                out.for_model.lines().filter(|line| line.parse::<usize>().is_ok()).collect::<Vec<_>>().join("\n");
            assert_eq!(body, expected, "{args}");
        }
    }

    #[test]
    fn invalid_read_arguments_do_not_mark_the_file_as_seen() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), "a\nb\nc\n").unwrap();
        let b = tester(tmp.path(), vec![]);
        for range in [
            serde_json::json!({"start":0}),
            serde_json::json!({"end":0}),
            serde_json::json!({"count":0}),
            serde_json::json!({"count":-1}),
            serde_json::json!({"start":"bad"}),
            serde_json::json!({"end":1.5}),
            serde_json::json!({"start":4}),
            serde_json::json!({"start":usize::MAX}),
        ] {
            let mut args = range;
            args["path"] = serde_json::json!("a.txt");
            let mut cx = CallContext::new(crate::Interrupt::default());
            let out = b.read(&args, &mut cx);
            assert!(!out.ok, "{args}");
            assert!(cx.shown.is_empty(), "{args}");
        }
    }

    #[test]
    fn a_read_without_range_arguments_still_returns_small_files_or_an_outline() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), "a\nb\nc\n").unwrap();
        let mut b = tester(tmp.path(), vec![]);
        let mut cx = CallContext::new(crate::Interrupt::default());
        let out = b.read(&serde_json::json!({"path":"a.txt"}), &mut cx);
        assert!(out.ok);
        assert_eq!(out.for_model, "a\nb\nc\n");
        assert_eq!(cx.shown, ["a.txt"]);
        b.limits.whole_file_lines = 2;
        let mut cx = CallContext::new(crate::Interrupt::default());
        let out = b.read(&serde_json::json!({"path":"a.txt"}), &mut cx);
        assert!(out.ok && out.for_model.contains("symbols") && out.for_model.contains("count"));
        assert!(cx.shown.is_empty());
    }

    #[test]
    fn a_test_file_may_grow_but_its_tests_never_change() {
        let original = "import unittest\nfrom shop import a\n\nclass T(unittest.TestCase):\n    def test_one(self):\n        self.assertEqual(a(1), 1)\n\n    def test_two(self):\n        self.assertEqual(a(2), 2)\n";
        let cases: &[(&str, &str, &str, bool)] = &[
            (
                "append at the end",
                "        self.assertEqual(a(2), 2)\n",
                "        self.assertEqual(a(2), 2)\n\n    def test_three(self):\n        self.assertEqual(a(3), 3)\n",
                true,
            ),
            (
                "insert in the middle",
                "    def test_two(self):\n",
                "    def test_mid(self):\n        self.assertTrue(a(0) == 0)\n\n    def test_two(self):\n",
                true,
            ),
            ("an import at the top", "import unittest\n", "import unittest\nimport math\n", true),
            ("change an assertion", "self.assertEqual(a(1), 1)", "self.assertEqual(a(1), 2)", false),
            ("delete a test", "\n    def test_two(self):\n        self.assertEqual(a(2), 2)\n", "\n", false),
            (
                "reorder two tests",
                "    def test_one(self):\n        self.assertEqual(a(1), 1)\n\n    def test_two(self):\n        self.assertEqual(a(2), 2)\n",
                "    def test_two(self):\n        self.assertEqual(a(2), 2)\n\n    def test_one(self):\n        self.assertEqual(a(1), 1)\n",
                false,
            ),
            (
                "whitespace of a line",
                "        self.assertEqual(a(1), 1)\n",
                "        self.assertEqual(a(1),  1)\n",
                false,
            ),
        ];
        for (what, old, new, allowed) in cases {
            let tmp = tempfile::tempdir().unwrap();
            fs::create_dir_all(tmp.path().join("tests")).unwrap();
            fs::write(tmp.path().join("tests/test_a.py"), original).unwrap();
            let b = tester(tmp.path(), Vec::new());
            let cx = CallContext::new(crate::interrupt::Interrupt::default());
            let out = b.edit(&serde_json::json!({"path": "tests/test_a.py", "old": old, "new": new}), &cx);
            let now = fs::read_to_string(tmp.path().join("tests/test_a.py")).unwrap();
            assert_eq!(out.ok, *allowed, "{what}: {}", out.for_model);
            if *allowed {
                assert_ne!(now, original, "{what}");
            } else {
                assert_eq!(now, original, "{what}: nothing written");
                assert!(
                    out.for_model.contains("you may add tests to tests/test_a.py, not change existing ones"),
                    "{what}: {}",
                    out.for_model
                );
            }
        }
        // A file a --protect glob names stays whole, additions too.
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("tests")).unwrap();
        fs::write(tmp.path().join("tests/test_a.py"), original).unwrap();
        let b = tester(tmp.path(), vec!["tests/*".into()]);
        let cx = CallContext::new(crate::interrupt::Interrupt::default());
        let out = b.edit(&serde_json::json!({"path": "tests/test_a.py", "old": "import unittest\n", "new": "import unittest\nimport math\n"}), &cx);
        assert!(!out.ok);
        assert_eq!(fs::read_to_string(tmp.path().join("tests/test_a.py")).unwrap(), original);
    }

    #[test]
    fn an_edit_that_misses_shows_the_file_where_it_meant() {
        let tmp = tempfile::tempdir().unwrap();
        let text: String = (1..=40)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("line 20", "    total = price * qty");
        fs::write(tmp.path().join("a.py"), &text).unwrap();
        let b = tester(tmp.path(), Vec::new());
        let cx = CallContext::new(crate::interrupt::Interrupt::default());
        let out = b.edit(&serde_json::json!({"path": "a.py", "old": "total = price * quantity", "new": "x"}), &cx);
        assert!(!out.ok);
        assert!(out.for_model.contains("20 |     total = price * qty"), "{}", out.for_model);
        assert!(!out.for_model.contains(" 2 | line 2\n"), "only around the place: {}", out.for_model);
    }
}
