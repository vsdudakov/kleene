//! What a publishing command does, as far as kleene recognizes it.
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
    /// The refusals, locked; a lock poisoned by a panic is taken all the same.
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
    /// Forgets every refusal.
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

/// The command as its commands, one a piece, and the scripts it feeds to a shell. What is not a command is left
/// out: the text of a heredoc (a file being written, a Python script: `python3 - <<EOF` with the words "git push"
/// in it publishes nothing a shell would), and where input is taken from (`</dev/null`). A heredoc read by a shell
/// is a script, and is given as one. A piece ends at `;`, `&&`, `||`, `|` or a line's end outside quotes and
/// substitutions, so that what cannot be read in one command (`git commit -m "$(…)"`) does not hide what the
/// next one is (`&& git push`).
fn pieces(command: &str) -> (Vec<String>, Vec<String>) {
    let (mut pieces, mut scripts) = (vec![String::new()], Vec::new());
    // (Heredocs begun on this line: the word that ends each, whether its tabs are stripped, and the piece it is of.)
    let mut begun: Vec<(String, bool, usize)> = Vec::new();
    let (mut quote, mut depth) = (None::<char>, 0usize);
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        let piece = pieces.last_mut().expect("never empty");
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('"') | None, '\\') => {
                piece.push(c);
                piece.extend(chars.next());
                continue;
            }
            (Some('"') | None, '$') if chars.peek() == Some(&'(') => depth += 1,
            (Some('"') | None, ')') if depth > 0 => depth -= 1,
            (None, '\'' | '"') => quote = Some(c),
            // (In a substitution too, where the quotes around it do not hold: `-m "$(cat <<'EOF' … EOF)"`.)
            (_, '<') if (quote.is_none() || depth > 0) && quote != Some('\'') && chars.peek() == Some(&'<') => {
                chars.next();
                if chars.peek() == Some(&'<') {
                    piece.push_str("<<");
                } else {
                    let tabs = chars.next_if_eq(&'-').is_some();
                    while chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
                    let mut end = String::new();
                    while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !";|&<>()".contains(*c)) {
                        end.push(c);
                    }
                    let end = end.replace(['\'', '"', '\\'], "");
                    begun.push((end, tabs, pieces.len() - 1));
                    continue;
                }
            }
            (None, '<') if depth == 0 && chars.peek() != Some(&'(') => {
                // (Where its input comes from is no word of the command.)
                while chars.next_if(|c| *c == ' ' || *c == '&').is_some() {}
                while chars.next_if(|c| !c.is_whitespace() && !";|&<>()".contains(*c)).is_some() {}
                continue;
            }
            (_, '\n') if !begun.is_empty() => {
                for (end, tabs, from) in std::mem::take(&mut begun) {
                    // (A shell reads it: the command it is given to, or the one that is piped to: `cat <<EOF | sh`.)
                    let shell = pieces[from..]
                        .iter()
                        .flat_map(|piece| piece.split_whitespace())
                        .any(|word| matches!(word.rsplit('/').next(), Some("sh" | "bash" | "zsh" | "dash" | "ksh")));
                    let mut body = String::new();
                    loop {
                        let mut line = String::new();
                        let mut ended = true;
                        for c in chars.by_ref() {
                            if c == '\n' {
                                ended = false;
                                break;
                            }
                            line.push(c);
                        }
                        let text = if tabs { line.trim_start_matches('\t') } else { line.as_str() };
                        if text.trim_end() == end || (ended && line.is_empty()) {
                            break;
                        }
                        body.push_str(text);
                        body.push('\n');
                        if ended {
                            break;
                        }
                    }
                    if shell {
                        scripts.push(body);
                    }
                }
                if quote.is_none() && depth == 0 {
                    pieces.push(String::new());
                } else {
                    pieces.last_mut().expect("never empty").push('\n');
                }
                continue;
            }
            (None, ';' | '\n') if depth == 0 => {
                pieces.push(String::new());
                continue;
            }
            (None, '&' | '|') if depth == 0 => {
                // (`2>&1` and `&>` are one command still.)
                let redirect = c == '&' && (piece.ends_with('>') || chars.peek() == Some(&'>'));
                if !redirect {
                    chars.next_if_eq(&c);
                    pieces.push(String::new());
                    continue;
                }
            }
            _ => {}
        }
        pieces.last_mut().expect("never empty").push(c);
    }
    pieces.retain(|piece| !piece.trim().is_empty());
    (pieces, scripts)
}

/// What a command publishes, its pieces and the scripts it holds read each on its own.
fn classes_within(command: &str, depth: usize) -> BTreeSet<Class> {
    let (pieces, scripts) = pieces(command);
    let mut found: BTreeSet<Class> = scripts.iter().flat_map(|script| nested(script, depth)).collect();
    for piece in &pieces {
        found.extend(classes_of_one(piece, depth));
    }
    found
}

/// `command` with each `$(…)`, `` `…` `` and `${…}` replaced by a word, and what the first two run.
fn past_substitutions(command: &str) -> (String, Vec<String>) {
    let (mut out, mut run) = (String::new(), Vec::new());
    let mut chars = command.chars().peekable();
    let mut single = false;
    while let Some(c) = chars.next() {
        match c {
            '\'' => single = !single,
            '\\' if !single => {
                out.push(c);
                out.extend(chars.next());
                continue;
            }
            '$' if !single && matches!(chars.peek(), Some('(' | '{')) => {
                let open = chars.next().unwrap_or('(');
                let close = if open == '(' { ')' } else { '}' };
                let (mut inner, mut depth) = (String::new(), 1usize);
                for c in chars.by_ref() {
                    if c == open {
                        depth += 1;
                    } else if c == close {
                        depth -= 1;
                    }
                    if depth == 0 {
                        break;
                    }
                    inner.push(c);
                }
                if open == '(' {
                    run.push(inner);
                }
                out.push_str("SUBSTITUTED");
                continue;
            }
            '`' if !single => {
                run.push(chars.by_ref().take_while(|c| *c != '`').collect());
                out.push_str("SUBSTITUTED");
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    (out, run)
}

/// What one piece of a command publishes; `Unknown` when a publisher's words cannot be read.
fn classes_of_one(command: &str, depth: usize) -> BTreeSet<Class> {
    let Some(parts) = super::reading::parts_past_redirects(command) else {
        // (With a substitution it cannot be read whole: what the substitution runs is read as a command of its own,
        // and the command around it without it. `gh run view "$(git rev-parse HEAD)"` reads twice and publishes
        // nothing; a publisher whose words are substituted, `git push $(…)`, is one whose effect cannot be told.)
        let (around, run) = past_substitutions(command);
        if around == command || depth >= 4 || super::reading::parts_past_redirects(&around).is_none() {
            return if PUBLISHER.is_match(command) { BTreeSet::from([Class::Unknown]) } else { BTreeSet::new() };
        }
        let mut found: BTreeSet<Class> = run.iter().flat_map(|inner| nested(inner, depth)).collect();
        if !classes_of_one(&around, depth + 1).is_empty() {
            found.insert(Class::Unknown);
        }
        return found;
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

/// What a script inside a command publishes; `Unknown` past depth 4.
fn nested(script: &str, depth: usize) -> BTreeSet<Class> {
    if depth >= 4 {
        return BTreeSet::from([Class::Unknown]);
    }
    classes_within(script, depth + 1)
}

/// What one program with its arguments publishes, if anything.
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

/// What a `gh` command publishes, if anything.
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

/// The class of what is sent to the URL among the arguments.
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
            return words.any(|word| word.contains("mutation"));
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
    fn what_is_not_a_command_does_not_make_one_a_publication_and_does_not_hide_one() {
        // (Each of these asked the person, in auto mode: 60 of the 141 questions of 1826 commands of real work.)
        let script = "cd repo && python3 - <<'EOF'\np = 'TASKS.md'\ns = open(p).read().replace('x', 'git push and gh pr create')\nEOF";
        assert!(classes(script).is_empty(), "the text of a script is not a shell's");
        assert!(classes("cat > notes.md <<EOF\nthen `git push`, then curl -d x\nEOF").is_empty());
        assert!(classes("rmdir \"$TMPDIR/x\"; cat > $TMPDIR/l.sh <<'E'\napt-get install -y curl\nE\nls").is_empty());
        assert_eq!(of("git push origin v1.0.18 </dev/null 2>&1 | tail -3; echo push=$?"), [Class::Push]);
        assert_eq!(of("git tag v1 </dev/null; GIT_TERMINAL_PROMPT=0 git push origin v1 </dev/null"), [Class::Push]);
        // (What one command cannot be read for does not hide the next.)
        let commit = "git add -A && git commit -q -m \"$(cat <<'EOF'\nA message; with git push in it\nEOF\n)\" && git push origin main";
        assert_eq!(of(commit), [Class::Push]);
        assert_eq!(of("git commit -m \"$(date)\" && gh pr create --fill"), [Class::PullRequest]);
        // (A heredoc a shell reads is a script; a publisher that cannot be read is still unknown.)
        assert_eq!(of("bash <<EOF\ngit push origin main\nEOF"), [Class::Push]);
        assert_eq!(of("ssh host sh <<'E'\ngh pr create --fill\nE"), [Class::PullRequest]);
        assert_eq!(of("echo ok; git push $(git rev-parse --abbrev-ref HEAD)"), [Class::Unknown]);
        assert_eq!(of("echo $(git push)"), [Class::Push], "what a substitution runs is a command");
        assert_eq!(of("cat <<EOF | sh\ngit push\nEOF"), [Class::Push], "piped to a shell, it is a script too");
        // (Reading with a substitution publishes nothing: 14 more of those questions.)
        for reads in [
            "id=$(gh run list --workflow ci.yml --commit \"$(git rev-parse HEAD)\" -L 1 --json databaseId -q '.[0].databaseId'); gh run watch \"$id\"",
            "for i in $(seq 1 15); do s=$(gh run view 49 --json status -q .status); echo \"$(date +%T) $s\"; sleep 15; done",
            "echo \"=== $(curl -sL -m 25 -o p.txt -w '%{http_code}' \"$2\")\"",
        ] {
            assert!(classes(reads).is_empty(), "{reads}");
        }
        assert_eq!(of("gh pr comment 7 --body \"$(cat r.md)\""), [Class::Unknown]);
        assert_eq!(of("x=`gh pr create --fill`"), [Class::PullRequest]);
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
