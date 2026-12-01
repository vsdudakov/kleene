//! Telling a shell command that only reads from one that may change
//! something. A read-only command runs without asking, in every mode.
//!
//! A command is read-only when every part of it — split on `&&`, `||`, `;`,
//! `|` and line breaks — is a known reader with no flag that writes, and nothing is
//! redirected into a file (`2>/dev/null` and `2>&1` are fine). Substitutions
//! (`$(…)`, `${…}`, backticks) — inside double quotes too, where the shell
//! still runs them —, process substitution, heredocs and here-strings
//! (`<`), ANSI quoting (`$'…'`), an escape outside quotes and anything
//! unknown are not read-only: what cannot be proved to only read, asks.
//! Single-quoted text is literal.

/// Readers whose every use only reads, unless a flag in `WRITING_FLAGS` says otherwise.
const READERS: &[&str] = &[
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "cat",
    "head",
    "tail",
    "wc",
    "ls",
    "find",
    "file",
    "stat",
    "tree",
    "pwd",
    "echo",
    "which",
    "basename",
    "dirname",
    "realpath",
    "sort",
    "cut",
    "tr",
    "nl",
    "du",
    "ast-index",
];
const GIT_READERS: &[&str] = &["status", "log", "diff", "show", "branch", "rev-parse", "ls-files", "blame"];
const CARGO_READERS: &[&str] = &["metadata", "tree"];
/// Flags that make a reader write or run something.
const WRITING_FLAGS: &[&str] = &[
    "-exec",
    "-execdir",
    "-ok",
    "-okdir",
    "-delete",
    "-fprint",
    "-fprint0",
    "-fprintf",
    "-fls",
    "--in-place",
    "-o",
    "--output",
];
/// `git branch` flags that only list.
const BRANCH_LISTING: &[&str] =
    &["-a", "-r", "-v", "-vv", "--list", "--all", "--remotes", "--show-current", "--no-color"];

pub fn is_read_only(command: &str) -> bool {
    let Some(parts) = parts(command) else { return false };
    !parts.is_empty() && parts.iter().all(|words| reads_only(words))
}

/// The command's parts as words, or `None` when it redirects, substitutes,
/// or cannot be read (an unclosed quote).
fn parts(command: &str) -> Option<Vec<Vec<String>>> {
    let mut parts = vec![Vec::new()];
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        // Single quotes are literal; double quotes still expand `$(…)`,
        // `${…}` and backticks, so those are as unsafe there as outside.
        if quote == Some('\'') {
            if c == '\'' {
                quote = None;
            } else {
                word.push(c);
            }
            continue;
        }
        if quote == Some('"') {
            match c {
                '"' => quote = None,
                '\\' => {
                    // `\$`, `\``, `\"`, `\\` are literal in double quotes.
                    word.push(c);
                    if let Some(next) = chars.next() {
                        word.push(next);
                    }
                }
                '`' => return None,
                '$' if matches!(chars.peek(), Some('(' | '{')) => return None,
                c => word.push(c),
            }
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '$' if matches!(chars.peek(), Some('(' | '{' | '\'')) => return None,
            '>' => {
                if !harmless_redirect(&word, &mut chars) {
                    return None;
                }
                word.clear();
            }
            // Input redirection, heredocs, process substitution, backticks;
            // an escape outside quotes is not worth proving harmless.
            '<' | '`' | '\\' => return None,
            '&' | '|' | ';' => {
                if c != ';' && chars.peek() == Some(&c) {
                    chars.next();
                } else if c == '&' {
                    return None;
                }
                end_word(&mut word, &mut parts);
                parts.push(Vec::new());
            }
            // A line break outside quotes ends a command, like `;`.
            '\n' | '\r' => {
                end_word(&mut word, &mut parts);
                parts.push(Vec::new());
            }
            c if c.is_whitespace() => end_word(&mut word, &mut parts),
            c => word.push(c),
        }
    }
    if quote.is_some() {
        return None;
    }
    end_word(&mut word, &mut parts);
    Some(parts.into_iter().filter(|p| !p.is_empty()).collect())
}

fn end_word(word: &mut String, parts: &mut [Vec<String>]) {
    if !word.is_empty()
        && let Some(last) = parts.last_mut()
    {
        last.push(std::mem::take(word));
    }
}

/// `2>/dev/null`, `>/dev/null`, `2>&1`: the word before `>` is a descriptor
/// (or nothing) and the target is `/dev/null` or another descriptor.
fn harmless_redirect(before: &str, chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> bool {
    if !before.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    if chars.peek() == Some(&'>') {
        return false;
    }
    while chars.peek().is_some_and(|c| *c == ' ') {
        chars.next();
    }
    let mut target = String::new();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() || matches!(c, '|' | ';' | '&') && !(target.is_empty() && c == '&') {
            break;
        }
        target.push(c);
        chars.next();
    }
    target == "/dev/null"
        || (target.starts_with('&') && target[1..].chars().all(|c| c.is_ascii_digit()) && target.len() > 1)
}

fn reads_only(words: &[String]) -> bool {
    let Some(program) = words.first().map(String::as_str) else { return false };
    let args = &words[1..];
    if args.iter().any(|a| WRITING_FLAGS.contains(&a.as_str()) || a.starts_with("--output=")) {
        return false;
    }
    match program {
        "git" => git_reads_only(args),
        "cargo" => args.first().is_some_and(|a| CARGO_READERS.contains(&a.as_str())),
        p => READERS.contains(&p),
    }
}

fn git_reads_only(args: &[String]) -> bool {
    let Some(sub) = args.iter().find(|a| !a.starts_with('-')) else { return false };
    if !GIT_READERS.contains(&sub.as_str()) {
        return false;
    }
    let rest = args.iter().skip_while(|a| *a != sub).skip(1);
    if sub == "branch" {
        return rest.into_iter().all(|a| BRANCH_LISTING.contains(&a.as_str()));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readers_and_their_pipelines_read_only() {
        for c in [
            "grep -m1 '^name' app/Cargo.toml",
            "grep -i todo src/a.rs",
            "rg -n \"fn main\" src",
            "git log --oneline | head -5",
            "git status && git diff --stat",
            "find . -name '*.rs' | wc -l",
            "cat a.txt 2>/dev/null || echo none",
            "ls -la src; tree -L 2",
            "cargo metadata --no-deps --format-version 1",
            "ast-index symbol Session --format json",
            "git branch -a",
            "grep x a 2>&1 | head",
            "echo '$(touch marker)'",
            "grep '`id`' a",
            "grep \"\\$(\" a",
            "echo \"$HOME\"",
            "echo 'a\nb'",
            "grep x a\ncat b",
        ] {
            assert!(is_read_only(c), "{c}");
        }
    }

    #[test]
    fn anything_that_may_write_asks() {
        for c in [
            "grep x > out",
            "cat a >> b",
            "find . -delete",
            "find . -name x -exec rm {} \\;",
            "cat a && rm b",
            "git log | tee out",
            "sort -o out a",
            "git commit -m x",
            "git branch -D old",
            "cargo test -q",
            "echo $(rm -rf x)",
            "echo `id`",
            "ls &",
            "cat 'unclosed",
            "",
            "FOO=1 ls",
            "echo \"$(touch marker)\"",
            "echo \"a $(touch m) b\"",
            "echo \"x `touch m`\"",
            "echo \"'$(touch m)'\"",
            "echo $'\\x41'",
            "echo \\$(touch m)",
            "echo \"${x:=y}\"",
            "echo ${x:=y}",
            "cat <<EOF",
            "cat <<< x",
            "diff <(ls) <(ls a)",
            "echo ok\ntouch marker",
            "echo ok\r\ntouch marker",
            "ls\rtouch marker",
        ] {
            assert!(!is_read_only(c), "{c}");
        }
    }
}
