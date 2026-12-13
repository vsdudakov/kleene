//! The code index: `ast-index`, in process for the agent, the fix harness and
//! context building. Started in the background so the prompt is usable at once;
//! a lookup waits for it to be ready.

use crate::interrupt::Interrupt;
use crate::process;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

const LOOKUP_TIMEOUT: Duration = Duration::from_secs(60);
const BUILD_TIMEOUT: Duration = Duration::from_mins(30);
const READY_WAIT: Duration = Duration::from_secs(300);

/// One place in the code a lookup found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: String,
    pub line: u64,
    pub kind: Option<String>,
    /// The signature, or the line's text.
    pub text: String,
}

impl Hit {
    pub fn describe(&self) -> String {
        let kind = self.kind.as_deref().map(|k| format!(" {k}")).unwrap_or_default();
        format!("{}:{}{kind} {}", self.path, self.line, self.text.trim())
    }
}

/// What the harness asks the code index.
pub trait CodeIndex: Send + Sync {
    fn symbol(&self, name: &str) -> Vec<Hit>;
    fn usages(&self, name: &str) -> Vec<Hit>;
    fn implementations(&self, name: &str) -> Vec<Hit>;
    /// The symbols of one file, one per line (`:line name [kind]`).
    fn outline(&self, path: &str) -> Vec<String>;
    fn search(&self, query: &str) -> Vec<Hit>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Readiness {
    Preparing,
    Ready,
}

/// `ast-index` over one project.
pub struct AstIndex {
    root: PathBuf,
    ready: Arc<(Mutex<Readiness>, Condvar)>,
}

impl AstIndex {
    /// Starts bringing the index up to date in the background.
    pub fn prepare(root: &Path) -> AstIndex {
        let ready = Arc::new((Mutex::new(Readiness::Preparing), Condvar::new()));
        let index = AstIndex { root: root.to_path_buf(), ready: Arc::clone(&ready) };
        let root = root.to_path_buf();
        thread::spawn(move || {
            update_or_rebuild(&root);
            let (state, changed) = &*ready;
            if let Ok(mut state) = state.lock() {
                *state = Readiness::Ready;
            }
            changed.notify_all();
        });
        index
    }

    /// Brings the index up to date now, on this thread.
    pub fn prepared_now(root: &Path) -> AstIndex {
        update_or_rebuild(root);
        AstIndex { root: root.to_path_buf(), ready: Arc::new((Mutex::new(Readiness::Ready), Condvar::new())) }
    }

    fn wait_ready(&self) {
        let (state, changed) = &*self.ready;
        if let Ok(guard) = state.lock() {
            let _ = changed.wait_timeout_while(guard, READY_WAIT, |s| *s == Readiness::Preparing);
        }
    }

    fn ask(&self, args: &[&str]) -> Option<String> {
        self.wait_ready();
        let cmd = index_command(&self.root, args);
        let out = process::run(cmd, LOOKUP_TIMEOUT, &Interrupt::default()).ok()?;
        out.success().then_some(out.text)
    }

    fn hits(&self, command: &str, name: &str) -> Vec<Hit> {
        self.ask(&[command, name, "--format", "json"]).map(|t| parse_hits(&t)).unwrap_or_default()
    }
}

/// Keep ephemeral projects off the user's shared cache-layout lease. The same
/// project reuses its cache for builds and lookups; isolated copies own theirs.
fn index_command(root: &Path, args: &[&str]) -> std::process::Command {
    let mut command = process::program("ast-index", args, root);
    let isolated = root.join(".kleene/isolated").is_file();
    if isolated || std::env::var_os("AST_INDEX_CACHE_DIR").is_none() {
        command.env("AST_INDEX_CACHE_DIR", root.join(".kleene/index-cache"));
    }
    if isolated {
        command.env_remove("AST_INDEX_DB_PATH");
    }
    command
}

/// `ast-index update`, and `rebuild` when it says there is no index yet.
fn update_or_rebuild(root: &Path) {
    let quiet = Interrupt::default();
    let update = process::run(index_command(root, &["update"]), BUILD_TIMEOUT, &quiet);
    let missing = match &update {
        Ok(out) => !out.success() || out.text.to_lowercase().contains("not found"),
        Err(_) => return,
    };
    if missing {
        let _ = process::run(index_command(root, &["rebuild"]), BUILD_TIMEOUT, &quiet);
    }
}

impl CodeIndex for AstIndex {
    fn symbol(&self, name: &str) -> Vec<Hit> {
        self.hits("symbol", name)
    }

    fn usages(&self, name: &str) -> Vec<Hit> {
        self.hits("usages", name)
    }

    fn implementations(&self, name: &str) -> Vec<Hit> {
        self.hits("implementations", name)
    }

    fn outline(&self, path: &str) -> Vec<String> {
        self.ask(&["outline", path]).map(|t| parse_outline(&t)).unwrap_or_default()
    }

    fn search(&self, query: &str) -> Vec<Hit> {
        self.hits("search", query)
    }
}

/// The project's files: `git ls-files`, else nothing (a project outside git
/// gets no `@` completion).
pub fn project_files(root: &Path) -> Vec<String> {
    let cmd = process::program("git", &["ls-files"], root);
    match process::run(cmd, LOOKUP_TIMEOUT, &Interrupt::default()) {
        Ok(out) if out.success() => out.text.lines().map(String::from).collect(),
        _ => Vec::new(),
    }
}

/// Hits from `ast-index … --format json`: an `items` list, or the lists of `search`.
pub fn parse_hits(json: &str) -> Vec<Hit> {
    let Ok(value) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    ["items", "symbols", "content_matches", "files", "references"]
        .iter()
        .filter_map(|key| value.get(key).and_then(Value::as_array))
        .flatten()
        .filter_map(hit_of)
        .collect()
}

fn hit_of(item: &Value) -> Option<Hit> {
    let path = item["path"].as_str()?.to_string();
    let text = ["signature", "context", "content", "name"]
        .iter()
        .find_map(|key| item[key].as_str())
        .unwrap_or_default()
        .to_string();
    Some(Hit { path, line: item["line"].as_u64().unwrap_or(0), kind: item["kind"].as_str().map(String::from), text })
}

/// The outline's symbol lines, without annotations.
pub fn parse_outline(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| l.starts_with(':') && !l.ends_with("[annotation]"))
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_come_from_items_and_search_lists() {
        let symbol =
            r#"{"items":[{"name":"format","kind":"function","line":4,"signature":"fn format()","path":"src/m.ts"}]}"#;
        let hits = parse_hits(symbol);
        assert_eq!(hits[0].describe(), "src/m.ts:4 function fn format()");
        let search = r#"{"content_matches":[{"content":"x()","line":2,"path":"a.rs"}],"files":[]}"#;
        assert_eq!(parse_hits(search)[0].text, "x()");
        assert!(parse_hits("not json").is_empty());
    }

    #[test]
    fn outline_keeps_symbols_and_drops_annotations() {
        let text = "Outline of src/cart.rs:\n  :3 Line [class]\n  :10 #[cfg] [annotation]\n  :6 total [function]\n";
        assert_eq!(parse_outline(text), [":3 Line [class]", ":6 total [function]"]);
    }
}
