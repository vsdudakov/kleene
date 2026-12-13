//! Replacing text in a file's text: exactly, or with the indentation of the lines a model copied wrong. No file
//! is read or written here; [`super::files`] does that.

#[derive(Debug, PartialEq, Eq)]
pub struct Applied {
    pub text: String,
    /// The 1-based line where `old` started.
    pub line: usize,
}

/// Lines shown around the closest match of a missed edit.
const EXCERPT_AROUND: usize = 6;

/// The lines of `text` around where `old`'s first line comes closest
/// (most of its words in common), numbered: a fresh copy to edit from.
pub fn nearest_excerpt(text: &str, old: &str) -> Option<String> {
    let first = old.lines().map(str::trim).find(|l| !l.is_empty())?;
    let words = |l: &str| -> Vec<String> {
        l.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).map(String::from).collect()
    };
    let wanted = words(first);
    let lines: Vec<&str> = text.lines().collect();
    let (best, score) = lines
        .iter()
        .enumerate()
        .map(|(i, l)| (i, words(l).iter().filter(|w| wanted.contains(w)).count()))
        .max_by_key(|(i, score)| (*score, std::cmp::Reverse(*i)))?;
    if score == 0 {
        return None;
    }
    let (from, to) = (best.saturating_sub(EXCERPT_AROUND), (best + EXCERPT_AROUND + 1).min(lines.len()));
    let width = to.to_string().len();
    Some((from..to).map(|i| format!("{:>width$} | {}", i + 1, lines[i])).collect::<Vec<_>>().join("\n"))
}

/// How many times `old` occurs in `text`, overlapping ones counted.
fn occurrences(text: &str, old: &str) -> usize {
    let Some(step) = old.chars().next().map(char::len_utf8) else { return 0 };
    let (mut count, mut from) = (0, 0);
    while let Some(at) = text[from..].find(old) {
        count += 1;
        // The next search starts one character after this match's start.
        from += at + step;
    }
    count
}

/// `text` with `old` replaced by `new`, when `old` occurs exactly once.
pub fn apply_edit(text: &str, old: &str, new: &str) -> Result<Applied, usize> {
    let count = occurrences(text, old);
    if count != 1 {
        return Err(count);
    }
    let at = text.find(old).unwrap_or(0);
    Ok(Applied { text: text.replacen(old, new, 1), line: text[..at].matches('\n').count() + 1 })
}

/// `text` with `old` replaced by `new` where `old` matches only once
/// line by line with each line's surrounding whitespace ignored — a small
/// model's copy with the indentation or trailing spaces wrong. `new` is
/// shifted by the indentation the first line was off by.
pub fn apply_loosely(text: &str, old: &str, new: &str) -> Option<Applied> {
    let old = old.trim_end_matches(['\n', ' ', '\t']).trim_start_matches('\n');
    let wanted: Vec<&str> = old.lines().map(str::trim).collect();
    if wanted.is_empty() || wanted.iter().all(|l| l.is_empty()) {
        return None;
    }
    // Each line with its own separator, so the text outside the edit keeps its.
    let pieces: Vec<&str> = text.split_inclusive('\n').collect();
    let bare = |piece: &'_ str| -> usize {
        let line = piece.strip_suffix('\n').unwrap_or(piece);
        line.strip_suffix('\r').unwrap_or(line).len()
    };
    let lines: Vec<&str> = pieces.iter().map(|p| &p[..bare(p)]).collect();
    let starts: Vec<usize> = (0..lines.len().saturating_sub(wanted.len() - 1))
        .filter(|&i| wanted.iter().enumerate().all(|(k, w)| lines[i + k].trim() == *w))
        .collect();
    let [at] = starts[..] else { return None };
    // The indentation is counted in characters: a no-break space is two bytes.
    let indent = |l: &str| l.chars().take_while(|c| c.is_whitespace()).count();
    let first_old = old.lines().next().unwrap_or_default();
    let (have, gave) = (indent(lines[at]), indent(first_old));
    let shifted: Vec<String> = new
        .lines()
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else if have >= gave {
                let more: String = lines[at].chars().take(have - gave).collect();
                format!("{more}{l}")
            } else {
                l.chars().skip((gave - have).min(indent(l))).collect()
            }
        })
        .collect();
    let last = at + wanted.len() - 1;
    let offset = |i: usize| pieces[..i].iter().map(|p| p.len()).sum::<usize>();
    // The lines found, without the last one's separator: that stays as it is.
    let (mut from, mut to) = (offset(at), offset(last) + lines[last].len());
    if shifted.is_empty() {
        // Nothing comes in their place: the lines go with a separator, the
        // last one's own, or the one before them when the file ends there.
        if pieces[last].len() > lines[last].len() {
            to = offset(last + 1);
        } else if at > 0 {
            from = offset(at - 1) + lines[at - 1].len();
        }
    }
    // New lines are joined the way the lines found were ended.
    let ending = |i: usize| &pieces[i][lines[i].len()..];
    let model = if ending(at).is_empty() && at > 0 { ending(at - 1) } else { ending(at) };
    let separator = if model == "\r\n" { "\r\n" } else { "\n" };
    let joined = format!("{}{}{}", &text[..from], shifted.join(separator), &text[to..]);
    Some(Applied { text: joined, line: at + 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_needs_one_occurrence_and_knows_its_line() {
        assert_eq!(apply_edit("a\nb\nc", "b", "B"), Ok(Applied { text: "a\nB\nc".into(), line: 2 }));
        assert_eq!(apply_edit("x x", "x", "y"), Err(2));
        assert_eq!(apply_edit("x", "", "y"), Err(0));
        assert_eq!(apply_edit("Цена: 1", "1", "2").unwrap().text, "Цена: 2");
    }

    #[test]
    fn a_piece_that_overlaps_itself_is_counted_at_every_place_it_starts() {
        assert_eq!(apply_edit("ababa", "aba", "x"), Err(2));
        assert_eq!(apply_edit("яяя", "яя", "x"), Err(2));
        assert_eq!(apply_edit("abab", "aba", "x").unwrap().text, "xb");
    }

    #[test]
    fn an_edit_with_the_indentation_wrong_still_applies_once() {
        let text = "fn a() {\n    let x = 1;\n    x + 1\n}\n";
        let applied = apply_loosely(text, "let x = 1;\nx + 1", "let x = 2;\nx + 2").unwrap();
        assert_eq!(applied.text, "fn a() {\n    let x = 2;\n    x + 2\n}\n");
        assert_eq!(applied.line, 2);
        assert!(apply_loosely("a\nb\na\nb\n", "a\nb", "c").is_none(), "twice");
        assert!(apply_loosely(text, "nowhere", "x").is_none());
    }

    #[test]
    fn a_loose_edit_keeps_the_line_endings_of_the_file_around_it() {
        let text = "fn a() {\r\n    let x = 1;\r\n    x + 1\r\n}\r\n";
        let two = apply_loosely(text, "let x = 1;", "let x = 2;\nlet y = 3;").unwrap();
        assert_eq!(two.text, "fn a() {\r\n    let x = 2;\r\n    let y = 3;\r\n    x + 1\r\n}\r\n");
        assert_eq!(apply_loosely("a\n  b\nc\n", "b", "").unwrap().text, "a\nc\n");
        assert_eq!(
            apply_loosely("\u{a0}let x = 1;\nend\n", " let x = 1;", " let x = 2;").unwrap().text,
            " let x = 2;\nend\n"
        );
    }

    #[test]
    fn an_edit_that_misses_shows_the_lines_where_it_meant() {
        let text = (1..=40)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("line 20", "    total = price * qty");
        let excerpt = nearest_excerpt(&text, "total = price * quantity").unwrap();
        assert!(excerpt.contains("20 |     total = price * qty"), "{excerpt}");
        assert!(!excerpt.contains(" 2 | line 2\n"));
    }
}
