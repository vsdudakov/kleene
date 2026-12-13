//! Saved permission rules: `allow` and `deny` lists in settings files
//! (`{"permissions": {"allow": ["Shell(cargo test:*)"], "deny": ["Shell(rm:*)"]}}`).
//! A rule names a tool by its label and, in parentheses, what it applies to:
//! `cmd:*` is a prefix, a pattern with `*` is a glob, anything else is exact.
//! Deny wins over allow, and over every mode.

use crate::paths::{glob_match, write_whole};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub tool: String,
    pub pattern: Option<String>,
}

impl Rule {
    pub fn parse(text: &str) -> Option<Rule> {
        let text = text.trim();
        match text.split_once('(') {
            Some((tool, rest)) => {
                let pattern = rest.strip_suffix(')')?;
                Some(Rule { tool: tool.trim().into(), pattern: Some(pattern.to_string()) })
            }
            None if !text.is_empty() => Some(Rule { tool: text.into(), pattern: None }),
            None => None,
        }
    }

    fn matches(&self, label: &str, subject: &str) -> bool {
        if !same_tool(&self.tool, label) {
            return false;
        }
        let matches = |subject: &str| match &self.pattern {
            None => true,
            Some(p) if p.ends_with(":*") => subject.starts_with(&p[..p.len() - 2]),
            Some(p) if p.contains('*') => glob_match(p, subject),
            Some(p) => p == subject,
        };
        // (`git -C . push origin main` is the `git push` a rule names: allowed by an allow, refused by a deny.)
        matches(subject) || without_git_options(subject).is_some_and(|plain| matches(&plain))
    }
}

/// A git command without git's own options before its subcommand (`-C <dir>`, `-c <key=value>`, `--git-dir`,
/// `--work-tree`, `--no-pager`); `None` when it has none.
fn without_git_options(command: &str) -> Option<String> {
    let mut words = command.split_whitespace();
    if words.next() != Some("git") {
        return None;
    }
    let (mut kept, mut dropped) = (vec!["git"], false);
    while let Some(word) = words.next() {
        match word {
            "-C" | "-c" | "--git-dir" | "--work-tree" => {
                words.next();
                dropped = true;
            }
            "--no-pager" => dropped = true,
            w if w.starts_with("--git-dir=") || w.starts_with("--work-tree=") => dropped = true,
            w => {
                kept.push(w);
                kept.extend(words.by_ref());
            }
        }
    }
    dropped.then(|| kept.join(" "))
}

impl std::fmt::Display for Rule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.pattern {
            Some(p) => write!(f, "{}({p})", self.tool),
            None => write!(f, "{}", self.tool),
        }
    }
}

/// `Edit` covers the tools that change files, whatever their labels.
fn same_tool(rule: &str, label: &str) -> bool {
    let edits = ["edit", "update", "write"];
    let (r, l) = (rule.to_lowercase(), label.to_lowercase());
    r == l || (r == "edit" && edits.contains(&l.as_str())) || (r == "bash" && l == "shell")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub allow: Vec<Rule>,
    pub deny: Vec<Rule>,
    /// The files they came from, user's first.
    pub files: Vec<PathBuf>,
    /// Where a new allow rule is written: the last settings file named.
    pub save_to: Option<PathBuf>,
}

impl Rules {
    /// The rules of every settings file that exists, merged.
    pub fn load(files: &[PathBuf]) -> Rules {
        let mut rules = Rules { save_to: files.last().cloned(), ..Rules::default() };
        for file in files {
            let Ok(text) = fs::read_to_string(file) else { continue };
            let Ok(value) = serde_json::from_str::<Value>(&text) else { continue };
            let list = |key: &str| -> Vec<Rule> {
                value["permissions"][key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r.as_str())
                    .filter_map(Rule::parse)
                    .collect()
            };
            rules.allow.extend(list("allow"));
            rules.deny.extend(list("deny"));
            rules.files.push(file.clone());
        }
        rules
    }

    /// `Some(false)` when a deny rule matches, `Some(true)` for an allow rule, else `None`.
    pub fn decide(&self, label: &str, subject: &str) -> Option<bool> {
        if self.deny.iter().any(|r| r.matches(label, subject)) {
            return Some(false);
        }
        self.allow.iter().any(|r| r.matches(label, subject)).then_some(true)
    }

    /// Whether a deny rule refuses a kind of publication these classes make: `Shell(gh pr create:*)` denies a
    /// pull request opened through `gh api` or `curl` too, and a command whose effect cannot be told.
    pub fn denies_effect(&self, label: &str, classes: &std::collections::BTreeSet<super::publishing::Class>) -> bool {
        self.deny.iter().any(|rule| {
            same_tool(&rule.tool, label)
                && rule.pattern.as_deref().is_some_and(|pattern| {
                    let denied = super::publishing::classes(pattern.strip_suffix(":*").unwrap_or(pattern));
                    denied.iter().any(|class| super::publishing::Refusal::Class(*class).covers(classes))
                })
        })
    }

    /// A broad Shell allow rule is not an explicit publication grant.
    ///
    /// A command of several parts (`git commit -m x && git push`) is allowed when each of its publications is,
    /// as Claude Code judges a compound command part by part: the other parts are the mode's to allow.
    pub fn allows_publication(&self, label: &str, command: &str) -> bool {
        let allowed = |subject: &str| {
            self.allow.iter().any(|rule| {
                rule.matches(label, subject)
                    && rule.pattern.as_ref().is_some_and(|pattern| {
                        super::publishing::publishes(pattern.strip_suffix(":*").unwrap_or(pattern))
                    })
            })
        };
        // (A command with a shell wrapper or a substitution cannot be read as parts: only the whole command counts.
        // One read as parts is judged by them: `git push:*` does not cover `git push && gh pr comment`.)
        let Some(parts) = super::reading::parts(command) else { return allowed(command) };
        let publications: Vec<String> =
            parts.iter().map(|words| words.join(" ")).filter(|part| super::publishing::publishes(part)).collect();
        !publications.is_empty() && publications.iter().all(|part| allowed(part))
    }

    /// Whether a rule would allow `command`'s publications if it were written plainly: it has a substitution
    /// or a shell wrapper that keeps it from being read as parts.
    pub fn allows_publication_plainly(&self, label: &str, command: &str) -> bool {
        super::reading::parts(command).is_none()
            && self.allow.iter().any(|rule| {
                same_tool(&rule.tool, label)
                    && rule.pattern.as_ref().is_some_and(|pattern| {
                        super::publishing::publishes(pattern.strip_suffix(":*").unwrap_or(pattern))
                    })
            })
    }

    pub fn describe(&self) -> String {
        let list = |rules: &[Rule]| {
            if rules.is_empty() {
                "(none)".into()
            } else {
                rules.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
            }
        };
        let files = self.files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join(", ");
        format!(
            "Allow: {}\nDeny: {}\nFrom: {}",
            list(&self.allow),
            list(&self.deny),
            if files.is_empty() { "(no settings files)".into() } else { files }
        )
    }
}

/// Adds an allow rule to a settings file, keeping what else it holds.
pub fn save_allow(file: &Path, rule: &Rule) -> std::io::Result<()> {
    let mut value: Value =
        fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}));
    if !value.is_object() {
        value = json!({});
    }
    let allow = value["permissions"]["allow"].as_array().cloned().unwrap_or_default();
    let text = rule.to_string();
    if !allow.iter().any(|r| r.as_str() == Some(text.as_str())) {
        let mut allow = allow;
        allow.push(Value::String(text));
        value["permissions"]["allow"] = Value::Array(allow);
    }
    write_whole(file, &(serde_json::to_string_pretty(&value).unwrap_or_default() + "\n"))
}

/// Writes `text` as the whole of `path` at once: another kleene reading it meanwhile reads the old text or the
/// new, never part of one.
#[cfg(test)]
mod tests {
    use super::*;

    fn rules(allow: &[&str], deny: &[&str]) -> Rules {
        Rules {
            allow: allow.iter().filter_map(|r| Rule::parse(r)).collect(),
            deny: deny.iter().filter_map(|r| Rule::parse(r)).collect(),
            files: Vec::new(),
            save_to: None,
        }
    }

    #[test]
    fn a_compound_command_is_allowed_when_each_of_its_publications_is() {
        let rules = Rules { allow: vec![Rule::parse("Shell(git push:*)").unwrap()], ..Rules::default() };
        assert!(rules.allows_publication("Shell", "git push origin main"));
        assert!(rules.allows_publication("Shell", "git add a && git commit -qm x && git push origin main 2>&1"));
        assert!(!rules.allows_publication("Shell", "git push origin main && gh pr comment 1 --body x"), "one is not");
        assert!(!rules.allows_publication("Shell", "git status"), "no publication to allow");
        assert!(!rules.allows_publication("Shell", "sh -c \"$(echo git push)\""), "not read as parts");
        assert!(
            rules.allows_publication_plainly("Shell", "git push; git -C \"$(git rev-parse --show-toplevel)\" status")
        );
        assert!(!rules.allows_publication_plainly("Shell", "git push origin main"), "read as parts: judged as such");
    }

    #[test]
    fn git_s_own_options_do_not_hide_the_subcommand_from_a_rule() {
        let rules = rules(&["Shell(git push:*)"], &["Shell(git reset:*)"]);
        assert!(rules.allows_publication("Shell", "git -C . commit -m x && git -C . push origin main 2>&1"));
        assert_eq!(rules.decide("Shell", "git -c core.pager=cat --no-pager reset --hard"), Some(false));
        assert_eq!(rules.decide("Shell", "git -C . status"), None);
    }

    #[test]
    fn prefixes_globs_and_exact_rules_match() {
        let r = rules(
            &["Shell(cargo test:*)", "Edit(src/**)", "Shell(git status)"],
            &["Shell(rm:*)", "Edit(src/secret.rs)"],
        );
        assert_eq!(r.decide("Shell", "cargo test -q -p core"), Some(true));
        assert_eq!(r.decide("Shell", "git status"), Some(true));
        assert_eq!(r.decide("Shell", "git status -s"), None);
        assert_eq!(r.decide("Shell", "rm -rf target"), Some(false));
        assert_eq!(r.decide("Update", "src/ui/app.rs"), Some(true));
        assert_eq!(r.decide("Write", "src/secret.rs"), Some(false), "deny wins over allow");
        assert_eq!(r.decide("Update", "README.md"), None);
        assert_eq!(rules(&["Bash(ls:*)"], &[]).decide("Shell", "ls src"), Some(true));
    }

    #[test]
    fn rules_load_merge_and_save() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user.json");
        let project = tmp.path().join("p/.kleene/settings.json");
        fs::write(&user, r#"{"permissions": {"deny": ["Shell(rm:*)"]}, "other": 1}"#).unwrap();
        save_allow(&project, &Rule::parse("Shell(cargo test -q)").unwrap()).unwrap();
        save_allow(&project, &Rule::parse("Shell(cargo test -q)").unwrap()).unwrap();
        let loaded = Rules::load(&[user.clone(), project.clone()]);
        assert_eq!(loaded.allow, vec![Rule::parse("Shell(cargo test -q)").unwrap()]);
        assert_eq!(loaded.deny.len(), 1);
        assert!(loaded.describe().starts_with("Allow: Shell(cargo test -q)\nDeny: Shell(rm:*)"));
        assert!(fs::read_to_string(&user).unwrap().contains("other"));
        assert_eq!(Rule::parse("Shell("), None);
    }
}
