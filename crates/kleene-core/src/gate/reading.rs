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
    // (`rg --pre <program>` runs the program on every file, `--hostname-bin` to name the machine.)
    "--pre",
    "--hostname-bin",
];
/// Readers none of whose flags writes or runs anything: a pattern the shell expands (`*`, `$x`) into an option
/// changes nothing they do. Of the others, `find . -name a -*` is `find . -name a -delete` beside a file so named.
const NO_FLAG_WRITES: &[&str] = &[
    "grep", "egrep", "fgrep", "cat", "head", "tail", "wc", "ls", "stat", "du", "echo", "basename", "dirname",
    "realpath", "nl", "cut", "tr", "comm", "which", "pwd", "cd",
];
/// `git branch` flags that only list.
const BRANCH_LISTING: &[&str] =
    &["-a", "-r", "-v", "-vv", "--list", "--all", "--remotes", "--show-current", "--no-color"];

/// Whether a command only reads: every part of it, and nothing the shell would expand.
pub fn is_read_only(command: &str) -> bool {
    let Some(parts) = marked(command) else { return false };
    !parts.is_empty() && parts.iter().all(|(words, wild)| !wild && reads_only(words))
}

/// What keeps `command` from being read-only, for the one who wrote it: the
/// part that is no known reader, or that the command redirects or substitutes.
pub fn obstacle(command: &str) -> Option<String> {
    let Some(parts) = marked(command) else {
        return Some("it redirects into a file, substitutes a command, or has an unclosed quote".into());
    };
    let (part, wild) = parts.iter().find(|(words, wild)| *wild || !reads_only(words))?;
    Some(if *wild && reads_only(part) {
        format!(
            "`{}` leaves the shell a pattern or a variable that may become an option of it: quote it",
            part.join(" ")
        )
    } else {
        format!("`{}` is not a read-only command", part.join(" "))
    })
}

/// The command's parts as words, or `None` when it redirects, substitutes,
/// or cannot be read (an unclosed quote).
pub(crate) fn parts(command: &str) -> Option<Vec<Vec<String>>> {
    Some(split(command, false)?.into_iter().map(|(words, _)| words).collect())
}

/// [`parts`], each with whether a word of it is one the shell may turn into an option (`-*`, `*`, `$x`, `{a,b}`)
/// of a program that has options that write: `find . -name a -*` is `find . -name a -delete` beside a file so
/// named. Such a part is not known to only read.
pub(super) fn marked(command: &str) -> Option<Vec<(Vec<String>, bool)>> {
    split(command, false)
}

/// [`parts`], reading through output sent to a file too, which is no word of the command: for telling what a
/// command runs, not whether it writes.
pub(super) fn parts_past_redirects(command: &str) -> Option<Vec<Vec<String>>> {
    Some(split(command, true)?.into_iter().map(|(words, _)| words).collect())
}

/// Splits a command into its parts and their words, each marked when the shell may expand it; none when it cannot be
/// read.
fn split(command: &str, files: bool) -> Option<Vec<(Vec<String>, bool)>> {
    // (The next word is where output goes.)
    let mut target = false;
    // (The word may become an option once the shell expands it.)
    let mut wild = false;
    let mut parts = vec![(Vec::new(), false)];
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
                c => {
                    wild |= c == '$' && opens_option(&word);
                    word.push(c);
                }
            }
            continue;
        }
        match c {
            // (An empty word of its own, `''`: `sed -i '' …` on a Mac.)
            '\'' | '"' if word.is_empty() && chars.peek() == Some(&c) => {
                chars.next();
                if chars.peek().is_none_or(|next| next.is_whitespace() || ";|&".contains(*next))
                    && let Some((last, _)) = parts.last_mut()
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
                end_word(&mut word, &mut parts, &mut target, &mut wild);
                while chars.next_if(|c| ">&|".contains(*c)).is_some() {}
                while chars.next_if_eq(&' ').is_some() {}
                // (`> >(…)` runs what is in it.)
                if chars.peek().is_some_and(|c| "(>".contains(*c)) {
                    return None;
                }
                target = true;
            }
            // (`&>` is one redirect, not the end of a command.)
            '&' if files && chars.peek() == Some(&'>') => {
                end_word(&mut word, &mut parts, &mut target, &mut wild);
            }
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
                end_word(&mut word, &mut parts, &mut target, &mut wild);
                parts.push((Vec::new(), false));
            }
            // A line break outside quotes ends a command, like `;`.
            '\n' | '\r' => {
                end_word(&mut word, &mut parts, &mut target, &mut wild);
                parts.push((Vec::new(), false));
            }
            c if c.is_whitespace() => end_word(&mut word, &mut parts, &mut target, &mut wild),
            c => {
                wild |= "*?[{$".contains(c) && opens_option(&word);
                word.push(c);
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    end_word(&mut word, &mut parts, &mut target, &mut wild);
    Some(parts.into_iter().filter(|(words, _)| !words.is_empty()).collect())
}

/// Whether what the shell puts in place of a pattern or a variable written here may begin with `-`: at the start
/// of a word, or after a `-` of its own.
fn opens_option(word: &str) -> bool {
    word.is_empty() || word.starts_with('-')
}

/// Ends the word, if there is one; where output goes (`target`) is not kept. A `wild` word given to a program
/// that has options that write marks the part.
fn end_word(word: &mut String, parts: &mut [(Vec<String>, bool)], target: &mut bool, wild: &mut bool) {
    let wild = std::mem::take(wild);
    if !word.is_empty()
        && let Some((last, marked)) = parts.last_mut()
    {
        let word = std::mem::take(word);
        if !std::mem::take(target) {
            *marked |= wild && last.first().is_some_and(|program| !NO_FLAG_WRITES.contains(&program.as_str()));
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

/// Whether one program with its arguments only reads.
pub(super) fn reads_only(words: &[String]) -> bool {
    let Some(program) = words.first().map(String::as_str) else { return false };
    let args = &words[1..];
    // (A long option may be cut short, `--outp=x`, and take its value joined, `--pre=sh`.)
    let writes = |a: &String| {
        WRITING_FLAGS.contains(&a.split_once('=').map_or(a.as_str(), |(name, _)| name)) || a.starts_with("--ou")
    };
    if args.iter().any(writes) {
        return false;
    }
    match program {
        // (`-o out`, `-oout` and `-uo out` all write `out`.)
        // (`--compress-program` runs one. `--o=out` is `--output` cut as short as `sort` takes it.)
        "sort" => !args.iter().any(|a| {
            a.starts_with("--co")
                || a.starts_with("--o")
                || a.starts_with('-') && !a.starts_with("--") && a.contains('o')
        }),
        // (`-C` writes a compiled magic file.)
        "file" => {
            !args.iter().any(|a| a.starts_with("--co") || a.starts_with('-') && !a.starts_with("--") && a.contains('C'))
        }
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

/// Whether a `git` command only reads; its options before the subcommand are read too.
fn git_reads_only(args: &[String]) -> bool {
    // Git's own options before the subcommand: `-C` takes the folder after it, which is no subcommand
    // (`git -C log reset --hard`); `-c` sets what git runs (`core.fsmonitor`, a pager), and asks, as any other.
    let mut rest = args.iter();
    let sub = loop {
        match rest.next().map(String::as_str) {
            Some("-C") if rest.next().is_some() => {}
            Some("--no-pager" | "-P" | "--no-optional-locks") => {}
            Some(sub) if !sub.starts_with('-') => break sub,
            _ => return false,
        }
    };
    if !GIT_READERS.contains(&sub) {
        return false;
    }
    if sub == "branch" {
        return rest.all(|a| BRANCH_LISTING.contains(&a.as_str()));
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
            "git -C app --no-pager log -3",
            "cat *.txt | grep -c x *",
            "find . -name '*.rs' -name \"*.toml\" | head",
            "find src/*.rs -newer a",
            "rg -n x src/*",
            "rg --pretty needle src",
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
            "sort --compress-program=sh a",
            "sort --o=out a",
            "file --co magic",
            "rg --pre rm x victim.txt",
            "rg --pre=rm x victim.txt",
            "git log --outp=x",
            "git -C log reset --hard",
            "git -c core.fsmonitor=x status",
            "find . -name victim.txt -*",
            "find . -name a *",
            "find . {-delete,}",
            "find . $X",
            "find . \"$X\"",
            "sort *",
            "file -C -m x",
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
