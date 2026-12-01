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
    fn mutation_failed(&self, output: &str) -> bool {
        mutation_failed(output)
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

/// A mutation may make a previously passing test body throw before its assertion
/// returns. Node's named test diagnostics distinguish that from failure to load
/// the test file. This is mutation evidence, not requirement relevance or L2
/// evidence for accepting a newly generated reproduction.
pub(super) fn mutation_failed(text: &str) -> bool {
    if crate::languages::checks::severity(text, false).broken {
        return false;
    }
    let normalized = text.to_ascii_lowercase();
    if normalized.contains("err_test_failure") {
        return false; // Node's file/worker failure, not a completed test body.
    }
    crate::checks::assertion_failed(text)
        || (normalized.contains("testcontext.<anonymous>")
            && normalized.contains("node:internal/test_runner/test")
            && ((normalized.contains("test at ") && normalized.contains("✖ failing tests:"))
                || (normalized.contains("failuretype: 'testcodefailure'") && normalized.contains("not ok "))))
}
