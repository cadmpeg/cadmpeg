// SPDX-License-Identifier: Apache-2.0
//! The plane through points that are to be flat.

use crate::math::{Point3, Vector3};

/// The plane that a set of points spans the widest.
///
/// The point farthest from the first one gives the first direction, and the
/// point farthest from that line gives the normal. Three points that are close
/// together, or almost on one line, then do not tilt the plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointPlane {
    /// The first point.
    pub origin: Point3,
    /// The unit direction to the farthest point.
    pub direction: Vector3,
    /// The unit normal.
    pub normal: Vector3,
    /// The largest distance of a point from the first point.
    pub reach: f64,
    /// The largest distance of a point from the line along `direction`. Points
    /// within rounding of one line have a small width and no sure normal.
    pub width: f64,
    /// The largest distance of a point from the plane.
    pub gap: f64,
}

impl PointPlane {
    /// The plane through `points`, or `None` where they lie on one point or
    /// exactly on one line, and where a distance is not finite.
    #[must_use]
    pub fn through(points: &[Point3]) -> Option<Self> {
        let origin = *points.first()?;
        let longest = |vectors: &mut dyn Iterator<Item = Vector3>| {
            vectors
                .map(|vector| (vector.norm(), vector))
                .max_by(|left, right| left.0.total_cmp(&right.0))
                .filter(|(length, _)| length.is_finite())
        };
        let offsets = || points.iter().map(|point| point.vector_from(origin));
        let (reach, farthest) = longest(&mut offsets())?;
        let direction = farthest.unit()?;
        let (width, widest) = longest(&mut offsets().map(|offset| direction.cross(offset)))?;
        let normal = widest.unit()?;
        let gap = offsets()
            .map(|offset| offset.dot(normal).abs())
            .fold(0.0, f64::max);
        gap.is_finite().then_some(Self {
            origin,
            direction,
            normal,
            reach,
            width,
            gap,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::PointPlane;
    use crate::math::{Point3, Vector3};

    fn vector(x: f64, y: f64, z: f64) -> Vector3 {
        Vector3::new(x, y, z)
    }

    #[test]
    fn points_on_one_side_of_a_slanted_outline_do_not_tilt_the_plane() {
        let u = vector(2.0, -1.0, 0.7).unit().expect("direction");
        let normal = u.cross(vector(0.3, 0.9, 1.1)).unit().expect("normal");
        let v = normal.cross(u);
        let origin = Point3::new(12.3, -45.6, 78.9);
        let outline = [
            (0.0, 0.0),
            (350.0, 0.0),
            (1000.0, 0.0),
            (1000.0, 1500.0),
            (0.0, 1500.0),
        ]
        .map(|(s, t)| origin.translated(u, s).translated(v, t));
        let plane = PointPlane::through(&outline).expect("plane");
        assert_eq!(plane.origin, origin);
        assert!(plane.normal.dot(normal).abs() > 1.0 - 1.0e-14);
        assert!(plane.gap < 1.0e-12, "{}", plane.gap);
        assert!((plane.reach - 1000.0_f64.hypot(1500.0)).abs() < 1.0e-9);
        let width = 1000.0 * 1500.0 / plane.reach;
        assert!((plane.width - width).abs() < 1.0e-9);
    }

    #[test]
    fn a_point_off_the_plane_shows_in_the_gap() {
        let points = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(0.0, 3.0, 0.0),
            Point3::new(1.0, 1.0, 0.5),
        ];
        let gap = PointPlane::through(&points).expect("plane").gap;
        assert!((gap - 0.5).abs() < 1.0e-15);
    }

    #[test]
    fn points_on_one_line_define_no_plane() {
        let on_line = [0.0, 1.0, 5.0].map(|x| Point3::new(x, x, 0.0));
        assert_eq!(PointPlane::through(&on_line), None);
        assert_eq!(PointPlane::through(&on_line[..1]), None);
        assert_eq!(PointPlane::through(&[]), None);
    }
}
