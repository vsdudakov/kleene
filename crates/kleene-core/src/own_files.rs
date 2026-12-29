//! The person's and the project's own files (commands, skills, agents, flows), found and opened one way.
//!
//! Each kind is kept in several folders, the project's before the person's. [`load`] walks them in that order,
//! a folder's entries sorted by name, and the first of a name wins: a project's file hides the person's of the
//! same name. A markdown file may begin with front matter, a block of `key: value` lines between two `---`
//! lines: [`front_matter`] cuts it off the text, and [`field`] reads one key of it as YAML writes it.

use std::fs;
use std::path::{Path, PathBuf};

/// What `parse` makes of each entry of `dirs` that is `wanted`, the folders in order and a folder's entries
/// sorted; of two with one `name`, the first is kept. An entry `parse` gives nothing for is left out.
pub fn load<T>(
    dirs: &[PathBuf],
    wanted: impl Fn(&Path) -> bool,
    mut parse: impl FnMut(&Path) -> Option<T>,
    name: impl Fn(&T) -> &str,
) -> Vec<T> {
    let mut out: Vec<T> = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| wanted(p)).collect();
        found.sort();
        for entry in found {
            if let Some(one) = parse(&entry)
                && !out.iter().any(|o| name(o) == name(&one))
            {
                out.push(one);
            }
        }
    }
    out
}

/// Whether `path` is named `<something>.<extension>`.
pub fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|e| e == extension)
}

/// The text of `file`, its lines ending as Unix ends them: a file checked out or saved on Windows (`\r\n`) is
/// read as any other, so its front matter does not become its body.
pub fn read(file: &Path) -> Option<String> {
    Some(fs::read_to_string(file).ok()?.replace("\r\n", "\n"))
}

/// `text` as its front matter (the lines between a first `---` line and the next) and the body after it; with no
/// front matter, an empty head and the whole text.
pub fn front_matter(text: &str) -> (&str, &str) {
    match text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---")) {
        Some((head, body)) => (head, body.trim_start_matches(|c| c != '\n').trim_start_matches('\n')),
        None => ("", text),
    }
}

/// A key's value in YAML front matter: a plain or quoted scalar (a ` #` comment after a plain one dropped), or a
/// block (`|`, `>`) of the lines indented under the key, joined by spaces.
pub fn field(head: &str, key: &str) -> Option<String> {
    let lines: Vec<&str> = head.lines().collect();
    let at = lines
        .iter()
        .position(|l| !l.starts_with([' ', '\t']) && l.split_once(':').is_some_and(|(k, _)| k.trim() == key))?;
    let value = lines[at].split_once(':')?.1.trim();
    if value.starts_with(['|', '>']) {
        let block: Vec<&str> = lines[at + 1..]
            .iter()
            .take_while(|l| l.trim().is_empty() || l.starts_with([' ', '\t']))
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();
        return Some(block.join(" "));
    }
    // (Quoted as YAML quotes: in single quotes `''` is one quote; in double quotes a backslash escapes.)
    if let Some(inner) = value.strip_prefix('\'') {
        let mut out = String::new();
        let mut chars = inner.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\'' if chars.peek() == Some(&'\'') => {
                    chars.next();
                    out.push('\'');
                }
                '\'' => break,
                c => out.push(c),
            }
        }
        return Some(out);
    }
    if let Some(inner) = value.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => break,
                },
                '"' => break,
                c => out.push(c),
            }
        }
        return Some(out);
    }
    Some(value.split_once(" #").map_or(value, |(v, _)| v).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_of_front_matter_is_read_as_yaml_writes_it() {
        let head =
            "name: a\ndescription: |\n  Line one\n  and two.\nflag: true # only the person\nquoted: \"x: y\"\nnext: 1";
        assert_eq!(field(head, "description").as_deref(), Some("Line one and two."));
        assert_eq!(field(head, "flag").as_deref(), Some("true"));
        assert_eq!(field(head, "quoted").as_deref(), Some("x: y"));
        assert_eq!(field(head, "missing"), None);
        assert_eq!(field("d: 'the user''s'", "d").as_deref(), Some("the user's"));
        assert_eq!(field("d: \"say \\\"hi\\\"\"", "d").as_deref(), Some("say \"hi\""));
    }

    #[test]
    fn front_matter_is_cut_off_the_text_and_a_text_with_none_is_all_body() {
        assert_eq!(front_matter("---\nname: a\n---\nBody.\n"), ("name: a", "Body.\n"));
        assert_eq!(front_matter("---\nname: a\n--- \n\nBody."), ("name: a", "Body."));
        assert_eq!(front_matter("Body.\n---\nmore"), ("", "Body.\n---\nmore"));
    }

    #[test]
    fn the_first_folder_s_file_wins_over_a_later_one_of_its_name_and_a_folder_is_read_sorted() {
        let tmp = tempfile::tempdir().unwrap();
        let (project, user) = (tmp.path().join("project"), tmp.path().join("user"));
        for (dir, name, text) in
            [(&project, "b.md", "project b"), (&project, "a.md", "project a"), (&user, "a.md", "user a")]
        {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join(name), text).unwrap();
        }
        fs::write(user.join("c.txt"), "not wanted").unwrap();
        fs::write(user.join("d.md"), "").unwrap();
        let dirs = [project, tmp.path().join("none"), user];
        let parse = |file: &Path| {
            let text = read(file).filter(|text| !text.is_empty())?;
            Some((file.file_stem()?.to_string_lossy().into_owned(), text))
        };
        let found = load(&dirs, |p| has_extension(p, "md"), parse, |(name, _)| name);
        assert_eq!(found, [("a".to_string(), "project a".to_string()), ("b".to_string(), "project b".to_string())]);
    }
}
