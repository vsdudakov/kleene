//! What a review looks at: a unified diff split into files and hunks, the
//! hunks that fit the budget (largest first), and the symbols they change.

use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileDiff {
    pub path: String,
    /// The `diff --git` header lines up to the first hunk.
    pub header: String,
    pub hunks: Vec<Hunk>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Hunk {
    /// The new file's first line and line count (`@@ -a,b +start,len @@`).
    pub start: u64,
    pub len: u64,
    pub text: String,
}

static HUNK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@").expect("valid regex"));

/// A unified diff (`git diff`) as files and hunks.
pub fn parse(diff: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let path = rest.rsplit(" b/").next().unwrap_or(rest).to_string();
            files.push(FileDiff { path, header: format!("{line}\n"), hunks: Vec::new() });
            continue;
        }
        let Some(file) = files.last_mut() else { continue };
        if let Some(c) = HUNK.captures(line) {
            let start = c[1].parse().unwrap_or(0);
            let len = c.get(2).map_or(1, |m| m.as_str().parse().unwrap_or(1));
            file.hunks.push(Hunk { start, len, text: format!("{line}\n") });
        } else if let Some(hunk) = file.hunks.last_mut() {
            hunk.text.push_str(line);
            hunk.text.push('\n');
        } else {
            file.header.push_str(line);
            file.header.push('\n');
        }
    }
    files
}

/// The diff as shown to the model: the largest hunks that fit `max_chars`,
/// each file's in order; and what was left out, per file.
pub fn select(files: &[FileDiff], max_chars: usize) -> (Vec<FileDiff>, Vec<String>) {
    let mut order: Vec<(usize, usize)> =
        files.iter().enumerate().flat_map(|(f, file)| (0..file.hunks.len()).map(move |h| (f, h))).collect();
    order.sort_by_key(|&(f, h)| std::cmp::Reverse(files[f].hunks[h].text.len()));
    let mut kept = vec![vec![false; 0]; files.len()];
    for (f, file) in files.iter().enumerate() {
        kept[f] = vec![false; file.hunks.len()];
    }
    let mut size = 0;
    for (f, h) in order {
        let header = if kept[f].iter().any(|k| *k) { 0 } else { files[f].header.len() };
        let cost = files[f].hunks[h].text.len() + header;
        if size + cost <= max_chars {
            kept[f][h] = true;
            size += cost;
        }
    }
    let mut shown = Vec::new();
    let mut left_out = Vec::new();
    for (f, file) in files.iter().enumerate() {
        let hunks: Vec<Hunk> = file.hunks.iter().zip(&kept[f]).filter(|(_, k)| **k).map(|(h, _)| h.clone()).collect();
        let dropped = file.hunks.len() - hunks.len();
        if dropped > 0 {
            let lines: usize =
                file.hunks.iter().zip(&kept[f]).filter(|(_, k)| !**k).map(|(h, _)| h.text.lines().count()).sum();
            left_out.push(format!("{} ({dropped} of {} hunks, {lines} lines)", file.path, file.hunks.len()));
        }
        if !hunks.is_empty() {
            shown.push(FileDiff { path: file.path.clone(), header: file.header.clone(), hunks });
        }
    }
    (shown, left_out)
}

pub fn render(files: &[FileDiff]) -> String {
    let mut out = String::new();
    for f in files {
        out.push_str(&f.header);
        for h in &f.hunks {
            out.push_str(&h.text);
        }
    }
    out
}

/// Lines added and removed.
pub fn counts(files: &[FileDiff]) -> (usize, usize) {
    let lines = files.iter().flat_map(|f| f.hunks.iter()).flat_map(|h| h.text.lines().skip(1));
    lines.fold((0, 0), |(a, r), l| match l.as_bytes().first() {
        Some(b'+') => (a + 1, r),
        Some(b'-') => (a, r + 1),
        _ => (a, r),
    })
}

/// Names the added lines call, most likely first.
pub fn called_in_added(files: &[FileDiff]) -> Vec<String> {
    let added: String = files
        .iter()
        .flat_map(|f| f.hunks.iter())
        .flat_map(|h| h.text.lines().filter(|l| l.starts_with('+')).map(|l| format!("{}\n", &l[1..])))
        .collect();
    super::gather::called_names(&added)
}

/// A symbol of an outline (`:12 total [function]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub line: u64,
    pub name: String,
}

const KINDS: &[&str] =
    &["function", "method", "class", "struct", "interface", "type", "enum", "trait", "impl", "constant"];

pub fn outline_symbols(outline: &[String]) -> Vec<Symbol> {
    outline
        .iter()
        .filter_map(|l| {
            let (line, rest) = l.trim().strip_prefix(':')?.split_once(' ')?;
            let (name, kind) = rest.rsplit_once(" [")?;
            let line = line.parse().ok()?;
            KINDS.contains(&kind.trim_end_matches(']')).then(|| Symbol { line, name: name.trim().into() })
        })
        .collect()
}

/// The symbols a file's hunks change: those defined inside a hunk, and the
/// one each hunk starts in.
pub fn changed(symbols: &[Symbol], hunks: &[Hunk]) -> Vec<Symbol> {
    let mut out: Vec<Symbol> = Vec::new();
    for h in hunks {
        let mut line = h.start;
        let mut edited = std::collections::BTreeSet::new();
        for text in h.text.lines().filter(|text| !text.starts_with("@@")) {
            match text.as_bytes().first() {
                Some(b'+') => {
                    edited.insert(line);
                    line += 1;
                }
                Some(b'-') => {
                    edited.insert(line);
                }
                Some(b' ') => line += 1,
                _ => {}
            }
        }
        if !edited.is_empty() {
            for line in edited {
                if let Some(symbol) = symbols.iter().filter(|s| s.line <= line).max_by_key(|s| s.line)
                    && !out.contains(symbol)
                {
                    out.push(symbol.clone());
                }
            }
            continue;
        }
        let end = h.start + h.len.max(1);
        let enclosing = symbols.iter().filter(|s| s.line <= h.start).max_by_key(|s| s.line);
        let inside = symbols.iter().filter(|s| s.line > h.start && s.line < end);
        for s in enclosing.into_iter().chain(inside) {
            if !out.contains(s) {
                out.push(s.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/src/cart.rs b/src/cart.rs\nindex 1..2 100644\n--- a/src/cart.rs\n+++ b/src/cart.rs\n@@ -5,3 +5,3 @@ pub struct Line\n /// doc\n-    lines.iter().sum()\n+    lines.iter().skip(1).sum()\n@@ -20,1 +20,2 @@\n x\n+y\ndiff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-a\n+b\n";

    #[test]
    fn a_diff_parses_into_files_and_hunks() {
        let files = parse(DIFF);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "src/cart.rs");
        assert_eq!(files[0].hunks.len(), 2);
        assert_eq!((files[0].hunks[0].start, files[0].hunks[0].len), (5, 3));
        assert_eq!((files[1].hunks[0].start, files[1].hunks[0].len), (1, 1));
        assert_eq!(render(&files), DIFF);
        assert_eq!(counts(&files), (3, 2));
        assert_eq!(called_in_added(&files), ["iter", "skip", "sum"]);
    }

    #[test]
    fn selection_keeps_the_largest_hunks_and_says_what_it_left_out() {
        let files = parse(DIFF);
        let (shown, left) = select(&files, 200);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].hunks.len(), 1);
        assert!(shown[0].hunks[0].text.contains("skip(1)"));
        assert_eq!(left, ["src/cart.rs (1 of 2 hunks, 3 lines)", "README.md (1 of 1 hunks, 3 lines)"]);
        assert_eq!(select(&files, 10_000).1.len(), 0);
    }

    #[test]
    fn unchanged_neighbor_functions_in_hunk_context_do_not_expand_review_scope() {
        let symbols = vec![Symbol { line: 1, name: "unrelated".into() }, Symbol { line: 5, name: "changed".into() }];
        let files = parse(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,7 +1,7 @@\n fn unrelated() {\n     1;\n }\n \n fn changed() {\n-    old();\n+    new();\n }\n",
        );
        assert_eq!(changed(&symbols, &files[0].hunks), [symbols[1].clone()]);
    }

    #[test]
    fn changed_symbols_come_from_the_outline() {
        let outline: Vec<String> =
            [":3 Line [class]", ":6 total [function]", ":10 #[cfg] [annotation]", ":19 other [function]"]
                .iter()
                .map(|s| (*s).to_string())
                .collect();
        let symbols = outline_symbols(&outline);
        assert_eq!(symbols.len(), 3);
        let hunks =
            vec![Hunk { start: 7, len: 3, text: String::new() }, Hunk { start: 18, len: 4, text: String::new() }];
        let names: Vec<String> = changed(&symbols, &hunks).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["total", "other"]);
    }
}
