//! Ordered results from bounded parallel deterministic work; no model required.
use crate::Interrupt;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, thiserror::Error)]
pub enum Error<E: std::fmt::Debug> {
    #[error("cancelled before execution")]
    Cancelled,
    #[error("worker panicked")]
    Panicked,
    #[error("branch failed: {0:?}")]
    Branch(E),
}
pub fn for_each<T: Sync, R: Send, E: Send + std::fmt::Debug>(
    items: &[T],
    limit: usize,
    interrupt: &Interrupt,
    work: impl Fn(&T) -> Result<R, E> + Sync,
) -> Vec<Result<R, Error<E>>> {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..limit.max(1).min(items.len()))
            .map(|_| {
                let (next, work) = (&next, &work);
                scope.spawn(move || {
                    let mut output = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(index) else {
                            break;
                        };
                        let result = if interrupt.is_raised() {
                            Err(Error::Cancelled)
                        } else {
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(item)))
                                .map_err(|_| Error::Panicked)
                                .and_then(|r| r.map_err(Error::Branch))
                        };
                        output.push((index, result));
                    }
                    output
                })
            })
            .collect();
        let mut results: Vec<_> = jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect();
        results.sort_by_key(|(index, _)| *index);
        results.into_iter().map(|(_, result)| result).collect()
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failure_and_panic_preserve_every_branch_and_input_order() {
        let output = for_each(&[0, 1, 2, 3], 2, &Interrupt::default(), |n| {
            if *n == 1 {
                return Err("failed");
            }
            assert_ne!(*n, 2, "worker crash");
            Ok(n * 2)
        });
        assert!(matches!(output.as_slice(), [Ok(0), Err(Error::Branch(_)), Err(Error::Panicked), Ok(6)]));
    }
}
