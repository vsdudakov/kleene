//! Reading a check: which one a project has, what its output says failed,
//! and whether one run is worse than another.

use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

const DIGEST_CHARS: usize = 4_000;

/// The check a project's files suggest.
pub fn detect(root: &Path) -> Option<String> {
    crate::languages::Registry::default().detect_check(root)
}

static SIGNAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)error|fail|panick|assert|traceback|exception|expected|left:|right:|E   ").expect("valid regex")
});

/// The lines of a check's output that say what failed, with a little around them.
pub fn digest(output: &str) -> String {
    let lines: Vec<&str> = output.lines().collect();
    let mut keep = vec![false; lines.len()];
    for (i, line) in lines.iter().enumerate() {
        if SIGNAL.is_match(line) {
            let end = (i + 4).min(lines.len());
            keep[i.saturating_sub(2)..end].fill(true);
        }
    }
    let picked: Vec<&str> = lines.iter().zip(&keep).filter(|(_, k)| **k).map(|(l, _)| *l).collect();
    let picked = if picked.is_empty() { lines[lines.len().saturating_sub(40)..].to_vec() } else { picked };
    let text = picked.join("\n");
    if text.chars().count() <= DIGEST_CHARS {
        return text;
    }
    format!("{}\n…", text.chars().take(DIGEST_CHARS).collect::<String>())
}

static FAILURE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bFAILED\b|[1-9]\d* failed|error(\[|:)").expect("valid regex"));
static PASSED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+) passed").expect("valid regex"));
static RESULT_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)passed|test result").expect("valid regex"));

/// The line that says how the check went: a failure first, else the result
/// that ran the most (a crate's doc tests also report `0 passed`).
pub fn summary(output: &str) -> String {
    let lines: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let cut = |l: &str| l.chars().take(110).collect::<String>();
    if let Some(line) = lines.iter().find(|l| FAILURE_LINE.is_match(l)) {
        return cut(line);
    }
    let passed = |l: &str| PASSED.captures(l).and_then(|c| c[1].parse::<u64>().ok()).unwrap_or(0);
    if let Some(line) = lines.iter().filter(|l| RESULT_LINE.is_match(l)).max_by_key(|l| passed(l)) {
        return cut(line);
    }
    lines.last().map(|l| cut(l)).unwrap_or_default()
}

static BROKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)error\[E\d+\]|error TS\d+|could not compile|SyntaxError|IndentationError|ImportError|ModuleNotFoundError|cannot find module|ERR_MODULE_NOT_FOUND",
    )
    .expect("valid regex")
});
static FAILING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^.*(\bFAILED\b|\bFAIL\b|panicked at|^error\b|^E\s).*$").expect("valid regex"));

/// How bad a failing output is: a build that does not build is worse than
/// any number of failing tests, and more failing lines are worse than fewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Severity {
    pub broken: bool,
    pub failures: usize,
}

pub fn severity(output: &str, passes: bool) -> Severity {
    if passes {
        return Severity { broken: false, failures: 0 };
    }
    Severity { broken: BROKEN.is_match(output), failures: FAILING.find_iter(output).count().max(1) }
}

/// A build/import error can itself be the requested failure. This conservative
/// routing hint is not a claim that a diagnostic proves the full requirement.
pub fn requests_build_repair(task: &str) -> bool {
    static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)(importing[^.\n]*fails|does not (build|compile|type-check)|doesn't (build|compile)|broken (build|import)|ошибк[^.\n]*(сборк|импорт)|не (собирается|компилируется))"
    ).expect("valid regex")
    });
    REQUEST.is_match(task)
}

/// Whether a command run through `shell` is a check whose result says how the work stands.
pub fn is_check_command(command: &str) -> bool {
    static CHECK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(test|tests|pytest|tsc|clippy|check|build|lint|mypy|vet|jest|vitest)\b").expect("valid regex")
    });
    CHECK.is_match(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_the_check_from_the_project_files() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(detect(tmp.path()), None);
        std::fs::create_dir(tmp.path().join("tests")).unwrap();
        assert_eq!(detect(tmp.path()).as_deref(), Some("python3 -m pytest -q"));
        std::fs::write(tmp.path().join("tsconfig.json"), "{}").unwrap();
        assert_eq!(detect(tmp.path()).as_deref(), Some("npx tsc --noEmit"));
        std::fs::write(tmp.path().join("Cargo.toml"), "").unwrap();
        assert_eq!(detect(tmp.path()).as_deref(), Some("cargo test -q"));
    }

    const CARGO: &str = "running 2 tests\ntest a ... ok\ntest b ... FAILED\n\nfailures:\n\n---- b stdout ----\nthread 'b' panicked at src/cart.rs:16:9:\nassertion `left == right` failed\n  left: 200\n right: 2250\n\ntest result: FAILED. 1 passed; 1 failed\n";

    #[test]
    fn digest_keeps_the_failure_and_summary_names_it() {
        let d = digest(CARGO);
        assert!(d.contains("panicked at src/cart.rs:16:9") && d.contains("right: 2250"));
        assert_eq!(summary(CARGO), "test b ... FAILED");
        assert_eq!(summary("ok\n3 passed in 0.1s\n"), "3 passed in 0.1s");
        assert_eq!(summary("test result: ok. 0 passed\ntest result: ok. 5 passed"), "test result: ok. 5 passed");
        let quiet: String = (0..100).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        assert!(digest(&quiet).starts_with("line 60"));
    }

    #[test]
    fn a_broken_build_is_worse_than_failing_tests() {
        let tests = severity(CARGO, false);
        let build = severity("error[E0308]: mismatched types\n --> src/a.rs:1:1", false);
        assert!(build > tests);
        assert!(severity("", true) < tests);
        assert!(severity("FAIL a\nFAIL b", false) > severity("FAIL a", false));
    }

    #[test]
    fn check_commands_are_told_apart() {
        assert!(is_check_command("cargo test -q"));
        assert!(is_check_command("npx tsc --noEmit"));
        assert!(!is_check_command("ls src"));
    }
    #[test]
    fn node_missing_modules_are_execution_failures_regardless_of_capitalization() {
        for message in ["Error: Cannot find module './dist/wrong'", "Error [ERR_MODULE_NOT_FOUND]: Cannot find package"]
        {
            assert!(severity(message, false).broken, "{message}");
        }
        assert!(!severity("AssertionError [ERR_ASSERTION]: expected 2, actual 1", false).broken);
    }
}
