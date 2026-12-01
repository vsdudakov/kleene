//! A shared flag the UI raises (Esc, Ctrl+C) and long work checks.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Default, Debug)]
pub struct Interrupt(Arc<AtomicBool>, Option<std::time::Instant>);

impl Interrupt {
    pub fn raise(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_raised(&self) -> bool {
        self.0.load(Ordering::Relaxed) || self.1.is_some_and(|deadline| std::time::Instant::now() >= deadline)
    }

    /// A child deadline shares cancellation but cannot extend its parent's deadline.
    pub fn with_timeout(&self, timeout: std::time::Duration) -> Self {
        let deadline = std::time::Instant::now() + timeout;
        Self(Arc::clone(&self.0), Some(self.1.map_or(deadline, |parent| parent.min(deadline))))
    }

    pub fn remaining(&self) -> Option<std::time::Duration> {
        self.1.map(|deadline| deadline.saturating_duration_since(std::time::Instant::now()))
    }

    pub fn reset(&self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_child_deadline_never_cancels_its_parent_or_gets_extended() {
        let parent = Interrupt::default();
        let bounded = parent.with_timeout(std::time::Duration::ZERO);
        assert!(bounded.is_raised());
        assert!(!parent.is_raised());
        assert!(bounded.with_timeout(std::time::Duration::from_secs(100)).is_raised());
        parent.raise();
        assert!(bounded.is_raised());
    }
}
