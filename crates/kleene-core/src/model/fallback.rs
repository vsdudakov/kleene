//! Models to fall back on: the first that is there works; when it is not (its program or endpoint not reached, the
//! subscription's limit hit, the provider overloaded, its sign-in gone), the next one takes the same call, before
//! any word of it came. The one that took over keeps working for the rest of the agent's life, and the person is
//! told at the next turn.

use super::{Delta, ForTurn, Model, ModelError, Reply, Request};
use crate::Interrupt;
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// What the choosers of one agent share: which of its models works now, which the person was told of, and why the
/// one before it gave up.
#[derive(Default)]
struct Shared {
    at: AtomicUsize,
    told: AtomicUsize,
    why: Mutex<String>,
}

pub struct Fallback {
    /// The models in order; the first is the one asked for.
    models: Vec<Arc<dyn Model>>,
    /// Where `models[0]` stands in the agent's list: a turn's chooser starts at the model that works now.
    offset: usize,
    shared: Arc<Shared>,
}

impl Fallback {
    /// `first`, then each of `then` in turn when the one before is not there.
    pub fn new(first: Arc<dyn Model>, then: Vec<Arc<dyn Model>>) -> Fallback {
        Fallback { models: std::iter::once(first).chain(then).collect(), offset: 0, shared: Arc::default() }
    }

    /// The one of `models` that works now.
    fn now(&self) -> usize {
        self.shared.at.load(Ordering::SeqCst).saturating_sub(self.offset).min(self.models.len() - 1)
    }
}

/// Whether `error` says the model is not there for now, whatever was asked: then another one is asked the same.
fn not_there(error: &ModelError) -> bool {
    const SAID: [&str; 10] = [
        "usage limit",
        "rate limit",
        "hit your limit",
        "limit reached",
        "quota",
        "overloaded",
        "not logged in",
        "credit balance",
        "--version` failed",
        "insufficient",
    ];
    match error {
        ModelError::Unreachable(_) => true,
        ModelError::Refused { status, .. } => matches!(status, 401 | 402 | 403 | 429 | 500..),
        ModelError::Server(why) => {
            let why = why.to_lowercase();
            SAID.iter().any(|said| why.contains(said))
        }
        // (A stream cut is tried again by the agent; the run's own limit is the run's.)
        ModelError::Stream(_) | ModelError::Limit(_) => false,
    }
}

impl Model for Fallback {
    fn name(&self) -> &str {
        self.models[self.now()].name()
    }

    fn for_turn(&self, messages: &[Value], interrupt: &Interrupt) -> Option<ForTurn> {
        let at = self.now();
        let model = &self.models[at];
        let mut notes = Vec::new();
        if self.shared.told.swap(self.offset + at, Ordering::SeqCst) != self.offset + at {
            let why = self.shared.why.lock().unwrap_or_else(PoisonError::into_inner).clone();
            notes.push(format!("{} works now: the model before it is not there ({why}).", model.name()));
        }
        // (A model that chooses one of its own for the turn, `claude:auto`, chooses; the rest still stand behind.)
        let (chosen, usage) = match model.for_turn(messages, interrupt) {
            Some(turn) => {
                notes.extend(turn.note);
                (turn.model, turn.usage)
            }
            None => (Arc::clone(model), None),
        };
        let models = std::iter::once(chosen).chain(self.models[at + 1..].iter().cloned()).collect();
        let turn = Fallback { models, offset: self.offset + at, shared: Arc::clone(&self.shared) };
        Some(ForTurn { model: Arc::new(turn), usage, note: (!notes.is_empty()).then(|| notes.join(" ")) })
    }

    fn worked(&self, failure: Option<&str>) {
        self.models[self.now()].worked(failure);
    }

    fn turn_effort(&self) -> Option<super::Effort> {
        self.models[self.now()].turn_effort()
    }

    /// (Any of them may come to work: one that tells no cost is the answer, then one that may not.)
    fn tells_cost(&self) -> Option<bool> {
        let told: Vec<Option<bool>> = self.models.iter().map(|model| model.tells_cost()).collect();
        if told.contains(&Some(false)) { Some(false) } else { told.iter().copied().min().flatten() }
    }

    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        let mut at = self.now();
        loop {
            let mut began = false;
            let reply = self.models[at].complete(request, interrupt, &mut |delta| {
                began = true;
                on(delta);
            });
            match reply {
                Err(error) if !began && at + 1 < self.models.len() && !interrupt.is_raised() && not_there(&error) => {
                    *self.shared.why.lock().unwrap_or_else(PoisonError::into_inner) =
                        format!("{}: {error}", self.models[at].name());
                    at += 1;
                    self.shared.at.fetch_max(self.offset + at, Ordering::SeqCst);
                }
                reply => return reply,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Effort;
    use super::*;

    /// A model that fails with `error`, or answers its name.
    struct Fake(&'static str, Option<fn() -> ModelError>);
    impl Model for Fake {
        fn name(&self) -> &str {
            self.0
        }
        fn complete(&self, _: &Request<'_>, _: &Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
            match self.1 {
                Some(error) => Err(error()),
                None => Ok(Reply { content: self.0.into(), ..Reply::default() }),
            }
        }
    }

    #[test]
    fn a_model_out_of_its_limit_gives_way_to_the_next_for_good_and_the_person_is_told_once() {
        let limit = || ModelError::Server("You've hit your usage limit".into());
        let models: Vec<Arc<dyn Model>> =
            vec![Arc::new(Fake("codex:gpt-5", Some(limit))), Arc::new(Fake("cursor:auto", None))];
        let model = Fallback::new(Arc::new(Fake("claude:opus", Some(limit))), models);
        let tools = serde_json::json!([]);
        let request = Request {
            messages: &[],
            tools: &tools,
            effort: Effort::Low,
            max_tokens: 50,
            session_prefix: None,
            prompt_tokens: crate::budget::Budget::default().prompt_tokens(),
            require_tool: false,
            schema: None,
            left_usd: None,
        };
        let first = model.for_turn(&[], &Interrupt::default()).unwrap();
        assert_eq!((first.model.name(), first.note), ("claude:opus", None));
        let reply = first.model.complete(&request, &Interrupt::default(), &mut |_| {}).unwrap();
        assert_eq!((reply.content.as_str(), model.name()), ("cursor:auto", "cursor:auto"));
        let next = model.for_turn(&[], &Interrupt::default()).unwrap();
        let note = next.note.unwrap();
        assert!(note.starts_with("cursor:auto works now") && note.contains("codex:gpt-5: "), "{note}");
        assert_eq!(model.for_turn(&[], &Interrupt::default()).unwrap().note, None, "told once");

        let refused = || ModelError::Refused { status: 400, body: "bad request".into() };
        let wrong = Fallback::new(Arc::new(Fake("a", Some(refused))), vec![Arc::new(Fake("b", None))]);
        assert!(wrong.complete(&request, &Interrupt::default(), &mut |_| {}).is_err(), "a wrong request stays");
    }
}
