// SPDX-License-Identifier: Apache-2.0
//! Jobs run on a fixed set of worker threads ahead of the caller that
//! takes their results in job order.
//!
//! The workers start each job from the latest checkpoint of the caller's
//! decode, and start no job more than a window ahead of the last one the
//! caller took, so the results waiting to be taken stay bounded. The same
//! threads run every job, so the memory a taken result frees serves the
//! jobs after it.

use std::panic::AssertUnwindSafe;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use cadmpeg_core::decode::DecodeCheckpoint;

/// The results of a run of jobs, made ahead of the caller that takes them.
pub(super) struct Ahead<T> {
    state: Mutex<State<T>>,
    /// A job's result is made, a job may start, or the run stops.
    changed: Condvar,
    /// The weight of each job.
    weights: Vec<usize>,
    /// The total weight of the jobs that may be started and not taken,
    /// where more than one job is.
    window: usize,
}

struct State<T> {
    /// The checkpoint that the next job starts from.
    checkpoint: DecodeCheckpoint,
    /// The next job to start.
    next: usize,
    /// The total weight of the jobs started and not taken.
    ahead: usize,
    /// The number of jobs taken.
    taken: usize,
    slots: Vec<Slot<T>>,
    stopped: bool,
}

enum Slot<T> {
    Pending,
    Made(T),
    /// The job panicked, or its result is taken.
    Gone,
}

impl<T: Send> Ahead<T> {
    /// A run of jobs of `weights`, the first starting from `checkpoint`.
    /// A job starts where the jobs started and not taken, with it, weigh no
    /// more than `window`, or where none is.
    pub(super) fn new(weights: Vec<usize>, window: usize, checkpoint: DecodeCheckpoint) -> Self {
        Self {
            state: Mutex::new(State {
                checkpoint,
                next: 0,
                ahead: 0,
                taken: 0,
                slots: weights.iter().map(|_| Slot::Pending).collect(),
                stopped: false,
            }),
            changed: Condvar::new(),
            weights,
            window,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `job` on the next job that may start, from the checkpoint the
    /// caller gave last, until no job is left or the run stops. A worker
    /// thread runs this; it waits while the window is full.
    pub(super) fn work(&self, job: impl Fn(usize, &DecodeCheckpoint) -> T) {
        loop {
            let mut state = self.lock();
            let (at, checkpoint) = loop {
                if state.stopped || state.next >= state.slots.len() {
                    return;
                }
                let weight = self.weights[state.next];
                if state.next == state.taken || state.ahead + weight <= self.window {
                    break (state.next, state.checkpoint.clone());
                }
                state = self
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            };
            state.next += 1;
            state.ahead += self.weights[at];
            drop(state);
            let made = std::panic::catch_unwind(AssertUnwindSafe(|| job(at, &checkpoint)));
            let mut state = self.lock();
            state.slots[at] = made.map_or(Slot::Gone, Slot::Made);
            drop(state);
            self.changed.notify_all();
        }
    }

    /// The result of job `at`, the job after the last one taken, once a
    /// worker makes it; none where its job panicked. Jobs started after
    /// this start from `checkpoint`.
    pub(super) fn take(&self, at: usize, checkpoint: DecodeCheckpoint) -> Option<T> {
        let mut state = self.lock();
        state.checkpoint = checkpoint;
        state.taken = at;
        self.changed.notify_all();
        while matches!(state.slots[at], Slot::Pending) {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let made = std::mem::replace(&mut state.slots[at], Slot::Gone);
        state.taken = at + 1;
        state.ahead -= self.weights[at];
        drop(state);
        self.changed.notify_all();
        match made {
            Slot::Made(made) => Some(made),
            Slot::Pending | Slot::Gone => None,
        }
    }

    /// Starts no further job, so that the workers return.
    pub(super) fn stop(&self) {
        self.lock().stopped = true;
        self.changed.notify_all();
    }
}

/// Stops a run when it drops, so that its workers return however the
/// caller leaves.
pub(super) struct StopOnDrop<'a, T: Send>(pub(super) &'a Ahead<T>);

impl<T: Send> Drop for StopOnDrop<'_, T> {
    fn drop(&mut self) {
        self.0.stop();
    }
}
