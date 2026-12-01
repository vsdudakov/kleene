use super::{LanguageAdapter, imports, project, quote};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Python;
impl LanguageAdapter for Python {
    fn probe(&self, _: &Path, _: &str, code: &str) -> Result<crate::process::probe::CheckCommand, String> {
        Ok(crate::process::probe::CheckCommand::Program(crate::process::ProgramCommand {
            program: "python3".into(),
            // Same-size edits within one second may reuse stale .pyc bytes.
            // A fresh cache namespace reads current source; -B prevents writes.
            args: vec![
                "-B".into(),
                "-c".into(),
                format!(
                    "import sys as _kleene_sys, tempfile as _kleene_tempfile\nwith _kleene_tempfile.TemporaryDirectory(prefix='kleene-pycache-') as _kleene_cache:\n    _kleene_sys.pycache_prefix = _kleene_cache\n    exec(compile({}, '<kleene-probe>', 'exec'))",
                    serde_json::to_string(code).map_err(|e| e.to_string())?
                ),
            ],
        }))
    }
    fn is_test_file(&self, path: &str) -> bool {
        Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("test_") || n.ends_with("_test.py"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Interrupt, process};
    use std::{
        fs,
        time::{Duration, UNIX_EPOCH},
    };

    #[test]
    fn probe_ignores_cached_bytecode_after_a_same_size_same_timestamp_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("value.py");
        let timestamp = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let write = |source: &str| {
            fs::write(&file, source).unwrap();
            fs::File::open(&file).unwrap().set_times(fs::FileTimes::new().set_modified(timestamp)).unwrap();
        };
        write("def value(): return 1\n");
        let compile =
            process::program("python3", &["-c", "import py_compile; py_compile.compile('value.py')"], tmp.path());
        assert!(process::run(compile, Duration::from_secs(10), &Interrupt::default()).unwrap().success());
        write("def value(): return 2\n");
        let check = Python.probe(tmp.path(), "value.py", "from value import value; assert value() == 2").unwrap();
        let run = check.run(tmp.path(), None, Duration::from_secs(10), &Interrupt::default()).unwrap();
        assert!(run.success(), "{}", run.text);
    }
}
