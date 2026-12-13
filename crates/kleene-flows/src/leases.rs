//! Write leases: which run may change which files. A run that writes takes
//! the whole repository, or only the files it declared; runs whose file sets
//! are disjoint write at the same time, and a run that needs a file someone
//! else holds waits for it.

use crate::interrupt::Interrupt;
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const RECHECK: Duration = Duration::from_millis(100);

#[derive(Default)]
pub struct Leases {
    state: Mutex<Held>,
    freed: Condvar,
}

#[derive(Default)]
struct Held {
    /// Who holds the whole repository.
    whole: Option<u64>,
    /// Who holds each file.
    files: BTreeMap<String, u64>,
}

/// What a lease covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Whole,
    Files(Vec<String>),
}

impl Held {
    fn free_for(&self, holder: u64, scope: &Scope) -> bool {
        if self.whole.is_some_and(|h| h != holder) {
            return false;
        }
        match scope {
            Scope::Whole => self.files.values().all(|h| *h == holder),
            Scope::Files(files) => files.iter().all(|f| self.files.get(f).is_none_or(|h| *h == holder)),
        }
    }

    fn take(&mut self, holder: u64, scope: &Scope) {
        match scope {
            Scope::Whole => self.whole = Some(holder),
            Scope::Files(files) => {
                for f in files {
                    self.files.insert(f.clone(), holder);
                }
            }
        }
    }
}

/// A held lease; dropping it gives the files back.
pub struct Lease {
    leases: Arc<Leases>,
    holder: u64,
    scope: Scope,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut held) = self.leases.state.lock() {
            match &self.scope {
                Scope::Whole => {
                    if held.whole == Some(self.holder) {
                        held.whole = None;
                    }
                }
                Scope::Files(files) => {
                    for f in files {
                        if held.files.get(f) == Some(&self.holder) {
                            held.files.remove(f);
                        }
                    }
                }
            }
        }
        self.leases.freed.notify_all();
    }
}

impl Leases {
    /// The lease now, or `None` when someone else holds part of it.
    pub fn try_take(self: &Arc<Self>, holder: u64, scope: Scope) -> Option<Lease> {
        let mut held = self.state.lock().ok()?;
        if !held.free_for(holder, &scope) {
            return None;
        }
        held.take(holder, &scope);
        Some(Lease { leases: Arc::clone(self), holder, scope })
    }

    /// Waits for the lease; `None` when the interrupt is raised first.
    pub fn take(self: &Arc<Self>, holder: u64, scope: Scope, interrupt: &Interrupt) -> Option<Lease> {
        let mut held = self.state.lock().ok()?;
        loop {
            if interrupt.is_raised() {
                return None;
            }
            if held.free_for(holder, &scope) {
                held.take(holder, &scope);
                return Some(Lease { leases: Arc::clone(self), holder, scope });
            }
            held = self.freed.wait_timeout(held, RECHECK).ok()?.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Scope {
        Scope::Files(names.iter().map(|s| (*s).to_string()).collect())
    }

    #[test]
    fn disjoint_files_are_held_at_once_and_overlaps_wait() {
        let leases = Arc::new(Leases::default());
        let a = leases.try_take(1, files(&["src/a.rs"])).unwrap();
        let _b = leases.try_take(2, files(&["src/b.rs"])).unwrap();
        assert!(leases.try_take(3, files(&["src/a.rs", "src/c.rs"])).is_none(), "a.rs is held");
        assert!(leases.try_take(3, Scope::Whole).is_none(), "the whole repository is not free");
        drop(a);
        assert!(leases.try_take(3, files(&["src/a.rs"])).is_some());
    }

    #[test]
    fn the_whole_repository_excludes_everyone_else() {
        let leases = Arc::new(Leases::default());
        let whole = leases.try_take(1, Scope::Whole).unwrap();
        assert!(leases.try_take(2, files(&["x"])).is_none());
        assert!(leases.try_take(1, files(&["x"])).is_some(), "the holder may narrow its own");
        let waiter = {
            let leases = Arc::clone(&leases);
            std::thread::spawn(move || leases.take(2, Scope::Whole, &Interrupt::default()).is_some())
        };
        std::thread::sleep(Duration::from_millis(50));
        drop(whole);
        assert!(waiter.join().unwrap());
        let stop = Interrupt::default();
        stop.raise();
        let _held = leases.try_take(5, Scope::Whole);
        assert!(leases.take(6, Scope::Whole, &stop).is_none());
    }
}
