//! Read-only task intake. An inferred project-wide test is not a task specification.
use super::{Interrupt, Io, Model, RunResult, Session, Status};
use crate::{
    flow::{StageContract, Step, Target},
    subprocess::Error,
};

pub(super) use crate::artifacts::task::{Approach, ChangePlan};

/// The words a task's intake stops with when it could not name the change (files, criteria, a check).
pub(super) const NO_SCOPE: &str =
    "Task intake needs concrete files, acceptance criteria, a targeted check and its relevance";

/// Whether `reason` is the intake's: the change could not be scoped from the repository.
pub(super) fn unscoped(reason: &str) -> bool {
    [NO_SCOPE, "Task scope was not established", "Invalid task plan"].iter().any(|r| reason.contains(r))
}
impl ChangePlan {
    pub fn validate(&self, root: &std::path::Path) -> Result<(), Error> {
        if self.files.is_empty()
            || self.acceptance.is_empty()
            || self.acceptance.iter().any(|s| s.trim().is_empty())
            || self.check.trim().is_empty()
            || self.check.contains('\0')
            || self.reason.trim().is_empty()
        {
            return Err(Error(NO_SCOPE.into()));
        }
        for path in &self.files {
            // A directory is a scope too: a sweep does not know its files beforehand.
            crate::workspace::paths::contained(root, path).map_err(Error)?;
            if crate::artifacts::snapshot::generated_path(path) {
                // (The folder as a whole is mostly kleene's own; what a person keeps in it is named.)
                let hint = if path.trim_end_matches('/').ends_with(".kleene") {
                    " (a project's own workflows are in .kleene/flows, its settings in .kleene/settings.json: name those)"
                } else {
                    ""
                };
                return Err(Error(format!("Task scope must name source, not generated output: {path}{hint}")));
            }
        }
        Ok(())
    }
}
impl Session {
    pub(super) fn scope_change(
        &mut self,
        task: &str,
        io: &mut dyn Io,
        interrupt: &Interrupt,
        model: &dyn Model,
    ) -> Result<(Result<ChangePlan, Error>, RunResult), Error> {
        // Reuse the discovery FSM; keep a single source of tool and progress rules.
        let mut flow = self.library.flow("implement", &self.tools.names()).map_err(|e| Error(e.to_string()))?;
        flow.name = "task-scope".into();
        flow.system = "task-scope.md".into();
        flow.pipeline = None;
        let kept = ["context", "plan", "plan_now"];
        flow.states.retain(|name, _| kept.contains(&name.as_str()));
        flow.rules.retain(|rule| kept.contains(&rule.from.as_str()));
        for rule in &mut flow.rules {
            if rule.to == Target::State("split".into()) {
                rule.to = Target::Done;
            }
            if rule.to == Target::State("plan_now".into()) {
                rule.note = Some("Use the observed source to return the ChangePlan JSON now, with a targeted check. Do not edit files or return an implementation split plan.".into());
            }
        }
        for step in flow.states.values_mut() {
            if let Step::Model(step) = step {
                // (It edits nothing: there is no tool for it. But it runs commands, as the mode allows them:
                // what the change is may be outside the repository, in a pull request's comments (`gh api`),
                // a tracker's card (the project's `scripts/jira.sh`), a service's errors. Read-only, it could
                // not look, and guessed: Copilot's comments on pricing were scoped to the frontend's i18n.)
                step.read_only = false;
                if !step.tools.is_empty() && !step.tools.iter().any(|t| t == "shell") {
                    step.tools.push("shell".into());
                }
                step.prompt = None;
                step.output = Some(crate::flow::Output::ChangePlan);
                step.contract = Some(StageContract {
                    inputs: "Original request and actual repository evidence, including existing tests and scripts.".into(),
                    action: "Locate the task, define its acceptance criteria and select a check for those criteria. When the request points outside the repository (a pull request's comments, a tracker's card or issue, a service's errors), fetch it first with shell: gh, the project's own scripts, the tokens it keeps. Do not edit files, and do not run or fix an unrelated project-wide test.".into(),
                    outputs: "Read-only discovery calls, then exactly one ChangePlan JSON object: files, acceptance, check, approach (repair or change), reason. Repair is a specific reproducible bug; change covers translations, refactoring, docs, bulk maintenance and features.".into(),
                });
            }
        }
        // Every step is read-only, so what changes in the tree meanwhile is the person's doing.
        let result = self.run_flow(&flow, task, None, io, interrupt, Some(model));
        let plan = if result.status == Status::Done {
            serde_json::from_str::<ChangePlan>(result.answer.trim())
                .map_err(|e| Error(format!("Invalid task plan: {e}")))
                .and_then(|plan| plan.validate(&self.config.root).map(|()| plan))
        } else {
            Err(Error(result.reason.clone().unwrap_or_else(|| "Task scope was not established".into())))
        };
        Ok((plan, result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_intake_that_found_no_scope_is_told_from_other_failures_however_deep_it_is() {
        assert!(unscoped(&format!("subprocess: subprocess: {NO_SCOPE}")));
        assert!(unscoped("Invalid task plan: missing field `files`"));
        assert!(!unscoped("subprocess: the check failed"));
    }

    #[test]
    fn a_scope_may_name_a_directory_and_never_generated_output() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("app/src/ui")).unwrap();
        let plan = |file: &str| ChangePlan {
            files: vec![file.into()],
            acceptance: vec!["every label reads in Russian".into()],
            check: "cargo test i18n".into(),
            approach: Approach::Change,
            reason: "the catalog test covers the labels".into(),
        };
        assert!(plan("app/src/ui/").validate(dir.path()).is_ok());
        assert!(plan("app/src/ui/new.rs").validate(dir.path()).is_ok());
        assert!(plan("target/debug/app").validate(dir.path()).is_err());
        assert!(plan("../elsewhere").validate(dir.path()).is_err());
    }
}
