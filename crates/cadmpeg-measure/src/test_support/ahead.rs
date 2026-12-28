// SPDX-License-Identifier: Apache-2.0
//! Piece integrals on a forced schedule of nodes evaluated ahead.

use crate::ahead::tally::{Tally, FORCED, TALLY};
use crate::ahead::Schedule;

pub(crate) const IN_ORDER: Schedule = Schedule {
    splits_in_order: usize::MAX,
    idle: 0,
};

pub(crate) const ONE_THREAD: Schedule = Schedule {
    splits_in_order: 0,
    idle: 0,
};

pub(crate) const AHEAD: Schedule = Schedule {
    splits_in_order: 0,
    idle: 3,
};

struct Restore {
    forced: Option<Schedule>,
    tally: Tally,
}

impl Drop for Restore {
    fn drop(&mut self) {
        FORCED.set(self.forced);
        TALLY.set(self.tally);
    }
}

pub(crate) fn scheduled<T>(schedule: Schedule, run: impl FnOnce() -> T) -> (T, Tally) {
    let _restore = Restore {
        forced: FORCED.replace(Some(schedule)),
        tally: TALLY.replace(Tally::default()),
    };
    let value = run();
    (value, TALLY.take())
}
