// SPDX-License-Identifier: Apache-2.0
//! Parameter positions of the pointers in boundary, loop, and analytic surface
//! records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// The Type 141 support.
pub(crate) const BOUNDARY_SUPPORT: usize = 3;
/// The Type 142 support.
pub(crate) const CURVE_ON_SURFACE_SUPPORT: usize = 2;
/// The Type 142 parameter curve.
pub(crate) const CURVE_ON_SURFACE_PCURVE: usize = 3;
/// The Type 142 model curve.
pub(crate) const CURVE_ON_SURFACE_CURVE: usize = 4;
/// The Type 143 support.
pub(crate) const BOUNDED_SUPPORT: usize = 2;
/// The number of Type 143 boundaries.
pub(crate) const BOUNDED_COUNT: usize = 3;
/// The first Type 143 boundary.
pub(crate) const BOUNDED_BOUNDARIES: usize = 4;
/// The Type 144 support.
pub(crate) const TRIMMED_SUPPORT: usize = 1;
/// The number of Type 144 inner boundaries.
pub(crate) const TRIMMED_INNER_COUNT: usize = 3;
/// The Type 144 outer boundary.
pub(crate) const TRIMMED_OUTER_BOUNDARY: usize = 4;
/// The first Type 144 inner boundary.
pub(crate) const TRIMMED_INNER_BOUNDARIES: usize = 5;
/// The location point of Types 190, 192, 194, 196, and 198.
pub(crate) const ANALYTIC_LOCATION: usize = 1;

/// The axis and the reference direction of an analytic surface.
pub(crate) const fn analytic_directions(entity_type: i64) -> Option<[usize; 2]> {
    Some(match entity_type {
        190 => [2, 3],
        192 => [2, 4],
        194 | 198 => [2, 5],
        196 => [3, 4],
        _ => return None,
    })
}

/// A counted list of curve uses. The fixed fields of a use end in the number
/// of its parameter curves, which follow them, each a pointer at the end of
/// `stride` fields.
#[derive(Clone, Copy)]
pub(crate) struct CurveUses {
    pub(crate) count: usize,
    fixed: usize,
    stride: usize,
}

impl CurveUses {
    /// The curves of a Type 141 boundary.
    pub(crate) const BOUNDARY: Self = Self {
        count: 4,
        fixed: 3,
        stride: 1,
    };
    /// The edge uses of a Type 508 loop.
    pub(crate) const LOOP: Self = Self {
        count: 1,
        fixed: 5,
        stride: 2,
    };

    pub(crate) const fn first(self) -> usize {
        match self.count.checked_add(1) {
            Some(first) => first,
            None => self.count,
        }
    }

    /// The parameter curve count of the use that starts at `start`.
    pub(crate) fn pcurve_count(self, start: usize) -> Option<usize> {
        start.checked_add(self.fixed.checked_sub(1)?)
    }

    /// The pointer to parameter curve `index` of the use that starts at `start`.
    pub(crate) fn pcurve(self, start: usize, index: usize) -> Option<usize> {
        self.next(start, index.checked_add(1)?)?.checked_sub(1)
    }

    /// The start of the use after the use that starts at `start` and has
    /// `pcurves` parameter curves.
    pub(crate) fn next(self, start: usize, pcurves: usize) -> Option<usize> {
        pcurves
            .checked_mul(self.stride)?
            .checked_add(self.fixed)?
            .checked_add(start)
    }

    /// The start and the parameter curve count of use `index`, where `count`
    /// reads the count at a position.
    pub(crate) fn nth(
        self,
        index: usize,
        count: impl Fn(usize) -> Option<usize>,
    ) -> Option<(usize, usize)> {
        let pcurves = |start| count(self.pcurve_count(start)?);
        let start =
            (0..index).try_fold(self.first(), |start, _| self.next(start, pcurves(start)?))?;
        Some((start, pcurves(start)?))
    }
}

#[cfg(test)]
mod tests {
    use super::CurveUses;

    #[test]
    fn a_curve_use_is_found_after_uses_of_other_lengths() {
        // Type 508: two uses, with one and with two parameter curves.
        let edges = [508, 2, 0, 1, 1, 1, 1, 0, 11, 0, 1, 2, 1, 2, 0, 13, 0, 15];
        let count = |index: usize| usize::try_from(*edges.get(index)?).ok();
        let (start, pcurves) = CurveUses::LOOP.nth(1, count).unwrap();
        assert_eq!((start, pcurves), (9, 2));
        assert_eq!(edges[CurveUses::LOOP.pcurve(2, 0).unwrap()], 11);
        assert_eq!(edges[CurveUses::LOOP.pcurve(start, 1).unwrap()], 15);
        // Type 141: two curves, with two and with one parameter curve.
        let boundary = [141, 1, 0, 1, 2, 3, 1, 2, 5, 7, 9, 2, 1, 11];
        let count = |index: usize| usize::try_from(*boundary.get(index)?).ok();
        let (start, pcurves) = CurveUses::BOUNDARY.nth(1, count).unwrap();
        assert_eq!((start, pcurves), (10, 1));
        assert_eq!(boundary[CurveUses::BOUNDARY.pcurve(5, 1).unwrap()], 7);
        assert_eq!(boundary[CurveUses::BOUNDARY.pcurve(start, 0).unwrap()], 11);
    }
}
