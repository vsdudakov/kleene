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
    "cd",
    "echo",
    "which",
    "basename",
    "dirname",
    "realpath",
    "sort",
    "comm",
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

/// What keeps `command` from being read-only, for the one who wrote it: the
/// part that is no known reader, or that the command redirects or substitutes.
pub fn obstacle(command: &str) -> Option<String> {
    let Some(parts) = parts(command) else {
        return Some("it redirects into a file, substitutes a command, or has an unclosed quote".into());
    };
    let part = parts.iter().find(|words| !reads_only(words))?;
    Some(format!("`{}` is not a read-only command", part.join(" ")))
}

/// The command's parts as words, or `None` when it redirects, substitutes,
/// or cannot be read (an unclosed quote).
pub(crate) fn parts(command: &str) -> Option<Vec<Vec<String>>> {
    split(command, false)
}

/// [`parts`], reading through output sent to a file too, which is no word of the command: for telling what a
/// command runs, not whether it writes.
pub(super) fn parts_past_redirects(command: &str) -> Option<Vec<Vec<String>>> {
    split(command, true)
}

fn split(command: &str, files: bool) -> Option<Vec<Vec<String>>> {
    // (The next word is where output goes.)
    let mut target = false;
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
            // (An empty word of its own, `''`: `sed -i '' …` on a Mac.)
            '\'' | '"' if word.is_empty() && chars.peek() == Some(&c) => {
                chars.next();
                if chars.peek().is_none_or(|next| next.is_whitespace() || ";|&".contains(*next))
                    && let Some(last) = parts.last_mut()
                {
                    last.push(String::new());
                }
            }
            '\'' | '"' => quote = Some(c),
            '$' if matches!(chars.peek(), Some('(' | '{' | '\'')) => return None,
            '>' if files => {
                // (A number before `>` is the descriptor redirected, not a word.)
                if word.chars().all(|c| c.is_ascii_digit()) {
                    word.clear();
                }
                end_word(&mut word, &mut parts, &mut target);
                while chars.next_if(|c| ">&|".contains(*c)).is_some() {}
                while chars.next_if_eq(&' ').is_some() {}
                // (`> >(…)` runs what is in it.)
                if chars.peek().is_some_and(|c| "(>".contains(*c)) {
                    return None;
                }
                target = true;
            }
            // (`&>` is one redirect, not the end of a command.)
            '&' if files && chars.peek() == Some(&'>') => end_word(&mut word, &mut parts, &mut target),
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
                end_word(&mut word, &mut parts, &mut target);
                parts.push(Vec::new());
            }
            // A line break outside quotes ends a command, like `;`.
            '\n' | '\r' => {
                end_word(&mut word, &mut parts, &mut target);
                parts.push(Vec::new());
            }
            c if c.is_whitespace() => end_word(&mut word, &mut parts, &mut target),
            c => word.push(c),
        }
    }
    if quote.is_some() {
        return None;
    }
    end_word(&mut word, &mut parts, &mut target);
    Some(parts.into_iter().filter(|p| !p.is_empty()).collect())
}

/// Ends the word, if there is one; where output goes (`target`) is not kept.
fn end_word(word: &mut String, parts: &mut [Vec<String>], target: &mut bool) {
    if !word.is_empty()
        && let Some(last) = parts.last_mut()
    {
        let word = std::mem::take(word);
        if !std::mem::take(target) {
            last.push(word);
        }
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

pub(super) fn reads_only(words: &[String]) -> bool {
    let Some(program) = words.first().map(String::as_str) else { return false };
    let args = &words[1..];
    if args.iter().any(|a| WRITING_FLAGS.contains(&a.as_str()) || a.starts_with("--output=")) {
        return false;
    }
    match program {
        // (`-o out`, `-oout` and `-uo out` all write `out`.)
        "sort" => !args.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('o')),
        "git" => git_reads_only(args),
        "sed" => sed_reads_only(args),
        "cargo" => args.first().is_some_and(|a| CARGO_READERS.contains(&a.as_str())),
        // `uniq in out` writes `out`: a second operand asks.
        "uniq" => args.iter().filter(|a| *a == "-" || !a.starts_with('-')).count() <= 1,
        p => READERS.contains(&p),
    }
}

/// `sed` that prints: no in-place flag (`-i…`, `--in-place`), no script
/// file, and scripts with no `w`/`W`/`e` command and no `w`/`e` flag on `s`.
fn sed_reads_only(args: &[String]) -> bool {
    let mut scripts: Vec<&str> = Vec::new();
    let mut named_script = false;
    let mut rest = args.iter();
    let mut first_free: Option<&str> = None;
    while let Some(arg) = rest.next() {
        if let Some(long) = arg.strip_prefix("--") {
            if long.starts_with("in-place") || long.starts_with("file") {
                return false;
            }
            if let Some(script) = long.strip_prefix("expression=") {
                scripts.push(script);
                named_script = true;
            } else if long == "expression" {
                let Some(script) = rest.next() else { return false };
                scripts.push(script);
                named_script = true;
            }
        } else if let Some(short) = arg.strip_prefix('-').filter(|s| !s.is_empty()) {
            // (`-I` is a Mac's `-i`.)
            if short.contains(['i', 'I', 'f']) {
                return false;
            }
            if let Some(at) = short.find('e') {
                let attached = &short[at + 1..];
                let script = if attached.is_empty() { rest.next().map(String::as_str) } else { Some(attached) };
                let Some(script) = script else { return false };
                scripts.push(script);
                named_script = true;
            }
        } else if first_free.is_none() {
            first_free = Some(arg);
        }
    }
    if !named_script {
        let Some(script) = first_free else { return false };
        scripts.push(script);
    }
    scripts.iter().all(|s| sed_script_reads_only(s))
}

/// One `sed` script: every command is one that only prints or edits the
/// stream. What cannot be read asks.
pub(super) fn sed_script_reads_only(script: &str) -> bool {
    let chars: Vec<char> = script.chars().collect();
    let mut i = 0;
    // Up to and past the next unescaped `delim`; `None` when it never comes.
    let past = |from: usize, delim: char| -> Option<usize> {
        let mut j = from;
        while j < chars.len() {
            match chars[j] {
                '\\' => j += 2,
                c if c == delim => return Some(j + 1),
                _ => j += 1,
            }
        }
        None
    };
    let line_end = |from: usize| chars[from..].iter().position(|c| *c == '\n').map_or(chars.len(), |p| from + p);
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() || matches!(c, ';' | '{' | '}' | '!' | ',' | '$' | '~') || c.is_ascii_digit() {
            i += 1;
            continue;
        }
        match c {
            '/' => match past(i + 1, '/') {
                Some(next) => i = next,
                None => return false,
            },
            '\\' => {
                let Some(&delim) = chars.get(i + 1) else { return false };
                match past(i + 2, delim) {
                    Some(next) => i = next,
                    None => return false,
                }
            }
            's' | 'y' => {
                let Some(&delim) = chars.get(i + 1) else { return false };
                let Some(middle) = past(i + 2, delim) else { return false };
                let Some(end) = past(middle, delim) else { return false };
                i = end;
                if c == 's' {
                    while i < chars.len() && (chars[i].is_ascii_alphanumeric()) {
                        if matches!(chars[i], 'w' | 'W' | 'e') {
                            return false;
                        }
                        i += 1;
                    }
                }
            }
            // Text or a file name to the end of the line (`r` only reads).
            'a' | 'i' | 'c' | 'r' | 'R' => i = line_end(i),
            ':' | 'b' | 't' | 'T' => {
                i += 1;
                while i < chars.len() && !matches!(chars[i], ';' | '\n' | '}') {
                    i += 1;
                }
            }
            'p' | 'P' | 'd' | 'D' | 'n' | 'N' | 'g' | 'G' | 'h' | 'H' | 'x' | 'l' | '=' | 'q' | 'Q' | 'z' | 'F' => {
                i += 1;
            }
            // `w`, `W` (write a file), `e` (run a command), anything unknown.
            _ => return false,
        }
    }
    true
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
            "grep -rhoP 't!\\(\"[^\"]+\"\\)' app/src/ui | sed 's/t!(\"//; s/\")$//' | sort | uniq -c | sort -rn",
            "comm -23 keys.txt known.txt",
            "cd app/src/ui && grep -rn 'literal' --include='*.rs' . | grep -v 't!' | head -80",
        ] {
            assert!(is_read_only(c), "{c}");
        }
        assert!(!is_read_only("sort a | uniq - out.txt"));
        assert_eq!(obstacle("grep x a | tee out").as_deref(), Some("`tee out` is not a read-only command"));
        assert!(obstacle("grep x a > out").is_some_and(|why| why.contains("redirects")));
        assert_eq!(obstacle("grep x a | sort"), None);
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
            "sort -oout a",
            "sort -uo out a",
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

    #[test]
    fn sed_reads_unless_it_edits_in_place_writes_or_runs() {
        for c in [
            "grep -n x a | sed 's/x/y/g'",
            "sed -n '1,20p' a.txt",
            "sed -e 's/error/E/' -e '/^$/d' a",
            "sed -E 's#a/b#c#2;p' a",
            "sed -n '/start/,/end/p' a",
        ] {
            assert!(is_read_only(c), "{c}");
        }
        for c in [
            "sed -i 's/x/y/' a",
            "sed -i.bak 's/x/y/' a",
            "sed -ni 's/x/y/p' a",
            "sed --in-place 's/x/y/' a",
            "sed -e 's/x/y/w out' a",
            "sed 's/x/y/e' a",
            "sed 'w out' a",
            "sed -n '/x/w out' a",
            "sed '1e date' a",
            "sed -f script.sed a",
            "sed --file=s a",
            "sed 's/x/y",
        ] {
            assert!(!is_read_only(c), "{c}");
        }
    }
}
