// SPDX-License-Identifier: Apache-2.0
//! What a match of stored member rings with faces assumes.

use super::ProfileGeometryWork;

/// The assumptions of a match, each with a loss code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::design) struct RingAssumptions {
    /// Consecutive pieces of a curve across a pruned crossing count as one
    /// member use.
    pub(in crate::design) crossing_runs: bool,
    /// The curve that sets the direction of an edge of coincident curves.
    pub(in crate::design) coincident: bool,
    /// A curve outside the arrangement makes no island in a selected face.
    pub(in crate::design) island_absence: bool,
    /// A coincident twin circle has a node at angle pi that cancels across
    /// adjacent pieces.
    pub(in crate::design) coincident_circle_piece: bool,
    /// The curves that divide a joined face ring are the member list.
    pub(in crate::design) piece_partition: bool,
}

impl RingAssumptions {
    /// The assumption that every reading of counted rings permits.
    pub(in crate::design) const PIECES: Self = Self {
        crossing_runs: false,
        coincident: false,
        island_absence: false,
        coincident_circle_piece: false,
        piece_partition: true,
    };

    /// Whether `allowed` holds each assumption of `self`.
    pub(in crate::design) fn within(self, allowed: Self) -> bool {
        self | allowed == allowed
    }

    /// Record each assumption for the open selection.
    pub(in crate::design) fn charge(self, work: &ProfileGeometryWork) {
        if self.crossing_runs {
            work.note_crossing_runs_assumed();
        }
        if self.coincident {
            work.note_coincident_direction_assumed();
        }
        if self.island_absence {
            work.note_island_absence_assumed();
        }
        if self.coincident_circle_piece {
            work.note_coincident_circle_piece_assumed();
        }
        if self.piece_partition {
            work.note_piece_partition_assumed();
        }
    }
}

impl std::ops::BitOr for RingAssumptions {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self {
            crossing_runs: self.crossing_runs | other.crossing_runs,
            coincident: self.coincident | other.coincident,
            island_absence: self.island_absence | other.island_absence,
            coincident_circle_piece: self.coincident_circle_piece | other.coincident_circle_piece,
            piece_partition: self.piece_partition | other.piece_partition,
        }
    }
}

impl std::ops::BitOrAssign for RingAssumptions {
    fn bitor_assign(&mut self, other: Self) {
        *self = *self | other;
    }
}

#[cfg(test)]
mod tests;
