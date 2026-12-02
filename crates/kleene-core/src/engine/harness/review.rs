//! The review's harness steps: the changes to review, then what they touch.

use super::{check, context, diff, search};
use crate::engine::{Engine, Run, Stop};
use crate::events::Event;
use crate::process;
use crate::tools::ToolView;
use regex::Regex;
use std::sync::LazyLock;
use std::time::Duration;

const GIT_TIMEOUT: Duration = Duration::from_secs(60);
const MOST_SYMBOLS: usize = 8;
const MOST_CALLERS: usize = 5;
const MOST_CALLEES: usize = 6;
const MOST_NEEDS: usize = 4;

static AGAINST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bagainst\s+([\w./@^~-]+)").expect("valid regex"));

/// The base a task names (`… against <ref>`), if any.
pub fn named_base(task: &str) -> Option<String> {
    AGAINST.captures(task).map(|c| c[1].trim_end_matches('.').to_string())
}

/// The files a unit's task limits it to (`Files: a, b`).
pub fn only_files(task: &str) -> Option<Vec<String>> {
    task.lines()
        .find_map(|l| l.strip_prefix("Files:"))
        .map(|rest| rest.split(',').map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).collect())
}

impl Engine<'_> {
    fn git(&self, args: &[&str]) -> Option<String> {
        let out = process::run(process::program("git", args, &self.config.root), GIT_TIMEOUT, self.interrupt).ok()?;
        out.success().then_some(out.text)
    }

    /// The repository's default branch, else `main`.
    fn default_branch(&self) -> String {
        self.git(&["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "main".into())
    }

    pub(super) fn gather_diff(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        if self.config.check.is_some() {
            self.check(run)?;
        }
        self.emit(run, Event::ToolStarted { title: "Diff".into() });
        let uncommitted = self.git(&["diff", "-U5", "HEAD"]).unwrap_or_default();
        let (what, text) = if uncommitted.trim().is_empty() {
            let base = named_base(&run.task).unwrap_or_else(|| self.default_branch());
            let range = format!("{base}...HEAD");
            let text = self.git(&["diff", "-U5", &range]).unwrap_or_default();
            (format!("the branch against {base}"), text)
        } else {
            ("the uncommitted changes".to_string(), uncommitted)
        };
        let mut files = diff::parse(&text);
        // A new module is absent from git diff until staged; review it as an
        // addition without staging or changing the user's index.
        if let Some(untracked) = self.git(&["ls-files", "--others", "--exclude-standard", "-z"]) {
            for path in untracked.split('\0').filter(|p| !p.is_empty()) {
                if crate::artifacts::snapshot::generated_path(path) || files.iter().any(|f| f.path == path) {
                    continue;
                }
                let Ok((_, full)) = crate::workspace::paths::contained(&self.config.root, path) else {
                    continue;
                };
                let Ok(meta) = std::fs::metadata(&full) else {
                    continue;
                };
                if !meta.is_file() || meta.len() > self.config.limits.max_file_bytes {
                    continue;
                }
                let Ok(source) = std::fs::read_to_string(full) else {
                    continue;
                };
                let lines = source.lines().count() as u64;
                files.push(diff::FileDiff {
                    path: path.into(),
                    header: format!("diff --git a/{path} b/{path}\nnew file\n"),
                    hunks: vec![diff::Hunk {
                        start: 1,
                        len: lines,
                        text: format!(
                            "@@ -0,0 +1,{lines} @@\n{}",
                            source.lines().fold(String::new(), |mut out, line| {
                                out.push('+');
                                out.push_str(line);
                                out.push('\n');
                                out
                            })
                        ),
                    }],
                });
            }
        }

        if let Some(only) = only_files(&run.task) {
            files.retain(|f| only.contains(&f.path));
        }
        if files.iter().all(|f| f.hunks.is_empty()) {
            run.facts.set("diff.empty");
            let view = ToolView::Summary(format!("nothing to review in {what}"));
            self.emit(run, Event::ToolFinished { title: "Diff".into(), ok: true, view });
            run.summary = Some(format!("No changes to review in {what}."));
            return Ok(());
        }
        let (shown, left_out) = diff::select(&files, self.source_chars());
        let (added, removed) = diff::counts(&files);
        let mut message = format!(
            "Task: {}\n\nReview {what}: {} files, +{added} -{removed}.\n\n```diff\n{}```",
            run.task,
            files.len(),
            diff::render(&shown)
        );
        if !left_out.is_empty() {
            message.push_str(&format!("\n\nLeft out for space (read them if they matter): {}", left_out.join(", ")));
        }
        if let Some(c) = run.last_check.as_ref().filter(|c| !c.passes) {
            message.push_str(&format!("\n\nThe check fails:\n```\n{}\n```", check::digest(&c.output)));
        }
        let hunks: usize = shown.iter().map(|f| f.hunks.len()).sum();
        let summary = format!("{} files, {hunks} hunks shown, {} files cut", files.len(), left_out.len());
        self.emit(
            run,
            Event::ToolFinished { title: format!("Diff({what})"), ok: true, view: ToolView::Summary(summary) },
        );
        for file in &shown {
            run.context.saw(&file.path);
        }
        run.diff = shown;
        run.draft = Some(message);
        Ok(())
    }

    pub(super) fn gather_context(&mut self, run: &mut Run<'_>) {
        self.emit(run, Event::ToolStarted { title: "Context".into() });
        let mut pack = Pack { parts: Vec::new(), room: self.source_chars() / 2 };
        let mut touched = Vec::new();
        for file in &run.diff {
            let symbols = diff::outline_symbols(&self.index.outline(&file.path));
            let changed = diff::changed(&symbols, &file.hunks);
            self.add_file(&mut pack, &file.path, &changed);
            touched.extend(changed.into_iter().take(MOST_SYMBOLS).map(|s| (file.path.clone(), s)));
        }
        for (path, s) in &touched {
            let callers: Vec<String> = self
                .index
                .usages(&s.name)
                .into_iter()
                .filter(|h| !(h.path == *path && h.line == s.line))
                .take(MOST_CALLERS)
                .map(|h| h.describe())
                .collect();
            if !callers.is_empty() {
                pack.add(format!("Where `{}` is used:\n{}", s.name, callers.join("\n")));
            }
        }
        let shown: Vec<String> = run.diff.iter().map(|f| f.path.clone()).collect();
        for name in diff::called_in_added(&run.diff).into_iter().take(MOST_CALLEES) {
            for hit in self.index.symbol(&name).into_iter().filter(|h| !shown.contains(&h.path)).take(1) {
                if let Some(part) = numbered_definition(&self.config.root, &hit.path, hit.line) {
                    pack.add(part);
                }
            }
        }
        for part in literal_usages(&self.config.root, &run.diff) {
            pack.add(part);
        }
        let names: Vec<&str> = touched.iter().map(|(_, s)| s.name.as_str()).collect();
        if !pack.parts.is_empty() {
            let block = format!(
                "\n\nThe code the changes touch, as it is now (lines numbered). This is everything the review needs; \
                 look things up only if a finding depends on code not shown.\n\n{}",
                pack.parts.join("\n\n")
            );
            run.draft.get_or_insert_with(String::new).push_str(&block);
        }
        let found = if names.is_empty() { "nothing indexed".to_string() } else { names.join(", ") };
        self.emit(run, Event::ToolFinished { title: "Context".into(), ok: true, view: ToolView::Summary(found) });
    }

    /// A changed file: whole when small, else its outline and the changed definitions.
    fn add_file(&self, pack: &mut Pack, path: &str, changed: &[diff::Symbol]) {
        let Ok(text) = std::fs::read_to_string(self.config.root.join(path)) else { return };
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() <= self.config.limits.whole_file_lines {
            pack.add(format!("### {path} (whole file)\n```\n{}\n```", numbered(&lines, 0, lines.len())));
            return;
        }
        pack.add(format!("### {path} outline\n{}", self.index.outline(path).join("\n")));
        for s in changed {
            if let Some(part) = numbered_definition(&self.config.root, path, s.line) {
                pack.add(part);
            }
        }
    }

    /// Answers the model's `Need:` lines: a path (with an optional line
    /// range) is read, a name is looked up and its definition shown.
    pub(super) fn fetch_needs(&mut self, run: &mut Run<'_>) {
        let needs = needs_of(run.conversation.last_answer().unwrap_or_default());
        self.emit(run, Event::ToolStarted { title: format!("Fetch({})", needs.join(", ")) });
        let mut pack = Pack { parts: Vec::new(), room: self.source_chars() / 2 };
        for need in &needs {
            pack.add(self.fetch(need));
        }
        run.draft =
            Some(format!("Here is what you asked for:\n\n{}\n\nNow write the review.", pack.parts.join("\n\n")));
        let view = ToolView::Summary(format!("{} fetched", needs.len()));
        self.emit(run, Event::ToolFinished { title: "Fetch".into(), ok: true, view });
    }

    fn fetch(&self, need: &str) -> String {
        resolve_need(&self.config.root, need, self.index, self.config.limits.read_lines)
    }
}

/// Keys of added table entries searched for, and matches shown for each.
const MOST_KEYS: usize = 8;
const MATCHES_PER_KEY: usize = 6;
const CONFIG: &[&str] = &[".json", ".yaml", ".yml", ".toml", ".ini", ".env", ".properties"];

/// The key of an added line that looks like data: a table entry or a map
/// entry that starts with a string (`("Send …", "…"),`, `"key": …`), or a
/// key in a configuration file (`name = …`, `name: …`). `None` for code.
fn data_key(path: &str, line: &str) -> Option<String> {
    let t = line.trim_start();
    let opened = t.trim_start_matches(['(', '[', '{', ' ']);
    if let Some(quote) = opened.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let rest = &opened[1..];
        let mut key = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    key.push(c);
                    key.extend(chars.next());
                }
                c if c == quote => return (key.chars().filter(|c| c.is_alphabetic()).count() >= 3).then_some(key),
                c => key.push(c),
            }
        }
        return None;
    }
    if CONFIG.iter().any(|e| path.ends_with(e)) {
        let key = t.split([':', '=']).next()?.trim().trim_matches(['"', '\'']);
        return (key.len() >= 3 && key.chars().all(|c| c.is_alphanumeric() || "_-.".contains(c)))
            .then(|| key.to_string());
    }
    None
}

/// For each added table entry or configuration key, where its key is used
/// elsewhere, by an exact text search: so a review sees that a new
/// translation's English is used, without a `Need:` round.
pub fn literal_usages(root: &std::path::Path, files: &[diff::FileDiff]) -> Vec<String> {
    let mut keys: Vec<(String, String)> = Vec::new();
    for file in files {
        for hunk in &file.hunks {
            for line in hunk.text.lines().filter_map(|l| l.strip_prefix('+')) {
                if let Some(key) = data_key(&file.path, line)
                    && !keys.iter().any(|(_, k)| *k == key)
                {
                    keys.push((file.path.clone(), key));
                }
            }
        }
    }
    keys.into_iter()
        .take(MOST_KEYS)
        .map(|(path, key)| {
            let found: Vec<String> = search::text(root, &key, MATCHES_PER_KEY + 4)
                .into_iter()
                .filter(|m| m.path != path)
                .take(MATCHES_PER_KEY)
                .map(|m| format!("{}:{}: {}", m.path, m.line, m.text))
                .collect();
            if found.is_empty() {
                format!("Text search for `{key}` (added in {path}) outside {path}: no match for this exact text in tracked files.")
            } else {
                format!("Where `{key}` (added in {path}) is used, by text search:\n{}", found.join("\n"))
            }
        })
        .collect()
}

static CITED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:bug|risk|nit)(?:\*\*)?\s*`([^`:]+):\d+").expect("valid regex"));

/// The files a review's findings cite that it was not shown: neither in
/// `shown` (the diff and the context) nor anywhere in the conversation.
pub fn uncited(answer: &str, shown: &[String], conversation: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in CITED.captures_iter(answer) {
        let path = c[1].trim().trim_start_matches("./").to_string();
        if !shown.contains(&path) && !conversation.contains(&format!("### {path}")) && !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

/// Lines of a text search shown for one `Need:`.
const MOST_MATCHES: usize = 20;

static IDENTIFIER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][\w]*(::[A-Za-z_][\w]*)*$").expect("valid regex"));

/// What a `Need:` gets: a path (with an optional line range) is read; a
/// plain name is looked up in the code index and, when it defines nothing,
/// searched as text; anything else (a quoted string, a message, a key) is
/// searched as text. It always says which search ran, and calls something
/// absent only when every search came up empty.
pub fn resolve_need(
    root: &std::path::Path,
    need: &str,
    index: &dyn crate::code_index::CodeIndex,
    read_lines: usize,
) -> String {
    let need = need.trim().trim_matches('`');
    let (path, range) = need.split_once(':').map_or((need, None), |(p, r)| (p, Some(r)));
    let full = root.join(path.trim());
    if !path.trim().is_empty()
        && full.is_file()
        && crate::workspace::paths::contained(root, path.trim()).is_ok()
        && let Ok(text) = std::fs::read_to_string(&full)
    {
        let lines: Vec<&str> = text.lines().collect();
        let (from, to) = range
            .and_then(|r| {
                let (a, b) = r.split_once('-').unwrap_or((r, r));
                Some((a.trim().parse::<usize>().ok()?.saturating_sub(1), b.trim().parse::<usize>().ok()?))
            })
            .unwrap_or((0, lines.len()));
        let to = to.min(lines.len()).min(from + read_lines);
        return format!("### {path}\n```\n{}\n```", numbered(&lines, from, to));
    }
    let literal = need.trim_matches(|c| c == '"' || c == '\'');
    let mut said = String::new();
    if IDENTIFIER.is_match(need) {
        let name = need.rsplit("::").next().unwrap_or(need);
        let parts: Vec<String> =
            index.symbol(name).iter().take(2).filter_map(|h| numbered_definition(root, &h.path, h.line)).collect();
        if !parts.is_empty() {
            return parts.join("\n\n");
        }
        said = format!("No symbol named `{name}` in the code index; ");
    }
    let matches = search::text(root, literal, MOST_MATCHES);
    if matches.is_empty() {
        return format!("{said}text search for `{literal}`: no match for this exact text in tracked files.");
    }
    let lines: Vec<String> = matches.iter().map(|m| format!("{}:{}: {}", m.path, m.line, m.text)).collect();
    let more = if matches.len() == MOST_MATCHES { " (the first ones)" } else { "" };
    format!("{said}text search for `{literal}`: {} matches{more}\n{}", matches.len(), lines.join("\n"))
}

/// Parts of a message, as many as fit its room.
struct Pack {
    parts: Vec<String>,
    room: usize,
}

impl Pack {
    fn add(&mut self, part: String) {
        if part.len() <= self.room && !self.parts.contains(&part) {
            self.room -= part.len();
            self.parts.push(part);
        }
    }
}

/// Lines `from..to` (0-based) with their 1-based numbers.
fn numbered(lines: &[&str], from: usize, to: usize) -> String {
    let width = to.to_string().len();
    (from..to.min(lines.len())).map(|i| format!("{:>width$} | {}", i + 1, lines[i])).collect::<Vec<_>>().join("\n")
}

fn numbered_definition(root: &std::path::Path, path: &str, line: u64) -> Option<String> {
    let text = std::fs::read_to_string(root.join(path)).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    let (first, end) = context::definition_span(&lines, line)?;
    Some(format!("### {path}:{line}\n```\n{}\n```", numbered(&lines, first, end)))
}

static NEED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*Need:\s*(.+?)\s*$").expect("valid regex"));

/// What a reply asks the harness to fetch: its `Need:` lines.
pub fn needs_of(answer: &str) -> Vec<String> {
    NEED.captures_iter(answer).map(|c| c[1].trim_matches('`').to_string()).take(MOST_NEEDS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_may_name_its_base() {
        assert_eq!(named_base("Review the changes against origin/main."), Some("origin/main".into()));
        assert_eq!(named_base("Review my work"), None);
    }

    #[test]
    fn need_lines_are_read_and_numbers_line_up() {
        assert_eq!(needs_of("Looks risky.\nNeed: `discounted`\nNeed: src/a.rs:3-9\n"), ["discounted", "src/a.rs:3-9"]);
        assert!(needs_of("No findings.\nOutcome: done").is_empty());
        assert_eq!(numbered(&["a", "b", "c"], 1, 3), "2 | b\n3 | c");
    }

    struct NoSymbols;

    impl crate::code_index::CodeIndex for NoSymbols {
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
    fn a_needed_string_is_found_where_it_is_used() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::write(
            tmp.path().join("src/changes.rs"),
            "fn a() {\n    say(language, \"Send the answers to {name}\");\n}\n",
        )
        .unwrap();
        let said = resolve_need(tmp.path(), "\"Send the answers to {name}\"", &NoSymbols, 200);
        assert!(said.contains("src/changes.rs:2"), "{said}");
        assert!(said.contains("text search"), "{said}");
        // A name the index does not know is searched as text too.
        let said = resolve_need(tmp.path(), "say", &NoSymbols, 200);
        assert!(said.contains("No symbol named `say`") && said.contains("src/changes.rs:2"), "{said}");
        // Absent only once both searches came up empty, and said so exactly.
        let said = resolve_need(tmp.path(), "\"Nowhere at all\"", &NoSymbols, 200);
        assert!(said.contains("no match for this exact text in tracked files"), "{said}");
    }

    #[test]
    fn an_added_table_entry_is_shown_where_its_key_is_used() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::write(
            tmp.path().join("src/changes.rs"),
            "fn a() {\n    say(language, \"Send the answers to {name}\");\n}\n",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("src/i18n.rs"),
            "const T: &[(&str, &str)] = &[\n    (\"Send the answers to {name}\", \"Отправьте ответы {name}\"),\n];\n",
        )
        .unwrap();
        let diff = "diff --git a/src/i18n.rs b/src/i18n.rs\n--- a/src/i18n.rs\n+++ b/src/i18n.rs\n@@ -1,2 +1,3 @@\n const T: &[(&str, &str)] = &[\n+    (\"Send the answers to {name}\", \"Отправьте ответы {name}\"),\n ];\n";
        let files = diff::parse(diff);
        let parts = literal_usages(tmp.path(), &files);
        assert_eq!(parts.len(), 1, "{parts:?}");
        assert!(
            parts[0].contains("Send the answers to {name}") && parts[0].contains("src/changes.rs:2"),
            "{}",
            parts[0]
        );
        assert!(!parts[0].contains("src/i18n.rs:2"), "the changed line itself is not a use: {}", parts[0]);
        // Code that only mentions a string is no table.
        let code = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-x\n+    println!(\"hello there\");\n";
        assert!(literal_usages(tmp.path(), &diff::parse(code)).is_empty());
    }

    #[test]
    fn a_finding_must_cite_code_the_review_was_shown() {
        let answer = "- **bug** `src/a.rs:3` — wrong sign\n- **risk** `src/elsewhere.rs:9` — presumably breaks\n";
        assert_eq!(uncited(answer, &["src/a.rs".into()], ""), ["src/elsewhere.rs"]);
        assert!(uncited(answer, &["src/a.rs".into()], "### src/elsewhere.rs\n```").is_empty(), "fetched counts");
        assert!(uncited("No findings.", &[], "").is_empty());
        assert_eq!(uncited("bug `missing.rs:1` Wrong sign.", &[], ""), ["missing.rs"]);
        assert_eq!(uncited("1. risk `missing.rs:1` Wrong sign.", &[], ""), ["missing.rs"]);
    }
}
