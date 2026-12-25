// SPDX-License-Identifier: Apache-2.0
//! The coordinate ranges of the two patches that a hole stores for one cylinder.

use crate::axis::Axis;

#[derive(Debug, Clone, Copy)]
pub(super) struct PatchRanges {
    pub(super) patches: [[f64; 2]; 2],
    /// Whether the lower bounds agree, and whether the upper bounds agree.
    common: [bool; 2],
    pub(super) adjacent: bool,
}

impl PatchRanges {
    pub(super) fn of_corners(
        corners: &[[[f64; 3]; 2]; 2],
        close: impl Fn(f64, f64) -> bool,
    ) -> Option<[Self; 3]> {
        corners
            .as_flattened()
            .as_flattened()
            .iter()
            .all(|value| value.is_finite())
            .then(|| {
                Axis::ALL.map(|axis| {
                    let patches = corners.map(|[first, second]| {
                        let (first, second) = (first[axis.index()], second[axis.index()]);
                        [first.min(second), first.max(second)]
                    });
                    let [first, second] = patches;
                    Self {
                        patches,
                        common: [close(first[0], second[0]), close(first[1], second[1])],
                        adjacent: close(first[1], second[0]) || close(second[1], first[0]),
                    }
                })
            })
    }

    pub(super) fn shared(&self) -> bool {
        self.common == [true, true]
    }

    pub(super) fn one_sided(&self) -> Option<[f64; 2]> {
        let side = match self.common {
            [true, false] => 1,
            [false, true] => 0,
            _ => return None,
        };
        Some(self.patches.map(|patch| patch[side]))
    }

    pub(super) fn union(&self) -> [f64; 2] {
        let [first, second] = self.patches;
        [first[0].min(second[0]), first[1].max(second[1])]
    }

    pub(super) fn span(&self) -> f64 {
        let [low, high] = self.union();
        high - low
    }
}

pub(super) fn envelope_scale(corners: &[[[f64; 3]; 2]], dimensions: &[f64]) -> f64 {
    corners
        .as_flattened()
        .as_flattened()
        .iter()
        .chain(dimensions)
        .map(|value| value.abs())
        .fold(1.0, f64::max)
}
