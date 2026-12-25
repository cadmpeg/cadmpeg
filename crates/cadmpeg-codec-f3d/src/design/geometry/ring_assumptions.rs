// SPDX-License-Identifier: Apache-2.0
//! What a match of stored member rings with faces assumes.

use super::ProfileGeometryWork;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::design) struct RingAssumptions(u8);

impl RingAssumptions {
    pub(in crate::design) const NONE: Self = Self(0);
    pub(in crate::design) const CROSSING_RUNS: Self = Self(1);
    pub(in crate::design) const COINCIDENT: Self = Self(1 << 1);
    pub(in crate::design) const ISLAND_ABSENCE: Self = Self(1 << 2);
    pub(in crate::design) const COINCIDENT_CIRCLE_PIECE: Self = Self(1 << 3);
    pub(in crate::design) const PIECE_PARTITION: Self = Self(1 << 4);

    pub(in crate::design) const fn when(self, made: bool) -> Self {
        if made {
            self
        } else {
            Self::NONE
        }
    }

    pub(in crate::design) const fn holds(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub(in crate::design) const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub(in crate::design) fn charge(self, work: &ProfileGeometryWork) {
        type Note = fn(&ProfileGeometryWork);
        const NOTES: [(RingAssumptions, Note); 5] = [
            (
                RingAssumptions::CROSSING_RUNS,
                ProfileGeometryWork::note_crossing_runs_assumed,
            ),
            (
                RingAssumptions::COINCIDENT,
                ProfileGeometryWork::note_coincident_direction_assumed,
            ),
            (
                RingAssumptions::ISLAND_ABSENCE,
                ProfileGeometryWork::note_island_absence_assumed,
            ),
            (
                RingAssumptions::COINCIDENT_CIRCLE_PIECE,
                ProfileGeometryWork::note_coincident_circle_piece_assumed,
            ),
            (
                RingAssumptions::PIECE_PARTITION,
                ProfileGeometryWork::note_piece_partition_assumed,
            ),
        ];
        for (assumption, note) in NOTES {
            if self.holds(assumption) {
                note(work);
            }
        }
    }
}

impl std::ops::BitOr for RingAssumptions {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for RingAssumptions {
    fn bitor_assign(&mut self, other: Self) {
        *self = *self | other;
    }
}

#[cfg(test)]
mod tests;
