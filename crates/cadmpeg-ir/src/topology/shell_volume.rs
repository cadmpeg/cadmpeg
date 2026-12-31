// SPDX-License-Identifier: Apache-2.0
//! The signed volume inside a closed shell of sampled faces.

use cadmpeg_core::convert::f64_from_index;

use crate::math::portable::Portable;
use crate::math::{Point2, Point3};

/// A volume of at most this part of the largest volumes that its triangles can
/// have is rounding.
const FLAT_PART: f64 = 1.0e-9;

/// The faces of one closed shell, for the sign and the size of the volume
/// they enclose. A face counts as the triangles between a point of its
/// surface and the segments of its sampled rings.
#[derive(Debug, Clone, Default)]
pub struct ShellVolume {
    origin: Option<Point3>,
    six_volume: f64,
    /// The sum that `six_volume` would have if every triangle stood at a right
    /// angle to the line to its inside point. The volumes themselves give no
    /// scale: on a flat ring each of them is rounding.
    six_volume_bound: f64,
}

impl ShellVolume {
    /// Adds a face from its rings, each sampled in the direction in which the
    /// shell runs it, and a point of its surface `inside` them. Two faces on
    /// one ring, as the two sides of a lens, enclose a volume only between
    /// their inside points, so a point of the ring does not serve. A face
    /// without `inside` takes the mean of its first ring. `None` where a ring
    /// has fewer than three points or the face has no ring.
    pub fn add_face<Ring: AsRef<[Point3]>>(
        &mut self,
        rings: &[Ring],
        inside: Option<Point3>,
    ) -> Option<()> {
        if rings.iter().any(|ring| ring.as_ref().len() < 3) {
            return None;
        }
        let first = rings.first()?.as_ref();
        let origin = *self.origin.get_or_insert(first[0]);
        let apex = match inside {
            Some(point) => point,
            None => mean_and_spread(first)?.0,
        }
        .vector_from(origin);
        for ring in rings.iter().map(Ring::as_ref) {
            for (index, point) in ring.iter().enumerate() {
                let next = ring[(index + 1) % ring.len()];
                let turn = point.vector_from(origin).cross(next.vector_from(origin));
                self.six_volume += apex.dot(turn);
                self.six_volume_bound += apex.norm() * turn.norm();
            }
        }
        Some(())
    }

    /// Whether the faces enclose nothing beyond the rounding of the sum, as two
    /// faces on one ring do that have no inside points.
    fn is_flat(&self) -> bool {
        self.six_volume.abs() <= FLAT_PART * self.six_volume_bound
    }

    /// The enclosed volume: positive where the rings run counterclockwise
    /// seen from outside the shell. `None` where the faces enclose nothing or
    /// the sum is not finite.
    #[must_use]
    pub fn signed(&self) -> Option<f64> {
        (self.six_volume.is_finite() && !self.is_flat()).then_some(self.six_volume / 6.0)
    }
}

/// The part of a full turn that `triangle` takes of the view from `point`:
/// positive where the triangle runs counterclockwise seen from the far side.
/// The parts of a closed shell add up to one full turn at a point inside it,
/// and to none at a point outside.
#[must_use]
pub fn turn_about(triangle: [Point3; 3], point: Point3) -> f64 {
    let [a, b, c] = triangle.map(|corner| corner.vector_from(point));
    let [la, lb, lc] = [a.norm(), b.norm(), c.norm()];
    let half = a
        .dot(b.cross(c))
        .portable_atan2(la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb);
    half / (2.0 * std::f64::consts::PI)
}

/// Winding-number containment result for a point relative to a closed shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellContainment {
    /// Winding number magnitude indicates the point is inside the shell.
    Inside,
    /// Winding number magnitude indicates the point is outside the shell.
    Outside,
    /// Winding number magnitude is near the surface or non-finite.
    Undetermined,
}

const INSIDE_TURN: f64 = 0.75;
const OUTSIDE_TURN: f64 = 0.25;
const ON_SURFACE_RATIO: f64 = 1e-12;

fn turn_or_on_surface(triangle: [Point3; 3], point: Point3) -> Option<f64> {
    let [a, b, c] = triangle.map(|corner| corner.vector_from(point));
    let [la, lb, lc] = [a.norm(), b.norm(), c.norm()];
    let num = a.dot(b.cross(c));
    let den = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
    let scale = la * lb * lc;
    if scale == 0.0 || (den <= 0.0 && num.abs() <= ON_SURFACE_RATIO * scale) {
        return None;
    }
    Some(num.portable_atan2(den) / (2.0 * std::f64::consts::PI))
}

/// Whether axis-aligned box `inner` (`[low, high]`) lies inside `outer`
/// expanded by `slack` on every side.
#[must_use]
pub fn bbox_encloses(inner: [[f64; 3]; 2], outer: [[f64; 3]; 2], slack: f64) -> bool {
    let [inner_low, inner_high] = inner;
    let [outer_low, outer_high] = outer;
    (0..3).all(|axis| {
        inner_low[axis] >= outer_low[axis] - slack && inner_high[axis] <= outer_high[axis] + slack
    })
}

/// The centroid of the largest triangle in `triangles`.
#[must_use]
pub fn largest_triangle_center(triangles: impl IntoIterator<Item = [Point3; 3]>) -> Option<Point3> {
    triangles
        .into_iter()
        .map(|triangle| {
            let [a, b, c] = triangle;
            let area = b.vector_from(a).cross(c.vector_from(a)).norm();
            (area, triangle)
        })
        .max_by(|left, right| left.0.total_cmp(&right.0))
        .map(|(_, [a, b, c])| {
            Point3::new(
                (a.x + b.x + c.x) / 3.0,
                (a.y + b.y + c.y) / 3.0,
                (a.z + b.z + c.z) / 3.0,
            )
        })
}

/// Classifies whether `point` lies inside, outside, or ambiguously near the
/// closed shell formed by `triangles`.
#[must_use]
pub fn point_containment(
    triangles: impl IntoIterator<Item = [Point3; 3]>,
    point: Point3,
) -> ShellContainment {
    let mut turns = 0.0;
    for triangle in triangles {
        let Some(turn) = turn_or_on_surface(triangle, point) else {
            return ShellContainment::Undetermined;
        };
        turns += turn;
    }
    let mag = turns.abs();
    if !mag.is_finite() {
        ShellContainment::Undetermined
    } else if mag > INSIDE_TURN {
        ShellContainment::Inside
    } else if mag < OUTSIDE_TURN {
        ShellContainment::Outside
    } else {
        ShellContainment::Undetermined
    }
}

/// The mean of chart points on the sides of a face. The surface point there
/// is an inside point of the face for [`ShellVolume::add_face`].
#[must_use]
pub fn mean_chart_point(points: &[Point2]) -> Option<Point2> {
    let count = f64_from_index(points.len()).filter(|count| *count > 0.0)?;
    let sum = |axis: fn(&Point2) -> f64| points.iter().map(axis).sum::<f64>();
    Some(Point2::new(
        sum(|point| point.u) / count,
        sum(|point| point.v) / count,
    ))
}

/// The mean of `points` and the distance from it to the farthest of them.
/// A vertex that joins several edge ends lies at this mean. `None` without a
/// point.
#[must_use]
pub fn mean_and_spread(points: &[Point3]) -> Option<(Point3, f64)> {
    let count = f64_from_index(points.len()).filter(|count| *count > 0.0)?;
    let share = count.recip();
    // Large coordinates overflow their sum although their mean is finite, so
    // that case takes the shares before the sum.
    let axis = |coordinate: fn(&Point3) -> f64| {
        let values = points.iter().map(coordinate);
        let total = values.clone().sum::<f64>();
        let mean = if total.is_finite() {
            total * share
        } else {
            values.clone().map(|value| value * share).sum()
        };
        if !mean.is_finite() {
            return mean;
        }
        // A mean lies between its values. Rounding must not move it off
        // values that are all equal.
        mean.max(values.clone().fold(f64::INFINITY, f64::min))
            .min(values.fold(f64::NEG_INFINITY, f64::max))
    };
    let mean = Point3::new(
        axis(|point| point.x),
        axis(|point| point.y),
        axis(|point| point.z),
    );
    let spread = points
        .iter()
        .map(|point| point.distance(mean))
        .fold(0.0, f64::max);
    Some((mean, spread))
}

#[cfg(test)]
mod tests {
    use super::{mean_and_spread, mean_chart_point, turn_about, ShellVolume};
    use crate::math::{Point2, Point3};

    #[test]
    fn equal_ends_join_at_their_point_without_a_spread() {
        for coordinate in [0.1, 0.7, 12.3, -45.6] {
            let end = Point3::new(coordinate, -coordinate, 3.0 * coordinate);
            for count in 1..=7 {
                assert_eq!(mean_and_spread(&vec![end; count]), Some((end, 0.0)));
            }
        }
    }

    #[test]
    fn a_joined_vertex_lies_at_the_mean_of_its_ends() {
        let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)];
        assert_eq!(
            mean_and_spread(&ends),
            Some((Point3::new(1.0, 0.0, 0.0), 1.0))
        );
        assert_eq!(mean_and_spread(&[]), None);
    }

    #[test]
    fn the_mean_of_large_ends_stays_finite() {
        let end = Point3::new(1e308, -1e308, 0.0);
        let mean = mean_and_spread(&[end, end]).map(|(mean, _)| mean);
        assert_eq!(mean, Some(end));
    }

    fn square() -> Vec<Point3> {
        [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
            .map(|[x, y]| Point3::new(x, y, 0.0))
            .to_vec()
    }

    fn turned(mut ring: Vec<Point3>) -> Vec<Point3> {
        ring.reverse();
        ring
    }

    fn between(top: Option<f64>, bottom: Option<f64>) -> f64 {
        let above = |height: Option<f64>| height.map(|z| Point3::new(0.0, 0.0, z));
        let mut volume = ShellVolume::default();
        volume.add_face(&[square()], above(top)).unwrap();
        volume.add_face(&[turned(square())], above(bottom)).unwrap();
        volume.signed().unwrap()
    }

    #[test]
    fn two_faces_on_one_ring_enclose_the_space_between_their_inside_points() {
        assert!((between(Some(3.0), Some(-3.0)) - 8.0).abs() < 1.0e-12);
        assert!((between(Some(-3.0), Some(3.0)) + 8.0).abs() < 1.0e-12);
    }

    #[test]
    fn a_face_without_an_inside_point_is_flat_at_the_mean_of_its_ring() {
        assert!((between(Some(3.0), None) - 4.0).abs() < 1.0e-12);
    }

    #[test]
    fn two_faces_on_one_ring_are_flat_without_inside_points() {
        let corners = [[0.1, 0.2], [7.7, 0.4], [9.1, 8.3], [4.3, 9.7], [0.6, 6.1]];
        let warped = [0.3, 5.5, 2.9, 4.1, 1.7];
        let slanted = corners.map(|[x, y]| 0.3 * x - 0.7 * y + 0.1);
        for heights in [warped, slanted] {
            let ring: Vec<_> = corners
                .iter()
                .zip(heights)
                .map(|(&[x, y], z)| Point3::new(x, y, z))
                .collect();
            let mut volume = ShellVolume::default();
            volume.add_face(std::slice::from_ref(&ring), None).unwrap();
            volume.add_face(&[turned(ring)], None).unwrap();
            assert_eq!(volume.signed(), None, "{volume:?}");
        }
        let mut volume = ShellVolume::default();
        let above = |z| Some(Point3::new(0.0, 0.0, z));
        volume.add_face(&[square()], above(1.0e-3)).unwrap();
        volume.add_face(&[turned(square())], above(0.0)).unwrap();
        assert!(volume.signed().is_some());
    }

    #[test]
    fn a_hole_ring_takes_its_area_from_the_face() {
        let hole = turned(square())
            .into_iter()
            .map(|point| Point3::new(point.x / 2.0, point.y / 2.0, 0.0))
            .collect();
        let apex = Some(Point3::new(0.0, 0.0, 3.0));
        let mut volume = ShellVolume::default();
        volume.add_face(&[square(), hole], apex).unwrap();
        assert!((volume.signed().unwrap() - 3.0).abs() < 1.0e-12);
    }

    #[test]
    fn a_ring_of_two_points_states_no_volume() {
        let mut volume = ShellVolume::default();
        let ring = square().into_iter().take(2).collect::<Vec<_>>();
        assert_eq!(volume.add_face(&[square(), ring], None), None);
        assert_eq!(volume.add_face::<Vec<Point3>>(&[], None), None);
    }

    #[test]
    fn the_triangles_of_a_closed_shell_make_one_turn_about_a_point_inside() {
        let corners = [
            [1.0, 1.0, 1.0],
            [1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
        ]
        .map(Point3::from);
        let sides = [[0, 1, 2], [0, 3, 1], [0, 2, 3], [1, 3, 2]];
        let turns = |point: [f64; 3]| {
            sides
                .iter()
                .map(|side| turn_about(side.map(|corner| corners[corner]), point.into()))
                .sum::<f64>()
        };
        for inside in [[0.0; 3], [0.5, 0.4, 0.4]] {
            assert!((turns(inside) - 1.0).abs() < 1.0e-12, "{inside:?}");
        }
        assert!(turns([2.0, 0.0, 0.0]).abs() < 1.0e-12);
        let triangles = sides.map(|side| side.map(|corner| corners[corner]));
        assert_eq!(
            super::point_containment(triangles, Point3::new(0.0, 0.0, 0.0)),
            super::ShellContainment::Inside
        );
        assert_eq!(
            super::point_containment(triangles, Point3::new(2.0, 0.0, 0.0)),
            super::ShellContainment::Outside
        );
        let face_center = super::largest_triangle_center(triangles).unwrap();
        assert_eq!(
            super::point_containment(triangles, face_center),
            super::ShellContainment::Undetermined
        );
    }

    #[test]
    fn the_mean_of_no_chart_points_is_absent() {
        assert_eq!(mean_chart_point(&[]), None);
        assert_eq!(
            mean_chart_point(&[Point2::new(0.0, 2.0), Point2::new(4.0, 0.0)]),
            Some(Point2::new(2.0, 1.0))
        );
    }

    #[test]
    fn bbox_encloses_checks_containment_with_and_without_slack() {
        let outer = [[0.0, 0.0, 0.0], [10.0, 10.0, 10.0]];
        let inner = [[1.0, 1.0, 1.0], [9.0, 9.0, 9.0]];
        let touching = [[0.0, 0.0, 0.0], [10.0, 10.0, 10.0]];
        let slightly_over = [[-0.0005, 0.0, 0.0], [10.0005, 10.0, 10.0]];
        assert!(super::bbox_encloses(inner, outer, 0.0));
        assert!(super::bbox_encloses(touching, outer, 0.0));
        assert!(!super::bbox_encloses(slightly_over, outer, 0.0));
        assert!(super::bbox_encloses(slightly_over, outer, 0.001));
    }
}
