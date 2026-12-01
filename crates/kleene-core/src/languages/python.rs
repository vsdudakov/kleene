use super::{LanguageAdapter, imports, project, quote};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Python;
impl LanguageAdapter for Python {
    fn probe(&self, _: &Path, _: &str, code: &str) -> Result<crate::process::probe::CheckCommand, String> {
        Ok(crate::process::probe::CheckCommand::Program(crate::process::ProgramCommand {
            program: "python3".into(),
            args: vec!["-c".into(), code.into()],
        }))
    }
    fn name(&self) -> &'static str {
        "python"
    }
    fn describe_project(&self, root: &Path) -> Vec<String> {
        project::python(root)
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["py", "pyi"]
    }
    fn project_check(&self, root: &Path) -> Option<String> {
        let tests =
            std::fs::read_dir(root).ok()?.flatten().any(|e| e.file_name().to_string_lossy().starts_with("test"));
        (tests || root.join("pyproject.toml").exists()).then(|| "python3 -m pytest -q".into())
    }
    fn diagnostics(&self, _: &Path, path: &str, has: &dyn Fn(&str) -> bool) -> Option<String> {
        Some(format!(
            "{} {}",
            if has("ruff") { "ruff check --output-format concise" } else { "python3 -m py_compile" },
            quote(path)
        ))
    }
    fn import_candidates(&self, file: &str, text: &str) -> Vec<Vec<PathBuf>> {
        imports::python(Path::new(file).parent().unwrap_or(Path::new("")), text)
    }
}
