//! What a change must not leave behind, found in the lines it added without
//! asking a model: a key or a token, a debugger's stop, the marks of a merge
//! left unresolved, a line crediting an AI. Each is certain when found (a
//! pre-commit hook's kind of rule), so a finding goes back to the model as a
//! fact and not as an opinion.

use regex::Regex;
use std::sync::LazyLock;

struct Rule {
    what: &'static str,
    /// The file extensions it holds for; empty for all.
    only: &'static [&'static str],
    pattern: &'static str,
}

const RULES: &[Rule] = &[
    Rule { what: "a private key", only: &[], pattern: r"-----BEGIN [A-Z ]*PRIVATE KEY-----" },
    Rule {
        what: "what looks like a secret token",
        only: &[],
        pattern: r"\b(AKIA[0-9A-Z]{16}|gh[pousr]_[A-Za-z0-9]{36,}|xox[baprs]-[A-Za-z0-9-]{20,}|sk-(ant-|proj-)?[A-Za-z0-9_-]{32,})\b",
    },
    Rule { what: "an unresolved merge mark", only: &[], pattern: r"^(<{7} |>{7} |={7}$)" },
    Rule {
        what: "a line crediting an AI",
        only: &[],
        pattern: r"(?i)(co-authored-by:\s*(claude|codex|chatgpt|copilot)|generated (with|by) \[?(claude|codex|chatgpt))",
    },
    Rule {
        what: "a debugger's stop",
        only: &["py"],
        pattern: r"^\s*(breakpoint\(\)|import i?pdb\b|i?pdb\.set_trace\(\))",
    },
    Rule {
        what: "a debugger's stop",
        only: &["js", "jsx", "ts", "tsx", "mjs", "cjs", "vue", "svelte"],
        pattern: r"^\s*debugger;?\s*$",
    },
    Rule { what: "a debugging macro", only: &["rs"], pattern: r"\bdbg!\(" },
    Rule { what: "a debugger's stop", only: &["rb"], pattern: r"^\s*(binding\.pry|byebug|debugger)\s*$" },
];

static COMPILED: LazyLock<Vec<Regex>> =
    LazyLock::new(|| RULES.iter().map(|r| Regex::new(r.pattern).expect("a hygiene rule")).collect());

/// What the lines `after` has and `before` had not must not hold: each with its line.
pub fn left_behind(path: &str, before: &str, after: &str) -> Vec<String> {
    let ext = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    let mut had: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for line in before.lines() {
        *had.entry(line).or_default() += 1;
    }
    let mut found = Vec::new();
    for (number, line) in after.lines().enumerate() {
        // (A line the file had already is not this change's.)
        if let Some(left) = had.get_mut(line).filter(|left| **left > 0) {
            *left -= 1;
            continue;
        }
        for (rule, pattern) in RULES.iter().zip(COMPILED.iter()) {
            if (rule.only.is_empty() || rule.only.contains(&ext.as_str())) && pattern.is_match(line) {
                found.push(format!("{path}:{}: {}", number + 1, rule.what));
                break;
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_change_added_is_found_and_what_was_there_is_not() {
        let before = "import os\nbreakpoint()\n";
        let after = "import os\nbreakpoint()\nimport pdb\nprint('total', total)\nKEY = 'AKIAABCDEFGHIJKLMNOP'\n<<<<<<< HEAD\n=======\n# Co-Authored-By: Claude <x@y>\n";
        assert_eq!(
            left_behind("app/pay.py", before, after),
            [
                "app/pay.py:3: a debugger's stop",
                "app/pay.py:5: what looks like a secret token",
                "app/pay.py:6: an unresolved merge mark",
                "app/pay.py:7: an unresolved merge mark",
                "app/pay.py:8: a line crediting an AI",
            ]
        );
        assert!(left_behind("app/pay.py", after, after).is_empty(), "nothing added, nothing found");
        // A rule of one language says nothing of another's file.
        assert!(left_behind("notes.md", "", "breakpoint()\ndebugger;\ndbg!(x)\n").is_empty());
        assert_eq!(left_behind("src/a.ts", "", "  debugger;\nconst debuggerName = 1;\n").len(), 1);
        assert_eq!(left_behind("src/a.rs", "", "let x = dbg!(total);\n").len(), 1);
        assert_eq!(left_behind("id_rsa", "", "-----BEGIN OPENSSH PRIVATE KEY-----\n").len(), 1);
        assert!(
            left_behind("a.md", "", "A heading\n=======\nsk-short\n").len() == 1,
            "a setext underline is the one false alarm a merge mark has"
        );
    }
}
