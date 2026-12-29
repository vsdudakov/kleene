//! The settings files, read: each is a JSON object, and where two name one setting the later file's holds.
//!
//! Everything that takes something from the settings (the permission rules, the hooks, the MCP servers, the
//! program's own settings, the artist's tools) reads the files here. A file that is not there, is empty or cannot
//! be read as JSON gives nothing: whoever starts the program says so before the work begins ([`read`] tells why).

use serde_json::Value;
use std::path::{Path, PathBuf};

/// What `file` holds: none when it is not there or is empty, else its JSON, or why it cannot be read as JSON.
pub fn read(file: &Path) -> Option<Result<Value, serde_json::Error>> {
    let text = std::fs::read_to_string(file).ok()?;
    (!text.trim().is_empty()).then(|| serde_json::from_str(&text))
}

/// Each of `files` that can be read as JSON, in the order given, with what it holds.
pub fn values(files: &[PathBuf]) -> Vec<(PathBuf, Value)> {
    files.iter().filter_map(|file| Some((file.clone(), read(file)?.ok()?))).collect()
}

/// The setting `key` of `files`, a later file's over an earlier one's; two objects are merged key by key.
pub fn merged(files: &[PathBuf], key: &str) -> Option<Value> {
    let mut found: Option<Value> = None;
    for (_, mut all) in values(files) {
        let Some(value) = all.as_object_mut().and_then(|all| all.remove(key)) else { continue };
        found = Some(match (found, value) {
            (Some(Value::Object(mut earlier)), Value::Object(later)) => {
                earlier.extend(later);
                Value::Object(earlier)
            }
            (_, value) => value,
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_later_file_holds_over_an_earlier_one_and_a_broken_file_gives_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &str| {
            std::fs::write(tmp.path().join(name), text).unwrap();
            tmp.path().join(name)
        };
        let files = [
            file("person.json", r#"{"mode": "plan", "tools": {"blender": "b", "unity": "u"}}"#),
            file("broken.json", "{not json"),
            file("empty.json", " \n"),
            tmp.path().join("none.json"),
            file("project.json", r#"{"mode": "auto", "tools": {"blender": "other"}}"#),
        ];
        let kept: Vec<PathBuf> = values(&files).into_iter().map(|(file, _)| file).collect();
        assert_eq!(kept, [files[0].clone(), files[4].clone()]);
        assert_eq!(merged(&files, "mode"), Some(json!("auto")));
        assert_eq!(merged(&files, "tools"), Some(json!({"blender": "other", "unity": "u"})));
        assert_eq!(merged(&files, "model"), None);
        assert!(matches!(super::read(&files[1]), Some(Err(_))), "a broken file says why");
        assert!(super::read(&files[2]).is_none() && super::read(&files[3]).is_none());
    }
}
