//! Saved permission rules: `allow` and `deny` lists in settings files
//! (`{"permissions": {"allow": ["Shell(cargo test:*)"], "deny": ["Shell(rm:*)"]}}`).
//! A rule names a tool by its label and, in parentheses, what it applies to:
//! `cmd:*` is a prefix, `cmd *` is that command with any arguments or none, another pattern with `*` is a glob,
//! anything else is exact. A shell command of several parts is allowed when a rule or its reading covers each.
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
    /// A rule from its text, `Tool` or `Tool(pattern)`; none when it is empty or not closed.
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

    /// Whether the rule is of this tool and its pattern takes `subject`, with or without Git's own options.
    fn matches(&self, label: &str, subject: &str) -> bool {
        if !same_tool(&self.tool, label) {
            return false;
        }
        let matches = |subject: &str| match &self.pattern {
            None => true,
            Some(p) if let Some(head) = any_arguments(p) => {
                subject.strip_prefix(head).is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
            }
            Some(p) if p.ends_with(":*") => subject.starts_with(&p[..p.len() - 2]),
            Some(p) if p.contains('*') => glob_match(p, subject),
            Some(p) => p == subject,
        };
        // (`git -C . push origin main` is the `git push` a rule names: allowed by an allow, refused by a deny.)
        matches(subject) || without_git_options(subject).is_some_and(|plain| matches(&plain))
    }
}

/// The command of a `cmd *` pattern.
fn any_arguments(pattern: &str) -> Option<&str> {
    pattern.strip_suffix(" *").filter(|head| !head.contains('*'))
}

/// The command a rule's pattern names, without what stands for its arguments.
fn head(pattern: &str) -> &str {
    pattern.strip_suffix(":*").or_else(|| any_arguments(pattern)).unwrap_or(pattern)
}

/// Programs that run what they are given: any of their commands is any command at all.
const RUNNERS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "fish", "eval", "source", ".", "sudo", "doas", "env", "xargs", "timeout",
    "nohup", "nice", "time", "command", "exec", "ssh", "python", "python3", "node", "ruby", "perl",
];

/// Programs whose first argument says what they do.
const BY_SUBCOMMAND: &[&str] =
    &["git", "cargo", "npm", "pnpm", "yarn", "docker", "podman", "kubectl", "go", "pip", "pip3", "brew", "make"];

/// What kind of command `part` is: `git push`, `gh pr comment`, `rm`. `None` when a rule for its kind would cover
/// more than that.
fn kind(part: &str) -> Option<String> {
    let part = without_git_options(part).unwrap_or_else(|| part.to_string());
    let words: Vec<&str> = part.split_whitespace().collect();
    let program = *words.first()?;
    let name = program.rsplit('/').next().unwrap_or_default();
    let plain = |word: &str, more: &str| {
        word.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c) || more.contains(c))
    };
    if RUNNERS.contains(&name) || program.starts_with('-') || !plain(program, "./") {
        return None;
    }
    let length = match name {
        "gh" if words.get(1) == Some(&"api") => 2,
        "gh" => 3,
        name if BY_SUBCOMMAND.contains(&name) => 2,
        _ => 1,
    };
    let kind = words.get(..length)?;
    kind[1..].iter().all(|word| !word.starts_with('-') && plain(word, ":")).then(|| kind.join(" "))
}

/// The parts of `command` that do something, each as its words and as one line; `None` when it cannot be read.
fn doing(command: &str) -> Option<Vec<(Vec<String>, String)>> {
    let parts = super::reading::marked(command)?;
    // (A part with a word the shell may turn into an option that writes is not known to only read: it is given
    // without its words, which are looked at for nothing else, and so is a rule's to allow.)
    let unless = |wild: bool, words: Vec<String>| if wild { Vec::new() } else { words };
    Some(parts.into_iter().map(|(words, wild)| (words.join(" "), unless(wild, words))).map(|(p, w)| (w, p)).collect())
}

/// [`doing`], read through output sent to a file too.
fn parts_of(command: &str) -> Option<Vec<(Vec<String>, String)>> {
    doing(command).or_else(|| {
        let parts = super::reading::parts_past_redirects(command)?;
        Some(parts.into_iter().map(|words| (words.join(" "), words)).map(|(part, words)| (words, part)).collect())
    })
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
        for (file, value) in crate::settings_files::values(files) {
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
            rules.files.push(file);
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
                    let denied = super::publishing::classes(head(pattern));
                    denied.iter().any(|class| super::publishing::Refusal::Class(*class).covers(classes))
                })
        })
    }

    /// The parts of `command` a deny rule refuses, when it has others no rule does: `git push` of
    /// `git commit -m x && git push`. `None` when it is refused whole, or cannot be read as parts.
    pub fn denied_parts(&self, label: &str, command: &str) -> Option<Vec<String>> {
        let parts = parts_of(command)?;
        let all = parts.len();
        let denied: Vec<String> = parts
            .into_iter()
            .map(|(_, part)| part)
            .filter(|part| {
                let classes = super::publishing::classes(part);
                self.decide(label, part) == Some(false) || (!classes.is_empty() && self.denies_effect(label, &classes))
            })
            .collect();
        (!denied.is_empty() && denied.len() < all).then_some(denied)
    }

    /// Whether a deny rule refuses a part of `command`: `rm:*` is a no to `echo ok && rm a`.
    pub fn denies_part(&self, label: &str, command: &str) -> bool {
        parts_of(command).is_some_and(|parts| parts.iter().any(|(_, part)| self.decide(label, part) == Some(false)))
    }

    /// Whether a rule names the tool whole, or this very command.
    fn allows_exactly(&self, label: &str, command: &str) -> bool {
        self.allow
            .iter()
            .any(|rule| same_tool(&rule.tool, label) && rule.pattern.as_deref().is_none_or(|p| p == command))
    }

    /// Whether one part of a command needs no asking: it only reads, or an allow rule takes it.
    fn allows_part(&self, label: &str, words: &[String], part: &str) -> bool {
        super::reading::reads_only(words) || self.allow.iter().any(|rule| rule.matches(label, part))
    }

    /// Whether the allow rules cover the whole of a shell command: `cargo test:*` is no yes to what stands after
    /// `cargo test &&`. One that cannot be read as parts is judged whole.
    pub fn allows_command(&self, label: &str, command: &str) -> bool {
        let whole = || self.allow.iter().any(|rule| rule.matches(label, command));
        // (A rule for the very command, `echo ok`, is none for `echo ok > file`: only one that takes arguments is.)
        let by_rule = |part: &[String]| {
            let open = |rule: &&Rule| rule.pattern.as_deref().is_none_or(|p| p.contains('*'));
            self.allow.iter().filter(open).any(|rule| rule.matches(label, &part.join(" ")))
        };
        match doing(command) {
            _ if self.allows_exactly(label, command) => true,
            Some(parts) if parts.len() > 1 => parts.iter().all(|(words, part)| self.allows_part(label, words, part)),
            Some(_) => whole(),
            // Output sent to a file: each part is a rule's (its reading is no yes to what it writes).
            None => match super::reading::parts_past_redirects(command) {
                Some(parts) if parts.len() > 1 => parts.iter().all(|part| by_rule(part)),
                Some(_) => whole(),
                // What cannot be read as parts is a rule's whole only when nothing in it can run another
                // command: `echo *` is no yes to `echo "$(rm -f x)"`.
                None => {
                    !["$(", "`", "<(", ">("].iter().any(|runs| command.contains(runs))
                        && !command.contains([';', '|', '&', '\n', '\r'])
                        && whole()
                }
            },
        }
    }

    /// The rules "any command of this kind" adds for `command`: one for the kind of each part no rule covers yet.
    /// `None` when the kind of one cannot be told, or when such rules would not be a yes to it.
    pub fn kinds(&self, label: &str, command: &str) -> Option<Vec<Rule>> {
        let mut rules: Vec<Rule> = Vec::new();
        for (words, part) in doing(command)? {
            let publication = super::publishing::publishes(&part);
            if !publication && self.allows_part(label, &words, &part) {
                continue;
            }
            let kind = kind(&part)?;
            if publication && !super::publishing::publishes(&kind) {
                return None;
            }
            let rule = Rule { tool: label.to_string(), pattern: Some(format!("{kind} *")) };
            if !rules.contains(&rule) {
                rules.push(rule);
            }
        }
        let new = Rules { allow: rules.clone(), ..Rules::default() };
        let enough = !super::publishing::publishes(command) || new.allows_publication(label, command);
        (!rules.is_empty() && enough).then_some(rules)
    }

    /// A broad Shell allow rule is not an explicit publication grant.
    ///
    /// A command of several parts (`git commit -m x && git push`) is allowed when each of its publications is,
    /// as Claude Code judges a compound command part by part: the other parts are the mode's to allow.
    pub fn allows_publication(&self, label: &str, command: &str) -> bool {
        let allowed = |subject: &str| {
            self.allow.iter().any(|rule| {
                rule.matches(label, subject)
                    && rule.pattern.as_ref().is_some_and(|pattern| super::publishing::publishes(head(pattern)))
            })
        };
        if self.allows_exactly(label, command) {
            return super::publishing::publishes(command);
        }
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
                    && rule.pattern.as_ref().is_some_and(|pattern| super::publishing::publishes(head(pattern)))
            })
    }

    /// The allow and deny rules and the files they come from, as text for the person.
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
    if !value["permissions"].is_null() && !value["permissions"].is_object() {
        let why = format!("{}: \"permissions\" is not an object, so no rule can be added to it", file.display());
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, why));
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
    fn a_compound_command_is_covered_only_part_by_part() {
        let rules = rules(&["Shell(cargo test:*)", "Shell(git push *)"], &[]);
        for covered in ["cargo test -q", "cd api && cargo test; git push origin main 2>&1", "git push"] {
            assert!(rules.allows_command("Shell", covered), "{covered}");
        }
        for other in ["cargo test && rm -rf build", "git push; make", "git pushx", "git push-all origin"] {
            assert!(!rules.allows_command("Shell", other), "{other}");
        }
    }

    #[test]
    fn a_rule_is_no_yes_to_what_a_command_runs_inside_itself() {
        let rules = rules(&["Shell(echo *)", "Shell(cargo test:*)"], &["Shell(rm:*)"]);
        for covered in ["echo a\\.b", "cargo test > log.txt", "cargo test < in.txt", "echo ${HOME}"] {
            assert!(rules.allows_command("Shell", covered), "{covered}");
        }
        let exact = Rules { allow: vec![Rule::parse("Shell(echo ok)").unwrap()], ..Rules::default() };
        assert!(
            !exact.allows_command("Shell", "echo ok > out.txt")
                && !exact.allows_command("Shell", "echo ok > out.txt; echo ok")
        );
        for other in ["echo \"$(rm -f victim.txt)\"", "echo `id`", "echo a > x; make", "cargo test > log && make"] {
            assert!(!rules.allows_command("Shell", other), "{other}");
        }
        assert!(rules.denies_part("Shell", "echo ok && rm victim.txt"));
        assert!(rules.denies_part("Shell", "echo ok > log; rm victim.txt"));
        assert!(!rules.denies_part("Shell", "echo rm"));
    }

    #[test]
    fn the_kind_of_a_command_is_its_program_and_what_it_is_told_to_do() {
        let none = Rules::default();
        let of = |command: &str| -> Option<Vec<String>> {
            Some(none.kinds("Shell", command)?.iter().map(ToString::to_string).collect())
        };
        assert_eq!(of("git -C api push origin main"), Some(vec!["Shell(git push *)".into()]));
        assert_eq!(of("gh pr comment 7 --body x"), Some(vec!["Shell(gh pr comment *)".into()]));
        assert_eq!(
            of("cd a && make test && rm x; rm y"),
            Some(vec!["Shell(make test *)".into(), "Shell(rm *)".into()])
        );
        for untold in [
            "sudo rm -rf x",
            "bash -c 'git push'",
            "python3 x.py",
            "X=1 make",
            "npm --prefix a test",
            "make > log",
            "echo $(date)",
            "gh api repos/o/r/issues -f title=x",
            "git log -1",
        ] {
            assert_eq!(of(untold), None, "{untold}");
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
        // (Settings whose "permissions" is no object are left as they are, and the rule is said not to be kept.)
        let odd = tmp.path().join("odd.json");
        fs::write(&odd, r#"{"permissions": false}"#).unwrap();
        assert!(save_allow(&odd, &Rule::parse("Shell(ls)").unwrap()).is_err());
        assert_eq!(fs::read_to_string(&odd).unwrap(), r#"{"permissions": false}"#);
        assert_eq!(Rule::parse("Shell("), None);
    }
}
