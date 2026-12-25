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

pub(crate) fn scheduled<T>(schedule: Schedule, run: impl FnOnce() -> T) -> (T, Tally) {
    FORCED.set(Some(schedule));
    TALLY.set(Tally::default());
    let value = run();
    FORCED.set(None);
    (value, TALLY.take())
}
