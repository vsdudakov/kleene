//! What the core needs of whoever shows its work to a person: the terminal, the headless JSON, the voice, the
//! bench. One frontend serves the main agent and every background agent at once, so its methods take `&self`
//! and it is shared between threads.

use crate::events::{Answer, Event, Mode};
use crate::tools::{Effect, View};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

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
    /// A question answered in words (an MCP server's question to the person), not a yes or a no: the words come back as
    /// [`Answer::No`]'s `say`.
    pub open: bool,
    /// The plan to approve, for the question plan mode ends with.
    pub plan: Option<String>,
    /// The kind of command [`Answer::AlwaysKind`] would allow (`` `git push *` ``); none when there is none.
    pub kind: Option<String>,
}

pub(crate) struct Pending {
    pub message: Option<u64>,
    pub text: String,
}

impl From<&str> for Pending {
    fn from(text: &str) -> Self {
        Self { message: None, text: text.into() }
    }
}

pub trait Frontend: Send + Sync {
    /// Only model generation may yield to interactive input. Tools keep their own cancellation rules.
    fn follow_up(&self) -> Option<Arc<AtomicBool>> {
        None
    }
    /// Shows an event.
    fn emit(&self, event: Event);
    /// Asks the person, and waits for the answer.
    fn ask(&self, question: Question) -> Answer;
    /// The mode now: the person may change it while the agent works.
    fn mode(&self) -> Mode;
    /// What the person typed for the turn in progress since it was last asked.
    fn said(&self) -> Vec<String>;
    /// Agent `agent` was stopped: a question of its that still waits for the person is answered no.
    fn withdraw(&self, _agent: u32) {}
}

/// The frontend of one agent's turn: the main agent's (number 0) as the person's frontend is, a background agent's
/// under its number (its events go out wrapped, its questions name it, and what the person types goes to the main
/// agent, not to it: it is told things with [`Tagged::tell`]).
pub struct Tagged {
    agent: AtomicU32,
    inner: Arc<dyn Frontend>,
    /// What a background agent was told and has not read yet.
    told: Mutex<Vec<Pending>>,
    pending: Arc<AtomicBool>,
    /// What sends the call it waits on to the background when it is told something ([`Tagged::listen`]).
    lever: std::sync::OnceLock<crate::background::Lever>,
}

impl Tagged {
    /// A frontend for agent `agent` over `inner`, with nothing told yet.
    pub fn new(agent: u32, inner: Arc<dyn Frontend>) -> Tagged {
        Tagged {
            agent: AtomicU32::new(agent),
            inner,
            pending: Arc::default(),
            told: Mutex::new(Vec::new()),
            lever: std::sync::OnceLock::new(),
        }
    }

    /// From now on, what a background agent is told comes first: what its call at work waits on goes to the
    /// background, by `lever`, and it reads what it was told at once.
    pub fn listen(&self, lever: crate::background::Lever) {
        let _ = self.lever.set(lever);
    }

    /// Something more for a background agent: it reads it at its next step.
    pub fn tell(&self, text: &str) {
        self.submit(text, None);
    }

    /// Leaves the agent a text to read at its next step; a message of the person's (`message`) makes a call give way.
    pub(crate) fn submit(&self, text: &str, message: Option<u64>) {
        // (Under the lock it is read with: a call makes way for what is not read yet, never for what was.)
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        told.push(Pending { message, text: text.into() });
        if message.is_some() {
            self.pending.store(true, Ordering::Release);
        }
        if let Some(lever) = self.lever.get() {
            lever.message();
        }
    }

    /// From now on, the turn is agent `agent`'s.
    pub fn set(&self, agent: u32) {
        self.agent.store(agent, Ordering::SeqCst);
    }

    /// The agent whose events these are.
    fn agent(&self) -> u32 {
        self.agent.load(Ordering::SeqCst)
    }

    /// What a background agent was told and has not read, taken: read from now on. [`Tagged::heard`] shows it so.
    pub(crate) fn take_told(&self) -> Vec<Pending> {
        let mut held = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let told = std::mem::take(&mut *held);
        self.pending.store(false, Ordering::Release);
        if let Some(lever) = self.lever.get() {
            lever.no_message();
        }
        told
    }

    /// Shows what was taken with [`Tagged::take_told`] as read: its words.
    pub(crate) fn heard(&self, told: Vec<Pending>) -> Vec<String> {
        for item in &told {
            self.emit(Event::Heard { message: item.message, text: item.text.clone() });
        }
        told.into_iter().map(|m| m.text).collect()
    }
}

impl Frontend for Tagged {
    fn follow_up(&self) -> Option<Arc<AtomicBool>> {
        if self.agent() == 0 { self.inner.follow_up() } else { Some(self.pending.clone()) }
    }
    fn emit(&self, event: Event) {
        match self.agent() {
            0 => self.inner.emit(event),
            agent => self.inner.emit(Event::Agent { agent, event: Box::new(event) }),
        }
    }
    fn ask(&self, mut question: Question) -> Answer {
        let agent = self.agent();
        if agent != 0 {
            question.title = format!("agent {agent}: {}", question.title);
        }
        question.agent = agent;
        self.inner.ask(question)
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn said(&self) -> Vec<String> {
        if self.agent() == 0 {
            return self.inner.said();
        }
        let told = self.take_told();
        self.heard(told)
    }
    fn withdraw(&self, agent: u32) {
        self.inner.withdraw(agent);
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
        Mode::Manual
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}
