//! What the core needs of a frontend (the terminal, the headless JSON, the voice, the bench): somewhere to
//! send events, someone to answer questions, the mode now, and the messages typed while the agent works.

use crate::config::Mode;
use crate::events::{Answer, Event};

/// What the core needs from whoever runs it.
pub trait Io {
    fn emit(&mut self, event: Event);
    /// Waits for the answer to the question emitted with `id`.
    fn answer(&mut self, id: u64) -> Answer;
    /// The mode now; the person may change it while a run works.
    fn mode(&mut self) -> Mode;
    /// The messages the person typed for the run in progress since it last asked ([`Command::Add`]).
    ///
    /// [`Command::Add`]: crate::events::Command::Add
    fn added(&mut self) -> Vec<Added> {
        Vec::new()
    }
    /// Messages the run took and no model read before it ended: they are requests of their own, next.
    fn unheard(&mut self, _texts: Vec<String>) {}
    /// Runs one of kleene's workflows for the model, as a tool (`workflow`): its account, or why it could
    /// not run; none where no workflow can be run from here.
    fn helper(&mut self, _flow: &str, _task: &str, _publish: bool) -> Option<Result<String, String>> {
        None
    }
}

/// A message typed while a run works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub text: String,
    /// It asks for the run's result to be posted (as the chooser reads it).
    pub publish: bool,
}
