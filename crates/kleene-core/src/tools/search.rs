//! `glob` and `grep`: finding files by name, and lines by a regular expression.
//!
//! Both look at the project's files: in a Git repository the files Git tracks or would add (what `.gitignore`
//! leaves out is not looked at), elsewhere every file outside hidden folders.

use super::{Effect, Outcome, Place, Spec, Tool, View, object, text};
use crate::frontend::Frontend;
use crate::paths::glob_match;
use regex::RegexBuilder;
use serde_json::{Value, json};
use std::path::Path;

/// The most names or lines one call gives.
const MOST: usize = 200;

pub struct Glob;
pub struct Grep;

impl Tool for Glob {
    fn fork(&self) -> Option<Box<dyn Tool>> {
        Some(Box::new(Glob))
    }

    fn spec(&self) -> Spec {
        Spec {
            name: "glob".into(),
            label: "Glob".into(),
            description: "Find the project's files whose path matches a pattern: `*` is any run of characters \
                (slashes too), `?` one. `*.rs`, `src/*test*`."
                .into(),
            parameters: object(json!({"pattern": {"type": "string"}}), &["pattern"]),
            effect: Effect::Observe,
            subject: Some("pattern".into()),
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let pattern = text(args, "pattern").trim_start_matches("./");
        let found: Vec<String> = project_files(&place.root).into_iter().filter(|f| matches_path(pattern, f)).collect();
        let summary = format!("Found {} files", found.len());
        Outcome::done(listed(found, "files"), View::Summary(summary))
    }
}

/// Whether the pattern matches: `**/` is any folders or none, so `**/a.rs` finds `a.rs` at the root too.
fn matches_path(pattern: &str, path: &str) -> bool {
    glob_match(pattern, path) || (pattern.contains("**/") && glob_match(&pattern.replace("**/", ""), path))
}

impl Tool for Grep {
    fn fork(&self) -> Option<Box<dyn Tool>> {
        Some(Box::new(Grep))
    }

    fn spec(&self) -> Spec {
        Spec {
            name: "grep".into(),
            label: "Search".into(),
            description: "Find lines matching a regular expression in the project's files, as `path:line: text`. \
                `glob` narrows the files (`*.py`)."
                .into(),
            parameters: object(
                json!({"pattern": {"type": "string"}, "glob": {"type": "string"},
                       "ignore_case": {"type": "boolean"}}),
                &["pattern"],
            ),
            effect: Effect::Observe,
            subject: Some("pattern".into()),
        }
    }

    fn call(&mut self, args: &Value, place: &Place, _: &dyn Frontend) -> Outcome {
        let ignore_case = args.get("ignore_case").and_then(Value::as_bool).unwrap_or(false);
        let regex = match RegexBuilder::new(text(args, "pattern")).case_insensitive(ignore_case).build() {
            Ok(regex) => regex,
            Err(e) => return Outcome::failed(format!("Not a regular expression: {e}")),
        };
        let only = text(args, "glob");
        let mut found = Vec::new();
        for file in project_files(&place.root) {
            if place.interrupt.is_raised() || found.len() > MOST {
                break;
            }
            if !only.is_empty() && !matches_path(only, &file) && !glob_match(&format!("*/{only}"), &file) {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(place.root.join(&file)) else { continue };
            for (i, line) in content.lines().enumerate().filter(|(_, l)| regex.is_match(l)) {
                found.push(format!("{file}:{}: {}", i + 1, line.trim_end()));
            }
        }
        let summary = format!("Found {} lines", found.len());
        Outcome::done(listed(found, "lines"), View::Summary(summary))
    }
}

/// At most [`MOST`] of `found`, saying how many more there were.
fn listed(mut found: Vec<String>, what: &str) -> String {
    if found.is_empty() {
        return format!("No {what} found.");
    }
    let more = found.len().saturating_sub(MOST);
    found.truncate(MOST);
    if more > 0 {
        found.push(format!("… and {more} more {what}: narrow the search"));
    }
    found.join("\n")
}

/// The project's files, relative to `root`, sorted.
pub fn project_files(root: &Path) -> Vec<String> {
    let git = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        // (A program the repository's settings name, which a command in the sandbox may have written there.)
        .args(["-c", "core.fsmonitor=false"])
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .stderr(std::process::Stdio::null())
        .output();
    let mut files = match git {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .filter(|f| !f.is_empty() && root.join(f).is_file())
            .map(String::from)
            .collect(),
        _ => walk(root),
    };
    files.sort();
    files
}

/// Every file under `root`, outside hidden folders, without following links.
fn walk(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && !hidden => folders.push(path),
                Ok(kind) if kind.is_file() => {
                    files.extend(path.strip_prefix(root).ok().map(|p| p.to_string_lossy().into_owned()));
                }
                _ => {}
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{budget::Budget, interrupt::Interrupt};
    use std::fs;

    #[test]
    fn files_are_found_by_name_and_lines_by_a_pattern_outside_hidden_folders() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("src")).unwrap();
        fs::create_dir_all(tmp.path().join(".cache")).unwrap();
        fs::write(tmp.path().join("src/a.rs"), "fn main() {}\nfn other() {}\n").unwrap();
        fs::write(tmp.path().join(".cache/b.rs"), "fn main() {}\n").unwrap();
        let place = Place {
            root: tmp.path().into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        };
        assert_eq!(Glob.call(&json!({"pattern": "*.rs"}), &place, &crate::frontend::Nobody).for_model, "src/a.rs");
        for pattern in ["**/a.rs", "src/**/a.rs", "**/*.rs"] {
            let found = Glob.call(&json!({ "pattern": pattern }), &place, &crate::frontend::Nobody);
            assert_eq!(found.for_model, "src/a.rs", "{pattern}");
        }
        assert!(matches_path("**/calc.py", "calc.py"));
        assert_eq!(
            Grep.call(&json!({"pattern": "fn o"}), &place, &crate::frontend::Nobody).for_model,
            "src/a.rs:2: fn other() {}"
        );
        assert_eq!(
            Grep.call(&json!({"pattern": "main", "glob": "*.py"}), &place, &crate::frontend::Nobody).for_model,
            "No lines found."
        );
        assert!(!Grep.call(&json!({"pattern": "("}), &place, &crate::frontend::Nobody).ok);
    }
}
