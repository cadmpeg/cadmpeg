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

/// A bound on how far the curves of the rows `first` and `second` part on one
/// knot vector: the largest distance between poles at one place, and what the
/// difference between the ratios of their weights can move a point. `None`
/// where the rows count different poles or none, where a weight is not
/// positive, and where the bound is not finite.
#[must_use]
pub fn side_gap(
    first: impl IntoIterator<Item = (Point3, f64)>,
    second: impl IntoIterator<Item = (Point3, f64)>,
) -> Option<f64> {
    let (mut first, mut second) = (first.into_iter(), second.into_iter());
    let mut start = None;
    let (mut gap, mut extent) = (0.0_f64, 0.0_f64);
    let (mut low, mut high) = (f64::INFINITY, 0.0_f64);
    loop {
        let ((a, a_weight), (b, b_weight)) = match (first.next(), second.next()) {
            (Some(a), Some(b)) => (a, b),
            (None, None) => break,
            _ => return None,
        };
        let distances = [a.distance(b), a.distance(*start.get_or_insert(a))];
        if !(a_weight > 0.0 && b_weight > 0.0 && distances.iter().all(|value| value.is_finite())) {
            return None;
        }
        let ratio = b_weight / a_weight;
        (low, high) = (low.min(ratio), high.max(ratio));
        (gap, extent) = (gap.max(distances[0]), extent.max(distances[1]));
    }
    start?;
    let bound = gap + (high / low - 1.0) * extent;
    bound.is_finite().then_some(bound)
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

    /// All four sides of the loop in its direction, including collapsed sides.
    pub fn sides(self) -> impl Iterator<Item = SideUse> {
        (0..4).map(move |at| {
            let side = if self.counterclockwise { at } else { 3 - at };
            SideUse {
                side,
                edge: if self.is_seam(side) { side % 2 } else { side },
                forward: (side < 2) == self.counterclockwise,
            }
        })
    }

    /// The uses of the loop in its direction.
    pub fn uses(self) -> impl Iterator<Item = SideUse> {
        self.sides().filter(move |used| !self.collapsed[used.side])
    }
}

#[cfg(test)]
mod tests {
    use super::{side_extent, side_gap, NaturalBoundary, SideUse, SIDE_CORNERS};
    use crate::eval::nurbs_surface_isocurve;
    use crate::geometry::nurbs::{
        NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes, SurfaceParameterAxis,
    };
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
        let gap = side_gap(first, row([1.0, 0.6, 1.0])).unwrap();
        assert!((gap - 0.2 * 5.0_f64.sqrt()).abs() < 1e-12, "{gap}");
        assert_eq!(side_gap(row([-1.0, 1.0, 1.0]), row([-1.0, 1.0, 1.0])), None);
    }

    #[test]
    fn the_end_rows_of_an_unclamped_closed_patch_are_one_curve() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let columns = 7;
        for degree_count in [2_usize, 3, 5] {
            let period = 11;
            let degree = u32::try_from(degree_count).unwrap();
            let row = |at: usize| {
                let at = f64::from(u32::try_from(at % period).unwrap());
                let turn = at / 11.0 * std::f64::consts::TAU;
                let pole = |column: u32| {
                    let along = f64::from(column);
                    Point3::new(
                        (3.0 + along) * turn.cos(),
                        (3.0 + along) * turn.sin(),
                        along,
                    )
                };
                let weight = |column: u32| 1.0 + 0.7 * (1.3 * at + 2.1 * f64::from(column)).sin();
                (
                    (0..columns).map(pole).collect::<Vec<_>>(),
                    (0..columns).map(weight).collect::<Vec<_>>(),
                )
            };
            let count = period + degree_count;
            let (poles, weights) = (0..count).map(row).unzip();
            let knots = |count: usize, degree: usize| -> Vec<f64> {
                (0..=count + degree)
                    .map(|at| 1000.3 + 0.1 * f64::from(u32::try_from(at).unwrap()))
                    .collect()
            };
            let along = knots(count, degree_count);
            let ends = [along[degree_count], along[count]];
            let surface = NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(degree, along, false),
                NurbsSurfaceAxis::new(1, knots(7, 1), false),
                NurbsSurfaceLanes::new(poles, Some(weights)),
                false,
            )
            .unwrap();
            let [first, last] = ends.map(|at| {
                nurbs_surface_isocurve(&ctx, &surface, SurfaceParameterAxis::U, at)
                    .unwrap()
                    .unwrap()
            });
            let gap = side_gap(first.weighted_poles(), last.weighted_poles());
            assert!(gap.is_some_and(|gap| gap < 1e-9), "{degree}: {gap:?}");
        }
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
