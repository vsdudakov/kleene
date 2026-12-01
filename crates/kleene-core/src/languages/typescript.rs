use super::diagnostics::nearest;
use super::{LanguageAdapter, imports, project, quote};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct TypeScript;
impl LanguageAdapter for TypeScript {
    fn probe(&self, _: &Path, _: &str, code: &str) -> Result<crate::process::probe::CheckCommand, String> {
        Ok(crate::process::probe::CheckCommand::Program(crate::process::ProgramCommand {
            program: "node".into(),
            args: vec!["-e".into(), code.into()],
        }))
    }
    fn mutation_failed(&self, output: &str) -> bool {
        super::javascript::mutation_failed(output)
    }
    fn is_test_file(&self, path: &str) -> bool {
        super::is_script_test(path)
    }
    fn name(&self) -> &'static str {
        "typescript"
    }
    fn describe_project(&self, root: &Path) -> Vec<String> {
        let mut lines = project::node(root);
        lines.extend(project::typescript(root));
        lines
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["ts", "tsx", "mts", "cts"]
    }
    fn project_check(&self, root: &Path) -> Option<String> {
        root.join("tsconfig.json").exists().then(|| "npx tsc --noEmit".into())
    }
    fn diagnostics(&self, root: &Path, path: &str, _: &dyn Fn(&str) -> bool) -> Option<String> {
        let dir = nearest(root, path, "tsconfig.json")?;
        Some(format!("npx tsc --noEmit -p {}", quote(if dir.is_empty() { "." } else { &dir })))
    }
    fn import_candidates(&self, file: &str, text: &str) -> Vec<Vec<PathBuf>> {
        imports::scripts(file, text)
    }
    fn source_for_output(&self, root: &Path, file: &str) -> Option<String> {
        imports::from_build_output(root, file)
    }
}
