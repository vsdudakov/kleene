//! A bounded review/repair task. Child completion never completes its parent.
use super::{Event, Io, Mode, RunResult};
use crate::events::Answer;

/// Child events share the caller's permissions but not its task lifecycle.
pub(super) struct StageIo<'a> {
    pub(super) inner: &'a mut dyn Io,
    pub(super) stage: &'a str,
}
impl Io for StageIo<'_> {
    fn emit(&mut self, event: Event) {
        match event {
            Event::RunStarted { .. } | Event::RunFinished { .. } => (),
            Event::Answer { .. } if self.stage == "task-scope" => (),
            Event::StateEntered { state } => {
                self.inner.emit(Event::StateEntered { state: format!("{} / {state}", self.stage) });
            }
            event => self.inner.emit(event),
        }
    }
    fn answer(&mut self, id: u64) -> Answer {
        self.inner.answer(id)
    }
    fn mode(&mut self) -> Mode {
        self.inner.mode()
    }
}

pub(super) fn absorb(parent: &mut RunResult, child: &RunResult) {
    parent.stats.model_calls += child.stats.model_calls;
    parent.stats.tool_calls += child.stats.tool_calls;
    parent.stats.tokens_sent += child.stats.tokens_sent;
    parent.stats.tokens_received += child.stats.tokens_received;
    for (path, before) in &child.before {
        parent.before.entry(path.clone()).or_insert_with(|| before.clone());
    }
    for path in &child.files_changed {
        if !parent.files_changed.contains(path) {
            parent.files_changed.push(path.clone());
        }
    }
    for spec in &child.checks {
        if !parent.checks.contains(spec) {
            parent.checks.push(spec.clone());
        }
    }
}
