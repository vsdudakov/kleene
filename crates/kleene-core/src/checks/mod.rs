//! Check execution facts and recovery decisions, independent of the model and UI.
pub mod batch;
use crate::artifacts::{Execution, Relevance, RunOutcome};
use crate::process::{Ended, Output};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    Regression,
    Environment,
    External,
    Inconclusive,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Recovery {
    Fix,
    RepairEnvironment,
    NeedsInput,
}
impl FailureClass {
    pub fn recovery(self) -> Recovery {
        match self {
            Self::Regression => Recovery::Fix,
            Self::Environment => Recovery::RepairEnvironment,
            Self::External | Self::Inconclusive => Recovery::NeedsInput,
        }
    }
    pub fn flag(self) -> &'static str {
        match self {
            Self::Regression => "check.regression",
            Self::Environment => "check.environment",
            Self::External => "check.external",
            Self::Inconclusive => "check.inconclusive",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assessment {
    pub outcome: RunOutcome,
    pub execution: Execution,
    pub relevance: Relevance,
    pub failure: Option<FailureClass>,
}

/// Classification is routing evidence, not proof that a failed assertion matches
/// the user's requirement. Ordinary compiler/import failures remain repairable;
/// only recognizable launcher failures are classified as environment problems.
pub fn assess(output: &Output) -> Assessment {
    let (outcome, execution) = match output.ended {
        Ended::Exited(0) => (RunOutcome::Passed, Execution::Completed),
        Ended::Exited(_) => (RunOutcome::Failed, Execution::Completed),
        Ended::TimedOut => (RunOutcome::Timeout, Execution::Interrupted),
        Ended::Interrupted | Ended::Signalled => (RunOutcome::Inconclusive, Execution::Interrupted),
    };
    let failure = if outcome == RunOutcome::Passed {
        None
    } else if execution != Execution::Completed {
        Some(FailureClass::Inconclusive)
    } else {
        let text = output.text.to_ascii_lowercase();
        if matches!(output.ended, Ended::Exited(126 | 127))
            || text.contains(": command not found")
            || text.contains(": no module named pytest")
            || text.contains(": no module named 'pytest'")
            || text.contains("error: no such command: ")
            || text.contains("could not find cargo.toml")
        {
            Some(FailureClass::Environment)
        } else if text.contains("could not resolve host:")
            || text.contains("failed to download from ")
            || text.contains("temporary failure in name resolution")
            || text.contains("connection refused")
            || text.contains("certificate verify failed")
        {
            Some(FailureClass::External)
        } else {
            Some(FailureClass::Regression)
        }
    };
    Assessment {
        outcome,
        execution,
        relevance: if failure == Some(FailureClass::Regression) && !output.text.trim().is_empty() {
            Relevance::DiagnosticObserved
        } else {
            Relevance::Uncertain
        },
        failure,
    }
}

/// Named assertion diagnostics are stronger evidence than an arbitrary nonzero
/// exit. Compilation, import failures, timeout and checker crashes do not kill a mutant.
pub fn assertion_failed(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("assertionerror")
        || text.contains("err_assertion")
        || text.contains("assertionfailederror")
        || (text.contains("assertion") && text.contains("failed"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn node_test_body_errors_kill_mutants_but_do_not_prove_reproduction_assertions() {
        use crate::languages::LanguageAdapter;
        let mutation_failed = |text: &str| crate::languages::TypeScript.mutation_failed(text);
        let spec = "✖ failing tests:\ntest at tests/value.test.js:2:1\n✖ parses boundary\n  Error: unexpected input\n    at TestContext.<anonymous> (tests/value.test.js:2:50)\n    at Test.run (node:internal/test_runner/test:1402:25)";
        let tap = "not ok 1 - parses boundary\n  failureType: 'testCodeFailure'\n  error: 'unexpected input'\n  stack: |-\n    TestContext.<anonymous> (tests/value.test.js:2:50)\n    Test.run (node:internal/test_runner/test:1402:25)";
        for text in [spec, tap] {
            assert!(mutation_failed(text));
            assert!(crate::languages::JavaScript.mutation_failed(text));
            assert!(!crate::languages::Rust.mutation_failed(text));
            assert!(!assertion_failed(text));
        }
        for diagnostic in ["SyntaxError: unexpected token", "Error [ERR_MODULE_NOT_FOUND]", "code: 'ERR_TEST_FAILURE'"]
        {
            assert!(!mutation_failed(&format!("{spec}\n{diagnostic}")));
        }
        assert!(!mutation_failed("Error: unexpected input"));
        assert!(!mutation_failed(
            "not ok 1 - tests/value.test.js\nfailureType: 'testCodeFailure'\nexitCode: 1\ncode: 'ERR_TEST_FAILURE'"
        ));
        assert!(mutation_failed("AssertionError [ERR_ASSERTION]: expected 5, got 6"));
    }

    #[test]
    fn execution_failure_never_becomes_a_regression_or_success() {
        for ended in [Ended::TimedOut, Ended::Interrupted, Ended::Signalled] {
            let result = assess(&Output { ended, text: "all tests passed".into() });
            assert_ne!(result.outcome, RunOutcome::Passed);
            assert_eq!(result.failure.unwrap().recovery(), Recovery::NeedsInput);
            assert_eq!(result.relevance, Relevance::Uncertain);
        }
    }
    #[test]
    fn project_import_and_compilation_errors_are_distinct_from_missing_tools() {
        for message in [
            "ModuleNotFoundError: No module named 'shop.tax'",
            "Error [ERR_MODULE_NOT_FOUND]: Cannot find module './wrong.js'",
            "error[E0425]: cannot find value tax in this scope",
        ] {
            assert_eq!(
                assess(&Output { ended: Ended::Exited(1), text: message.into() }).failure,
                Some(FailureClass::Regression)
            );
        }
        for (code, message) in [(127, "sh: tsc: not found"), (1, "python3: No module named pytest")] {
            let result = assess(&Output { ended: Ended::Exited(code), text: message.into() });
            assert_eq!(result.failure.unwrap().recovery(), Recovery::RepairEnvironment);
        }
    }
    #[test]
    fn network_failure_requests_input_and_assertion_failure_repairs_code() {
        let assess_text = |text: &str| assess(&Output { ended: Ended::Exited(1), text: text.into() });
        assert_eq!(
            assess_text("curl: (6) Could not resolve host: registry.example").failure,
            Some(FailureClass::External)
        );
        let assertion = assess_text("AssertionError: expected 7, got 13");
        assert_eq!(assertion.failure.unwrap().recovery(), Recovery::Fix);
        assert_ne!(assertion.relevance, Relevance::RequirementMatched);
        assert_eq!(
            assess(&Output { ended: Ended::Exited(0), text: "previous failure: command not found".into() }).failure,
            None
        );
    }
}
