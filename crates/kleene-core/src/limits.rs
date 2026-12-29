//! The limits of a run with nobody at it (`kleene run --max-turns`, `--max-budget-usd`): the most model calls the
//! work on one message may take, and the most dollars the run may spend.
//!
//! One [`Limits`] is shared by the main agent and every background agent of the chat: their calls and their cost
//! count too, as the bound is on what the run costs. A model call is what Claude Code names a turn (`--max-turns`);
//! kleene's own turn is the whole work on a message.
//!
//! The cost is what the model calls said they cost ([`crate::model::Usage::cost_usd`]): nothing is priced here.

use crate::events::Stop;
use std::sync::{Mutex, PoisonError};

#[derive(Debug)]
pub struct Limits {
    max_turns: Option<u32>,
    max_budget_usd: Option<f64>,
    /// The model calls begun for the message at work, and the dollars the run has spent.
    used: Mutex<(u32, f64)>,
}

impl Limits {
    /// Limits with nothing used yet; `None` is no limit.
    pub fn new(max_turns: Option<u32>, max_budget_usd: Option<f64>) -> Limits {
        Limits { max_turns, max_budget_usd, used: Mutex::new((0, 0.0)) }
    }

    /// A new message of the person's: its work has all its model calls. What the run spent stays spent.
    pub fn new_message(&self) {
        self.used.lock().unwrap_or_else(PoisonError::into_inner).0 = 0;
    }

    /// Why no further model call may be made, when none may.
    pub fn over(&self) -> Option<(Stop, String)> {
        self.reached(*self.used.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Takes one model call: what the run may still spend, where it has a budget; else why the call may not be made.
    pub fn take(&self) -> Result<Option<f64>, (Stop, String)> {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(why) = self.reached(*used) {
            return Err(why);
        }
        used.0 += 1;
        Ok(self.max_budget_usd.map(|most| most - used.1))
    }

    /// An optional summary may use a call when there is also room for the work to continue.
    pub(crate) fn take_for_summary(&self) -> Result<Option<f64>, (Stop, String)> {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        let after = (used.0.saturating_add(1), used.1);
        if let Some(why) = self.reached(after) {
            return Err(why);
        }
        *used = after;
        Ok(self.max_budget_usd.map(|most| most - used.1))
    }

    /// A model call said it cost this many dollars.
    pub fn spend(&self, usd: f64) {
        self.used.lock().unwrap_or_else(PoisonError::into_inner).1 += usd;
    }

    /// Why the run ends for its budget: said also when the model's own agent, given what was left, stopped at it.
    pub fn spent(&self) -> (Stop, String) {
        let spent = self.used.lock().unwrap_or_else(PoisonError::into_inner).1;
        (Stop::MaxBudget, self.budget_spent(spent))
    }

    /// The words for a budget spent.
    fn budget_spent(&self, spent: f64) -> String {
        let most = self.max_budget_usd.unwrap_or(spent);
        format!("the run spent ${spent:.4} of its budget of ${most} (max_budget_usd)")
    }

    /// The limit these counts reach, with the words for it; the budget before the model calls.
    fn reached(&self, (calls, spent): (u32, f64)) -> Option<(Stop, String)> {
        if self.max_budget_usd.is_some_and(|most| spent >= most) {
            return Some((Stop::MaxBudget, self.budget_spent(spent)));
        }
        let most = self.max_turns.filter(|most| calls >= *most)?;
        let calls = if most == 1 { "1 model call".to_string() } else { format!("{most} model calls") };
        Some((Stop::MaxTurns, format!("the work on this message made {calls}, the most it may (max_turns)")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calls_of_one_message_are_counted_and_a_new_message_has_them_all_again() {
        let limits = Limits::new(Some(2), None);
        assert_eq!((limits.take(), limits.take()), (Ok(None), Ok(None)));
        let (stop, why) = limits.take().unwrap_err();
        assert_eq!(stop, Stop::MaxTurns);
        assert_eq!(why, "the work on this message made 2 model calls, the most it may (max_turns)");
        assert_eq!(limits.over().map(|(stop, _)| stop), Some(Stop::MaxTurns));
        limits.new_message();
        assert_eq!((limits.over(), limits.take()), (None, Ok(None)));
    }

    #[test]
    fn the_budget_is_of_the_whole_run_and_the_call_that_passes_it_is_the_last() {
        let limits = Limits::new(None, Some(0.5));
        assert_eq!(limits.take(), Ok(Some(0.5)));
        limits.spend(0.2);
        assert_eq!(limits.take(), Ok(Some(0.3)));
        limits.spend(0.4);
        let (stop, why) = limits.take().unwrap_err();
        assert_eq!(stop, Stop::MaxBudget);
        assert_eq!(why, "the run spent $0.6000 of its budget of $0.5 (max_budget_usd)");
        // (Money spent is spent: the next message has no more of it.)
        limits.new_message();
        assert_eq!(limits.take().unwrap_err().0, Stop::MaxBudget);
        assert_eq!(limits.spent().0, Stop::MaxBudget);
    }

    #[test]
    fn with_no_limit_every_call_is_taken() {
        let limits = Limits::new(None, None);
        limits.spend(100.0);
        assert!((0..1000).all(|_| limits.take() == Ok(None)));
    }
}
