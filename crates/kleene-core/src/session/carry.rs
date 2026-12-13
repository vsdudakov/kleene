//! The general agent is the base; a workflow is a helper that cannot stop the work (ADR 0010).
//!
//! A workflow that stops for a reason of kleene's own (`StopKind::Internal`: a contract, a stage, a tool)
//! hands the request, once, to kleene's general loop (`chat`, with every tool, the same model, and the same
//! permission gate), with what the workflow already changed kept where it is. The two stages make one
//! result: the change is the difference from the snapshot taken before the workflow, and the history of both
//! is kept. The agent saying it is done is not taken for done: acceptance runs the checks on the final
//! snapshot, re-reviews what the self-review left open, and only then asks the model whether the request is
//! met, whose word cannot stand in for any of that.
use super::{Interrupt, Io, Session};
use crate::artifacts::snapshot::Snapshot;
use crate::events::{Event, RunResult, Status, StopKind, Tone};
use crate::model::{Effort, Request};
use serde_json::json;
use std::sync::Arc;

/// The general loop, under its own name: a fresh conversation, not the person's chat.
pub(super) const CARRY: &str = "carry";
/// Model calls kept back from the work for acceptance: a re-review and the judgement.
const ACCEPTANCE_RESERVE: usize = 4;
/// The workflows for open work: chosen by the chooser, the general agent does it instead (ADR 0010).
const LED: &[&str] = &["implement", "fix", "spike", "service", "plain"];

impl Session {
    /// Whether the general agent does `flow`'s work itself: open work the chooser routed there.
    pub(super) fn agent_leads(&self, flow: &str) -> bool {
        self.routed_intent.is_some()
            && !self.carrying
            && self.config.general_agent
            && LED.contains(&flow)
            && self.library.flow_names().iter().any(|n| n == "chat")
    }

    /// Open work done by the general agent from the start: one budget, the change counted from `base`, done
    /// only on evidence (as after a hand-off), the pull request when one was asked for, the end said once.
    pub(super) fn run_led(
        &mut self,
        flow: &str,
        task: &str,
        base: &Snapshot,
        io: &mut dyn Io,
        interrupt: &Interrupt,
    ) -> RunResult {
        let change = matches!(flow, "fix" | "implement" | "plain")
            || self.routed_intent == Some(crate::config::TaskIntent::Change);
        if change {
            self.routed_intent = Some(crate::config::TaskIntent::Change);
        }
        let asked = matches!(self.routed_publish, crate::engine::Publish::Asked);
        let named = crate::engine::harness::review::named_pull(task).is_some();
        let pull = change && (asked || named || super::pull::asks_for_one(task));
        let mut held = super::pull::HoldEnd::new(io);
        let left = self.config.limits.model_calls.saturating_sub(self.spent).saturating_sub(ACCEPTANCE_RESERVE).max(1);
        let model = Arc::new(crate::model::budgeted::Budgeted::new(self.shared.model(), left));
        let request = if pull {
            format!(
                "{task}\n\n(kleene opens the pull request from your change when you are done: make the change and check it; do not commit, push or open the pull request yourself.)"
            )
        } else {
            task.to_string()
        };
        self.carrying = true;
        let mut result = self.run_primitive(CARRY, &request, None, &mut held, interrupt, Some(model.as_ref()));
        self.carrying = false;
        if let Ok(now) = Snapshot::capture(&self.config.root) {
            let patch = crate::workspace::Patch::between(base, &now);
            result.files_changed = patch.changes.keys().cloned().collect();
            result.patch = Some(patch);
        }
        result.flow = flow.to_string();
        if result.status == Status::Done {
            self.accept(task, &mut result, None, change, &mut held, interrupt);
        } else {
            self.classify(&mut result, interrupt);
            if model.exhausted() {
                result.stop = Some(StopKind::Budget);
            }
        }
        let result = if pull { self.open_pull_request(task, result, asked, &mut held) } else { result };
        if held.held.is_some() {
            io.emit(Event::RunFinished { result: result.clone() });
        }
        result
    }

    /// Sets what kind of stop `result` is, from where it was decided: the person's stop, a refusal the gate
    /// recorded for this request, or else kleene's own failure.
    pub(super) fn classify(&self, result: &mut RunResult, interrupt: &Interrupt) {
        if result.status == Status::Done {
            result.stop = None;
            return;
        }
        if result.status == Status::Cancelled || interrupt.is_raised() {
            result.stop = Some(StopKind::Cancelled);
            return;
        }
        let refused = self.permissions.refused;
        result.stop = result.stop.max(refused).or(Some(StopKind::Internal));
    }

    /// The request carried on by the general agent when `first` stopped for kleene's own reason; else
    /// `first`, its change counted from `base`.
    pub(super) fn carry_on(
        &mut self,
        task: &str,
        base: &Snapshot,
        mut first: RunResult,
        io: &mut dyn Io,
        interrupt: &Interrupt,
    ) -> RunResult {
        self.classify(&mut first, interrupt);
        let change = matches!(first.flow.as_str(), "fix" | "implement")
            || self.routed_intent == Some(crate::config::TaskIntent::Change);
        let general = self.config.general_agent && self.library.flow_names().iter().any(|n| n == "chat");
        if first.stop.is_none_or(|kind| !kind.carries_on()) || self.carrying || !general || interrupt.is_raised() {
            return first;
        }
        let spent = usize::try_from(first.stats.model_calls).unwrap_or(usize::MAX).saturating_add(self.spent);
        let left = self.config.limits.model_calls.saturating_sub(spent);
        if left <= ACCEPTANCE_RESERVE {
            first.stop = Some(StopKind::Budget);
            first.reason = Some(format!(
                "{} (and the request's model budget is spent: {spent} calls)",
                first.reason.as_deref().unwrap_or("stopped")
            ));
            return first;
        }
        let why = first.reason.clone().unwrap_or_else(|| "it did not finish".into());
        io.emit(Event::Note {
            tone: Tone::Info,
            text: format!("The {} workflow stopped ({why}): the general agent carries the request on.", first.flow),
        });
        let now = Snapshot::capture(&self.config.root).ok();
        let changed: Vec<String> = now
            .as_ref()
            .map(|now| crate::workspace::Patch::between(base, now).changes.into_keys().collect())
            .unwrap_or_default();
        let request = handover(task, &first, &changed);
        let model = Arc::new(crate::model::budgeted::Budgeted::new(self.shared.model(), left - ACCEPTANCE_RESERVE));
        self.carrying = true;
        let second = self.run_primitive(CARRY, &request, None, io, interrupt, Some(model.as_ref()));
        self.carrying = false;
        let first_reason = first.reason.clone();
        let mut result = self.combine(base, first, second);
        if result.status == Status::Done {
            self.accept(task, &mut result, first_reason.as_deref(), change, io, interrupt);
        } else {
            self.classify(&mut result, interrupt);
            if model.exhausted() {
                result.stop = Some(StopKind::Budget);
            }
            // (Both stages' reasons: what the workflow stopped at, and what the agent did.)
            result.reason = Some(format!(
                "{}; then the general agent: {}",
                first_reason.as_deref().unwrap_or("the workflow stopped"),
                result.reason.as_deref().unwrap_or("it did not finish")
            ));
        }
        result
    }

    /// The two stages as one result: the change from `base`, both histories, the agent's words last.
    fn combine(&self, base: &Snapshot, first: RunResult, second: RunResult) -> RunResult {
        let mut result = second;
        if let Ok(now) = Snapshot::capture(&self.config.root) {
            let patch = crate::workspace::Patch::between(base, &now);
            result.files_changed = patch.changes.keys().cloned().collect();
            result.patch = Some(patch);
        }
        let mut checks = first.checks;
        for check in std::mem::take(&mut result.checks) {
            if !checks.contains(&check) {
                checks.push(check);
            }
        }
        result.checks = checks;
        // (What the workflow's review left open stays with the result until acceptance re-reviews it.)
        if result.findings.is_none() {
            result.findings = first.findings;
        }
        let mut before = first.before;
        for (path, text) in std::mem::take(&mut result.before) {
            before.entry(path).or_insert(text);
        }
        result.before = before;
        super::routing::add_stats(&mut result.stats, &first.stats);
        let said = format!(
            "(The {} workflow stopped — {} — and the general agent carried the request on.)",
            first.flow,
            first.reason.as_deref().unwrap_or("it did not finish")
        );
        result.summary = format!("{}\n{said}", result.summary.trim_end()).trim().to_string();
        result.flow = first.flow;
        result
    }

    /// Done only on evidence: the checks pass on the final snapshot, nothing the self-review found is left,
    /// and the model judges the request met. Any of these failing, or the judgement failing, is not done.
    fn accept(
        &mut self,
        task: &str,
        result: &mut RunResult,
        first: Option<&str>,
        change: bool,
        io: &mut dyn Io,
        interrupt: &Interrupt,
    ) {
        let before = first.map(|f| format!("{f}; then ")).unwrap_or_default();
        let refuse = |result: &mut RunResult, io: &mut dyn Io, why: String| {
            io.emit(Event::Note { tone: Tone::Warning, text: format!("Not accepted: {why}") });
            result.status = Status::Stuck;
            result.stop = Some(StopKind::Internal);
            result.reason = Some(format!("{before}the general agent finished, and it was not accepted: {why}"));
        };
        // (The workflow's checks hold the request's terms: they run whether or not the agent changed a file,
        // so an agent that says "done" having done nothing is not taken at its word.)
        // (A change asked for is held to the project's check even when no file changed: "done" with nothing
        // done is checked, not believed.)
        if (change || !result.files_changed.is_empty() || !result.checks.is_empty())
            && let Err(why) = self.checks_pass(result, interrupt)
        {
            return refuse(result, io, why);
        }
        let open: Vec<String> = result
            .findings
            .iter()
            .flat_map(crate::artifacts::findings::Findings::bugs)
            .map(|f| format!("{}:{}: {}", f.proposal.path, f.proposal.line, f.proposal.message))
            .collect();
        if !open.is_empty() {
            let request = format!(
                "{task}\n\nSelf-review this task change on the current files. An earlier review found these; say for each whether it still holds, and report only those that do:\n- {}",
                open.join("\n- ")
            );
            let review = self.run_primitive("self-review", &request, None, io, interrupt, None);
            let still: Vec<String> = review
                .findings
                .iter()
                .flat_map(crate::artifacts::findings::Findings::bugs)
                .map(|f| format!("{}:{}: {}", f.proposal.path, f.proposal.line, f.proposal.message))
                .collect();
            super::routing::add_stats(&mut result.stats, &review.stats);
            if review.status != Status::Done {
                return refuse(result, io, format!("the open findings could not be re-reviewed: {}", open.join("; ")));
            }
            result.findings = review.findings;
            if !still.is_empty() {
                return refuse(result, io, format!("the self-review's findings still hold: {}", still.join("; ")));
            }
        }
        match self.judge(task, result, interrupt) {
            Ok(None) => {
                result.stop = None;
                result.reason = None;
            }
            Ok(Some(unfinished)) => refuse(result, io, format!("not finished: {unfinished}")),
            Err(why) => refuse(result, io, format!("acceptance could not be judged: {why}")),
        }
    }

    /// Each check of the request, and the project's when there is none, run now, on the final snapshot.
    fn checks_pass(&self, result: &RunResult, interrupt: &Interrupt) -> Result<(), String> {
        let mut commands: Vec<String> = Vec::new();
        for check in &result.checks {
            if !commands.contains(&check.command) {
                commands.push(check.command.clone());
            }
        }
        if commands.is_empty() {
            let found = self.config.check.clone().or_else(|| self.config.languages.detect_check(&self.config.root));
            commands.extend(found);
        }
        for command in commands {
            let cmd = match &self.config.sandbox {
                Some(sandbox) => sandbox.shell(&command, &self.config.root),
                None => crate::process::shell(&command, &self.config.root),
            };
            let out = crate::process::run(cmd, self.config.limits.check_timeout, interrupt)
                .map_err(|e| format!("the check `{command}` could not run: {e}"))?;
            if !out.success() {
                let tail: String =
                    out.text.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
                return Err(format!("the check `{command}` fails on the final files:\n{tail}"));
            }
        }
        Ok(())
    }

    /// The model's judgement of whether the request is met, from the request, the answer and the change:
    /// `None` when it is, else what is left. Its word is a judgement of meaning only.
    fn judge(&self, task: &str, result: &RunResult, interrupt: &Interrupt) -> Result<Option<String>, String> {
        let schema = json!({
            "type": "object",
            "properties": {
                "done": {"type": "boolean"},
                "unfinished": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["done", "unfinished"],
            "additionalProperties": false
        });
        let text = format!(
            "Judge whether this request is met by what was done. Answer only with the JSON the schema asks for: done is true only when every part of the request is done; unfinished lists each part that is not, in the request's language.\nJudge only what the request asks for. A step the agent mentions it did not take, which the request did not ask for (a full CI run, a wider check), is not unfinished. Opening the pull request, pushing it or posting its comment, when the request asks for that, is done by kleene after this judgement: it is not unfinished here.\n\nRequest:\n{task}\n\nWhat the agent answered:\n{}\n\nFiles changed: {}",
            super::routing::excerpt(&result.answer, 6000),
            if result.files_changed.is_empty() { "none".into() } else { result.files_changed.join(", ") }
        );
        let messages = vec![json!({"role": "user", "content": text})];
        let tools = json!([]);
        let request = Request {
            messages: &messages,
            tools: &tools,
            effort: Effort::Low,
            max_tokens: 1024,
            require_tool: false,
            schema: Some(("verdict", &schema)),
        };
        let reply = self.shared.model().complete(&request, interrupt, &mut |_| {}).map_err(|e| e.to_string())?;
        let verdict = verdict(&reply.content)
            .map(Result::err)
            .ok_or_else(|| format!("no valid verdict in {:?}", super::routing::excerpt(&reply.content, 200)))?;
        Ok(verdict)
    }
}

/// `Ok` when the verdict says done with nothing unfinished; `Err(what is left)` otherwise; no verdict
/// when the reply is not one.
fn verdict(reply: &str) -> Option<Result<(), String>> {
    let start = reply.find('{')?;
    let end = reply.rfind('}')?;
    let value: serde_json::Value = serde_json::from_str(reply.get(start..=end)?).ok()?;
    let done = value.get("done")?.as_bool()?;
    let unfinished: Vec<String> = value
        .get("unfinished")?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from))
        .collect();
    Some(if done && unfinished.is_empty() {
        Ok(())
    } else if unfinished.is_empty() {
        Err("the judgement says the request is not met".into())
    } else {
        Err(unfinished.join("; "))
    })
}

/// What the general agent is told: the request as it was asked, where the workflow stopped, what it changed
/// and left open, and that what it already published is not to be published again.
fn handover(task: &str, first: &RunResult, changed: &[String]) -> String {
    let mut text = format!(
        "{task}\n\n(kleene's {} workflow started on this request and stopped: {}. Carry the request on to its end, as it was asked, with your tools.",
        first.flow,
        first.reason.as_deref().unwrap_or("it did not finish")
    );
    if changed.is_empty() {
        text.push_str(" It changed no file.");
    } else {
        text.push_str(&format!(
            " What it changed is in the working tree, kept: {}. Read it before you go on; keep what is right of it.",
            changed.join(", ")
        ));
    }
    let open: Vec<String> = first
        .findings
        .iter()
        .flat_map(crate::artifacts::findings::Findings::bugs)
        .map(|f| format!("{}:{}: {}", f.proposal.path, f.proposal.line, f.proposal.message))
        .collect();
    if !open.is_empty() {
        text.push_str(&format!(
            " Its self-review found these, not repaired; repair each that holds, say why for each that does not:\n- {}\n",
            open.join("\n- ")
        ));
    }
    text.push_str(" What was already pushed or posted is not to be done again: look at the remote first.)");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verdict_is_done_only_when_it_says_so_with_nothing_left() {
        assert_eq!(verdict(r#"{"done":true,"unfinished":[]}"#), Some(Ok(())));
        assert_eq!(verdict(r#"ok: {"done":true,"unfinished":["the comment"]}"#), Some(Err("the comment".into())));
        assert_eq!(
            verdict(r#"{"done":false,"unfinished":[]}"#),
            Some(Err("the judgement says the request is not met".into()))
        );
        assert_eq!(verdict("I think it is done"), None);
        assert_eq!(verdict(r#"{"done":"yes","unfinished":[]}"#), None);
        assert_eq!(verdict(r#"{"unfinished":[]}"#), None);
    }
}
