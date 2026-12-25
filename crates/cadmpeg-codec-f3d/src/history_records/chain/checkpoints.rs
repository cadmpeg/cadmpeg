// SPDX-License-Identifier: Apache-2.0
//! Work that starts at the checkpoints of a history while a thread stores them.

use crate::history_records::AsmHistory;
use std::sync::{Condvar, Mutex, PoisonError};

/// The newest checkpoint of a history that work can start from. Checkpoints
/// count from the oldest state in steps of
/// [`checkpoint_spacing`](super::checkpoint_spacing).
pub(crate) struct Checkpoints {
    stored: Mutex<usize>,
    changed: Condvar,
}

impl Checkpoints {
    fn stored_through(checkpoint: usize) -> Self {
        Self {
            stored: Mutex::new(checkpoint),
            changed: Condvar::new(),
        }
    }

    fn reach(&self, checkpoint: usize) {
        let mut stored = self.stored.lock().unwrap_or_else(PoisonError::into_inner);
        *stored = (*stored).max(checkpoint);
        self.changed.notify_all();
    }

    /// Block until the history holds `checkpoint`, or stores no more.
    pub(crate) fn wait(&self, checkpoint: usize) {
        let mut stored = self.stored.lock().unwrap_or_else(PoisonError::into_inner);
        while *stored < checkpoint {
            stored = self
                .changed
                .wait(stored)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl AsmHistory {
    /// Run `work`. Meanwhile a thread stores the checkpoints up to the state of
    /// rank `max_rank`, counted from the oldest, if the history has not all of
    /// them.
    pub(crate) fn with_checkpoints<R>(
        &self,
        max_rank: usize,
        work: impl FnOnce(&Checkpoints) -> R,
    ) -> R {
        if self.has_checkpoints_through(max_rank) {
            return work(&Checkpoints::stored_through(usize::MAX));
        }
        let checkpoints = Checkpoints::stored_through(0);
        crate::scoped::scope(|scope| {
            let producer = scope.spawn(|| {
                self.warm_checkpoints_streaming(max_rank, |checkpoint| {
                    checkpoints.reach(checkpoint);
                });
            });
            let result = work(&checkpoints);
            drop(producer.join());
            result
        })
    }
}
