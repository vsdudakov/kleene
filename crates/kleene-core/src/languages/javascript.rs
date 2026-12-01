use super::{LanguageAdapter, imports, project, quote};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct JavaScript;
impl LanguageAdapter for JavaScript {
    fn probe(&self, _: &Path, _: &str, code: &str) -> Result<crate::process::probe::CheckCommand, String> {
        Ok(crate::process::probe::CheckCommand::Program(crate::process::ProgramCommand {
            program: "node".into(),
            args: vec!["-e".into(), code.into()],
        }))
    }
    fn is_test_file(&self, path: &str) -> bool {
        super::is_script_test(path)
    }
    fn name(&self) -> &'static str {
        "javascript"
    }
    fn describe_project(&self, root: &Path) -> Vec<String> {
        project::node(root)
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["js", "jsx", "mjs", "cjs"]
    }
    fn project_check(&self, root: &Path) -> Option<String> {
        let package: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("package.json")).ok()?).ok()?;
        package["scripts"]["test"].as_str().filter(|s| !s.is_empty()).map(|_| "npm test".into())
    }
    fn diagnostics(&self, _: &Path, path: &str, _: &dyn Fn(&str) -> bool) -> Option<String> {
        (!Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("jsx")))
            .then(|| format!("node --check {}", quote(path)))
    }
    fn import_candidates(&self, file: &str, text: &str) -> Vec<Vec<PathBuf>> {
        imports::scripts(file, text)
    }
}
