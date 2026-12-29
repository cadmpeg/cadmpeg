// SPDX-License-Identifier: Apache-2.0
//! Whether two directions, planes or axis lines are parallel, and how far
//! apart the parallel ones are.
//!
//! A caller compares the distance with its own limit: two planes or lines are
//! the same one where the distance is within it.

use crate::geometry::SolvedSurfaceGeometry;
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

/// Distance bound between parallel revolution axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DistanceLimit {
    /// Fixed upper bound on perpendicular line separation.
    Absolute(f64),
    /// Multiplier applied to the largest coordinate magnitude across axis
    /// origins and sphere centers (floored at `1.0`).
    RelativeScale(f64),
}

/// How [`common_revolution_axis`] handles surfaces without a unique
/// revolution axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NonAxisymmetric {
    /// Skip surfaces that do not return a revolution axis.
    Ignore,
    /// Require planes to be normal to the axis and spheres to sit on it;
    /// reject any other non-axisymmetric surface.
    ValidatePlanesAndSpheres,
}

/// Options for [`common_revolution_axis`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CommonAxisOptions {
    /// Minimum number of axisymmetric surfaces required.
    pub min_axes: usize,
    /// Maximum sine of the angle between aligned directions.
    pub angular_sine: f64,
    /// Upper bound on perpendicular distance to the common line.
    pub distance_limit: DistanceLimit,
    /// Treatment of planes, spheres, and other non-axisymmetric surfaces.
    pub non_axisymmetric: NonAxisymmetric,
    /// Threshold below which direction components are skipped when choosing a
    /// canonical direction sign.
    pub sign_band: f64,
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

/// Infer the single canonical revolution axis shared by `surfaces` under
/// `opts`.
#[must_use]
pub fn common_revolution_axis<'a>(
    surfaces: impl IntoIterator<Item = &'a SolvedSurfaceGeometry>,
    opts: CommonAxisOptions,
) -> Option<(FinitePoint3, UnitVector3)> {
    let mut axes = Vec::new();
    let mut plane_normals = Vec::new();
    let mut sphere_centers = Vec::new();
    for surface in surfaces {
        match (opts.non_axisymmetric, surface) {
            (NonAxisymmetric::ValidatePlanesAndSpheres, SolvedSurfaceGeometry::Plane(plane)) => {
                plane_normals.push(plane.frame().axis().to_unit_length());
            }
            (NonAxisymmetric::ValidatePlanesAndSpheres, SolvedSurfaceGeometry::Sphere(sphere)) => {
                sphere_centers.push(sphere.center().get());
            }
            (NonAxisymmetric::ValidatePlanesAndSpheres, other) => {
                let (origin, axis) = other.revolution_axis()?;
                axes.push((origin.get(), axis.to_unit_length()));
            }
            (NonAxisymmetric::Ignore, other) => {
                if let Some((origin, axis)) = other.revolution_axis() {
                    axes.push((origin.get(), axis.to_unit_length()));
                }
            }
        }
    }
    if axes.len() < opts.min_axes {
        return None;
    }
    let [(first_origin, first_direction), rest @ ..] = axes.as_slice() else {
        return None;
    };
    let (origin, direction) = canonical_axis_line(*first_origin, *first_direction, opts.sign_band)?;
    let limit = match opts.distance_limit {
        DistanceLimit::Absolute(value) => value,
        DistanceLimit::RelativeScale(scale) => {
            axes.iter()
                .map(|(point, _)| point)
                .chain(&sphere_centers)
                .flat_map(|point| <[f64; 3]>::from(*point))
                .map(f64::abs)
                .fold(1.0, f64::max)
                * scale
        }
    };
    let on_axis = |point: Point3, along: UnitVector3| {
        lines((origin.get(), direction), (point, along), opts.angular_sine)
            .is_some_and(|(_, distance)| distance <= limit)
    };
    let agrees = rest.iter().all(|(point, axis)| on_axis(*point, *axis))
        && sphere_centers
            .iter()
            .all(|center| on_axis(*center, direction))
        && plane_normals
            .iter()
            .all(|normal| directions(direction, *normal, opts.angular_sine).is_some());
    agrees.then_some((origin, direction))
}

#[cfg(test)]
mod tests {
    use super::{
        canonical_axis_line, common_revolution_axis, directions, lines, planes, CommonAxisOptions,
        DistanceLimit, NonAxisymmetric,
    };
    use crate::geometry::analytic::{CylinderSurface, PlaneSurface, SphereSurface};
    use crate::geometry::SolvedSurfaceGeometry;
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
    fn common_revolution_axis_enforces_min_axes_and_non_axisymmetric_policy() {
        let cyl = |origin: Point3| {
            SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    origin,
                    Vector3::new(-1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    5.0,
                )
                .unwrap(),
            )
        };
        let plane = |normal: Vector3| {
            SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(2.0, 0.0, 0.0),
                    normal,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )
        };
        let sphere = |center: Point3| {
            SolvedSurfaceGeometry::Sphere(
                SphereSurface::try_new(
                    center,
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    5.0,
                )
                .unwrap(),
            )
        };
        let strict = CommonAxisOptions {
            min_axes: 1,
            angular_sine: 1e-6,
            distance_limit: DistanceLimit::RelativeScale(1e-9),
            non_axisymmetric: NonAxisymmetric::ValidatePlanesAndSpheres,
            sign_band: 1e-12,
        };
        let c1 = cyl(Point3::new(10.0, 0.0, 0.0));
        let p_ok = plane(Vector3::new(1.0, 0.0, 0.0));
        let p_bad = plane(Vector3::new(0.0, 1.0, 0.0));
        let s_ok = sphere(Point3::new(5.0, 0.0, 0.0));
        let s_bad = sphere(Point3::new(5.0, 1.0, 0.0));

        assert!(common_revolution_axis([&c1, &p_ok, &s_ok], strict).is_some());
        assert_eq!(common_revolution_axis([&c1, &p_bad], strict), None);
        assert_eq!(common_revolution_axis([&c1, &s_bad], strict), None);

        let lenient = CommonAxisOptions {
            min_axes: 2,
            angular_sine: 1e-9,
            distance_limit: DistanceLimit::Absolute(1e-6),
            non_axisymmetric: NonAxisymmetric::Ignore,
            sign_band: 1e-9,
        };
        assert_eq!(common_revolution_axis([&c1, &p_bad], lenient), None);
        let c2 = cyl(Point3::new(-3.0, 0.0, 0.0));
        let (origin, unit) = common_revolution_axis([&c1, &c2, &p_bad], lenient).unwrap();
        assert_eq!(origin.get(), Point3::new(0.0, 0.0, 0.0));
        assert_eq!(unit, UnitVector3::X_AXIS);
    }
}
