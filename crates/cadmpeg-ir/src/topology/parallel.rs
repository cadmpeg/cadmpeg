// SPDX-License-Identifier: Apache-2.0
//! Whether two directions, planes or axis lines are parallel, and how far
//! apart the parallel ones are.
//!
//! A caller compares the distance with its own limit: two planes or lines are
//! the same one where the distance is within it.

use crate::math::{Point3, Vector3};
use crate::scalar::{FinitePoint3, UnitVector3};
use crate::topology::Sense;

/// Whether `other` runs with or against `direction`, or `None` where the sine
/// of the angle between their lines is above `sine`.
#[must_use]
pub fn directions(direction: UnitVector3, other: UnitVector3, sine: f64) -> Option<Sense> {
    let (direction, other) = (*direction.as_raw(), *other.as_raw());
    (direction.cross(other).norm() <= sine).then(|| {
        if direction.dot(other) < 0.0 {
            Sense::Reversed
        } else {
            Sense::Forward
        }
    })
}

/// The sense of the normal of `other` against the normal of `plane`, and the
/// signed distance from `plane` to the point of `other` along the normal of
/// `plane`. `None` where the planes are not parallel within `sine`.
///
/// A plane is a point and the normal.
#[must_use]
pub fn planes(
    plane: (Point3, UnitVector3),
    other: (Point3, UnitVector3),
    sine: f64,
) -> Option<(Sense, f64)> {
    let sense = directions(plane.1, other.1, sine)?;
    Some((sense, other.0.vector_from(plane.0).dot(*plane.1.as_raw())))
}

/// The sense of the direction of `other` against the direction of `line`, and
/// the distance from `line` to the point of `other`. `None` where the lines
/// are not parallel within `sine`.
///
/// A line is a point and the direction.
#[must_use]
pub fn lines(
    line: (Point3, UnitVector3),
    other: (Point3, UnitVector3),
    sine: f64,
) -> Option<(Sense, f64)> {
    let sense = directions(line.1, other.1, sine)?;
    Some((
        sense,
        other.0.vector_from(line.0).cross(*line.1.as_raw()).norm(),
    ))
}

/// The sense of `other` against `cylinder` where the two are one cylinder:
/// their radii differ by at most `linear`, and their axes are one line within
/// `sine` and `linear`.
///
/// A cylinder is the axis line and the radius.
#[must_use]
pub fn cylinders(
    cylinder: ((Point3, UnitVector3), f64),
    other: ((Point3, UnitVector3), f64),
    linear: f64,
    sine: f64,
) -> Option<Sense> {
    ((cylinder.1 - other.1).abs() <= linear)
        .then(|| lines(cylinder.0, other.0, sine))?
        .and_then(|(sense, distance)| (distance <= linear).then_some(sense))
}

/// The first of `axes` and their number, where each of the others is parallel
/// to it within `sine` and passes it within `distance`. `None` also where there
/// is no axis.
#[must_use]
pub fn one_line(
    axes: impl IntoIterator<Item = (Point3, UnitVector3)>,
    sine: f64,
    distance: f64,
) -> Option<((Point3, UnitVector3), usize)> {
    let mut axes = axes.into_iter();
    let first = axes.next()?;
    let mut count = 1usize;
    for other in axes {
        lines(first, other, sine).filter(|(_, apart)| *apart <= distance)?;
        count = count.checked_add(1)?;
    }
    Some((first, count))
}

/// Canonicalize an axis line by choosing a deterministic direction sign (the
/// first component exceeding `sign_band` in magnitude is positive) and
/// projecting `origin` onto the plane perpendicular to `direction`.
#[must_use]
pub fn canonical_axis_line(
    origin: Point3,
    mut direction: UnitVector3,
    sign_band: f64,
) -> Option<(FinitePoint3, UnitVector3)> {
    let raw = <[f64; 3]>::from(*direction.as_raw());
    if raw
        .iter()
        .find(|component| component.abs() > sign_band)
        .is_some_and(|component| component.is_sign_negative())
    {
        direction = direction.negated();
    }
    let projected = Point3::from(<[f64; 3]>::from(
        direction.perpendicular_part(Vector3::from(<[f64; 3]>::from(origin))),
    ));
    Some((FinitePoint3::new(projected)?, direction))
}

/// Infer the single canonical axis line shared by `axes` within
/// `angular_sine` and `distance_limit`, using `sign_band` for direction sign.
#[must_use]
pub fn common_axis_line(
    axes: impl IntoIterator<Item = (Point3, UnitVector3)>,
    min_axes: usize,
    angular_sine: f64,
    distance_limit: f64,
    sign_band: f64,
) -> Option<(FinitePoint3, UnitVector3)> {
    let ((first_origin, first_direction), count) = one_line(axes, angular_sine, distance_limit)?;
    let (origin, direction) = canonical_axis_line(first_origin, first_direction, sign_band)?;
    (count >= min_axes).then_some((origin, direction))
}

#[cfg(test)]
mod tests {
    use super::{canonical_axis_line, common_axis_line, directions, lines, planes};
    use crate::math::{Point3, Vector3};
    use crate::scalar::UnitVector3;
    use crate::topology::Sense;

    const SINE: f64 = 1.0e-6;

    fn turned(angle: f64) -> UnitVector3 {
        UnitVector3::normalized(Vector3::new(angle, 0.0, 1.0)).expect("a direction")
    }

    #[test]
    fn a_direction_is_parallel_within_the_sine_on_both_senses() {
        let z = UnitVector3::Z_AXIS;
        assert_eq!(directions(z, turned(0.9e-6), SINE), Some(Sense::Forward));
        assert_eq!(
            directions(z, turned(0.9e-6).negated(), SINE),
            Some(Sense::Reversed)
        );
        assert_eq!(directions(z, turned(1.1e-6), SINE), None);
        assert_eq!(directions(z, UnitVector3::X_AXIS, SINE), None);
    }

    #[test]
    fn a_plane_distance_is_signed_along_the_normal_of_the_first_plane() {
        let plane = (Point3::new(1.0, 2.0, 3.0), UnitVector3::Z_AXIS);
        let below = (Point3::new(-40.0, 7.0, 1.0), UnitVector3::Z_AXIS.negated());
        assert_eq!(planes(plane, below, SINE), Some((Sense::Reversed, -2.0)));
        let above = (Point3::new(9.0, 9.0, 4.5), UnitVector3::Z_AXIS);
        assert_eq!(planes(plane, above, SINE), Some((Sense::Forward, 1.5)));
        let across = (Point3::new(1.0, 2.0, 3.0), UnitVector3::Y_AXIS);
        assert_eq!(planes(plane, across, SINE), None);
    }

    #[test]
    fn a_line_distance_does_not_depend_on_the_points_of_the_lines() {
        let line = (Point3::new(0.0, 0.0, 5.0), UnitVector3::Z_AXIS);
        for along in [-100.0, 0.0, 7.0] {
            let other = (Point3::new(3.0, 4.0, along), UnitVector3::Z_AXIS.negated());
            assert_eq!(lines(line, other, SINE), Some((Sense::Reversed, 5.0)));
        }
        let across = (Point3::new(0.0, 0.0, 5.0), UnitVector3::X_AXIS);
        assert_eq!(lines(line, across, SINE), None);
    }

    #[test]
    fn a_point_that_is_not_a_number_is_at_no_distance() {
        let plane = (Point3::new(0.0, 0.0, 0.0), UnitVector3::Z_AXIS);
        let lost = (Point3::new(0.0, 0.0, f64::NAN), UnitVector3::Z_AXIS);
        let within = |found: Option<(Sense, f64)>| {
            found.is_some_and(|(_, distance)| distance.abs() <= f64::MAX)
        };
        assert!(!within(planes(plane, lost, SINE)));
        assert!(!within(lines(plane, lost, SINE)));
    }

    #[test]
    fn canonical_axis_line_flips_sign_and_projects_origin() {
        let dir = UnitVector3::normalized(Vector3::new(-1.0, 0.0, 0.0)).expect("unit");
        let (origin, unit) = canonical_axis_line(Point3::new(12.0, 3.0, 4.0), dir, 1e-9).unwrap();
        assert_eq!(origin.get(), Point3::new(0.0, 3.0, 4.0));
        assert_eq!(unit, UnitVector3::X_AXIS);
    }

    #[test]
    fn common_axis_line_enforces_min_axes_and_coaxiality() {
        let neg_x = UnitVector3::normalized(Vector3::new(-1.0, 0.0, 0.0)).expect("unit");
        let a = (Point3::new(10.0, 0.0, 0.0), neg_x);
        let b = (Point3::new(-3.0, 0.0, 0.0), UnitVector3::X_AXIS);
        let off = (Point3::new(0.0, 1.0, 0.0), UnitVector3::X_AXIS);

        assert_eq!(common_axis_line([a], 2, 1e-9, 1e-6, 1e-9), None);
        assert_eq!(common_axis_line([a, off], 2, 1e-9, 1e-6, 1e-9), None);
        let (origin, unit) = common_axis_line([a, b], 2, 1e-9, 1e-6, 1e-9).unwrap();
        assert_eq!(origin.get(), Point3::new(0.0, 0.0, 0.0));
        assert_eq!(unit, UnitVector3::X_AXIS);
    }
}
