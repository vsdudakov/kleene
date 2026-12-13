//! The code index tools: `symbol`, `usages`, `implementations`, `outline`, `search`.

use super::Builtin;
use crate::code_index::Hit;
use crate::tools::{Outcome, ToolView};
use serde_json::Value;

const MOST_HITS: usize = 30;

impl Builtin {
    pub(super) fn lookup(&self, name: &str, args: &Value, context: &mut crate::tools::CallContext) -> Outcome {
        let key = match name {
            "outline" => "path",
            "search" => "query",
            _ => "name",
        };
        let what = args.get(key).and_then(Value::as_str).unwrap_or_default().trim();
        if what.is_empty() {
            return Outcome::failed(format!("Give `{key}`."));
        }
        let lines: Vec<String> = if name == "outline" {
            context.discovered.insert(what.into());
            self.index.outline(what)
        } else {
            let hits = match name {
                "symbol" => self.index.symbol(what),
                "usages" => self.index.usages(what),
                "implementations" => self.index.implementations(what),
                _ => self.index.search(what),
            };
            context.discovered.extend(hits.iter().take(MOST_HITS).map(|h| h.path.clone()));
            // (A folder or a file's name asked for: its files are the answer, before what mentions it.)
            if name == "search"
                && let Some(text) = listed(&crate::code_index::project_files(&self.root), what)
            {
                let rest = described(&hits);
                let also = if rest.is_empty() {
                    String::new()
                } else {
                    format!("\n\nMentioned in:\n{}", rest.iter().take(8).cloned().collect::<Vec<_>>().join("\n"))
                };
                let shown: Vec<String> = text.lines().map(String::from).collect();
                return Outcome::done(format!("{text}{also}"), ToolView::Lines(shown));
            }
            described(&hits)
        };
        if lines.is_empty() {
            return Outcome::done("Nothing found.", ToolView::Summary("Nothing found".into()));
        }
        let total = lines.len();
        let shown: Vec<String> = lines.into_iter().take(MOST_HITS).collect();
        let mut text = shown.join("\n");
        if total > MOST_HITS {
            text.push_str(&format!("\n… {} more, narrow the name or query", total - MOST_HITS));
        }
        let text = self.budget.clip(&text, "a narrower name or query");
        Outcome::done(text, ToolView::Lines(shown))
    }
}

/// Files a folder shows at once.
const MOST_FILES: usize = 200;

/// The project's files that `query` names: those under it when it is a folder (`crates/app/src`,
/// `src/voice/`), those whose path ends with it when it is a file's name or the end of a path
/// (`pipeline.rs`, `flow/mod.rs`). `None` when it names neither: a word or a phrase to look for.
/// A model looks for code by its place as often as by a word in it, and was told "Nothing found" of
/// a folder that holds a hundred files.
fn listed(files: &[String], query: &str) -> Option<String> {
    let query = query.trim().trim_start_matches("./").trim_end_matches('/');
    if query.is_empty() || query.contains(char::is_whitespace) {
        return None;
    }
    let under = format!("{query}/");
    let inside = |path: &str| path.starts_with(&under) || path.contains(&format!("/{under}"));
    let named = |path: &str| path == query || path.ends_with(&format!("/{query}")) && query.contains(['.', '/']);
    let mut found: Vec<&String> = files.iter().filter(|path| inside(path)).collect();
    let folder = !found.is_empty();
    if !folder {
        found = files.iter().filter(|path| named(path)).collect();
    }
    if found.is_empty() {
        return None;
    }
    let mut text = if folder { format!("{} files under {query}:\n", found.len()) } else { String::new() };
    text.push_str(&found.iter().take(MOST_FILES).map(|p| p.as_str()).collect::<Vec<_>>().join("\n"));
    if found.len() > MOST_FILES {
        text.push_str(&format!("\n… {} more, name a folder inside it", found.len() - MOST_FILES));
    }
    Some(text)
}

fn described(hits: &[Hit]) -> Vec<String> {
    hits.iter().map(Hit::describe).collect()
}

#[cfg(test)]
mod tests {
    use super::listed;

    fn files() -> Vec<String> {
        [
            "Cargo.toml",
            "crates/core/src/lib.rs",
            "crates/core/src/flow/mod.rs",
            "crates/app/src/voice/mod.rs",
            "docs/flow.md",
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn a_folder_asked_for_is_answered_with_its_files_and_a_file_s_name_with_where_it_is() {
        let all = files();
        let core = listed(&all, "crates/core/src/").unwrap();
        assert!(core.starts_with("2 files under crates/core/src:\ncrates/core/src/lib.rs\n"), "{core}");
        // (A folder named from the middle of its path, as it is said aloud.)
        assert!(listed(&all, "app/src/voice").unwrap().ends_with("crates/app/src/voice/mod.rs"));
        assert_eq!(listed(&all, "flow/mod.rs").unwrap(), "crates/core/src/flow/mod.rs");
        assert_eq!(listed(&all, "lib.rs").unwrap(), "crates/core/src/lib.rs");
        assert_eq!(listed(&all, "Cargo.toml").unwrap(), "Cargo.toml");
    }

    #[test]
    fn a_word_or_a_phrase_to_look_for_is_not_taken_for_a_place() {
        let all = files();
        assert_eq!(listed(&all, "pub trait Model"), None);
        assert_eq!(listed(&all, "mod"), None, "a word that is the end of no path");
        assert_eq!(listed(&all, "pipeline.rs"), None, "a file that is not there");
        assert_eq!(listed(&all, "src"), Some(listed(&all, "src/").unwrap()), "a folder's bare name is the folder");
    }
}
