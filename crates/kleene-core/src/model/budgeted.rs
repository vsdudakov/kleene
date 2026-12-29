//! A task-wide model budget shared across subprocess boundaries.
use super::{Delta, Model, ModelError, Reply, Request};
use crate::Interrupt;
use std::sync::{Arc, Mutex};

pub struct Budgeted {
    model: Arc<dyn Model>,
    remaining: Mutex<usize>,
}
impl Budgeted {
    /// `model` for at most `calls` calls.
    pub fn new(model: Arc<dyn Model>, calls: usize) -> Self {
        Self { model, remaining: Mutex::new(calls) }
    }

    /// Whether every call of the budget is spent.
    pub fn exhausted(&self) -> bool {
        self.remaining.lock().map_or(true, |r| *r == 0)
    }
}
impl Model for Budgeted {
    fn name(&self) -> &str {
        self.model.name()
    }
    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        {
            let mut remaining =
                self.remaining.lock().map_err(|_| ModelError::Limit("task budget unavailable".into()))?;
            if *remaining == 0 || interrupt.is_raised() {
                return Err(ModelError::Limit("task model call limit reached".into()));
            }
            *remaining -= 1;
        }
        self.model.complete(request, interrupt, on)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Effort;
    use super::*;
    struct Fake;
    impl Model for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn complete(&self, _: &Request<'_>, _: &Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
            Ok(Reply::default())
        }
    }
    #[test]
    fn subprocess_boundaries_cannot_replenish_calls() {
        let model = Budgeted::new(Arc::new(Fake), 1);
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
        assert!(model.complete(&request, &Interrupt::default(), &mut |_| {}).is_ok());
        assert!(model.complete(&request, &Interrupt::default(), &mut |_| {}).is_err());
    }
}
