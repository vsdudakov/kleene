//! Extensible language objects. The engine uses this interface, never extension
//! switches. Default methods provide shared behavior without class inheritance.
use std::{
    fmt::Debug,
    path::{Path, PathBuf},
    sync::Arc,
};
pub mod checks;
pub mod diagnostics;
pub mod imports;
mod java;
pub mod literals;
pub mod mutations;
pub mod probe;
pub mod project;
pub use java::Java;
mod javascript;
pub use javascript::JavaScript;
mod typescript;
pub use typescript::TypeScript;
mod python;
pub use python::Python;
mod rust;
use mutations::{self as mutants, Mutant};
pub use rust::Rust;

pub trait LanguageAdapter: Debug + Send + Sync {
    fn name(&self) -> &'static str;
    /// Test modules, excluding shared runner configuration and fixtures.
    fn is_test_file(&self, _path: &str) -> bool {
        false
    }
    fn extensions(&self) -> &'static [&'static str];
    /// Prepare a probe without executing commands or modifying files.
    fn probe(&self, _root: &Path, _source: &str, _code: &str) -> Result<crate::process::probe::CheckCommand, String> {
        Err(format!("{} does not provide source probes; propose an explicit command", self.name()))
    }
    fn project_check(&self, _root: &Path) -> Option<String> {
        None
    }
    fn describe_project(&self, _root: &Path) -> Vec<String> {
        Vec::new()
    }
    fn diagnostics(&self, _root: &Path, _path: &str, _has: &dyn Fn(&str) -> bool) -> Option<String> {
        None
    }
    fn import_candidates(&self, _file: &str, _text: &str) -> Vec<Vec<PathBuf>> {
        Vec::new()
    }
    fn mutant(&self, text: &str, span: (usize, usize)) -> Option<Mutant> {
        mutants::mutant(text, span)
    }
    /// Recognizable failure of an executed test against a mutant. Environment,
    /// compilation and timeout checks are still enforced by the harness.
    fn mutation_failed(&self, output: &str) -> bool {
        crate::checks::assertion_failed(output)
    }
    fn literals(&self, text: &str, exclude_calls: &[String]) -> Vec<(usize, String)> {
        literals::literals_in(text, exclude_calls, false)
    }
    /// Resolve a generated entry point back to its source, if this language owns it.
    fn source_for_output(&self, _root: &Path, _file: &str) -> Option<String> {
        None
    }
    /// Limit symbol candidates to packages related to the focused files.
    fn source_scope(&self, _root: &Path, _files: &[String]) -> Vec<String> {
        Vec::new()
    }
}
fn is_script_test(path: &str) -> bool {
    Path::new(path)
        .file_stem()
        .and_then(|n| Path::new(n).extension())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("test") || ext.eq_ignore_ascii_case("spec"))
}
#[derive(Clone, Debug)]
pub struct Registry {
    languages: Vec<Arc<dyn LanguageAdapter>>,
}
impl Default for Registry {
    fn default() -> Self {
        Self {
            languages: vec![
                Arc::new(Rust),
                Arc::new(TypeScript),
                Arc::new(Python),
                Arc::new(JavaScript),
                Arc::new(Java),
                Arc::new(TextSource("go", &["go"])),
                Arc::new(TextSource("kotlin", &["kt", "kts"])),
                Arc::new(TextSource("ruby", &["rb"])),
            ],
        }
    }
}
impl Registry {
    /// Project-specific adapters take precedence over built-ins.
    pub fn register(&mut self, language: Arc<dyn LanguageAdapter>) {
        self.languages.insert(0, language);
    }
    pub fn for_path(&self, path: &str) -> Option<&dyn LanguageAdapter> {
        let ext = Path::new(path).extension()?.to_str()?;
        self.languages.iter().find(|l| l.extensions().iter().any(|e| ext.eq_ignore_ascii_case(e))).map(AsRef::as_ref)
    }
    pub fn detect_check(&self, root: &Path) -> Option<String> {
        self.languages.iter().find_map(|l| l.project_check(root))
    }
    pub fn describe_project(&self, root: &Path) -> Vec<String> {
        let mut lines = Vec::new();
        for adapter in &self.languages {
            for line in adapter.describe_project(root) {
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        if let Some(command) = self.detect_check(root) {
            lines.push(format!("Check: `{command}`"));
        }
        lines
    }
    pub fn source_for_output(&self, root: &Path, file: &str) -> Option<String> {
        self.languages.iter().find_map(|l| l.source_for_output(root, file))
    }
    pub fn source_scope(&self, root: &Path, files: &[String]) -> Vec<String> {
        // Mixed-language context must not inherit one language's package boundary.
        let adapters: Vec<_> = files.iter().filter_map(|f| self.for_path(f)).collect();
        match adapters.first() {
            Some(first) if adapters.iter().all(|l| l.name() == first.name()) => first.source_scope(root, files),
            _ => Vec::new(),
        }
    }
}
/// Lexical source discovery only; these languages have no build/import adapter yet.
#[derive(Debug)]
struct TextSource(&'static str, &'static [&'static str]);
impl LanguageAdapter for TextSource {
    fn name(&self) -> &'static str {
        self.0
    }
    fn extensions(&self) -> &'static [&'static str] {
        self.1
    }
}

fn quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "_./-".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Debug)]
    struct Extra;
    impl LanguageAdapter for Extra {
        fn name(&self) -> &'static str {
            "extra"
        }
        fn extensions(&self) -> &'static [&'static str] {
            &["extra"]
        }
        fn project_check(&self, root: &Path) -> Option<String> {
            root.join("project.extra").exists().then(|| "extra test".into())
        }
        fn import_candidates(&self, _: &str, _: &str) -> Vec<Vec<PathBuf>> {
            vec![vec![PathBuf::from("dependency.extra")]]
        }
        fn literals(&self, _: &str, _: &[String]) -> Vec<(usize, String)> {
            vec![(7, "custom literal".into())]
        }
        fn describe_project(&self, _: &Path) -> Vec<String> {
            vec!["Extra project".into()]
        }
        fn source_for_output(&self, _: &Path, file: &str) -> Option<String> {
            (file == "generated.extra").then(|| "source.extra".into())
        }
    }
    #[test]
    fn a_new_language_extends_checks_and_imports_without_changing_the_engine() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("project.extra"), "").unwrap();
        std::fs::write(tmp.path().join("dependency.extra"), "").unwrap();
        let mut languages = Registry::default();
        languages.register(Arc::new(Extra));
        assert_eq!(languages.detect_check(tmp.path()).as_deref(), Some("extra test"));
        assert_eq!(imports::imports_with(&languages, tmp.path(), "source.extra", ""), ["dependency.extra"]);
        assert_eq!(languages.for_path("source.extra").unwrap().name(), "extra");
        assert!(Registry::default().for_path("source.extra").is_none());
        std::fs::write(tmp.path().join("source.extra"), "invoice total").unwrap();
        let files = vec!["source.extra".into()];
        assert_eq!(crate::project::locate::locate_with(&languages, tmp.path(), &files, "invoice total", 1), files);
        assert!(crate::project::locate::locate(tmp.path(), &files, "invoice total", 1).is_empty());
        let candidates = crate::project::candidates::literals_with(&languages, tmp.path(), &files, &[], &[], 2);
        assert_eq!(candidates[0].text, "custom literal");
        assert_eq!(candidates[0].line, 7);
        assert_eq!(imports::entry_files_with(&languages, tmp.path(), "extra generated.extra"), files);
        assert!(languages.describe_project(tmp.path()).contains(&"Extra project".into()));
    }
    #[test]
    fn javascript_and_java_are_separate_adapters_and_paths_are_quoted() {
        let languages = Registry::default();
        assert_eq!(languages.for_path("A.java").unwrap().name(), "java");
        assert_eq!(languages.for_path("a.js").unwrap().name(), "javascript");
        assert_eq!(languages.for_path("a.ts").unwrap().name(), "typescript");
        assert_eq!(
            Python.diagnostics(Path::new("."), "space name.py", &|_| false).unwrap(),
            "python3 -m py_compile 'space name.py'"
        );
    }
}
