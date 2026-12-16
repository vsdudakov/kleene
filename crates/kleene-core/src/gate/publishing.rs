//! What a publishing command does, as far as kleene recognizes it (ADR 0012, stage 3).
//!
//! A refusal is of an effect, not of the words that asked for it. Once "no pull request" is said, or a rule
//! denies `gh pr create`, the pull request is not opened by `gh api`, `curl` or a script either. Pushing is
//! another effect: a pull request refused does not refuse a push allowed apart.
//!
//! Only recognized commands can be classified. A publisher that cannot be read (a substitution, a heredoc, an
//! unclosed quote) or whose target is unknown is `Unknown`, which every refusal covers. An arbitrary program
//! that publishes on its own is not seen here; the OS sandbox is the boundary for that (`authority.rs`), but on
//! Windows, where it does not cut the network.

use std::collections::BTreeSet;

/// A class of publication.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Commits sent to a remote (`git push`).
    Push,
    /// A pull request opened.
    PullRequest,
    /// A comment or a review posted.
    Comment,
    /// Another publication kleene recognizes (a merge, a release, an issue, an email).
    Other,
    /// A publication whose effect cannot be told: every refusal covers it.
    Unknown,
}

/// What a refusal covers for the rest of its request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Refusal {
    /// One class of publication, wherever it goes.
    Class(Class),
    /// Every publication.
    All,
}

impl Refusal {
    /// Whether this refusal covers a command with these classes.
    pub fn covers(self, classes: &BTreeSet<Class>) -> bool {
        match self {
            Refusal::All => !classes.is_empty(),
            Refusal::Class(class) => classes.contains(&class) || classes.contains(&Class::Unknown),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::All => "every publication",
            Refusal::Class(Class::Push) => "a push",
            Refusal::Class(Class::PullRequest) => "a pull request",
            Refusal::Class(Class::Comment) => "a comment or review",
            Refusal::Class(Class::Other) => "this kind of publication",
            Refusal::Class(Class::Unknown) => "a publication of this kind",
        })
    }
}

/// The refusals of one request, shared by every session that works for it (its worktree, its helpers, its
/// units): a copy of `Permissions` holds the same registry, so a refusal anywhere holds everywhere. It is
/// cleared where the request begins and ends (`Session::run`).
#[derive(Clone, Debug, Default)]
pub struct Refusals(std::sync::Arc<std::sync::Mutex<BTreeSet<Refusal>>>);

impl Refusals {
    fn set(&self) -> std::sync::MutexGuard<'_, BTreeSet<Refusal>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    /// Records what refusing `command` refuses.
    pub fn add(&self, command: &str) {
        self.set().extend(refusals_of(command));
    }
    /// The refusal that covers `classes`, if any.
    pub fn covering(&self, classes: &BTreeSet<Class>) -> Option<Refusal> {
        self.set().iter().copied().find(|r| r.covers(classes))
    }
    pub fn clear(&self) {
        self.set().clear();
    }
}

/// The refusals a refused command makes: one per class it publishes; all publication when its effect cannot
/// be told.
pub fn refusals_of(command: &str) -> BTreeSet<Refusal> {
    classes(command)
        .into_iter()
        .map(|class| if class == Class::Unknown { Refusal::All } else { Refusal::Class(class) })
        .collect()
}

/// The classes of publication `command` makes; empty when it publishes nothing kleene recognizes.
pub fn classes(command: &str) -> BTreeSet<Class> {
    classes_within(command, 0)
}

/// Words that publish, to tell a command that cannot be read: one that has them is `Unknown`.
static PUBLISHER: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\b(?:push|gh|curl|wget)\b").expect("valid publisher words"));

fn classes_within(command: &str, depth: usize) -> BTreeSet<Class> {
    let Some(parts) = super::reading::parts_past_redirects(command) else {
        return if PUBLISHER.is_match(command) { BTreeSet::from([Class::Unknown]) } else { BTreeSet::new() };
    };
    let mut found = BTreeSet::new();
    for words in &parts {
        for (i, word) in words.iter().enumerate() {
            let program = std::path::Path::new(word).file_name().and_then(|p| p.to_str()).unwrap_or_default();
            let rest = &words[i + 1..];
            // (A script given to a shell or to `eval` is read as the command it is: `sh -c 'git push'` pushes.)
            if matches!(program, "sh" | "bash" | "zsh" | "dash" | "ksh") {
                if let Some(at) = rest.iter().position(|w| w == "-c" || (w.starts_with('-') && w.ends_with('c')))
                    && let Some(script) = rest.get(at + 1)
                {
                    found.extend(nested(script, depth));
                }
            } else if program == "eval" {
                found.extend(nested(&rest.join(" "), depth));
            }
            if let Some(class) = class_of(program, rest) {
                found.insert(class);
            }
        }
    }
    found
}

fn nested(script: &str, depth: usize) -> BTreeSet<Class> {
    if depth >= 4 {
        return BTreeSet::from([Class::Unknown]);
    }
    classes_within(script, depth + 1)
}

fn class_of(program: &str, rest: &[String]) -> Option<Class> {
    let has = |word: &str| rest.iter().any(|w| w == word);
    match program {
        "git" if has("push") => Some(Class::Push),
        "git" if has("send-email") => Some(Class::Other),
        "gh" => gh(rest),
        "curl" if curl_writes(rest) => Some(by_url(rest)),
        "wget" if rest.iter().any(|s| s.starts_with("--post") || s.starts_with("--method")) => Some(by_url(rest)),
        _ => None,
    }
}

fn gh(rest: &[String]) -> Option<Class> {
    let words: Vec<&str> = rest.iter().map(String::as_str).filter(|w| !w.starts_with('-')).collect();
    match words.as_slice() {
        ["api", ..] if gh_api_writes(rest) => Some(api(rest)),
        ["api", ..] => None,
        ["pr", "create", ..] => Some(Class::PullRequest),
        ["pr" | "issue", "comment" | "review", ..] => Some(Class::Comment),
        _ if words.iter().any(|w| ["create", "merge", "edit", "comment", "close", "delete", "upload"].contains(w)) => {
            Some(Class::Other)
        }
        _ => None,
    }
}

/// A write through `gh api`, by its path or its GraphQL mutation.
fn api(rest: &[String]) -> Class {
    let text = rest.join(" ");
    if rest.iter().any(|w| w == "graphql") {
        return if text.contains("createPullRequest") {
            Class::PullRequest
        } else if ["addComment", "addPullRequestReview", "PullRequestReviewComment"].iter().any(|m| text.contains(m)) {
            Class::Comment
        } else {
            Class::Unknown
        };
    }
    by_path(&text)
}

fn by_url(rest: &[String]) -> Class {
    by_path(&rest.join(" "))
}

/// A GitHub-style REST path: `/pulls` opens a pull request; `/comments` and `/reviews` post; any other write
/// cannot be told.
fn by_path(text: &str) -> Class {
    static PULLS: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"repos/[^/\s]+/[^/\s]+/pulls/?(?:[\s'?]|$)").expect("valid"));
    static COMMENTS: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"/(?:comments|reviews)/?(?:[\s'?]|$)").expect("valid"));
    if PULLS.is_match(text) {
        Class::PullRequest
    } else if COMMENTS.is_match(text) {
        Class::Comment
    } else {
        Class::Unknown
    }
}

/// Whether `curl` is told to send something (a short flag takes its value joined to it).
fn curl_writes(rest: &[String]) -> bool {
    rest.iter().any(|s| {
        s.starts_with("-X")
            || s.starts_with("--request")
            || s.starts_with("--data")
            || s.starts_with("--json")
            || s.starts_with("-d")
            || s.starts_with("--upload")
            || s.starts_with("-T")
            || s.starts_with("-F")
            || s.starts_with("--form")
    })
}

/// Whether `command` publishes anything kleene recognizes.
pub fn publishes(command: &str) -> bool {
    !classes(command).is_empty()
}

/// Whether `gh api …` (its words after `gh`) changes something.
fn gh_api_writes(words: &[String]) -> bool {
    let mut words = words.iter().map(String::as_str).peekable();
    while let Some(word) = words.next() {
        let method = if let Some(m) =
            word.strip_prefix("--method=").or_else(|| word.strip_prefix("-X").filter(|m| !m.is_empty()))
        {
            Some(m.to_string())
        } else if word == "-X" || word == "--method" {
            words.next().map(str::to_string)
        } else {
            None
        };
        if method.is_some_and(|m| !m.eq_ignore_ascii_case("GET")) {
            return true;
        }
        if ["-f", "-F", "--field", "--raw-field", "--input"]
            .iter()
            .any(|f| word == *f || word.starts_with(&format!("{f}=")))
            || (word.starts_with("-f") || word.starts_with("-F")) && word.len() > 2 && !word.starts_with("--")
        {
            return true;
        }
        if word == "graphql" {
            // (A query reads; a mutation writes, and is told by its word.)
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(command: &str) -> Vec<Class> {
        classes(command).into_iter().collect()
    }

    #[test]
    fn each_recognized_publication_has_its_class() {
        assert_eq!(of("git push origin main"), [Class::Push]);
        assert_eq!(of("git -C backend push"), [Class::Push]);
        assert_eq!(of("gh pr create --fill"), [Class::PullRequest]);
        assert_eq!(of("gh pr comment 7 --body-file r.md"), [Class::Comment]);
        assert_eq!(of("gh pr review 7 --approve"), [Class::Comment]);
        assert_eq!(of("gh pr merge 7"), [Class::Other]);
        assert_eq!(of("gh api -X POST repos/acme/api/pulls -f title=x"), [Class::PullRequest]);
        assert_eq!(of("gh api repos/acme/api/issues/7/comments -f body=x"), [Class::Comment]);
        assert_eq!(
            of("gh api graphql -f query='mutation { createPullRequest(input: {}) { id } }'"),
            [Class::PullRequest]
        );
        assert_eq!(of("curl -X POST https://api.github.com/repos/acme/api/pulls -d '{}'"), [Class::PullRequest]);
        assert_eq!(of("curl -d x https://example.com/hook"), [Class::Unknown]);
        assert_eq!(of("git commit -m x && git push"), [Class::Push]);
        assert_eq!(of("git commit -m x && gh pr create --fill && git push"), [Class::Push, Class::PullRequest]);
    }

    #[test]
    fn nothing_that_only_reads_is_a_publication() {
        for command in ["git status", "gh pr view 7", "gh api repos/acme/api/pulls/7/comments", "curl https://x"] {
            assert!(classes(command).is_empty(), "{command}");
        }
    }

    #[test]
    fn output_sent_to_a_file_does_not_make_a_command_a_publication() {
        for command in [
            "git log -1; gh pr view 7 --json body --jq .body > \"$TMPDIR/b.md\"; grep -n x \"$TMPDIR/b.md\"",
            "gh api repos/acme/api/issues/7/comments >> log 2>&1",
            "curl https://x &> page",
            "gh pr view 7 >comment",
        ] {
            assert!(classes(command).is_empty(), "{command}");
        }
        assert_eq!(of("git push origin main > push.log 2>&1"), [Class::Push]);
        assert_eq!(of("gh pr comment 7 --body x >/tmp/out"), [Class::Comment]);
        assert_eq!(of("gh pr view 7 > >(sh)"), [Class::Unknown]);
        assert_eq!(of("gh pr view 7 >(sh)"), [Class::Unknown]);
    }

    #[test]
    fn a_script_given_to_a_shell_is_read_as_the_command_it_is() {
        // (These were no publication at all: the words `git push` were one argument to `sh`.)
        assert_eq!(of("sh -c 'git push origin main'"), [Class::Push]);
        assert_eq!(of("bash -lc \"gh pr create --fill\""), [Class::PullRequest]);
        assert_eq!(of("eval git push"), [Class::Push]);
        assert_eq!(of("git push $(git rev-parse --abbrev-ref HEAD)"), [Class::Unknown]);
    }

    #[test]
    fn a_refused_pull_request_covers_every_route_to_one_and_not_a_push() {
        let refused = refusals_of("gh pr create --fill");
        assert_eq!(refused, BTreeSet::from([Refusal::Class(Class::PullRequest)]));
        let covered = |command: &str| refused.iter().any(|r| r.covers(&classes(command)));
        assert!(covered("gh api -X POST repos/acme/api/pulls -f head=fix"));
        assert!(covered("curl -X POST https://api.github.com/repos/acme/api/pulls -d '{}'"));
        assert!(covered("sh -c 'gh pr create --fill'"));
        assert!(covered("curl -d x https://example.com/unknown"), "an effect that cannot be told is covered");
        assert!(!covered("git push origin fix"));
        assert!(!covered("git status"));
        assert_eq!(refusals_of("git push $(x)"), BTreeSet::from([Refusal::All]));
    }
}
