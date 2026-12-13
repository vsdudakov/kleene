//! The general agent is the base; a workflow is a helper that cannot stop the work (ADR 0010).
//!
//! A workflow that stops for a reason of kleene's own (`StopKind::Internal`: a contract, a stage, a tool)
//! hands the request, once, to kleene's general loop (`chat`, with every tool, the same model, and the same
//! permission gate), with what the workflow already changed kept where it is. The two stages make one
//! result: the change is the difference from the snapshot taken before the workflow, and the history of both
//! is kept. The agent saying it is done is not taken for done: acceptance runs the checks on the final
//! snapshot and re-reviews what the self-review left open: done on these facts, never on a model's word.
use super::{Interrupt, Io, Session};
use crate::artifacts::snapshot::Snapshot;
use crate::events::{Event, RunResult, Status, StopKind, Tone};
use std::sync::Arc;

/// The general loop, under its own name: a fresh conversation, not the person's chat.
pub(super) const CARRY: &str = "carry";
/// Model calls kept back from the work for acceptance: a re-review of open findings.
const ACCEPTANCE_RESERVE: usize = 4;
/// The workflows that are the general agent's helpers, as its `workflow` tool: defined jobs it may hand over.
const HELPERS: &[&str] =
    &["review", "self-review", "render", "bake", "optimize", "texture", "model3d", "picture", "unity"];

impl Session {
    /// Whether the general agent does `flow`'s work itself: every request no workflow was named for.
    pub(super) fn agent_leads(&self, flow: &str) -> bool {
        self.request.led
            && !self.request.carrying
            // (Off only to watch a workflow alone, in its tests: the workflow read is then run by itself.)
            && self.config.general_agent
            && flow != CARRY
            // (A review already given, to be posted as it is, is posted by the review workflow.)
            && !matches!(self.request.publish, crate::engine::Publish::Kept(_))
            && self.library.flow_names().iter().any(|n| n == "chat")
    }

    /// Open work done by the general agent from the start: one budget, the change counted from `base`, done
    /// only on evidence (as after a hand-off), the pull request when one was asked for, the end said once.
    /// Whether the work `flow` does on `task` ends in a pull request: a change asked to be posted, or naming a
    /// pull request, or asking for one in words; with no chooser, any request asking for one.
    pub(super) fn goes_to_a_pull_request(&self, flow: &str, task: &str) -> bool {
        let change =
            matches!(flow, "fix" | "implement") || self.request.intent == Some(crate::config::TaskIntent::Change);
        let asked = matches!(self.request.publish, crate::engine::Publish::Asked);
        let named = crate::engine::harness::review::named_pull(task).is_some();
        // (With no chooser, a pull request the request asks for in words — "fix them in one PR" — is opened from
        // the change the agent makes, whatever the work was read as.)
        (change && (asked || named || super::pull::asks_for_one(task)))
            || (self.request.intent.is_none() && super::pull::asks_for_one(task))
    }

    pub(super) fn run_led(
        &mut self,
        flow: &str,
        task: &str,
        base: &Snapshot,
        io: &mut dyn Io,
        interrupt: &Interrupt,
    ) -> RunResult {
        // (Work no workflow is for is what the chooser read it as: "commit, push and deploy" is an operation, and
        // held to a change it would make the agent invent one.)
        if matches!(flow, "fix" | "implement") {
            self.request.intent = Some(crate::config::TaskIntent::Change);
        }
        let asked = matches!(self.request.publish, crate::engine::Publish::Asked);
        let pull = self.goes_to_a_pull_request(flow, task);
        let mut held = super::pull::HoldEnd::new(io);
        let result = self.lead(flow, task, base, None, pull, &mut held, interrupt);
        let result = if pull { self.open_pull_request(task, result, asked, &mut held) } else { result };
        if held.held.is_some() {
            io.emit(Event::RunFinished { result: result.clone() });
        }
        result
    }

    /// Whether the general agent carries on a workflow the person named that ended `first` (classified): once,
    /// when it stopped for kleene's own reason, and never a refusal, a stop or the world's answer.
    pub(super) fn carries_on(&self, first: &RunResult, interrupt: &Interrupt) -> bool {
        first.stop.is_some_and(StopKind::carries_on)
            && !self.request.carrying
            && self.config.general_agent
            && self.library.flow_names().iter().any(|n| n == "chat")
            && !interrupt.is_raised()
    }

    /// The general agent's work on the request, and the one result of it (ADR 0012): the change counted from
    /// `base`, done only on evidence, one budget with what came before. `first` is a workflow the person named
    /// that stopped for kleene's own reason: the agent is told where it stopped and goes on from there, and the
    /// result keeps the workflow's checks, the findings it left open, the files as they were and its calls.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lead(
        &mut self,
        flow: &str,
        task: &str,
        base: &Snapshot,
        first: Option<RunResult>,
        pull: bool,
        io: &mut dyn Io,
        interrupt: &Interrupt,
    ) -> RunResult {
        let change =
            matches!(flow, "fix" | "implement") || self.request.intent == Some(crate::config::TaskIntent::Change);
        let before = first.as_ref().map_or(0, |f| usize::try_from(f.stats.model_calls).unwrap_or(usize::MAX));
        let spent = self.request.spent.saturating_add(before);
        let left = self.config.limits.model_calls.saturating_sub(spent);
        if let Some(mut first) = first.clone().filter(|_| left <= ACCEPTANCE_RESERVE) {
            first.stop = Some(StopKind::Budget);
            first.reason = Some(format!(
                "{} (and the request's model budget is spent: {spent} calls)",
                first.reason.as_deref().unwrap_or("stopped")
            ));
            return first;
        }
        let model = Arc::new(crate::model::budgeted::Budgeted::new(
            self.shared.model(),
            left.saturating_sub(ACCEPTANCE_RESERVE).max(1),
        ));
        let mut request = match &first {
            None => {
                let mut request = task.to_string();
                if HELPERS.contains(&flow) && self.library.flow_names().iter().any(|n| n == flow) {
                    request.push_str(&format!(
                        "\n\n(kleene's `{flow}` workflow is made for this: run it with the `workflow` tool, then check what it gives back and answer.)"
                    ));
                }
                request.push_str(&self.advice(flow));
                if flow == "git" {
                    request.push_str(super::GIT_ON_THE_REMOTE);
                }
                request
            }
            Some(first) => {
                let why = first.reason.clone().unwrap_or_else(|| "it did not finish".into());
                io.emit(Event::Note {
                    tone: Tone::Info,
                    text: format!(
                        "The {} workflow stopped ({why}): the general agent carries the request on.",
                        first.flow
                    ),
                });
                let changed: Vec<String> = Snapshot::capture(&self.config.root)
                    .map(|now| crate::workspace::Patch::between(base, &now).changes.into_keys().collect())
                    .unwrap_or_default();
                handover(task, first, &changed)
            }
        };
        if pull {
            request.push_str("\n\n(kleene opens the pull request from your change when you are done: make the change and check it; do not commit, push or open the pull request yourself.)");
        }
        let helpers: Vec<String> =
            self.library.flow_names().into_iter().filter(|n| HELPERS.contains(&n.as_str())).collect();
        let mut helping = Helpers {
            inner: io,
            config: self.config.clone(),
            shared: self.shared.clone(),
            holder: self.holder,
            permissions: self.permissions.clone(),
            model: Arc::clone(&model) as Arc<dyn crate::model::Model>,
            interrupt: interrupt.clone(),
            flows: helpers,
            request: task.to_string(),
            stats: crate::events::Stats::default(),
            helping: false,
        };
        self.request.carrying = true;
        let mut result = self.run_primitive(CARRY, &request, None, &mut helping, interrupt, Some(model.as_ref()));
        self.request.carrying = false;
        let (refused, stats) = (helping.permissions.refused, helping.stats);
        self.permissions.refused = self.permissions.refused.max(refused);
        super::routing::add_stats(&mut result.stats, &stats);
        if let Ok(now) = Snapshot::capture(&self.config.root) {
            let patch = crate::workspace::Patch::between(base, &now);
            result.files_changed = patch.changes.keys().cloned().collect();
            result.patch = Some(patch);
        }
        result.flow = flow.to_string();
        let first_reason = first.as_ref().and_then(|f| f.reason.clone());
        if let Some(first) = first {
            keep_from(&mut result, first);
        }
        if result.status == Status::Done {
            self.accept(task, &mut result, first_reason.as_deref(), change, io, interrupt);
        } else {
            self.classify(&mut result, interrupt);
            if model.exhausted() {
                result.stop = Some(StopKind::Budget);
            }
            // (Both stages' reasons: what the workflow stopped at, and what the agent did.)
            if let Some(first_reason) = first_reason {
                result.reason = Some(format!(
                    "{first_reason}; then the general agent: {}",
                    result.reason.as_deref().unwrap_or("it did not finish")
                ));
            }
        }
        result
    }

    /// What the reading of the request says to the general agent: which workflow it was read as, for what, and
    /// that this is a guess to check, not an order. Nothing when no workflow was read.
    fn advice(&self, flow: &str) -> String {
        if flow == super::plain::PLAIN {
            return String::new();
        }
        let Some(entry) = self.library.catalog().into_iter().find(|e| e.name == flow) else { return String::new() };
        let what = entry.description.as_deref().unwrap_or_default().trim().trim_end_matches('.');
        let mut text = format!(
            "\n\n(kleene read this request first, as a guess for you to check, not an order: it is `{flow}` work — {what}."
        );
        if self.request.intent == Some(crate::config::TaskIntent::Read) {
            text.push_str(" Read so, it asks for an answer: change no file unless the request asks for a change.");
        }
        text.push(')');
        text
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

    /// Done only on evidence: the checks pass on the final snapshot, nothing the self-review found is left,
    /// Done on these facts, never on a model's word.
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
            // (A review that reports a finding again ends without being done: what it reported is what holds.)
            if !still.is_empty() {
                result.findings = review.findings;
                return refuse(result, io, format!("the self-review's findings still hold: {}", still.join("; ")));
            }
            if review.status != Status::Done {
                return refuse(result, io, format!("the open findings could not be re-reviewed: {}", open.join("; ")));
            }
            result.findings = review.findings;
        }
        // (Done on facts alone. A model asked whether the request is met refused work that was done — "the CI
        // failure is not confirmed fixed" of a fix whose tests pass — more often than it caught work that was not.)
        result.stop = None;
        result.reason = None;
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
}

/// What `result`, the general agent's, keeps of `first`, the workflow it carried on: its checks, the findings it
/// left open until acceptance reviews them again, the files as they were before it, its calls, and a word of it.
fn keep_from(result: &mut RunResult, first: RunResult) {
    let mut checks = first.checks;
    for check in std::mem::take(&mut result.checks) {
        if !checks.contains(&check) {
            checks.push(check);
        }
    }
    result.checks = checks;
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

/// The general agent's way to kleene's workflows (its `workflow` tool): each run in a session of its own that
/// shares the model (within the request's budget), the index, the memory and the write lease, with the
/// person's permissions as they are, and gives back its account.
struct Helpers<'a> {
    inner: &'a mut dyn Io,
    config: crate::config::Config,
    shared: super::Shared,
    holder: u64,
    permissions: crate::engine::Permissions,
    model: Arc<dyn crate::model::Model>,
    interrupt: Interrupt,
    flows: Vec<String>,
    /// The person's request, for a review to find the pull request it names.
    request: String,
    stats: crate::events::Stats,
    /// A workflow is running for the agent: its start and its end are its own, not the request's.
    helping: bool,
}

impl Io for Helpers<'_> {
    fn emit(&mut self, event: Event) {
        if self.helping && matches!(event, Event::RunStarted { .. } | Event::RunFinished { .. }) {
            return;
        }
        self.inner.emit(event);
    }
    fn answer(&mut self, id: u64) -> crate::events::Answer {
        self.inner.answer(id)
    }
    fn mode(&mut self) -> crate::Mode {
        self.inner.mode()
    }
    fn added(&mut self) -> Vec<crate::engine::Added> {
        self.inner.added()
    }
    fn unheard(&mut self, texts: Vec<String>) {
        self.inner.unheard(texts);
    }
    fn helper(&mut self, flow: &str, task: &str, publish: bool) -> Option<Result<String, String>> {
        if !self.flows.iter().any(|f| f == flow) {
            return Some(Err(format!("No workflow `{flow}` to run: {}.", self.flows.join(", "))));
        }
        // (A review of a pull request by its link reads its source in a worktree at its head.)
        let asked_for = format!("{task}\n{}", self.request);
        let tree = (flow == "review")
            .then(|| super::worktree::place(&self.config.root, true, false, &asked_for))
            .flatten()
            .and_then(|place| super::worktree::make(&self.config.root, &self.config.instructions, &place).ok());
        let mut config = self.config.clone();
        if let Some(tree) = &tree {
            config.root.clone_from(&tree.root);
        }
        let mut session = Session::with_shared(config, &self.shared, Vec::new());
        session.holder = self.holder;
        session.permissions = self.permissions.clone();
        // (A request of the agent's own, worked as a helper: never carried on, made no worktree of its own.)
        session.request = super::request::Request {
            in_worktree: true,
            carrying: true,
            publish: if publish { crate::engine::Publish::Asked } else { crate::engine::Publish::No },
            ..super::request::Request::default()
        };
        session.requesting = true;
        self.helping = true;
        let model = Arc::clone(&self.model);
        let interrupt = self.interrupt.clone();
        let task = helper_task(flow, task, &self.request);
        let result = session.run_primitive(flow, &task, None, self, &interrupt, Some(model.as_ref()));
        if let Some(tree) = tree.filter(|t| t.made) {
            let _ = std::process::Command::new("git")
                .args(["worktree", "remove", &tree.path.to_string_lossy()])
                .current_dir(&self.config.root)
                .output();
        }
        self.helping = false;
        // (What the person allowed or refused in it holds for the rest of the request.)
        self.permissions = session.permissions;
        super::routing::add_stats(&mut self.stats, &result.stats);
        Some(Ok(account(flow, &result)))
    }
}

/// A workflow's run as the general agent is told it.
/// What a helper workflow is given: the agent's task, and for a review the person's request too.
///
/// A review is of what the person named: "review acme/orderdesk#12" handed over as "review the PR" reviewed the
/// local branch, found nothing changed, and the pull request was never read.
fn helper_task(flow: &str, task: &str, request: &str) -> String {
    if flow == "review" && !task.contains(request.trim()) {
        format!("{task}\n\n(The person's request: {})", request.trim())
    } else {
        task.to_string()
    }
}

fn account(flow: &str, result: &RunResult) -> String {
    let mut text = format!("The {flow} workflow ended {:?}", result.status).to_lowercase();
    if let Some(reason) = &result.reason {
        text.push_str(&format!(": {reason}"));
    }
    text.push_str(".\n");
    // (A review that found nothing to review says so in its summary: told only an empty answer, the agent took
    // the review as lost and made one of its own.)
    let said = if result.answer.trim().is_empty() { result.summary.trim() } else { result.answer.trim() };
    if !said.is_empty() {
        text.push_str(&format!("Its answer:\n{said}\n"));
    }
    if !result.files_changed.is_empty() {
        text.push_str(&format!("Files it changed: {}\n", result.files_changed.join(", ")));
    }
    let found: Vec<String> = result
        .findings
        .iter()
        .flat_map(crate::artifacts::findings::Findings::bugs)
        .map(|f| format!("- {}:{}: {}", f.proposal.path, f.proposal.line, f.proposal.message))
        .collect();
    if !found.is_empty() {
        text.push_str(&format!("What it found:\n{}\n", found.join("\n")));
    }
    // (A review that could not open the pull request was given up with it: the agent has the shell and `gh`. A
    // workflow that did its job is not to be done again: told to check it, a weaker model reran a review that had
    // found the bug three times and answered that it could not review.)
    if result.status != crate::events::Status::Done {
        text.push_str("What it could not do or left out, do yourself with your own tools.");
    }
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_review_helper_is_given_the_persons_request_and_another_helper_its_task_alone() {
        let asked = "review acme/orderdesk#12 and post it";
        let task = super::helper_task("review", "review the PR", asked);
        assert!(task.starts_with("review the PR") && task.contains(asked), "{task}");
        assert_eq!(super::helper_task("review", asked, asked), asked, "not said twice");
        assert_eq!(super::helper_task("picture", "a red square", asked), "a red square");
    }
}
