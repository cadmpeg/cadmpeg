// SPDX-License-Identifier: Apache-2.0
//! What a profile selection skipped, and what it assumes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// A set of notes. Each constant is a set of one note, and
/// [`Self::ordinals`] gives its place in a table of [`Self::COUNT`] entries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ProfileNotes(u32);

impl ProfileNotes {
    pub(crate) const COUNT: usize = 25;

    pub(crate) const NONE: Self = Self(0);
    pub(crate) const ARRANGEMENT_SKIPPED: Self = Self(1);
    pub(crate) const DENSIFICATION_SKIPPED: Self = Self(1 << 1);
    pub(crate) const CROSSING_LOOP_SKIPPED: Self = Self(1 << 2);
    pub(crate) const CROSSING_LOOP: Self = Self(1 << 3);
    pub(crate) const LOOP_FLAGS: Self = Self(1 << 4);
    pub(crate) const CUT_REGIONS: Self = Self(1 << 5);
    pub(crate) const CUT_REGIONS_BEYOND_PROFILE: Self = Self(1 << 6);
    pub(crate) const PIECE_PARTITION: Self = Self(1 << 7);
    pub(crate) const LATER_CURVE_BOUNDARY: Self = Self(1 << 8);
    pub(crate) const REVOLVE_AXIS_SIDE: Self = Self(1 << 9);
    pub(crate) const ISLAND_ABSENCE: Self = Self(1 << 10);
    pub(crate) const POLYLINE_SIDE: Self = Self(1 << 11);
    pub(crate) const CAP_OUTLINE: Self = Self(1 << 12);
    pub(crate) const CAP_CARRIER: Self = Self(1 << 13);
    pub(crate) const SHORTEST_LOOP: Self = Self(1 << 14);
    pub(crate) const HOLE_BOUNDARY_INFERRED: Self = Self(1 << 15);
    pub(crate) const REGION_HOLE_INFERRED: Self = Self(1 << 16);
    pub(crate) const CROSSING_RUNS_SKIPPED: Self = Self(1 << 17);
    pub(crate) const CROSSING_RUNS: Self = Self(1 << 18);
    pub(crate) const COMPOSED_GROUPS: Self = Self(1 << 19);
    pub(crate) const BODY_CIRCLE_RINGS: Self = Self(1 << 20);
    pub(crate) const COINCIDENT: Self = Self(1 << 21);
    pub(crate) const COINCIDENT_CIRCLE_PIECE: Self = Self(1 << 22);
    pub(crate) const HALF_LINE_SPAN: Self = Self(1 << 23);
    pub(crate) const CUT_FACE_UNREAD: Self = Self(1 << 24);

    /// The work that a selection left out at a resource limit.
    pub(crate) const SKIPS: Self = Self(
        Self::ARRANGEMENT_SKIPPED.0
            | Self::DENSIFICATION_SKIPPED.0
            | Self::CROSSING_LOOP_SKIPPED.0
            | Self::CROSSING_RUNS_SKIPPED.0,
    );

    pub(crate) const fn when(self, made: bool) -> Self {
        if made {
            self
        } else {
            Self::NONE
        }
    }

    pub(crate) const fn holds(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub(crate) const fn meets(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub(crate) const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub(super) fn ordinals(self) -> impl Iterator<Item = usize> {
        (0..Self::COUNT).filter(move |&ordinal| {
            u32::try_from(ordinal)
                .ok()
                .and_then(|shift| 1_u32.checked_shl(shift))
                .is_some_and(|flag| self.0 & flag != 0)
        })
    }
}

impl std::ops::BitOr for ProfileNotes {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitAnd for ProfileNotes {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

impl std::ops::BitOrAssign for ProfileNotes {
    fn bitor_assign(&mut self, other: Self) {
        *self = *self | other;
    }
}

#[cfg(test)]
mod tests;
