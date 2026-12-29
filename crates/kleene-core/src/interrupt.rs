//! A shared flag the UI raises (Esc, Ctrl+C) and long work checks.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// How often what waits looks at the flag.
pub const POLL: Duration = Duration::from_millis(50);

#[derive(Clone, Default, Debug)]
pub struct Interrupt(Arc<AtomicBool>, Option<Instant>, Option<Arc<FollowUp>>);

/// A generation that already observed a follow-up stays interrupted even if ↑ takes it back.
#[derive(Debug)]
struct FollowUp {
    pending: Arc<AtomicBool>,
    observed: AtomicBool,
}

impl FollowUp {
    /// Whether a message of the person's has been pending: once seen, it stays so.
    fn observed(&self) -> bool {
        if self.pending.load(Ordering::Acquire) {
            self.observed.store(true, Ordering::Release);
        }
        self.observed.load(Ordering::Acquire)
    }
}

impl Interrupt {
    /// Asks for the stop, for every clone.
    pub fn raise(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// The same stop, raised as well once `pending` shows a message of the person's.
    pub(crate) fn yielding_to(&self, pending: Option<Arc<AtomicBool>>) -> Self {
        Self(
            self.0.clone(),
            self.1,
            pending.map(|pending| Arc::new(FollowUp { pending, observed: AtomicBool::new(false) })),
        )
    }

    /// Whether to stop: asked for, a pending message seen, or the deadline passed.
    pub fn is_raised(&self) -> bool {
        self.0.load(Ordering::Relaxed)
            || self.2.as_ref().is_some_and(|p| p.observed())
            || self.1.is_some_and(|deadline| Instant::now() >= deadline)
    }

    /// A child deadline shares cancellation but cannot extend its parent's deadline.
    pub fn with_timeout(&self, timeout: Duration) -> Self {
        let deadline = Instant::now() + timeout;
        Self(Arc::clone(&self.0), Some(self.1.map_or(deadline, |parent| parent.min(deadline))), self.2.clone())
    }

    /// The time left to the deadline, if there is one.
    pub fn remaining(&self) -> Option<Duration> {
        self.1.map(|deadline| deadline.saturating_duration_since(Instant::now()))
    }

    /// Sleeps for `time`, or until it is raised.
    pub fn sleep(&self, time: Duration) {
        let end = Instant::now() + time;
        while !self.is_raised() && Instant::now() < end {
            std::thread::sleep(POLL.min(end.saturating_duration_since(Instant::now())));
        }
    }

    /// What `work` comes to, or `None` as soon as it is raised: work that cannot be stopped itself (a request with
    /// no answer yet) is left to end on a thread of its own, its result dropped.
    pub fn or_stopped<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (done, result) = mpsc::channel();
        std::thread::spawn(move || done.send(work()));
        loop {
            match result.recv_timeout(POLL) {
                Ok(result) => return Some(result),
                Err(mpsc::RecvTimeoutError::Timeout) if !self.is_raised() => {}
                Err(_) => return None,
            }
        }
    }

    /// Takes the stop back; a deadline passed stays passed.
    pub fn reset(&self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taking_back_input_does_not_revive_an_interrupted_generation() {
        let parent = Interrupt::default();
        let pending = Arc::new(AtomicBool::new(true));
        let generation = parent.yielding_to(Some(pending.clone()));
        assert!(generation.with_timeout(Duration::from_secs(5)).is_raised());
        pending.store(false, Ordering::Release);
        assert!(generation.is_raised());
        assert!(!parent.is_raised());
        assert!(!parent.yielding_to(Some(pending)).is_raised());
    }

    #[test]
    fn what_waits_ends_as_soon_as_it_is_raised() {
        let stop = Interrupt::default();
        assert_eq!(stop.or_stopped(|| 7), Some(7));
        let raiser = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            raiser.raise();
        });
        let started = Instant::now();
        assert_eq!(stop.or_stopped(|| std::thread::sleep(Duration::from_secs(20))), None);
        stop.sleep(Duration::from_secs(20));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_child_deadline_never_cancels_its_parent_or_gets_extended() {
        let parent = Interrupt::default();
        let bounded = parent.with_timeout(Duration::ZERO);
        assert!(bounded.is_raised());
        assert!(!parent.is_raised());
        assert!(bounded.with_timeout(Duration::from_secs(100)).is_raised());
        parent.raise();
        assert!(bounded.is_raised());
    }
}
