//! Read-only task intake. An inferred project-wide test is not a task specification.
use super::{Interrupt, Io, Model, RunResult, Session, Status};
use crate::{
    artifacts::snapshot::Snapshot,
    flow::{StageContract, Step, Target},
    subprocess::Error,
};

pub(super) use crate::artifacts::task::{Approach, ChangePlan};
impl ChangePlan {
    pub fn validate(&self, root: &std::path::Path) -> Result<(), Error> {
        if self.files.is_empty()
            || self.acceptance.is_empty()
            || self.acceptance.iter().any(|s| s.trim().is_empty())
            || self.check.trim().is_empty()
            || self.check.contains('\0')
            || self.reason.trim().is_empty()
        {
            return Err(Error(
                "Task intake needs concrete files, acceptance criteria, a targeted check and its relevance".into(),
            ));
        }
        for path in &self.files {
            let (_, full) = crate::workspace::paths::contained(root, path).map_err(Error)?;
            if full.is_dir() || crate::artifacts::snapshot::generated_path(path) {
                return Err(Error(format!("Task scope must name source files: {path}")));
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
    ) -> Result<(ChangePlan, RunResult), Error> {
        let before = Snapshot::capture(&self.config.root).map_err(|e| Error(e.to_string()))?;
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
                step.read_only = true;
                step.prompt = None;
                step.output = Some(crate::flow::Output::ChangePlan);
                step.contract = Some(StageContract {
                    inputs: "Original request and actual repository evidence, including existing tests and scripts.".into(),
                    action: "Locate the task, define its acceptance criteria and select a check for those criteria. Do not run or fix an unrelated project-wide test.".into(),
                    outputs: "Read-only discovery calls, then exactly one ChangePlan JSON object: files, acceptance, check, approach (repair or change), reason. Repair is a specific reproducible bug; change covers translations, refactoring, docs, bulk maintenance and features.".into(),
                });
            }
        }
        let result = self.run_flow(&flow, task, None, io, interrupt, Some(model));
        if result.status != Status::Done {
            return Err(Error(result.reason.unwrap_or_else(|| "Task scope was not established".into())));
        }
        if Snapshot::capture(&self.config.root).map_err(|e| Error(e.to_string()))?.id != before.id {
            return Err(Error("Task intake modified source before accepting a plan".into()));
        }
        let plan: ChangePlan =
            serde_json::from_str(result.answer.trim()).map_err(|e| Error(format!("Invalid task plan: {e}")))?;
        plan.validate(&self.config.root)?;
        Ok((plan, result))
    }
}
