//! What the core needs of whoever shows its work to a person: the terminal, the headless JSON, the voice, the
//! bench. One frontend serves the main agent and every background agent at once, so its methods take `&self`
//! and it is shared between threads.

use crate::events::{Answer, Event, Mode};
use crate::tools::{Effect, View};

/// A question for the person: whether a call may run.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub title: String,
    pub question: String,
    pub effect: Effect,
    /// The change it would make.
    pub preview: Option<View>,
    /// It would push or post outside this computer.
    pub publication: bool,
    /// The agent that asks: 0 for the main agent, a background agent's number.
    pub agent: u32,
}

pub trait Frontend: Send + Sync {
    /// Shows an event.
    fn emit(&self, event: Event);
    /// Asks the person, and waits for the answer.
    fn ask(&self, question: Question) -> Answer;
    /// The mode now: the person may change it while the agent works.
    fn mode(&self) -> Mode;
    /// What the person typed for the turn in progress since it was last asked.
    fn said(&self) -> Vec<String>;
}

/// The frontend of a background agent: its events go out under its number, its questions to the person, and
/// what the person types goes to the main agent, not to it.
pub struct Tagged {
    pub agent: u32,
    pub inner: std::sync::Arc<dyn Frontend>,
}

impl Frontend for Tagged {
    fn emit(&self, event: Event) {
        self.inner.emit(Event::Agent { agent: self.agent, event: Box::new(event) });
    }
    fn ask(&self, mut question: Question) -> Answer {
        question.title = format!("agent {}: {}", self.agent, question.title);
        question.agent = self.agent;
        self.inner.ask(question)
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

/// A frontend with nobody there: it shows nothing, and every question is answered [`Answer::Nobody`].
pub struct Nobody;

impl Frontend for Nobody {
    fn emit(&self, _: Event) {}
    fn ask(&self, _: Question) -> Answer {
        Answer::Nobody
    }
    fn mode(&self) -> Mode {
        Mode::Ask
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}
