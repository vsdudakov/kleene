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
    // Too long: what a compiler said went wrong is kept first, then the other
    // lines that say what failed, then what stands around the compiler's
    // lines, then the rest. The summary of a run that passed (`0 failed`) is
    // context, not a failure.
    let passing = |l: &str| RESULT_LINE.is_match(l) && !FAILURE_LINE.is_match(l);
    let rank = |l: &str| match l {
        l if BROKEN.is_match(l) || COMPILER_ERROR.is_match(l) => 0,
        l if SIGNAL.is_match(l) && !passing(l) => 1,
        _ => 3,
    };
    let mut ranks: Vec<u8> = picked.iter().map(|l| rank(l)).collect();
    for i in (0..ranks.len()).filter(|&i| ranks[i] == 0).collect::<Vec<_>>() {
        for near in &mut ranks[i.saturating_sub(2)..(i + 4).min(picked.len())] {
            *near = (*near).min(2);
        }
    }
    let mut order: Vec<usize> = (0..picked.len()).collect();
    order.sort_by_key(|&i| ranks[i]);
    let mut fits = vec![false; picked.len()];
    let mut left = DIGEST_CHARS;
    for i in order {
        let cost = picked[i].chars().count() + 1;
        if cost <= left {
            left -= cost;
            fits[i] = true;
        }
    }
    let kept: Vec<&str> = picked.iter().zip(&fits).filter(|(_, f)| **f).map(|(l, _)| *l).collect();
    if kept.is_empty() {
        return format!("{}\n…", text.chars().take(DIGEST_CHARS).collect::<String>());
    }
    format!("{}\n…", kept.join("\n"))
}

static COMPILER_ERROR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*error(\[|:)").expect("valid regex"));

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

/// A build or import error, by the form of the line that reports it: the
/// name stands at the head of the line (after pytest's `E`, or a path for
/// `tsc`), so a value a failed assertion prints (`right: "SyntaxError"`) is none.
static BROKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?im)^\s*(?:",
        r"error\[E\d+\]",
        r"|error: could not compile",
        r"|(?:\S+(?:\(\d+,\d+\):|:\d+:\d+ -) )?error TS\d+:",
        r"|(?:E\s+)?(?:Uncaught )?(?:[\w.]+\.)?(?:SyntaxError|IndentationError|ImportError|ModuleNotFoundError)(?::| while importing)",
        r"|(?:E\s+)?(?:Uncaught )?(?:Error: )?cannot find module",
        r"|(?:Uncaught )?Error \[ERR_MODULE_NOT_FOUND\]",
        r"|code: 'ERR_MODULE_NOT_FOUND'",
        r")",
    ))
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
/// Told by the program run and its subcommand, by position: `cargo test` and
/// `./check.sh` are checks, `ls build` and `grep -r test src` are not.
pub fn is_check_command(command: &str) -> bool {
    super::imports::commands(command).iter().any(|words| runs_a_check(words))
}

static CHECK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(test|tests|unittest|pytest|tsc|clippy|check|build|lint|mypy|vet|jest|vitest)\b")
        .expect("valid regex")
});
/// Programs that run the program named after them.
const WRAPPERS: &[&str] =
    &["npx", "bunx", "pnpx", "env", "time", "timeout", "sudo", "nice", "command", "exec", "xvfb-run"];
/// Programs whose first argument is a subcommand or a script's name.
const RUNNERS: &[&str] = &[
    "cargo", "go", "npm", "pnpm", "yarn", "bun", "deno", "make", "gmake", "just", "task", "dotnet", "mvn", "mvnw",
    "gradle", "gradlew", "uv", "poetry", "pdm", "hatch", "pipenv", "rye", "tox", "nox", "rake", "bundle", "mix",
    "swift", "zig", "bazel", "composer", "turbo", "nx", "sbt", "stack", "cabal",
];
/// Subcommands of a runner that name what to run next.
const PASS_ON: &[&str] = &["run", "exec", "run-script", "dlx", "x"];
const INTERPRETERS: &[&str] = &["python", "node", "ruby", "sh", "bash", "zsh", "php", "perl", "tsx", "ts-node"];

fn runs_a_check(words: &[String]) -> bool {
    // Options, `NAME=value` and a wrapper's numbers (`timeout 60`) are not the program.
    let plain = |w: &String| {
        !(w.starts_with(['-', '+'])
            || w.starts_with(|c: char| c.is_ascii_digit())
            || w.split('/').next().is_some_and(|head| head.contains('=')))
    };
    let (mut rest, mut subcommand, mut asked_to_run) = (words, false, false);
    loop {
        let Some(at) = rest.iter().position(plain) else { return false };
        // After `--` come the arguments of what was already named.
        if rest[..at].iter().any(|w| w == "--") {
            return false;
        }
        let written = rest[at].as_str();
        let word = written.rsplit('/').next().unwrap_or(written);
        rest = &rest[at + 1..];
        if subcommand {
            if !PASS_ON.contains(&word) {
                return CHECK.is_match(word);
            }
            (subcommand, asked_to_run) = (false, true);
        } else if WRAPPERS.contains(&word) {
            asked_to_run = true;
        } else if RUNNERS.contains(&word) {
            subcommand = true;
        } else if INTERPRETERS.contains(&word.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')) {
            return interprets_a_check(rest);
        } else {
            // A bare `test` is the shell's own test of a condition, unless something was asked to run it.
            return CHECK.is_match(word) && (asked_to_run || written != "test");
        }
    }
}

/// `python3 -m pytest`, `node --test`, or a script whose name says it checks (`node dist/check.js`).
fn interprets_a_check(args: &[String]) -> bool {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--test" => return true,
            "-m" => return args.next().is_some_and(|module| CHECK.is_match(module)),
            "-c" | "-e" | "-p" | "--eval" | "--print" => return false,
            flag if flag.starts_with('-') => {}
            script => return CHECK.is_match(script.rsplit('/').next().unwrap_or(script)),
        }
    }
    false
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
    fn a_check_is_told_by_the_program_and_its_subcommand_not_by_a_name_among_the_arguments() {
        for check in [
            "cd web && npm run test:unit",
            "python3 -m pytest -q",
            "python3.12 -m unittest discover",
            "uv run pytest tests/test_a.py",
            "poetry run python -m mypy src",
            "RUST_BACKTRACE=1 cargo +nightly clippy --all-targets",
            "(go vet ./... && go test ./...)",
            "make check",
            "pnpm exec vitest run",
            "yarn lint",
            "timeout 60 ./scripts/check.sh 2>&1 | tail -5",
            "node dist/check.js",
            "node --test 'dist/tests/*.js'",
            "pytest",
            "ls; ./test",
        ] {
            assert!(is_check_command(check), "{check}");
        }
        for other in [
            "ls build",
            "cat tests/test_cart.py",
            "grep -rn test src",
            "rm -rf build && mkdir build",
            "echo \"cargo test\"",
            "git commit -m 'fix the build'",
            "cargo run -- lint",
            "cargo fmt",
            "python3 -c 'print(\"check\")'",
            "python3 fix.py tests",
            "test -f build/out.js",
            "",
        ] {
            assert!(!is_check_command(other), "{other}");
        }
    }

    #[test]
    fn a_long_output_keeps_the_compiler_errors_before_passing_runs_and_context() {
        let passing = "running 3 tests\ntest result: ok. 3 passed; 0 failed; 0 ignored\n\n".repeat(200);
        let output = format!(
            "{passing}error[E0308]: mismatched types\n --> src/late.rs:7:5\n{passing}error: could not compile `late` (lib) due to 1 previous error\n"
        );
        let d = digest(&output);
        assert!(d.contains("error[E0308]: mismatched types") && d.contains("could not compile `late`"), "{d}");
        assert!(d.find("error[E0308]") < d.find("could not compile"), "the lines stay in their order");
        assert!(d.contains(" --> src/late.rs:7:5"), "{d}");
        assert!(d.contains("0 failed"), "what room is left goes to the context");
        assert!(d.chars().count() <= DIGEST_CHARS + 2 && d.ends_with('…'));
        let endless = "x".repeat(DIGEST_CHARS * 2);
        assert_eq!(digest(&endless).chars().count(), DIGEST_CHARS + 2);
    }

    #[test]
    fn a_value_a_failed_assertion_prints_is_not_a_build_error() {
        for printed in [
            "assertion `left == right` failed\n  left: \"ok\"\n right: \"SyntaxError\"",
            "E   AssertionError: assert 'ModuleNotFoundError: x' == 'ok'\nE   - ImportError: no\nE   + ok",
            "thread 'a' panicked at src/a.rs:1:1:\nexpected error[E0308] in the report, got \"could not compile\"",
            "AssertionError [ERR_ASSERTION]: Expected 'error TS2322: x' to equal 'Cannot find module'",
        ] {
            assert!(!severity(printed, false).broken, "{printed}");
        }
        for diagnostic in [
            "error[E0308]: mismatched types",
            "error: could not compile `cart` (lib) due to 1 previous error",
            "src/a.ts(3,7): error TS2322: Type 'string' is not assignable to type 'number'.",
            "src/a.ts:3:7 - error TS2322: Type 'string' is not assignable to type 'number'.",
            "error TS18003: No inputs were found in config file",
            "  File \"a.py\", line 1\n    def f(:\n          ^\nSyntaxError: invalid syntax",
            "E   ModuleNotFoundError: No module named 'cart'",
            "ImportError while importing test module '/p/tests/test_a.py'.",
            "E     File \"/p/a.py\", line 2\nE   IndentationError: unexpected indent",
            "Uncaught SyntaxError: Unexpected token '}'",
            "    Cannot find module './cart' from 'src/cart.test.js'",
            "  code: 'ERR_MODULE_NOT_FOUND',",
        ] {
            assert!(severity(diagnostic, false).broken, "{diagnostic}");
        }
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
