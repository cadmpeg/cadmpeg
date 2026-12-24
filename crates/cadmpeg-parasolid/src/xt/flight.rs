// SPDX-License-Identifier: Apache-2.0
//! Let threads that need one solve wait for the thread that runs it.
//!
//! A store of solves owns its keys, its entries, their eviction, and the
//! replay of the charges a solve recorded. It keeps one [`Flights`] table
//! beside the entries, behind the same lock, and claims in it each key that no
//! entry answers.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

use cadmpeg_ir::index::FastBuildHasher;

/// The value behind `mutex`, also after a thread panicked while it held it.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The solves of one store that threads run now.
pub(crate) struct Flights<K, T>(HashMap<K, Arc<Flight<T>>, FastBuildHasher>);

impl<K, T> Default for Flights<K, T> {
    fn default() -> Self {
        Self(HashMap::default())
    }
}

/// What a thread does for a key that no stored solve answers.
pub(crate) enum Claim<T> {
    /// Run the solve and give its result to the waiting threads through a
    /// [`Landing`].
    Run(Arc<Flight<T>>),
    /// Wait for the thread that runs the solve.
    Wait(Arc<Flight<T>>),
    /// Run the solve and share nothing: this thread already runs the key and
    /// would wait for itself, or the table cannot grow.
    Direct,
}

impl<K: Eq + Hash, T> Flights<K, T> {
    pub(crate) fn claim(&mut self, key: K) -> Claim<T> {
        let runner = std::thread::current().id();
        if let Some(flight) = self.0.get(&key) {
            return if flight.runner == runner {
                Claim::Direct
            } else {
                Claim::Wait(Arc::clone(flight))
            };
        }
        if self.0.try_reserve(1).is_err() {
            return Claim::Direct;
        }
        let flight = Arc::new(Flight {
            outcome: Mutex::new(Outcome::Running),
            done: Condvar::new(),
            runner,
        });
        self.0.insert(key, Arc::clone(&flight));
        Claim::Run(flight)
    }

    pub(crate) fn release(&mut self, key: &K) {
        self.0.remove(key);
    }

    /// Whether another thread runs `key`, so that a claim would wait.
    pub(crate) fn runs_elsewhere(&self, key: &K) -> bool {
        self.0
            .get(key)
            .is_some_and(|flight| flight.runner != std::thread::current().id())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether a thread waits for a solve of this table.
    #[cfg(test)]
    pub(crate) fn has_waiter(&self) -> bool {
        self.0.values().any(|flight| Arc::strong_count(flight) >= 3)
    }
}

/// A solve that one thread runs and others wait for.
pub(crate) struct Flight<T> {
    outcome: Mutex<Outcome<T>>,
    done: Condvar,
    runner: ThreadId,
}

enum Outcome<T> {
    Running,
    /// The solve ended. A refusal and a panic leave nothing to share.
    Ended(Option<T>),
}

impl<T: Clone> Flight<T> {
    /// The shared result, once the solve ended.
    pub(crate) fn wait(&self) -> Option<T> {
        let mut outcome = lock(&self.outcome);
        loop {
            if let Outcome::Ended(result) = &*outcome {
                return result.clone();
            }
            outcome = self
                .done
                .wait(outcome)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Ends a flight on every return and unwind of the thread that runs it.
pub(crate) struct Landing<T, R: FnMut()> {
    flight: Arc<Flight<T>>,
    release: R,
    result: Option<T>,
}

impl<T, R: FnMut()> Landing<T, R> {
    /// `release` takes the key of `flight` out of its table.
    pub(crate) fn new(flight: Arc<Flight<T>>, release: R) -> Self {
        Self {
            flight,
            release,
            result: None,
        }
    }

    /// Give `result` to the waiting threads when the flight ends.
    pub(crate) fn share(&mut self, result: T) {
        self.result = Some(result);
    }
}

impl<T, R: FnMut()> Drop for Landing<T, R> {
    fn drop(&mut self) {
        (self.release)();
        *lock(&self.flight.outcome) = Outcome::Ended(self.result.take());
        self.flight.done.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::{lock, Claim, Flights, Landing};
    use std::sync::Mutex;

    #[test]
    fn a_thread_does_not_wait_for_a_key_it_runs() {
        let mut flights = Flights::<u8, u8>::default();
        assert!(matches!(flights.claim(1), Claim::Run(_)));
        assert!(matches!(flights.claim(1), Claim::Direct));
        assert!(matches!(flights.claim(2), Claim::Run(_)));
        let claim = std::thread::scope(|scope| scope.spawn(|| flights.claim(1)).join());
        assert!(matches!(claim, Ok(Claim::Wait(_))));
    }

    #[test]
    fn a_flight_ends_with_its_result_or_with_none() {
        for shared in [Some(7), None] {
            let flights = Mutex::new(Flights::<u8, u8>::default());
            let Claim::Run(flight) = lock(&flights).claim(1) else {
                panic!("the table is empty");
            };
            let waiting = std::sync::Arc::clone(&flight);
            let mut landing = Landing::new(flight, || lock(&flights).release(&1));
            if let Some(result) = shared {
                landing.share(result);
            }
            drop(landing);
            assert_eq!(waiting.wait(), shared);
            assert!(lock(&flights).is_empty());
        }
    }
}
