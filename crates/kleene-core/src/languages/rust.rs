use super::diagnostics::nearest;
use super::{LanguageAdapter, imports, literals, project, quote};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Rust;
impl LanguageAdapter for Rust {
    fn probe(&self, root: &Path, source: &str, code: &str) -> Result<crate::process::probe::CheckCommand, String> {
        use crate::process::probe::{CheckCommand, CompiledProbe, ProbeArg};
        let dir = nearest(root, source, "Cargo.toml").ok_or_else(|| "No Cargo package for probe source".to_string())?;
        let manifest: toml::Table = std::fs::read_to_string(root.join(&dir).join("Cargo.toml"))
            .map_err(|e| e.to_string())?
            .parse()
            .map_err(|e: toml::de::Error| e.to_string())?;
        let name = manifest
            .get("lib")
            .and_then(|v| v.get("name"))
            .and_then(toml::Value::as_str)
            .or_else(|| manifest.get("package").and_then(|v| v.get("name")).and_then(toml::Value::as_str))
            .ok_or_else(|| "Probe source needs a Cargo library package".to_string())?
            .replace('-', "_");
        let mut targets = vec![root.join("target")];
        if let Some(target) = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from) {
            let target = if target.is_absolute() { target } else { root.join(target) };
            if !targets.contains(&target) {
                targets.push(target);
            }
        }
        let mut libraries: Vec<_> = targets
            .iter()
            .flat_map(|target| {
                std::fs::read_dir(target.join("debug/deps")).into_iter().flatten().flatten().map(|e| e.path())
            })
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with(&format!("lib{name}-"))
                        && Path::new(n).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("rlib"))
                })
            })
            .collect();
        libraries.sort();
        libraries.dedup();
        let [library] = libraries.as_slice() else {
            return Err(format!(
                "Need exactly one built debug library for {name}; found {}. Run the project build, or propose an explicit command.",
                libraries.len()
            ));
        };
        let deps = library.parent().ok_or_else(|| "Missing build directory".to_string())?;
        let edition =
            manifest.get("package").and_then(|v| v.get("edition")).and_then(toml::Value::as_str).unwrap_or("2021");
        Ok(CheckCommand::Compiled(CompiledProbe {
            compiler: "rustc".into(),
            extension: "rs".into(),
            code: code.into(),
            arguments: vec![
                ProbeArg::Literal(format!("--edition={edition}")),
                ProbeArg::Literal("--extern".into()),
                ProbeArg::Literal(format!("project={}", library.display())),
                ProbeArg::Literal("-L".into()),
                ProbeArg::Literal(format!("dependency={}", deps.display())),
                ProbeArg::Source,
                ProbeArg::Literal("-o".into()),
                ProbeArg::Executable,
            ],
        }))
    }
    fn is_test_file(&self, path: &str) -> bool {
        path.starts_with("tests/") || path.contains("/tests/")
    }
    fn name(&self) -> &'static str {
        "rust"
    }
    fn describe_project(&self, root: &Path) -> Vec<String> {
        project::cargo(root)
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["rs"]
    }
    fn project_check(&self, root: &Path) -> Option<String> {
        root.join("Cargo.toml").exists().then(|| "cargo test -q".into())
    }
    fn diagnostics(&self, root: &Path, path: &str, _: &dyn Fn(&str) -> bool) -> Option<String> {
        let dir = nearest(root, path, "Cargo.toml")?;
        let manifest: toml::Table = std::fs::read_to_string(root.join(dir).join("Cargo.toml")).ok()?.parse().ok()?;
        let name = manifest.get("package")?.get("name")?.as_str()?;
        Some(format!("cargo check -q --message-format short -p {}", quote(name)))
    }
    fn import_candidates(&self, file: &str, text: &str) -> Vec<Vec<PathBuf>> {
        imports::rust(file, text)
    }
    fn literals(&self, text: &str, exclude_calls: &[String]) -> Vec<(usize, String)> {
        literals::literals_in(text, exclude_calls, true)
    }
    fn source_scope(&self, root: &Path, files: &[String]) -> Vec<String> {
        with_path_dependencies(root, files)
    }
}
/// Package directories of focused files and their path dependencies. An
/// integration test belongs to its nearest Cargo.toml, never to a `tests` crate.
/// A package at the project root needs no prefix restriction.
pub(super) fn with_path_dependencies(root: &Path, files: &[String]) -> Vec<String> {
    let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut crates: Vec<String> = Vec::new();
    for package in files.iter().filter_map(|p| nearest(root, p, "Cargo.toml")) {
        if package.is_empty() {
            return Vec::new();
        }
        if !crates.contains(&package) {
            crates.push(package);
        }
    }
    let mut i = 0;
    while i < crates.len() {
        let manifest = std::fs::read_to_string(root.join(&crates[i]).join("Cargo.toml")).unwrap_or_default();
        let table: toml::Table = manifest.parse().unwrap_or_default();
        let paths: Vec<String> = ["dependencies", "dev-dependencies"]
            .iter()
            .filter_map(|s| table.get(*s).and_then(toml::Value::as_table))
            .flat_map(|deps| {
                deps.values().filter_map(|d| d.get("path").and_then(toml::Value::as_str).map(String::from))
            })
            .collect();
        for path in paths {
            let Ok(dir) = root.join(&crates[i]).join(path).canonicalize() else { continue };
            let Ok(relative) = dir.strip_prefix(&base) else { continue };
            let package = relative.to_string_lossy().into_owned();
            if package.is_empty() {
                return Vec::new();
            }
            if !crates.contains(&package) {
                crates.push(package);
            }
        }
        i += 1;
    }
    crates
}
