//! P0: evidence around the existing fix engine, enabled by a versioned flow policy.
use super::{Engine, Run, Stop};
use crate::artifacts::snapshot::Snapshot;
use crate::artifacts::{Artifact, At, Bindings, CheckRun, CheckSpec, Kind, RunOutcome, TaskState};
use crate::flow::Step;
use crate::flow::pipeline::{Acceptance, Policy};
use crate::subprocess::{Port, SnapshotRequirement, publish_observation};
use crate::workspace::paths::{PROTECTED_TESTS, glob_match};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Serialize, Deserialize)]
pub struct Evidence {
    pub state: TaskState,
    pub ports: Bindings,
    pub base_run: Option<u64>,
    pub spec: Option<u64>,
    pub env: String,
    pub require_red: bool,
    #[serde(default)]
    pub initial_command: Option<String>,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub protected: Vec<String>,
}
pub(crate) struct Pipeline {
    pub evidence: Evidence,
    pub policy: Policy,
    pub idle: usize,
    model_role: Option<crate::flow::ModelRole>,
    seen: BTreeSet<String>,
}
fn stuck(e: impl std::fmt::Display) -> Stop {
    Stop::Stuck(e.to_string())
}
impl Pipeline {
    pub fn new(policy: Policy, env: String, require_red: bool) -> Self {
        Self {
            evidence: Evidence {
                state: TaskState::default(),
                ports: Bindings::new(),
                base_run: None,
                spec: None,
                env,
                require_red: require_red && policy.acceptance == Acceptance::Repair,
                initial_command: None,
                origin: None,
                protected: Vec::new(),
            },
            policy,
            idle: 0,
            model_role: None,
            seen: BTreeSet::new(),
        }
    }
    /// Start repair from durable evidence instead of carrying reproduction
    /// instructions, searches and duplicated source through the whole task.
    pub fn begin_repair_context(&mut self) -> bool {
        if self.evidence.base_run.is_some() && self.model_role == Some(crate::flow::ModelRole::Reproduce) {
            self.model_role = None;
            true
        } else {
            false
        }
    }
    pub fn spec(&self) -> Result<&CheckSpec, Stop> {
        let record = self
            .evidence
            .state
            .resolve(&self.evidence.ports, "spec", Kind::CheckSpec, At::Historical)
            .map_err(stuck)?;
        let Artifact::CheckSpec(s) = &record.value else { unreachable!() };
        Ok(s)
    }
    pub fn pins_match(&self, snapshot: &Snapshot) -> Result<(), Stop> {
        if self.evidence.base_run.is_some() {
            let pins = &self.spec()?.pins;
            for (path, entry) in pins {
                if snapshot.files.get(path) != Some(entry) {
                    return Err(stuck(format!("accepted check changed: {path}; explicit re-acceptance required")));
                }
            }
            // A configuration file that was not there when the check was accepted can change its result as
            // well as a changed one can (a new `.env` the command reads). A new test file changes no test
            // that exists, and a repair may add one, so those are not held here.
            let added = snapshot.files.keys().find(|p| {
                !pins.contains_key(*p)
                    && (is_check_configuration(p) && !is_protected_test(p)
                        || self.evidence.protected.iter().any(|g| glob_match(g, p)))
            });
            if let Some(path) = added {
                return Err(stuck(format!("accepted check has a new input: {path}; explicit re-acceptance required")));
            }
        }
        Ok(())
    }
    pub fn check(
        &mut self,
        before: &Snapshot,
        after: &Snapshot,
        command: &str,
        additional: Option<&crate::process::probe::CheckCommand>,
        output: &crate::process::Output,
        task: &str,
    ) -> Result<(), Stop> {
        let initial = self.evidence.initial_command.is_none();
        if initial {
            self.evidence.initial_command = Some(command.into());
            self.evidence.origin = Some(before.id.clone());
        }
        self.pins_match(after)?;
        if before.id != after.id {
            return Err(stuck("check changed its input snapshot; result is inconclusive"));
        }
        self.evidence.state.remember(before.clone());
        if self.evidence.base_run.is_none() {
            let pins = before
                .files
                .iter()
                .filter(|(p, _)| is_check_input(p) || self.evidence.protected.iter().any(|g| glob_match(g, p)))
                .map(|(p, e)| (p.clone(), e.clone()))
                .collect();
            let outputs = publish_observation(
                &mut self.evidence.state,
                before,
                "accept-check",
                &Bindings::new(),
                vec![],
                std::collections::BTreeMap::from([(
                    "spec".into(),
                    Artifact::CheckSpec(CheckSpec {
                        command: command.into(),
                        additional: additional.cloned(),
                        base: before.id.clone(),
                        pins,
                        requirement: task.into(),
                    }),
                )]),
            )
            .map_err(stuck)?;
            let spec = outputs["spec"];
            self.evidence.spec = Some(spec);
            self.evidence.ports.insert("spec".into(), spec);
        }
        let spec = self.evidence.spec.ok_or_else(|| stuck("missing accepted check"))?;
        if command != self.spec()?.command || additional != self.spec()?.additional.as_ref() {
            return Err(stuck("check command differs from accepted specification"));
        }
        let assessment = crate::checks::assess(output);
        let outcome = assessment.outcome;
        let diagnostic = !output.text.trim().is_empty() && outcome == RunOutcome::Failed;
        let inputs = Bindings::from([("spec".into(), spec)]);
        let outputs = publish_observation(
            &mut self.evidence.state,
            before,
            "verify",
            &inputs,
            vec![Port::new("spec", Kind::CheckSpec, SnapshotRequirement::Historical)],
            std::collections::BTreeMap::from([(
                "run".into(),
                Artifact::CheckRun(CheckRun {
                    spec,
                    code: before.id.clone(),
                    env: self.evidence.env.clone(),
                    outcome,
                    execution: assessment.execution,
                    relevance: assessment.relevance,
                    failure: assessment.failure,
                    excerpt: super::harness::check::digest(&output.text),
                }),
            )]),
        )
        .map_err(stuck)?;
        let id = outputs["run"];
        self.evidence.ports.extend(outputs);
        let report = publish_observation(
            &mut self.evidence.state,
            before,
            "verify-report",
            &Bindings::from([("run".into(), id), ("spec".into(), spec)]),
            vec![
                Port::new("run", Kind::CheckRun, SnapshotRequirement::Current),
                Port::new("spec", Kind::CheckSpec, SnapshotRequirement::Historical),
            ],
            std::collections::BTreeMap::from([(
                "report".into(),
                Artifact::VerifyReport(crate::artifacts::VerifyReport { required: vec![spec], runs: vec![id] }),
            )]),
        )
        .map_err(stuck)?;
        self.evidence.ports.extend(report);
        let broken = crate::languages::checks::severity(&output.text, outcome == RunOutcome::Passed).broken;
        let expected_build_failure = crate::languages::checks::requests_build_repair(task);
        if self.policy.acceptance == Acceptance::Repair
            && self.evidence.base_run.is_none()
            && assessment.failure == Some(crate::checks::FailureClass::Regression)
            && outcome == RunOutcome::Failed
            && (initial
                || (!broken && crate::checks::assertion_failed(&output.text))
                || (broken && expected_build_failure))
        {
            self.evidence.base_run = Some(id);
        }
        if self
            .seen
            .insert(format!("check:{outcome:?}:diagnostic={diagnostic}:accepted={}", self.evidence.base_run.is_some()))
        {
            self.idle = 0;
        }
        Ok(())
    }
    pub fn locations(&mut self, snapshot: Snapshot, files: Vec<String>) -> Result<(), Stop> {
        let spec = self.evidence.spec.ok_or_else(|| stuck("localize needs accepted check"))?;
        let files: Vec<_> = files.into_iter().filter(|f| snapshot.files.contains_key(f)).collect();
        let inputs = Bindings::from([("spec".into(), spec)]);
        let outputs = publish_observation(
            &mut self.evidence.state,
            &snapshot,
            "localize",
            &inputs,
            vec![Port::new("spec", Kind::CheckSpec, SnapshotRequirement::Historical)],
            std::collections::BTreeMap::from([("locations".into(), Artifact::Locations(files.clone()))]),
        )
        .map_err(stuck)?;
        self.evidence.state.remember(snapshot);
        self.evidence.ports.extend(outputs);
        let mut new_place = false;
        for file in &files {
            new_place |= self.seen.insert(format!("location:{file}"));
        }
        if new_place {
            self.idle = 0;
        }
        Ok(())
    }
    pub fn mutations(&mut self, current: &Snapshot, report: crate::artifacts::MutationReport) -> Result<(), Stop> {
        let run =
            self.evidence.ports.get("run").copied().ok_or_else(|| stuck("mutation check needs verified tests"))?;
        let outputs = publish_observation(
            &mut self.evidence.state,
            current,
            "test-write",
            &Bindings::from([("run".into(), run)]),
            vec![Port::new("run", Kind::CheckRun, SnapshotRequirement::Current)],
            std::collections::BTreeMap::from([("mutations".into(), Artifact::MutationReport(report))]),
        )
        .map_err(stuck)?;
        self.evidence.ports.extend(outputs);
        Ok(())
    }
    pub fn success(&self, current: &Snapshot) -> Result<(), Stop> {
        self.pins_match(current)?;
        let report = self
            .evidence
            .state
            .resolve(&self.evidence.ports, "report", Kind::VerifyReport, At::Current(&current.id))
            .map_err(stuck)?;
        let Artifact::VerifyReport(report) = &report.value else { unreachable!() };
        report
            .require_success(
                &self.evidence.state,
                &[self.evidence.spec.ok_or_else(|| stuck("missing check"))?],
                current,
                &self.evidence.env,
            )
            .map_err(stuck)?;
        let record = self
            .evidence
            .state
            .resolve(&self.evidence.ports, "run", Kind::CheckRun, At::Current(&current.id))
            .map_err(stuck)?;
        let Artifact::CheckRun(check) = &record.value else { unreachable!() };
        if check.outcome != RunOutcome::Passed
            || check.env != self.evidence.env
            || Some(check.spec) != self.evidence.spec
        {
            return Err(stuck("mandatory check has no current passing result"));
        }
        if self.policy.acceptance == Acceptance::Tests {
            let origin = self.evidence.origin.as_deref().ok_or_else(|| stuck("missing test-writing baseline"))?;
            let original = self.evidence.state.snapshot(origin).map_err(stuck)?;
            if original.files.iter().any(|(path, bytes)| current.files.get(path) != Some(bytes)) {
                return Err(stuck("test-writing may not change existing source, tests or configuration"));
            }
            let record = self
                .evidence
                .state
                .resolve(&self.evidence.ports, "mutations", Kind::MutationReport, At::Current(&current.id))
                .map_err(stuck)?;
            let Artifact::MutationReport(m) = &record.value else { unreachable!() };
            if m.attempted < self.policy.min_mutants
                || m.inconclusive > 0
                || m.killed + m.survived + m.inconclusive != m.attempted
                || m.killed * 100 < self.policy.mutation_percent * m.attempted
            {
                return Err(stuck("generated tests do not meet the mutation acceptance threshold"));
            }
        }
        if self.evidence.require_red {
            let base = self
                .evidence
                .base_run
                .ok_or_else(|| stuck("no failing baseline: task is not demonstrated by the accepted check"))?;
            let ports = Bindings::from([("baseline".into(), base)]);
            let record = self
                .evidence
                .state
                .resolve(&ports, "baseline", Kind::CheckRun, At::Snapshot(&self.spec()?.base))
                .map_err(stuck)?;
            let Artifact::CheckRun(run) = &record.value else { unreachable!() };
            if run.spec != check.spec || run.outcome != RunOutcome::Failed {
                return Err(stuck("baseline does not match accepted specification"));
            }
        }
        Ok(())
    }
}
fn is_check_input(path: &str) -> bool {
    is_protected_test(path) || is_check_configuration(path)
}
fn is_protected_test(path: &str) -> bool {
    PROTECTED_TESTS.iter().any(|g| glob_match(g, path))
}
/// What a check's command reads besides the code and the tests: build and tool configuration, scripts.
fn is_check_configuration(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|ext| ["toml", "lock", "ini", "cfg", "sh"].iter().any(|wanted| ext.eq_ignore_ascii_case(wanted)))
        || path.rsplit('/').next().is_some_and(|n| {
            n.starts_with(".env")
                || matches!(n, "package.json" | "package-lock.json" | "npm-shrinkwrap.json" | "tsconfig.json")
                || (n.starts_with("tsconfig.")
                    && std::path::Path::new(n).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")))
        })
}

impl Engine<'_> {
    pub(super) fn pipeline_before(&self, step: &Step, run: &mut Run<'_>) -> Result<(), Stop> {
        let Some(p) = &mut run.pipeline else { return Ok(()) };
        if matches!(step, Step::Model(_)) && p.idle >= self.config.limits.repair_idle {
            return Err(stuck("repair made no progress; investigate the remaining cause"));
        }
        let current = Snapshot::capture(&self.config.root).map_err(stuck)?;
        p.pins_match(&current)?;
        run.context.file_policy = if p.policy.acceptance == Acceptance::Tests {
            crate::tools::FilePolicy::NewTests
        } else {
            crate::tools::FilePolicy::General
        };
        run.context.allow_check_proposal = matches!(step, Step::Model(m) if m.role == crate::flow::ModelRole::Reproduce)
            && p.evidence.base_run.is_none();
        if let Step::Model(model) = step {
            p.model_role = Some(model.role);
            p.idle += 1;
            p.evidence.state.resolve(&p.evidence.ports, "spec", Kind::CheckSpec, At::Historical).map_err(stuck)?;
            // Locations are historical clues, not proof of current contents;
            // editing tools still validate old text against the current file.
            p.evidence.state.resolve(&p.evidence.ports, "locations", Kind::Locations, At::Historical).map_err(stuck)?;
        }
        Ok(())
    }
    pub(super) fn pipeline_journal(&self, run: &mut Run<'_>) -> Result<(), Stop> {
        let Some(p) = &run.pipeline else { return Ok(()) };
        run.log.record("pipeline", &serde_json::json!({"ports": p.evidence.ports, "base_run": p.evidence.base_run}));
        if let Some(dir) = self.config.runs_dir.as_deref().and_then(std::path::Path::parent) {
            let dir = dir.join("evidence");
            std::fs::create_dir_all(&dir).map_err(stuck)?;
            let path = dir.join(format!("{}.json", run.id));
            crate::artifacts::journal::save(&path, &p.evidence).map_err(stuck)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::{Ended, Output};
    fn policy() -> Policy {
        Policy { acceptance: Acceptance::Repair, min_mutants: 1, mutation_percent: 100, version: 1 }
    }
    #[test]
    fn localization_data_can_change_while_accepted_tests_and_package_scripts_remain_pinned() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src/i18n")).unwrap();
        for (path, text) in [
            ("src/i18n/ru.json", "{}"),
            ("src/i18n/catalog.test.ts", "assert translations"),
            ("package.json", "{\"scripts\":{\"test\":\"vitest\"}} "),
        ] {
            std::fs::write(tmp.path().join(path), text).unwrap();
        }
        let base = Snapshot::capture(tmp.path()).unwrap();
        let mut pipeline = Pipeline::new(policy(), "env".into(), true);
        pipeline
            .check(
                &base,
                &base,
                "npm test",
                None,
                &Output { ended: Ended::Exited(1), text: "missing translation".into() },
                "translate",
            )
            .unwrap();
        std::fs::write(tmp.path().join("src/i18n/ru.json"), "{\"save\":\"Сохранить\"}").unwrap();
        pipeline.pins_match(&Snapshot::capture(tmp.path()).unwrap()).unwrap();
        for path in ["src/i18n/catalog.test.ts", "package.json"] {
            let original = std::fs::read(tmp.path().join(path)).unwrap();
            std::fs::write(tmp.path().join(path), "bypass").unwrap();
            assert!(pipeline.pins_match(&Snapshot::capture(tmp.path()).unwrap()).is_err());
            std::fs::write(tmp.path().join(path), original).unwrap();
        }
    }
    #[test]
    fn a_configuration_file_added_after_the_check_was_accepted_needs_it_accepted_again() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("tests")).unwrap();
        std::fs::write(tmp.path().join("code.py"), "bad").unwrap();
        std::fs::write(tmp.path().join("tests/test_code.py"), "assert good").unwrap();
        let base = Snapshot::capture(tmp.path()).unwrap();
        let mut p = Pipeline::new(policy(), "env".into(), true);
        p.evidence.protected = vec!["fixtures/*".into()];
        p.check(&base, &base, "test", None, &Output { ended: Ended::Exited(1), text: "assert failed".into() }, "fix")
            .unwrap();
        assert!(p.evidence.base_run.is_some());
        // The fix itself, and a new test beside the accepted one, are the repair's own work.
        std::fs::write(tmp.path().join("code.py"), "good").unwrap();
        std::fs::write(tmp.path().join("helper.py"), "new").unwrap();
        std::fs::write(tmp.path().join("tests/test_more.py"), "assert more").unwrap();
        p.pins_match(&Snapshot::capture(tmp.path()).unwrap()).unwrap();
        // The command reads an optional `.env`: adding one passes the check with no fix.
        std::fs::create_dir_all(tmp.path().join("fixtures")).unwrap();
        for path in [".env", "pytest.ini", "fixtures/data.json"] {
            std::fs::write(tmp.path().join(path), "SKIP=1").unwrap();
            let current = Snapshot::capture(tmp.path()).unwrap();
            let Stop::Stuck(why) = p.pins_match(&current).unwrap_err() else { panic!("{path}: not stuck") };
            assert!(why.contains(&format!("new input: {path}")), "{why}");
            assert!(p.success(&current).is_err(), "{path}: the final report sees it too");
            std::fs::remove_file(tmp.path().join(path)).unwrap();
        }
        p.pins_match(&Snapshot::capture(tmp.path()).unwrap()).unwrap();
    }
    #[test]
    fn generated_probe_runtime_errors_do_not_pin_a_false_reproduction() {
        let tmp = tempfile::tempdir().unwrap();
        let snapshot = Snapshot::capture(tmp.path()).unwrap();
        let mut p = Pipeline::new(policy(), "env".into(), true);
        let check = |p: &mut Pipeline, code, text: &str| {
            p.check(
                &snapshot,
                &snapshot,
                "check",
                None,
                &Output { ended: Ended::Exited(code), text: text.into() },
                "Add a feature",
            )
            .unwrap();
        };
        check(&mut p, 0, "tests passed");
        for diagnostic in [
            "ReferenceError: require is not defined in ES module scope",
            "Error [ERR_AMBIGUOUS_MODULE_SYNTAX]: Cannot determine intended module format",
            "TypeError: Cannot read properties of undefined",
            "Traceback: RuntimeError: probe is broken",
        ] {
            check(&mut p, 1, diagnostic);
            assert!(p.evidence.base_run.is_none(), "{diagnostic}");
        }
        check(&mut p, 1, "AssertionError [ERR_ASSERTION]: expected 5, got 4");
        assert!(p.evidence.base_run.is_some());
    }

    #[test]
    fn baseline_remains_evidence_but_only_a_fresh_pass_allows_success() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("code.py"), "bad").unwrap();
        std::fs::write(tmp.path().join("test_code.py"), "assert good").unwrap();
        let base = Snapshot::capture(tmp.path()).unwrap();
        let mut p = Pipeline::new(policy(), "env1".into(), true);
        p.check(&base, &base, "test", None, &Output { ended: Ended::Exited(1), text: "assert failed".into() }, "fix")
            .unwrap();
        assert!(p.success(&base).is_err());
        std::fs::write(tmp.path().join("code.py"), "good").unwrap();
        let fixed = Snapshot::capture(tmp.path()).unwrap();
        p.check(&fixed, &fixed, "test", None, &Output { ended: Ended::Exited(0), text: String::new() }, "fix").unwrap();
        p.success(&fixed).unwrap();
        let restored: Evidence = serde_json::from_slice(&serde_json::to_vec(&p.evidence).unwrap()).unwrap();
        let mut restarted = Pipeline::new(policy(), "env1".into(), true);
        restarted.evidence = restored;
        restarted.success(&fixed).unwrap();
        restarted.evidence.env = "env2".into();
        assert!(restarted.success(&fixed).is_err());
        std::fs::write(tmp.path().join("code.py"), "bad again").unwrap();
        assert!(p.success(&Snapshot::capture(tmp.path()).unwrap()).is_err());
        std::fs::write(tmp.path().join("test_code.py"), "pass").unwrap();
        assert!(p.pins_match(&Snapshot::capture(tmp.path()).unwrap()).is_err());
    }
    #[test]
    fn check_mutating_inputs_and_timeouts_cannot_prove_success() {
        let tmp = tempfile::tempdir().unwrap();
        let base = Snapshot::capture(tmp.path()).unwrap();
        let mut p = Pipeline::new(policy(), "env1".into(), false);
        p.check(&base, &base, "test", None, &Output { ended: Ended::TimedOut, text: String::new() }, "fix").unwrap();
        assert!(p.success(&base).is_err());
        std::fs::write(tmp.path().join("new"), "changed by check").unwrap();
        let after = Snapshot::capture(tmp.path()).unwrap();
        assert!(
            p.check(&base, &after, "test", None, &Output { ended: Ended::Exited(0), text: String::new() }, "fix")
                .is_err()
        );
    }
    #[test]
    fn pipeline_compiler_rejects_an_edit_without_accepted_inputs() {
        let tools = vec!["edit".into()];
        let text = r#"
name = "bad"
system = "fix.md"
start = "edit"
[pipeline]
version = 1
[states.edit]
step = "model"
tools = ["edit"]
[[rules]]
from = "edit"
to = "done"
"#;
        let e =
            crate::flow::compile("bad", text, &crate::flow::Known { tools: &tools, fragment: &|_| true }).unwrap_err();
        assert!(e.to_string().contains("unbound mandatory port spec"));
    }
    #[test]
    fn repeated_diagnostics_and_locations_do_not_reset_the_idle_budget() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.py"), "bad").unwrap();
        std::fs::write(tmp.path().join("b.py"), "bad").unwrap();
        let snapshot = Snapshot::capture(tmp.path()).unwrap();
        let mut p = Pipeline::new(policy(), "env1".into(), true);
        p.check(
            &snapshot,
            &snapshot,
            "test",
            None,
            &Output { ended: Ended::Exited(1), text: "assertion failed at time 1".into() },
            "fix",
        )
        .unwrap();
        p.idle = 3;
        p.check(
            &snapshot,
            &snapshot,
            "test",
            None,
            &Output { ended: Ended::Exited(1), text: "assertion failed at time 2".into() },
            "fix",
        )
        .unwrap();
        assert_eq!(p.idle, 3);
        p.locations(snapshot.clone(), vec!["a.py".into(), "b.py".into()]).unwrap();
        assert_eq!(p.idle, 0);
        p.idle = 3;
        p.locations(snapshot.clone(), vec!["a.py".into(), "b.py".into()]).unwrap();
        assert_eq!(p.idle, 3);
    }
}
