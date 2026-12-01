//! A task-wide model budget shared across subprocess boundaries.
use super::{Delta, Model, ModelError, Reply, Request};
use crate::Interrupt;
use std::sync::{Arc, Mutex};

pub struct Budgeted {
    model: Arc<dyn Model>,
    remaining: Mutex<(usize, u64)>,
}
impl Budgeted {
    pub fn new(model: Arc<dyn Model>, calls: usize, tokens: u64) -> Self {
        Self { model, remaining: Mutex::new((calls, tokens)) }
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
        let estimate = crate::budget::estimate_tokens(
            &serde_json::to_string(&(request.messages, request.tools)).unwrap_or_default(),
        ) as u64;
        let cap = {
            let mut remaining =
                self.remaining.lock().map_err(|_| ModelError::Stream("task budget unavailable".into()))?;
            if remaining.0 == 0 || remaining.1 <= estimate || interrupt.is_raised() {
                return Err(ModelError::Stream("task model budget exhausted".into()));
            }
            remaining.0 -= 1;
            let cap = u64::from(request.max_tokens).min(remaining.1 - estimate) as u32;
            // Reserve before dispatch; failed and concurrent requests also cost budget.
            remaining.1 -= estimate + u64::from(cap);
            cap
        };
        let bounded = Request { max_tokens: cap, ..*request };
        self.model.complete(&bounded, interrupt, on)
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
    fn subprocess_boundaries_cannot_replenish_calls_or_reserved_tokens() {
        let model = Budgeted::new(Arc::new(Fake), 1, 1000);
        let tools = serde_json::json!([]);
        let request =
            Request { messages: &[], tools: &tools, effort: Effort::Low, max_tokens: 50, require_tool: false };
        assert!(model.complete(&request, &Interrupt::default(), &mut |_| {}).is_ok());
        assert!(model.complete(&request, &Interrupt::default(), &mut |_| {}).is_err());
        let model = Budgeted::new(Arc::new(Fake), 10, 1);
        assert!(model.complete(&request, &Interrupt::default(), &mut |_| {}).is_err());
    }
}
