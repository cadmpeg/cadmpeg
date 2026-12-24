// SPDX-License-Identifier: Apache-2.0
//! Whether two sides of a spline patch are one curve, whether a side is one
//! point, and the loop that the sides then make.
//!
//! The sides of a patch stand in the order `v` low, `u` high, `v` high and `u`
//! low, and its corners in the order `(u, v)` low low, high low, high high and
//! low high.
//!
//! A side is a row of poles, each a point with its weight. On one knot vector
//! two rows with weights in one ratio give curves that part at no parameter by
//! more than their poles do, so the poles decide what samples of the curves
//! can miss.

use crate::disjoint_set::{root, union_to_least};
use crate::math::Point3;

/// Rounding of two cross products of weights that each carry one rounding,
/// relative to the products.
const WEIGHT_RATIO_ROUNDING: f64 = 4.0 * f64::EPSILON;

/// The largest distance between poles at one place of the rows `first` and
/// `second`. `None` where the rows count different poles or none, where their
/// weights are not positive in one ratio, and where a distance is not finite:
/// then the poles do not bound how far the two curves part.
#[must_use]
pub fn side_gap(
    first: impl IntoIterator<Item = (Point3, f64)>,
    second: impl IntoIterator<Item = (Point3, f64)>,
) -> Option<f64> {
    let (mut first, mut second) = (first.into_iter(), second.into_iter());
    let mut head = None;
    let mut gap = 0.0_f64;
    loop {
        let ((a, a_weight), (b, b_weight)) = match (first.next(), second.next()) {
            (Some(a), Some(b)) => (a, b),
            (None, None) => return head.map(|_| gap),
            _ => return None,
        };
        let (a_head, b_head) = *head.get_or_insert((a_weight, b_weight));
        let (left, right) = (a_weight * b_head, b_weight * a_head);
        let one_ratio = (left - right).abs() <= WEIGHT_RATIO_ROUNDING * left;
        let distance = a.distance(b);
        if !(a_weight > 0.0 && b_weight > 0.0 && one_ratio && distance.is_finite()) {
            return None;
        }
        gap = gap.max(distance);
    }
}

/// The largest distance of the poles of `side` from its first pole, which is
/// zero for a side that is one point. `None` for a side with no pole and where
/// a distance is not finite.
#[must_use]
pub fn side_extent(side: impl IntoIterator<Item = Point3>) -> Option<f64> {
    let mut side = side.into_iter();
    let first = side.next()?;
    side.map(|pole| pole.distance(first))
        .try_fold(0.0_f64, |extent, distance| {
            distance.is_finite().then(|| extent.max(distance))
        })
}

/// The corners of each side, in the direction of the side's parameter.
pub const SIDE_CORNERS: [[usize; 2]; 4] = [[0, 1], [1, 2], [3, 2], [0, 3]];

/// The loop along the whole domain of a patch, with the patch on its left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NaturalBoundary {
    collapsed: [bool; 4],
    same: [bool; 2],
    counterclockwise: bool,
}

/// One use of an edge in a [`NaturalBoundary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideUse {
    /// The side that the use runs along.
    pub side: usize,
    /// The side whose curve is the edge: the lower one of two sides that are
    /// one curve.
    pub edge: usize,
    /// Whether the use runs along the parameter of the side.
    pub forward: bool,
}

impl NaturalBoundary {
    /// The boundary of a patch where `collapsed` tells the sides that are one
    /// point and `same` whether sides 0 and 2, and sides 1 and 3, are one
    /// curve. The loop runs counterclockwise in `(u, v)` for a face on the
    /// side that `∂S/∂u × ∂S/∂v` points to.
    #[must_use]
    pub const fn new(collapsed: [bool; 4], same: [bool; 2], counterclockwise: bool) -> Self {
        Self {
            collapsed,
            same,
            counterclockwise,
        }
    }

    /// Whether `side` and the side opposite it share one edge.
    #[must_use]
    pub const fn is_seam(&self, side: usize) -> bool {
        let side = side % 2;
        self.same[side] && !self.collapsed[side] && !self.collapsed[side + 2]
    }

    /// Whether the curve of `side` is an edge of the loop.
    #[must_use]
    pub const fn has_edge(&self, side: usize) -> bool {
        !(self.collapsed[side] || side >= 2 && self.is_seam(side))
    }

    /// Whether the patch closes on itself, so that the loop bounds nothing.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        (0..4).all(|side| self.collapsed[side] || self.is_seam(side))
    }

    /// The lowest corner at the point of `corner`.
    #[must_use]
    pub fn corner(&self, corner: usize) -> usize {
        let mut corners = [0, 1, 2, 3];
        for ([start, end], collapsed) in SIDE_CORNERS.into_iter().zip(self.collapsed) {
            if collapsed {
                union_to_least(&mut corners, start, end);
            }
        }
        for side in (0..2).filter(|side| self.same[*side]) {
            for (first, second) in SIDE_CORNERS[side].into_iter().zip(SIDE_CORNERS[side + 2]) {
                union_to_least(&mut corners, first, second);
            }
        }
        root(&mut corners, corner)
    }

    /// The uses of the loop in its direction.
    pub fn uses(self) -> impl Iterator<Item = SideUse> {
        (0..4)
            .map(move |at| if self.counterclockwise { at } else { 3 - at })
            .filter(move |side| !self.collapsed[*side])
            .map(move |side| SideUse {
                side,
                edge: if self.is_seam(side) { side % 2 } else { side },
                forward: (side < 2) == self.counterclockwise,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{side_extent, side_gap, NaturalBoundary, SideUse, SIDE_CORNERS};
    use crate::math::Point3;

    fn row(weights: [f64; 3]) -> [(Point3, f64); 3] {
        [
            (Point3::new(0.0, 0.0, 0.0), weights[0]),
            (Point3::new(1.0, 2.0, 0.0), weights[1]),
            (Point3::new(2.0, 0.0, 0.0), weights[2]),
        ]
    }

    #[test]
    fn the_gap_of_two_rows_is_their_widest_pole_distance() {
        let first = row([1.0, 0.5, 1.0]);
        let mut second = first;
        assert_eq!(side_gap(first, second), Some(0.0));
        second[1].0.z = 0.25;
        second[2].0.y = -0.5;
        assert_eq!(side_gap(first, second), Some(0.5));
        assert_eq!(side_gap(first, second.into_iter().take(2)), None);
        assert_eq!(side_gap([], []), None);
    }

    #[test]
    fn weights_agree_in_one_ratio() {
        let first = row([1.0, 0.5, 1.0]);
        assert_eq!(side_gap(first, row([3.0, 1.5, 3.0])), Some(0.0));
        assert_eq!(side_gap(first, row([0.1, 0.05, 0.1])), Some(0.0));
        assert_eq!(side_gap(first, row([1.0, 0.6, 1.0])), None);
        assert_eq!(side_gap(row([-1.0, 1.0, 1.0]), row([-1.0, 1.0, 1.0])), None);
    }

    #[test]
    fn a_side_that_is_one_point_has_no_extent() {
        let point = Point3::new(1.0, 2.0, 3.0);
        assert_eq!(side_extent([point; 4]), Some(0.0));
        assert_eq!(
            side_extent(row([1.0; 3]).map(|(point, _)| point)),
            Some(5.0_f64.sqrt())
        );
        assert_eq!(side_extent([]), None);
        assert_eq!(
            side_extent([point, Point3::new(f64::INFINITY, 0.0, 0.0)]),
            None
        );
    }

    fn corners(boundary: NaturalBoundary) -> [usize; 4] {
        std::array::from_fn(|corner| boundary.corner(corner))
    }

    /// Each use of the loop starts at the corner where the use before it ends.
    #[test]
    fn the_uses_of_a_natural_boundary_close_a_loop() {
        for counterclockwise in [true, false] {
            for shape in 0..64_u8 {
                let bit = |at: usize| (shape >> at) & 1 == 1;
                let collapsed = std::array::from_fn(bit);
                let boundary = NaturalBoundary::new(collapsed, [bit(4), bit(5)], counterclockwise);
                let ends = |used: SideUse| {
                    let [start, end] =
                        SIDE_CORNERS[used.side].map(|corner| boundary.corner(corner));
                    if used.forward {
                        [start, end]
                    } else {
                        [end, start]
                    }
                };
                let uses: Vec<SideUse> = boundary.uses().collect();
                for (at, used) in uses.iter().enumerate() {
                    let next = uses[(at + 1) % uses.len()];
                    assert_eq!(ends(*used)[1], ends(next)[0], "{boundary:?}");
                    assert!(boundary.has_edge(used.edge), "{boundary:?}");
                }
            }
        }
    }

    #[test]
    fn a_tube_has_one_seam_edge_and_two_corners() {
        let tube = NaturalBoundary::new([false; 4], [false, true], true);
        let edges: Vec<_> = tube.uses().map(|used| (used.edge, used.forward)).collect();
        assert_eq!(edges, [(0, true), (1, true), (2, false), (1, false)]);
        assert_eq!(corners(tube), [0, 0, 2, 2]);
        assert!(!tube.is_closed());
    }

    #[test]
    fn a_patch_with_a_side_at_a_point_has_three_edges() {
        let fan = NaturalBoundary::new([false, false, true, false], [false; 2], false);
        let edges: Vec<_> = fan.uses().map(|used| (used.edge, used.forward)).collect();
        assert_eq!(edges, [(3, true), (1, false), (0, false)]);
        assert_eq!(corners(fan), [0, 1, 2, 2]);
    }

    #[test]
    fn a_patch_that_closes_on_itself_bounds_nothing() {
        let torus = NaturalBoundary::new([false; 4], [true; 2], true);
        assert!(torus.is_closed());
        assert_eq!(corners(torus), [0; 4]);
        let sphere = NaturalBoundary::new([true, false, true, false], [false, true], true);
        assert!(sphere.is_closed());
        assert_eq!(corners(sphere), [0, 0, 2, 2]);
        let horn_torus = NaturalBoundary::new([true, false, true, false], [true; 2], true);
        assert!(horn_torus.is_closed());
        assert_eq!(corners(horn_torus), [0; 4]);
    }
}
