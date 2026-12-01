//! The chat context: what a person's message names — files and symbols —
//! resolved before the first model call, to save the "go find it" turns.

use crate::code_index::CodeIndex;
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

const MOST_SYMBOLS: usize = 8;
/// Files suggested by their words where the message names none.
const LOCATED: usize = 3;
const HITS_PER_SYMBOL: usize = 3;
const WHOLE_FILE_CHARS: usize = 6_000;
/// Definitions shown with their source, and how many lines of it.
const SNIPPETS: usize = 3;
const SNIPPET_LINES: usize = 30;

static PATHLIKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w./-]+\.[A-Za-z0-9]{1,5}\b").expect("valid regex"));
static IDENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"@([A-Za-z_][\w:]*)\b|`([A-Za-z_][\w:.]*)`|\b([A-Z][a-z0-9]+(?:[A-Z][a-z0-9]*)+|[a-z][a-z0-9]*(?:_[a-z0-9]+)+|[A-Za-z_]\w*::\w+)\b|\b([A-Za-z_]\w{2,})\(")
        .expect("valid regex")
});

/// Verbs a message starts with when it asks for files to change.
const CHANGE_VERBS: &[&str] = &[
    "add",
    "change",
    "convert",
    "create",
    "delete",
    "edit",
    "extract",
    "fix",
    "implement",
    "make",
    "move",
    "refactor",
    "remove",
    "rename",
    "replace",
    "rewrite",
    "update",
    "write",
    "добавь",
    "измени",
    "исправь",
    "напиши",
    "перепиши",
    "переименуй",
    "реализуй",
    "сделай",
    "создай",
    "удали",
    "вынеси",
    "замени",
    "обнови",
    "почини",
];

/// Whether a message asks for a change rather than an answer: it starts
/// (after an optional "please") with a verb of changing.
pub fn asks_for_change(text: &str) -> bool {
    let words: Vec<String> = text
        .split_whitespace()
        .take(2)
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .collect();
    let first = match words.first().map(String::as_str) {
        Some("please" | "пожалуйста") => words.get(1),
        _ => words.first(),
    };
    first.is_some_and(|w| CHANGE_VERBS.contains(&w.as_str()))
}

/// What the model is told when it must edit now: where, by the task's own
/// words first, else by what it has read; and with which tool.
pub fn target_note(named: &[String], read: &[String], names: &[String]) -> String {
    let files: Vec<&String> =
        if named.is_empty() { read.iter().rev().take(3).collect() } else { named.iter().collect() };
    let mut text = String::from("Stop reading and make the change now.");
    if !files.is_empty() {
        let list: Vec<String> = files.iter().map(|f| format!("`{f}`")).collect();
        let what = if named.is_empty() { "You have read" } else { "The task names" };
        text.push_str(&format!(" {what} {}.", list.join(", ")));
    }
    if !names.is_empty() {
        let list: Vec<String> = names.iter().take(4).map(|n| format!("`{n}`")).collect();
        text.push_str(&format!(" It is about {}.", list.join(", ")));
    }
    text.push_str(" Call `edit` with text copied exactly from a file you have seen, or `write` for a new file.");
    text
}

/// Words of a request for an operation on the project rather than a change
/// of its code: version control, building, running, installing, cleaning.
const OPERATION_WORDS: &[&str] = &[
    "git",
    "merge",
    "pull",
    "rebase",
    "fetch",
    "push",
    "commit",
    "stash",
    "checkout",
    "cherry-pick",
    "revert",
    "deploy",
    "install",
    "uninstall",
    "build",
    "compile",
    "run",
    "start",
    "restart",
    "stop",
    "discard",
    "gitignore",
    "смерж",
    "слей",
    "подтяни",
    "запушь",
    "закоммить",
    "откати",
    "запусти",
    "перезапусти",
    "останови",
    "собери",
    "установи",
    "разверни",
    "задеплой",
    "выкати",
];
/// What an update is of when it is an operation: a branch, a remote.
const OPERATION_OBJECTS: &[&str] =
    &["main", "master", "origin", "branch", "upstream", "latest", "ветк", "последн", "удалённ"];

/// Whether a message asks for an operation (git, a build, a run, an install,
/// cleaning the working tree) rather than a change of code or an answer:
/// one of the operation words, or an update of a branch or a remote.
pub fn asks_for_operation(text: &str) -> bool {
    // Code the message names (`backticked`, snake_case) is not its request.
    let prose: String = text.split('`').step_by(2).collect::<Vec<_>>().join(" ");
    let lower = prose.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .filter(|w| !w.is_empty() && !w.contains('_'))
        .collect();
    let has = |stem: &str| words.iter().any(|w| w.starts_with(stem));
    if OPERATION_WORDS.iter().any(|w| has(w)) || lower.contains(".gitignore") {
        return true;
    }
    let updates = ["update", "upgrade", "sync", "обнови", "синхрониз"].iter().any(|w| has(w));
    let discards = ["удали изменения", "отмени изменения", "сбрось изменения", "выкинь изменения"]
        .iter()
        .any(|p| lower.contains(p));
    discards || (updates && OPERATION_OBJECTS.iter().any(|o| has(o)))
}

/// Phrases of a request to enumerate.
const AUDIT_PHRASES: &[&str] = &[
    "find all",
    "find every",
    "list all",
    "list every",
    "every place",
    "all places",
    "check everywhere",
    "all the places",
    "all occurrences",
    "each place",
    "найди все",
    "найти все",
    "перечисли",
    "проверь везде",
    "везде, где",
    "везде где",
    "все места",
    "все вхождения",
    "каждое место",
];

/// Whether a message asks to enumerate — find all, list every, check
/// everywhere — rather than to change one thing or answer one question.
pub fn asks_for_audit(text: &str) -> bool {
    let lower = text.to_lowercase();
    AUDIT_PHRASES.iter().any(|p| lower.contains(p))
}

/// The files and identifiers a message names.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Mentions {
    pub paths: Vec<String>,
    pub names: Vec<String>,
}

pub fn mentions(root: &Path, text: &str) -> Mentions {
    let mut m = Mentions::default();
    let mut spans = Vec::new();
    for found in PATHLIKE.find_iter(text) {
        let path = found.as_str().trim_start_matches("./").to_string();
        if root.join(&path).is_file() {
            spans.push(found.range());
            if !m.paths.contains(&path) {
                m.paths.push(path);
            }
        }
    }
    for c in IDENT.captures_iter(text) {
        let Some(raw) = (1..=4).find_map(|i| c.get(i)) else { continue };
        let name = raw.as_str().rsplit([':', '.']).next().unwrap_or_default().to_string();
        // A word that is part of a path the text names is not a name of its own.
        let is_path = spans.iter().any(|s| s.start <= raw.start() && raw.end() <= s.end);
        if name.len() > 2 && !is_path && !m.names.contains(&name) {
            m.names.push(name);
        }
    }
    m
}

/// The context block for a message, and the files shown in it whole.
pub fn attach(root: &Path, text: &str, index: &dyn CodeIndex, whole_lines: usize) -> (String, Vec<String>) {
    attach_with(&crate::languages::Registry::default(), root, text, index, whole_lines)
}

pub fn attach_with(
    languages: &crate::languages::Registry,
    root: &Path,
    text: &str,
    index: &dyn CodeIndex,
    whole_lines: usize,
) -> (String, Vec<String>) {
    let m = mentions(root, text);
    let mut parts = Vec::new();
    let mut whole = Vec::new();
    for path in &m.paths {
        let content = std::fs::read_to_string(root.join(path)).unwrap_or_default();
        if content.lines().count() <= whole_lines && content.len() <= WHOLE_FILE_CHARS {
            parts.push(format!("### {path}\n```\n{}\n```", content.trim_end()));
            whole.push(path.clone());
        } else {
            let outline = index.outline(path).join("\n");
            parts.push(format!("### {path} ({} lines; outline)\n{outline}", content.lines().count()));
        }
    }
    let hits: Vec<_> =
        m.names.iter().take(MOST_SYMBOLS).flat_map(|n| index.symbol(n).into_iter().take(HITS_PER_SYMBOL)).collect();
    if !hits.is_empty() {
        let listed: Vec<String> = hits.iter().map(crate::code_index::Hit::describe).collect();
        parts.push(format!("Definitions of what the message names:\n{}", listed.join("\n")));
    }
    for hit in hits.iter().filter(|h| !whole.contains(&h.path)).take(SNIPPETS) {
        if let Some(snippet) = snippet(root, &hit.path, hit.line) {
            parts.push(snippet);
        }
    }
    if m.paths.is_empty() && asks_for_change(text) && !asks_for_operation(text) {
        let files = crate::code_index::project_files(root);
        let located = super::locate::locate_with(languages, root, &files, text, LOCATED);
        if !located.is_empty() {
            let mut block = String::from("Files most related to the message (their symbols):");
            for path in &located {
                let outline = index.outline(path);
                let lines = if outline.is_empty() { "(no symbols indexed)".into() } else { outline.join("\n") };
                block.push_str(&format!("\n### {path}\n{lines}"));
            }
            parts.push(block);
        }
    }
    if parts.is_empty() {
        return (String::new(), whole);
    }
    (format!("<context>\n{}\n</context>", parts.join("\n\n")), whole)
}

/// The source at a definition: from its line, at most `SNIPPET_LINES`,
/// ending where the next top-level item starts.
pub fn snippet(root: &Path, path: &str, line: u64) -> Option<String> {
    let text = std::fs::read_to_string(root.join(path)).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    let (first, end) = definition_span(&lines, line)?;
    Some(format!("### {path}:{line}\n```\n{}\n```", lines[first..end].join("\n").trim_end()))
}

/// The lines of the definition at the 1-based `line`: its doc comments and
/// attributes, then up to `SNIPPET_LINES`, ending where the next item starts.
/// Returned as a 0-based half-open range.
pub fn definition_span(lines: &[&str], line: u64) -> Option<(usize, usize)> {
    let at = usize::try_from(line).ok()?.checked_sub(1)?;
    if at >= lines.len() {
        return None;
    }
    let first = (0..at).rev().take_while(|&i| is_preamble(lines[i])).last().unwrap_or(at);
    let mut end = (at + SNIPPET_LINES).min(lines.len());
    if let Some(next) = (at + 1..end).find(|&i| starts_item(lines[i])) {
        end = next;
    }
    Some((first, end))
}

/// The language a message is written in, when it is not English: told to the
/// model next to the message, since a small model drifts into English.
pub fn language(text: &str) -> Option<&'static str> {
    let prose: String = text.split('`').step_by(2).collect();
    let letters = prose.chars().filter(|c| c.is_alphabetic()).count();
    let cyrillic = prose.chars().filter(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё')).count();
    (letters > 0 && cyrillic * 2 >= letters).then_some("Russian")
}

/// Doc comments and attributes that belong to the definition below them.
fn is_preamble(line: &str) -> bool {
    let t = line.trim_start();
    ["///", "//!", "#[", "@", "/**", " *", "*", "#"].iter().any(|p| t.starts_with(p)) && !t.is_empty()
}

/// A line at the left margin that starts something new (not a closing brace).
fn starts_item(line: &str) -> bool {
    line.chars().next().is_some_and(|c| !c.is_whitespace() && c != '}' && c != ')' && c != ']')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_existing_paths_and_identifiers() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("src")).unwrap();
        std::fs::write(tmp.path().join("src/cart.rs"), "fn total() {}").unwrap();
        let m = mentions(tmp.path(), "Почини `total` в src/cart.rs и CartLine, parse_duration() и missing.rs");
        assert_eq!(m.paths, ["src/cart.rs"]);
        assert_eq!(m.names, ["total", "CartLine", "parse_duration"]);
        let at = mentions(tmp.path(), "see @src/cart.rs and @discounted please");
        assert_eq!(at.paths, ["src/cart.rs"]);
        assert_eq!(at.names, ["discounted"]);
    }

    #[test]
    fn russian_messages_are_told_apart() {
        assert_eq!(language("Что делает функция `discounted_price_in_cents`?"), Some("Russian"));
        assert_eq!(language("What does `ПРИВЕТ` do?"), None);
        assert_eq!(language("123"), None);
    }

    #[test]
    fn a_snippet_ends_where_the_next_item_starts() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.rs"), "/// doc\npub fn a() {\n    1\n}\n\npub fn b() {}\n").unwrap();
        assert_eq!(snippet(tmp.path(), "a.rs", 2).unwrap(), "### a.rs:2\n```\n/// doc\npub fn a() {\n    1\n}\n```");
        assert_eq!(snippet(tmp.path(), "a.rs", 99), None);
    }

    #[test]
    fn a_message_that_starts_with_a_verb_of_changing_asks_for_a_change() {
        assert!(asks_for_change("Write tests for `parse` in `tests/a.rs`."));
        assert!(asks_for_change("Please fix the tea price"));
        assert!(asks_for_change("Исправь цену чая"));
        assert!(!asks_for_change("What does `parse` do?"));
        assert!(!asks_for_change("Where is the price made?"));
        assert!(!asks_for_change(""));
    }

    #[test]
    fn the_target_names_the_task_s_files_first_then_what_was_read() {
        let note = target_note(&["tests/a.rs".into()], &["src/b.rs".into()], &["parse".into()]);
        assert!(note.contains("The task names `tests/a.rs`") && note.contains("`parse`") && !note.contains("src/b.rs"));
        let note = target_note(&[], &["src/a.rs".into(), "src/b.rs".into()], &[]);
        assert!(note.contains("You have read `src/b.rs`, `src/a.rs`"));
    }

    #[test]
    fn a_name_is_kept_though_a_named_path_holds_it_too() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("tests")).unwrap();
        std::fs::write(tmp.path().join("tests/test_double.py"), "").unwrap();
        let m = mentions(tmp.path(), "Write tests for `double` in tests/test_double.py.");
        assert_eq!(m.paths, ["tests/test_double.py"]);
        assert!(m.names.contains(&"double".to_string()), "{:?}", m.names);
        assert!(!m.names.iter().any(|n| n == "test_double"), "{:?}", m.names);
    }

    #[test]
    fn operations_are_told_from_changes_and_questions() {
        for op in [
            "обнови underdy до последнего main",
            "update to the latest main",
            "merge origin/main",
            "add .tool/ to .gitignore and discard the other changes",
            "запусти тесты и собери релиз",
            "сбрось изменения в src",
        ] {
            assert!(asks_for_operation(op), "{op}");
        }
        for not_op in
            ["Fix the tea price", "обнови цену в корзине", "What does `parse` do?", "Write tests for `reorder`"]
        {
            assert!(!asks_for_operation(not_op), "{not_op}");
        }
    }

    #[test]
    fn an_operation_gets_no_related_files() {
        struct NoIndex;
        impl CodeIndex for NoIndex {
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
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("main.rs"), "fn update_main_branch() {}\n").unwrap();
        std::process::Command::new("git").args(["init", "-q"]).current_dir(tmp.path()).output().unwrap();
        std::process::Command::new("git").args(["add", "-A"]).current_dir(tmp.path()).output().unwrap();
        let (block, _) = attach(tmp.path(), "update the project to the latest main branch", &NoIndex, 200);
        assert!(!block.contains("Files most related"), "{block}");
        let (block, _) = attach(tmp.path(), "Fix update_main_branch so it skips empty branches", &NoIndex, 200);
        assert!(block.contains("Files most related") || block.contains("main.rs"), "{block}");
    }

    #[test]
    fn enumeration_requests_are_audits() {
        for a in [
            "Find all UI strings that are not translated",
            "list every place where we call unwrap",
            "check everywhere that errors are logged",
            "найди все непереведённые строки интерфейса",
            "перечисли места, где не закрывается файл",
            "проверь везде, что ошибки логируются",
        ] {
            assert!(asks_for_audit(a), "{a}");
        }
        for not in ["Fix the tea price", "find the bug in parse", "What does `parse` do?", "обнови до последнего main"]
        {
            assert!(!asks_for_audit(not), "{not}");
        }
    }

    #[test]
    fn a_change_made_everywhere_is_no_audit() {
        assert!(!asks_for_audit("rename `foo` to `bar` everywhere"));
        assert!(!asks_for_audit("замени импорт везде"));
        assert!(asks_for_audit("покажи везде, где не закрывается файл"));
    }
}
