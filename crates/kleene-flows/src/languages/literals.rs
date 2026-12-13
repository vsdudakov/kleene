//! Shared lexical literal scanning; adapters may supply a language-specific parser.
/// The string literals of one file's text, outside comments, with their
/// lines, leaving out those whose nearest enclosing call is one of
/// `exclude_calls` (`t`, `tr!`, `i18n.t`: the last name before the `(`).
/// `rust`: a `'` starts a char or a lifetime, not a string.
pub fn literals_in(text: &str, exclude_calls: &[String], rust: bool) -> Vec<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line) = (0usize, 1usize);
    // Open parentheses and the call each belongs to.
    let mut calls: Vec<String> = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\n' => line += 1,
            '/' if next == Some('/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '#' if is_hash_comment(&chars, i) => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '/' if next == Some('*') => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i += 2;
                continue;
            }
            '(' => calls.push(name_before(&chars, i)),
            ')' => {
                calls.pop();
            }
            '"' | '\'' | '`' => {
                // A Rust lifetime or char ('a, 'x') is no string.
                if c == '\'' && rust && is_char_or_lifetime(&chars, i) {
                    i += 1;
                    continue;
                }
                // Python's triple quotes run to the next three.
                let triple = c != '`' && chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c);
                let start_line = line;
                let mut j = if triple { i + 3 } else { i + 1 };
                let mut value = String::new();
                let ends = |j: usize| {
                    if triple {
                        chars.get(j) == Some(&c) && chars.get(j + 1) == Some(&c) && chars.get(j + 2) == Some(&c)
                    } else {
                        chars[j] == c
                    }
                };
                while j < chars.len() && !ends(j) {
                    if chars[j] == '\\' && j + 1 < chars.len() {
                        value.push(chars[j]);
                        j += 1;
                    }
                    if chars[j] == '\n' {
                        line += 1;
                    }
                    value.push(chars[j]);
                    j += 1;
                }
                let inside =
                    calls.last().is_some_and(|name| exclude_calls.iter().any(|e| e.trim_end_matches('!') == name));
                if !inside {
                    out.push((start_line, value));
                }
                i = if triple { j + 3 } else { j + 1 };
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// `#` starts a comment in Python and shell, not in Rust attributes or JS
/// private names: only at a line's start (after spaces) or after a space.
fn is_hash_comment(chars: &[char], i: usize) -> bool {
    let next = chars.get(i + 1).copied();
    if matches!(next, Some('[' | '!' | '{')) {
        return false;
    }
    i == 0 || chars[i - 1].is_whitespace()
}

fn is_char_or_lifetime(chars: &[char], i: usize) -> bool {
    // 'x' and '\n' are chars; 'a without a closing quote nearby is a lifetime.
    match (chars.get(i + 1), chars.get(i + 2), chars.get(i + 3)) {
        (Some(_), Some('\''), _) | (Some('\\'), _, Some('\'')) => false,
        (Some(c), Some(d), _) => {
            c.is_alphanumeric() && (d.is_alphanumeric() || *d == '_' || d.is_whitespace() || *d == ',' || *d == '>')
        }
        _ => false,
    }
}

/// The name a `(` at `i` calls: the identifier right before it (`t`, `tr!`
/// as `tr`, `i18n.t` as `t`); empty when none.
fn name_before(chars: &[char], i: usize) -> String {
    let mut j = i;
    if j > 0 && chars[j - 1] == '!' {
        j -= 1;
    }
    let end = j;
    while j > 0 && (chars[j - 1].is_alphanumeric() || chars[j - 1] == '_') {
        j -= 1;
    }
    chars[j..end].iter().collect()
}
