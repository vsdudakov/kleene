//! The shape of a project, read from its manifests so the model does not
//! spend turns discovering it: a Cargo workspace's members and their package
//! names, a package.json's name, workspaces and scripts, a pyproject's name
//! and tests, and the check the harness would run.

use serde_json::Value;
use std::fs;
use std::path::Path;

const MOST_MEMBERS: usize = 40;
const MOST_SCRIPTS: usize = 12;
const SCRIPT_CHARS: usize = 80;

/// Backward-compatible project description with the built-in adapters.
pub fn describe(root: &Path) -> Vec<String> {
    crate::languages::Registry::default().describe_project(root)
}

fn read_toml(path: &Path) -> Option<toml::Table> {
    fs::read_to_string(path).ok()?.parse().ok()
}

pub(super) fn cargo(root: &Path) -> Vec<String> {
    let Some(manifest) = read_toml(&root.join("Cargo.toml")) else { return Vec::new() };
    let mut lines = Vec::new();
    if let Some(name) = manifest.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str) {
        lines.push(format!("Rust package: {name}"));
    }
    let members: Vec<String> = manifest
        .get("workspace")
        .and_then(|w| w.get("members"))
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str)
        .flat_map(|m| expand(root, m))
        .collect();
    if !members.is_empty() {
        let named: Vec<String> = members
            .iter()
            .take(MOST_MEMBERS)
            .map(|dir| match package_name(&root.join(dir)) {
                Some(name) if name != *dir => format!("{dir} → {name}"),
                _ => dir.clone(),
            })
            .collect();
        let more = members.len().saturating_sub(MOST_MEMBERS);
        let more = if more > 0 { format!(" (+{more} more)") } else { String::new() };
        lines.push(format!(
            "Rust workspace members (dir → package; `cargo test -p <package>`): {}{more}",
            named.join(", ")
        ));
    }
    lines
}

fn package_name(dir: &Path) -> Option<String> {
    let manifest = read_toml(&dir.join("Cargo.toml"))?;
    manifest.get("package")?.get("name")?.as_str().map(String::from)
}

/// A member pattern as directories: `crates/*` lists `crates`, else the path itself.
fn expand(root: &Path, pattern: &str) -> Vec<String> {
    let Some(parent) = pattern.strip_suffix("/*") else {
        return if root.join(pattern).is_dir() { vec![pattern.to_string()] } else { Vec::new() };
    };
    let Ok(entries) = fs::read_dir(root.join(parent)) else { return Vec::new() };
    let mut dirs: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().join("Cargo.toml").is_file())
        .map(|e| format!("{parent}/{}", e.file_name().to_string_lossy()))
        .collect();
    dirs.sort();
    dirs
}

pub(super) fn node(root: &Path) -> Vec<String> {
    let Some(package) =
        fs::read_to_string(root.join("package.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
    else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    if let Some(name) = package["name"].as_str() {
        lines.push(format!("Node package: {name}"));
    }
    if let Some(kind) = package["type"].as_str() {
        lines.push(format!("Node module type: {kind}"));
    }
    let workspaces = package["workspaces"].as_array().or_else(|| package["workspaces"]["packages"].as_array());
    if let Some(ws) = workspaces {
        let ws: Vec<&str> = ws.iter().filter_map(Value::as_str).collect();
        lines.push(format!("Node workspaces: {}", ws.join(", ")));
    }
    if let Some(scripts) = package["scripts"].as_object() {
        let listed: Vec<String> = scripts
            .iter()
            .take(MOST_SCRIPTS)
            .map(|(k, v)| {
                format!("{k}: `{}`", v.as_str().unwrap_or_default().chars().take(SCRIPT_CHARS).collect::<String>())
            })
            .collect();
        lines.push(format!("npm scripts (`npm run <name>`): {}", listed.join("; ")));
    }
    lines
}

/// Explicit compiler settings affect where a reproduction imports built code.
pub(super) fn typescript(root: &Path) -> Vec<String> {
    let Some(text) = fs::read_to_string(root.join("tsconfig.json")).ok() else { return Vec::new() };
    let text = text.lines().filter(|line| !line.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    let Ok(config) = serde_json::from_str::<Value>(&text) else { return Vec::new() };
    let fields: Vec<_> = ["rootDir", "outDir", "module", "moduleResolution", "noEmit"]
        .iter()
        .filter_map(|key| config["compilerOptions"].get(key).map(|value| format!("{key}={value}")))
        .collect();
    if fields.is_empty() {
        Vec::new()
    } else {
        vec![format!("TypeScript compiler (tsconfig.json): {}", fields.join(", "))]
    }
}

pub(super) fn python(root: &Path) -> Vec<String> {
    let Some(project) = read_toml(&root.join("pyproject.toml")) else { return Vec::new() };
    let mut lines = Vec::new();
    let name = project
        .get("project")
        .and_then(|p| p.get("name"))
        .or_else(|| project.get("tool").and_then(|t| t.get("poetry")).and_then(|p| p.get("name")));
    if let Some(name) = name.and_then(toml::Value::as_str) {
        lines.push(format!("Python package: {name}"));
    }
    let pytest = project.get("tool").and_then(|t| t.get("pytest")).is_some();
    if pytest {
        lines.push("Tests: `python3 -m pytest -q` (configured in pyproject.toml)".into());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, text: &str) {
        let full = root.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }

    #[test]
    fn a_cargo_workspace_lists_members_with_package_names() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, "Cargo.toml", "[workspace]\nmembers = [\"server\", \"crates/*\"]\n");
        write(root, "server/Cargo.toml", "[package]\nname = \"proj-server\"\n");
        write(root, "crates/core/Cargo.toml", "[package]\nname = \"core\"\n");
        write(root, "crates/notes/readme.md", "");
        let lines = describe(root);
        assert_eq!(
            lines[0],
            "Rust workspace members (dir → package; `cargo test -p <package>`): server → proj-server, crates/core → core"
        );
        assert_eq!(lines[1], "Check: `cargo test -q`");
    }

    #[test]
    fn node_and_python_manifests_name_packages_and_commands() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, "package.json", r#"{"name": "web", "workspaces": ["apps/*"], "scripts": {"test": "vitest run"}}"#);
        write(root, "pyproject.toml", "[project]\nname = \"tool\"\n[tool.pytest.ini_options]\n");
        let lines = describe(root);
        assert!(lines.contains(&"Node package: web".to_string()));
        assert!(lines.contains(&"Node workspaces: apps/*".to_string()));
        assert!(lines.contains(&"npm scripts (`npm run <name>`): test: `vitest run`".to_string()));
        assert!(lines.contains(&"Python package: tool".to_string()));
        assert!(lines.iter().any(|l| l.starts_with("Tests: `python3 -m pytest -q`")));
    }
    #[test]
    fn compiler_layout_is_reported_without_guessing_missing_settings() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join("tsconfig.json"),
            r#"{"compilerOptions":{"rootDir":".","outDir":"dist","module":"commonjs"}}"#,
        )
        .unwrap();
        assert_eq!(
            typescript(tmp.path()),
            ["TypeScript compiler (tsconfig.json): rootDir=\".\", outDir=\"dist\", module=\"commonjs\""]
        );
        fs::write(tmp.path().join("tsconfig.json"), "{}").unwrap();
        assert!(typescript(tmp.path()).is_empty());
    }
}
