//! What goes out to other people (a pull request, a review posted on one) is written the way the project asks:
//! its instructions often only link the procedure that says how ("[review](harness/skills/review/SKILL.md)"), and
//! that procedure links the shape ("[Posted comments](../../INTEGRATIONS.md#posted-comments)"). This finds them.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The repository's Markdown files the instruction files `files` link to, whose path has one of `words` as a
/// part ("review" finds `harness/skills/review/SKILL.md`), each with the sections they link to by an anchor;
/// within `budget` characters, each under its path. Only files inside `root` are read.
pub fn guidance(files: &[PathBuf], root: &Path, words: &[&str], budget: usize) -> String {
    let Ok(root) = root.canonicalize() else { return String::new() };
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut whole: Vec<PathBuf> = Vec::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        for (path, _) in links(file, &text, &root) {
            let shown = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().to_lowercase();
            let named = shown.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| words.contains(&part));
            if named && seen.insert(path.clone()) {
                whole.push(path);
            }
        }
    }
    let mut parts: Vec<(String, String)> = Vec::new();
    let mut sections: BTreeSet<(PathBuf, String)> = BTreeSet::new();
    for path in &whole {
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        parts.push((shown(path, &root), text.clone()));
        for (linked, anchor) in links(path, &text, &root) {
            if let Some(anchor) = anchor
                && !seen.contains(&linked)
                && sections.insert((linked.clone(), anchor.clone()))
                && let Some(part) = std::fs::read_to_string(&linked).ok().and_then(|t| section(&t, &anchor))
            {
                parts.push((format!("{}#{anchor}", shown(&linked, &root)), part));
            }
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    let share = budget / parts.len();
    parts
        .iter()
        .map(|(name, text)| format!("## {name}\n\n{}", text.chars().take(share).collect::<String>().trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn shown(path: &Path, root: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string()
}

/// The local Markdown files `text` (of `file`) links to, inside `root`, with the anchor of each link.
fn links(file: &Path, text: &str, root: &Path) -> Vec<(PathBuf, Option<String>)> {
    let dir = file.parent().unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("](") {
        rest = &rest[at + 2..];
        let Some(end) = rest.find(')') else { break };
        let target = rest[..end].split_whitespace().next().unwrap_or_default();
        rest = &rest[end..];
        if target.contains("://") || target.starts_with('#') || target.starts_with("mailto:") {
            continue;
        }
        let (path, anchor) = match target.split_once('#') {
            Some((p, a)) => (p, Some(a.to_lowercase())),
            None => (target, None),
        };
        if !path.to_lowercase().ends_with(".md") {
            continue;
        }
        let Ok(real) = dir.join(path).canonicalize() else { continue };
        if real.starts_with(root) && real.is_file() {
            out.push((real, anchor.filter(|a| !a.is_empty())));
        }
    }
    out
}

/// The section of Markdown `text` whose heading has the GitHub anchor `anchor`, up to the next heading of its
/// level or above.
fn section(text: &str, anchor: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let level = |l: &str| l.chars().take_while(|c| *c == '#').count();
    let heading = |l: &&str| level(l) > 0;
    // (A link a little behind its heading still finds it: "#posted-comments" for "Posted comments — short".)
    let start = lines.iter().position(|l| heading(l) && slug(l.trim_start_matches('#')) == anchor).or_else(|| {
        let lead = format!("{anchor}-");
        lines.iter().position(|l| heading(l) && slug(l.trim_start_matches('#')).starts_with(&lead))
    })?;
    let depth = level(lines[start]);
    let end =
        lines[start + 1..].iter().position(|l| (1..=depth).contains(&level(l))).map_or(lines.len(), |n| start + 1 + n);
    Some(lines[start..end].join("\n"))
}

/// A heading's anchor as GitHub makes it: lower case, spaces to `-`, other punctuation dropped.
fn slug(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_procedure_an_instruction_links_and_the_shape_it_links_are_found() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("harness/skills/review")).unwrap();
        std::fs::create_dir_all(root.join("harness/skills/dev")).unwrap();
        std::fs::write(
            root.join("AGENTS.md"),
            "- [review](harness/skills/review/SKILL.md#runner) · [dev](harness/skills/dev/SKILL.md) · [site](https://x.io/review.md)\n",
        )
        .unwrap();
        std::fs::write(
            root.join("harness/skills/review/SKILL.md"),
            "# Review\nPost one comment, shaped as [Posted comments](../../INTEGRATIONS.md#posted-comments).\n",
        )
        .unwrap();
        std::fs::write(root.join("harness/skills/dev/SKILL.md"), "# Dev\nnot this\n").unwrap();
        std::fs::write(
            root.join("harness/INTEGRATIONS.md"),
            "# Integrations\n## Slack\nno\n## Posted comments — short\nVerdict first.\n### Marker\nhidden head\n## Trello\nno\n",
        )
        .unwrap();
        let found = guidance(&[root.join("AGENTS.md")], root, &["review"], 10_000);
        assert!(found.contains("## harness/skills/review/SKILL.md\n\n# Review"), "{found}");
        assert!(found.contains(
            "## harness/INTEGRATIONS.md#posted-comments\n\n## Posted comments — short\nVerdict first.\n### Marker"
        ));
        assert!(!found.contains("Slack") && !found.contains("Trello") && !found.contains("not this"), "{found}");
        assert_eq!(guidance(&[root.join("AGENTS.md")], root, &["release"], 10_000), "");
    }

    #[test]
    fn an_anchor_is_made_as_github_makes_it() {
        assert_eq!(slug(" Voice and Slack"), "voice-and-slack");
        assert_eq!(slug("RULES › Worktrees"), "rules--worktrees");
    }
}
