// SPDX-License-Identifier: Apache-2.0
//! The exact curve in which a plane cuts an analytic surface.
//!
//! A plane is a point of it and its normal. The result is the complete curve:
//! a caller selects the branch that an edge uses, trims it and turns it. A
//! function returns `None` where no curve of its kind exists, which includes a
//! section that is only a point.

use super::analytic::{
    CircleCurve, ConeSurface, EllipseCurve, HyperbolaCurve, LineCurve, ParabolaCurve,
};
use super::SolvedCurveGeometry;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::scalar::{FinitePoint3, UnitVector3};

const EPS_CONIC_COEFFICIENT: f64 = 1.0e-12;
const EPS_APEX_RADIUS: f64 = 1.0e-12;
const EPS_CIRCULAR_RATIO: f64 = 1.0e-12;

/// The line in which two planes meet, along `first × second` from its point
/// nearest to the origin of the coordinates. `None` where the sine of the angle
/// between the planes is at most `sine`.
#[must_use]
pub fn plane_plane(
    first: (Point3, UnitVector3),
    second: (Point3, UnitVector3),
    sine: f64,
) -> Option<LineCurve> {
    let [first_normal, second_normal] = [first.1, second.1].map(|normal| *normal.as_raw());
    let cross = first_normal.cross(second_normal);
    let length = cross.norm();
    if length.is_nan() || length <= sine {
        return None;
    }
    let direction = UnitVector3::normalized(cross)?;
    let height = |(point, normal): (Point3, UnitVector3)| {
        point
            .vector_from(Point3::new(0.0, 0.0, 0.0))
            .dot(*normal.as_raw())
    };
    let point =
        (second_normal.scale(height(first)) - first_normal.scale(height(second))).cross(cross);
    let square = cross.dot(cross);
    let point = Point3::new(point.x / square, point.y / square, point.z / square);
    Some(LineCurve::new(FinitePoint3::new(point)?, direction))
}

/// The circle in which a plane cuts a sphere: its center and its radius. A
/// plane that touches the sphere has none.
#[must_use]
pub fn plane_sphere(
    plane: (Point3, UnitVector3),
    center: Point3,
    radius: f64,
) -> Option<(Point3, f64)> {
    let normal = *plane.1.as_raw();
    let height = plane.0.vector_from(center).dot(normal);
    let share = (height / radius).abs();
    (share < 1.0).then(|| {
        (
            center.translated(normal, height),
            radius.abs() * ((1.0 - share) * (1.0 + share)).sqrt(),
        )
    })
}

/// The circle about `center` that turns about `normal` and starts at
/// `reference`. `None` where the frame or the radius is not admitted.
#[must_use]
pub fn circle_section(
    center: Point3,
    normal: Vector3,
    reference: Vector3,
    radius: f64,
) -> Option<SolvedCurveGeometry> {
    CircleCurve::try_new(center, normal, reference, radius)
        .ok()
        .map(SolvedCurveGeometry::Circle)
}

/// The curve in which a plane cuts a circular cylinder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CylinderSection {
    /// Two lines along the axis, through `middle + across` and
    /// `middle − across`. They are one line where the plane touches the
    /// cylinder.
    Rulings {
        /// The point between the lines.
        middle: Point3,
        /// The displacement from there to the first line.
        across: Vector3,
    },
    /// A circle about the axis with the radius of the cylinder.
    Circle {
        /// The center.
        center: Point3,
    },
    /// An ellipse that has the radius of the cylinder as its minor radius.
    Ellipse {
        /// The center.
        center: Point3,
        /// The projection of the axis of the cylinder onto the plane.
        major_direction: UnitVector3,
        /// The major radius.
        major_radius: f64,
    },
}

impl CylinderSection {
    /// The circle or ellipse of this section of a cylinder of `radius`, turned
    /// by `normal`. A circle starts at `circle_reference`, an ellipse at its
    /// major direction. `None` for rulings, and where the frame or a radius is
    /// not admitted.
    #[must_use]
    pub fn conic(
        self,
        normal: Vector3,
        circle_reference: Vector3,
        radius: f64,
    ) -> Option<SolvedCurveGeometry> {
        match self {
            Self::Rulings { .. } => None,
            Self::Circle { center } => circle_section(center, normal, circle_reference, radius),
            Self::Ellipse {
                center,
                major_direction,
                major_radius,
            } => EllipseCurve::try_new(
                center,
                normal,
                *major_direction.as_raw(),
                major_radius,
                radius,
            )
            .ok()
            .map(SolvedCurveGeometry::Ellipse),
        }
    }
}

/// The limits of [`plane_cylinder`].
#[derive(Debug, Clone, Copy)]
pub struct CylinderSectionLimits {
    /// Largest cosine of the angle between the normal and the axis at which
    /// the plane is parallel to the axis.
    pub parallel: f64,
    /// Largest sine of that angle at which the plane is perpendicular to the
    /// axis.
    pub perpendicular: f64,
    /// Largest distance between the cylinder and a parallel plane outside it
    /// at which the two touch, as a part of the radius.
    pub contact: f64,
}

/// The section of the circular cylinder of `radius` about the line `axis`.
#[must_use]
pub fn plane_cylinder(
    plane: (Point3, UnitVector3),
    axis: (Point3, UnitVector3),
    radius: f64,
    limits: CylinderSectionLimits,
) -> Option<CylinderSection> {
    let (origin, axis) = (axis.0, *axis.1.as_raw());
    let normal = *plane.1.as_raw();
    let cosine = normal.dot(axis);
    let height = plane.0.vector_from(origin).dot(normal);
    if cosine.abs() <= limits.parallel {
        let depth = radius - height.abs();
        if depth.is_nan() || depth < -limits.contact * radius {
            return None;
        }
        let share = depth.max(0.0) / radius * (1.0 + height.abs() / radius);
        let half_width = radius * share.sqrt();
        return Some(CylinderSection::Rulings {
            middle: origin.translated(normal, height),
            across: axis.cross(normal).scale(half_width),
        });
    }
    let center = origin.translated(axis, height / cosine);
    if plane.1.perpendicular_part(axis).norm() <= limits.perpendicular {
        return Some(CylinderSection::Circle { center });
    }
    Some(CylinderSection::Ellipse {
        center,
        major_direction: plane.1.perpendicular_direction(axis)?,
        major_radius: radius / cosine.abs(),
    })
}

/// The crossing of the axes of two circular cylinders that have one radius.
/// The cylinders then meet in two ellipses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CylinderCrossing {
    /// The middle between the nearest points of the two axes.
    pub center: Point3,
    /// The distance between those points. The ellipses are exact where it is
    /// zero.
    pub gap: f64,
    /// `first × second`, the minor direction of both ellipses. Their minor
    /// radius is the radius of the cylinders.
    pub minor_direction: UnitVector3,
    /// The ellipse along `first + second`, then the one along
    /// `first − second`.
    pub ellipses: [CrossingEllipse; 2],
}

/// One ellipse of a [`CylinderCrossing`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrossingEllipse {
    /// The normal of its plane, which is the major direction of the other
    /// ellipse.
    pub normal: UnitVector3,
    /// The major direction.
    pub major_direction: UnitVector3,
    /// The major radius as a multiple of the radius of the cylinders.
    pub stretch: f64,
}

impl CylinderCrossing {
    /// The angle of `point` on `ellipse` of cylinders of `radius`, from the
    /// major to the minor direction. `None` where the point is farther than
    /// `tolerance` from the plane of the ellipse or from a cylinder.
    #[must_use]
    pub fn angle(
        &self,
        ellipse: &CrossingEllipse,
        point: Point3,
        radius: f64,
        tolerance: f64,
    ) -> Option<f64> {
        let offset = point.vector_from(self.center);
        let major = offset.dot(*ellipse.major_direction.as_raw()) / ellipse.stretch;
        let minor = offset.dot(*self.minor_direction.as_raw());
        (offset.dot(*ellipse.normal.as_raw()).abs() <= tolerance
            && (major.portable_hypot(minor) - radius).abs() <= tolerance)
            .then(|| minor.portable_atan2(major))
    }
}

/// The crossing of two axes of cylinders of one radius. `None` where the sine
/// of the angle between the axes is at most `sine`.
#[must_use]
pub fn equal_cylinders(
    first: (Point3, UnitVector3),
    second: (Point3, UnitVector3),
    sine: f64,
) -> Option<CylinderCrossing> {
    let [first_axis, second_axis] = [first.1, second.1].map(|axis| *axis.as_raw());
    let cross = first_axis.cross(second_axis);
    let length = cross.norm();
    if length.is_nan() || length <= sine {
        return None;
    }
    let minor_direction = UnitVector3::normalized(cross)?;
    let offset = second.0.vector_from(first.0);
    let along = (offset.dot(first_axis) - first_axis.dot(second_axis) * offset.dot(second_axis))
        / (length * length);
    let gap = offset.dot(*minor_direction.as_raw());
    let center = first
        .0
        .translated(first_axis, along)
        .translated(*minor_direction.as_raw(), 0.5 * gap);
    let sum = UnitVector3::normalized(first_axis + second_axis)?;
    let difference = UnitVector3::normalized(first_axis - second_axis)?;
    let ellipse = |major_direction: UnitVector3, normal: UnitVector3| CrossingEllipse {
        normal,
        major_direction,
        stretch: normal.as_raw().dot(first_axis).abs().recip(),
    };
    Some(CylinderCrossing {
        center: FinitePoint3::new(center)?.get(),
        gap: gap.abs(),
        minor_direction,
        ellipses: [ellipse(sum, difference), ellipse(difference, sum)],
    })
}

/// The conic in which a plane cuts a cone, in the plane's own orientation.
///
/// `perpendicular` is the largest sine of the angle between the normal and the
/// axis at which the plane is perpendicular to the axis. The section is then a
/// circle, or an ellipse on an elliptic cone, that starts at the reference
/// direction of the cone. A plane through the apex has no conic.
#[must_use]
pub fn plane_cone(
    plane: (Point3, UnitVector3),
    cone: &ConeSurface,
    perpendicular: f64,
) -> Option<SolvedCurveGeometry> {
    let normal = *plane.1.as_raw();
    let origin = cone.origin().get();
    let axis = *cone.frame().axis().as_raw();
    let x_axis = *cone.frame().reference().as_raw();
    let y_axis = axis.cross(x_axis);
    let (radius, ratio) = (cone.radius().get(), cone.ratio().get());
    let slope = cone.half_angle().get().portable_tan();
    let height = plane.0.vector_from(origin).dot(normal);
    if plane.1.perpendicular_part(axis).norm() <= perpendicular {
        let along = height / normal.dot(axis);
        let section = slope.mul_add(along, radius).abs();
        if section <= EPS_APEX_RADIUS {
            return None;
        }
        let center = origin.translated(axis, along);
        let reference = plane.1.perpendicular_direction(x_axis)?;
        return if (ratio - 1.0).abs() <= EPS_CIRCULAR_RATIO {
            CircleCurve::try_new(center, normal, *reference.as_raw(), section)
                .ok()
                .map(SolvedCurveGeometry::Circle)
        } else {
            ellipse(
                center,
                normal,
                *reference.as_raw(),
                [section, section * ratio],
            )
        };
    }

    // `foot + unit·(u·plane_u + v·plane_v)` lies on the cone where
    // `x² + (y/ratio)² − (radius + slope·z)²` is zero. The unit of length makes
    // the coefficients independent of the size of the model.
    let plane_u = *plane.1.perpendicular_direction(axis)?.as_raw();
    let plane_v = normal.cross(plane_u);
    let foot = origin.translated(normal, height);
    let coordinates = |vector: Vector3| {
        [
            vector.dot(x_axis),
            vector.dot(y_axis) / ratio,
            slope * vector.dot(axis),
        ]
    };
    let product = |first: [f64; 3], second: [f64; 3]| {
        first[0].mul_add(second[0], first[1] * second[1] - first[2] * second[2])
    };
    let mut start = coordinates(normal.scale(height));
    start[2] += radius;
    let unit = start
        .into_iter()
        .fold(0.0, |unit: f64, value| unit.max(value.abs()));
    let start = start.map(|value| value / unit);
    let (u, v) = (coordinates(plane_u), coordinates(plane_v));
    let (square_u, mixed, square_v) = (product(u, u), product(u, v), product(v, v));
    let (line_u, line_v) = (2.0 * product(start, u), 2.0 * product(start, v));
    let constant = product(start, start);

    let turn = 0.5 * (2.0 * mixed).portable_atan2(square_u - square_v);
    let (sine, cosine) = turn.portable_sin_cos();
    let principal = [(cosine, sine), (-sine, cosine)].map(|(along_u, along_v)| {
        (
            square_u * along_u * along_u
                + 2.0 * mixed * along_u * along_v
                + square_v * along_v * along_v,
            line_u * along_u + line_v * along_v,
            plane_u.scale(along_u) + plane_v.scale(along_v),
        )
    });
    let opposite_signs = principal[0].0.is_sign_negative() != principal[1].0.is_sign_negative();
    let keep = if opposite_signs {
        principal[0].0.is_sign_negative()
    } else {
        principal[0].0.abs() <= principal[1].0.abs()
    };
    let [first, second] = if keep {
        principal
    } else {
        [principal[1], principal[0]]
    };
    let (square_first, line_first, first_direction) = first;
    let (square_second, line_second, second_direction) = second;
    let scale = [
        square_first,
        square_second,
        line_first,
        line_second,
        constant,
    ]
    .into_iter()
    .fold(0.0, |scale: f64, value| scale.max(value.abs()));
    let point = |along_first: f64, along_second: f64| {
        foot.translated(first_direction, unit * along_first)
            .translated(second_direction, unit * along_second)
    };
    let center_second = -line_second / (2.0 * square_second);
    let rest = constant - line_second * line_second / (4.0 * square_second);
    if square_first.abs() <= EPS_CONIC_COEFFICIENT * scale {
        if line_first.abs() <= EPS_CONIC_COEFFICIENT * scale {
            return None;
        }
        let opening = -line_first / square_second;
        if opening.abs() <= EPS_CONIC_COEFFICIENT || !opening.is_finite() {
            return None;
        }
        return ParabolaCurve::try_new(
            point(-rest / line_first, center_second),
            normal,
            first_direction.scale(opening.signum()),
            unit * opening.abs() / 4.0,
        )
        .ok()
        .map(SolvedCurveGeometry::Parabola);
    }
    let center = point(-line_first / (2.0 * square_first), center_second);
    let rest = rest - line_first * line_first / (4.0 * square_first);
    if rest.is_nan() || rest.abs() <= EPS_CONIC_COEFFICIENT * scale {
        return None;
    }
    let [radius_first, radius_second] =
        [square_first, square_second].map(|square| unit * (rest / square).abs().sqrt());
    if square_first > 0.0 {
        return (rest < 0.0)
            .then(|| {
                ellipse(
                    center,
                    normal,
                    first_direction,
                    [radius_first, radius_second],
                )
            })
            .flatten();
    }
    let (major_direction, major_radius, minor_radius) = if rest > 0.0 {
        (first_direction, radius_first, radius_second)
    } else {
        (second_direction, radius_second, radius_first)
    };
    HyperbolaCurve::try_new(center, normal, major_direction, major_radius, minor_radius)
        .ok()
        .map(SolvedCurveGeometry::Hyperbola)
}

fn ellipse(
    center: Point3,
    normal: Vector3,
    direction: Vector3,
    radii: [f64; 2],
) -> Option<SolvedCurveGeometry> {
    let (ellipse, _) = EllipseCurve::try_from_semiaxes(center, normal, direction, radii).ok()?;
    Some(SolvedCurveGeometry::Ellipse(ellipse))
}

#[cfg(test)]
mod tests {
    use super::{
        equal_cylinders, plane_cone, plane_cylinder, plane_plane, plane_sphere, CylinderSection,
        CylinderSectionLimits,
    };
    use crate::geometry::analytic::{ConeSurface, CylinderSurface};
    use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
    use crate::math::{Point3, Vector3};
    use crate::scalar::{OrthonormalFrame3, UnitVector3};

    const LIMITS: CylinderSectionLimits = CylinderSectionLimits {
        parallel: 1.0e-10,
        perpendicular: 1.0e-10,
        contact: 1.0e-9,
    };

    fn unit(x: f64, y: f64, z: f64) -> UnitVector3 {
        UnitVector3::normalized(Vector3::new(x, y, z)).expect("a direction")
    }

    fn assert_near(actual: Point3, expected: Point3) {
        assert!(
            actual.distance(expected) <= 1.0e-12,
            "{actual:?} is not {expected:?}"
        );
    }

    fn points(curve: &SolvedCurveGeometry) -> Vec<Point3> {
        let place = |origin: Point3, frame: &OrthonormalFrame3, x: f64, y: f64| {
            let reference = *frame.reference().as_raw();
            origin
                .translated(reference, x)
                .translated(frame.axis().as_raw().cross(reference), y)
        };
        (-6..=6)
            .map(|step| f64::from(step) * 0.4)
            .flat_map(|t| match curve {
                SolvedCurveGeometry::Circle(circle) => {
                    let radius = circle.radius().get();
                    let point = |x, y| place(circle.center().get(), circle.frame(), x, y);
                    [point(radius * t.cos(), radius * t.sin()); 2]
                }
                SolvedCurveGeometry::Ellipse(ellipse) => {
                    let (major, minor) =
                        (ellipse.major_radius().get(), ellipse.minor_radius().get());
                    let point = |x, y| place(ellipse.center().get(), ellipse.frame(), x, y);
                    [point(major * t.cos(), minor * t.sin()); 2]
                }
                SolvedCurveGeometry::Parabola(parabola) => {
                    let focal = parabola.focal_distance().get();
                    let point = |x, y| place(parabola.vertex().get(), parabola.frame(), x, y);
                    [point(focal * t * t, 2.0 * focal * t); 2]
                }
                SolvedCurveGeometry::Hyperbola(hyperbola) => {
                    let (major, minor) = (
                        hyperbola.major_radius().get(),
                        hyperbola.minor_radius().get(),
                    );
                    let point = |x, y| place(hyperbola.center().get(), hyperbola.frame(), x, y);
                    [major, -major].map(|major| point(major * t.cosh(), minor * t.sinh()))
                }
                curve => panic!("{curve:?} is not a conic"),
            })
            .collect()
    }

    #[test]
    fn two_planes_meet_in_the_line_nearest_to_the_origin() {
        let first = (Point3::new(3.0, 7.0, -2.0), unit(1.0, 0.0, 0.0));
        let second = (Point3::new(9.0, 4.0, 5.0), unit(1.0, 1.0, 0.0));
        let line = plane_plane(first, second, 1.0e-9).expect("a line");
        assert_near(line.origin().get(), Point3::new(3.0, 10.0, 0.0));
        assert_eq!(*line.direction().as_raw(), Vector3::new(0.0, 0.0, 1.0));
    }

    #[test]
    fn planes_that_are_parallel_but_for_rounding_have_no_line() {
        let plane = |x: f64| (Point3::new(0.0, 0.0, 10.0), unit(x, 0.0, 1.0));
        assert_eq!(plane_plane(plane(0.0), plane(1.0e-16), 1.0e-9), None);
        assert!(plane_plane(plane(0.0), plane(1.0e-8), 1.0e-9).is_some());
    }

    #[test]
    fn a_cylinder_section_gives_the_conic_with_the_stated_normal() {
        let (center, major) = (Point3::new(1.0, 2.0, 3.0), unit(1.0, 0.0, 0.0));
        let normal = Vector3::new(0.0, 0.0, -1.0);
        let across = Vector3::new(0.0, 1.0, 0.0);
        let ellipse = CylinderSection::Ellipse {
            center,
            major_direction: major,
            major_radius: 5.0,
        };
        let Some(SolvedCurveGeometry::Ellipse(ellipse)) = ellipse.conic(normal, across, 3.0) else {
            panic!("an ellipse");
        };
        assert_eq!(*ellipse.frame().axis().as_raw(), normal);
        assert_eq!(ellipse.frame().reference(), &major);
        let circle = CylinderSection::Circle { center }.conic(normal, across, 3.0);
        let Some(SolvedCurveGeometry::Circle(circle)) = circle else {
            panic!("a circle");
        };
        assert_eq!(*circle.frame().reference().as_raw(), across);
        let rulings = CylinderSection::Rulings {
            middle: center,
            across,
        };
        assert_eq!(rulings.conic(normal, across, 3.0), None);
    }

    #[test]
    fn a_sphere_with_a_negative_radius_has_the_circle_of_the_positive_one() {
        let plane = (Point3::new(9.0, 9.0, 4.0), unit(0.0, 0.0, -1.0));
        for radius in [5.0, -5.0] {
            let (center, radius) =
                plane_sphere(plane, Point3::new(1.0, 2.0, 1.0), radius).expect("a circle");
            assert_near(center, Point3::new(1.0, 2.0, 4.0));
            assert!((radius - 4.0).abs() <= 1.0e-12);
        }
        assert_eq!(plane_sphere(plane, Point3::new(0.0, 0.0, 1.0), 3.0), None);
    }

    #[test]
    fn a_plane_along_the_axis_cuts_a_cylinder_in_two_lines() {
        let axis = (Point3::new(1.0, 1.0, 5.0), unit(0.0, 0.0, 1.0));
        let section = |x: f64| {
            plane_cylinder(
                (Point3::new(x, 40.0, -3.0), unit(1.0, 0.0, 0.0)),
                axis,
                5.0,
                LIMITS,
            )
        };
        let Some(CylinderSection::Rulings { middle, across }) = section(4.0) else {
            panic!("the plane cuts two lines");
        };
        assert_near(middle, Point3::new(4.0, 1.0, 5.0));
        assert_near(middle + across, Point3::new(4.0, 5.0, 5.0));
        for touching in [6.0, 6.0 + 4.0e-9] {
            assert!(matches!(
                section(touching),
                Some(CylinderSection::Rulings { across, .. }) if across.norm() == 0.0
            ));
        }
        assert_eq!(section(6.0 + 6.0e-9), None);
    }

    #[test]
    fn a_plane_through_the_axis_cuts_lines_at_the_radius_at_every_scale() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        for radius in [1.0e-200, 1.0, 1.0e200] {
            let axis = (origin, unit(0.0, 0.0, 1.0));
            let section = plane_cylinder((origin, unit(1.0, 0.0, 0.0)), axis, radius, LIMITS);
            let Some(CylinderSection::Rulings { middle, across }) = section else {
                panic!("the plane cuts two lines");
            };
            assert_eq!((middle, across.y.abs()), (origin, radius));
        }
    }

    #[test]
    fn a_section_of_a_cylinder_lies_on_the_plane_and_the_cylinder() {
        let (origin, axis, radius) = (Point3::new(3.0, -2.0, 8.0), unit(1.0, 2.0, -1.0), 4.0);
        let cylinder = SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                origin,
                *axis.as_raw(),
                *axis.derived_reference().as_raw(),
                radius,
            )
            .expect("a cylinder"),
        );
        let point = Point3::new(-1.0, 6.0, 2.0);
        assert!(matches!(
            plane_cylinder((point, axis.negated()), (origin, axis), radius, LIMITS),
            Some(CylinderSection::Circle { .. })
        ));
        for normal in [
            unit(1.0, 0.0, 0.0),
            unit(-1.0, -2.0, 0.0),
            unit(0.2, 0.1, 1.0),
            unit(1.0, 2.0 + 1.0e-7, -1.0),
        ] {
            let Some(CylinderSection::Ellipse {
                center,
                major_direction,
                major_radius,
            }) = plane_cylinder((point, normal), (origin, axis), radius, LIMITS)
            else {
                panic!("the plane is oblique");
            };
            assert!(OrthonormalFrame3::from_units(normal, major_direction).is_some());
            let major = major_direction.as_raw().scale(major_radius);
            let minor = normal
                .as_raw()
                .cross(*major_direction.as_raw())
                .scale(radius);
            for t in [0.0_f64, 0.7, 1.9, 3.3, 5.0] {
                let on_section = center.translated(major, t.cos()).translated(minor, t.sin());
                let height = on_section.vector_from(point).dot(*normal.as_raw());
                let distance = cylinder.signed_distance(on_section).expect("a distance");
                assert!(height.abs() <= 1.0e-12 && distance.abs() <= 1.0e-12);
            }
        }
    }

    #[test]
    fn a_section_of_a_cone_lies_on_the_plane_and_the_cone() {
        let (origin, axis) = (Point3::new(1.0, 2.0, -3.0), unit(1.0, -1.0, 3.0));
        let reference = axis.derived_reference();
        let across = axis.as_raw().cross(*reference.as_raw());
        for (radius, ratio, half_angle) in [(2.0, 1.0, 0.6), (0.0, 1.0, 0.3), (1.5, 0.4, 0.9)] {
            let cone = ConeSurface::try_new(
                origin,
                *axis.as_raw(),
                *reference.as_raw(),
                radius,
                ratio,
                half_angle,
            )
            .expect("a cone");
            let surface = SolvedSurfaceGeometry::Cone(cone);
            let point = origin.translated(*axis.as_raw(), 2.5);
            let mut kinds = [0; 4];
            for tilt in [
                0.0,
                1.0e-8,
                1.0e-7,
                0.4,
                0.6,
                1.0,
                1.4,
                std::f64::consts::FRAC_PI_2,
            ] {
                for turn in [0.0, 0.9, 2.5] {
                    let tilt = if tilt == 0.6 {
                        std::f64::consts::FRAC_PI_2 - half_angle
                    } else {
                        tilt
                    };
                    let radial =
                        reference.as_raw().scale(f64::cos(turn)) + across.scale(f64::sin(turn));
                    let normal = UnitVector3::normalized(
                        axis.as_raw().scale(f64::cos(tilt)) + radial.scale(f64::sin(tilt)),
                    )
                    .expect("a normal");
                    let plane = (point.translated(radial, 0.3), normal);
                    let curve = plane_cone(plane, &cone, 1.0e-10).expect("a conic");
                    kinds[match &curve {
                        SolvedCurveGeometry::Circle(_) => 0,
                        SolvedCurveGeometry::Ellipse(_) => 1,
                        SolvedCurveGeometry::Parabola(_) => 2,
                        _ => 3,
                    }] += 1;
                    for on_section in points(&curve) {
                        let size = on_section.distance(origin).max(1.0);
                        let height = on_section.vector_from(plane.0).dot(*normal.as_raw());
                        let distance = surface.signed_distance(on_section).expect("a distance");
                        assert!(
                            height.abs() <= 1.0e-11 * size && distance.abs() <= 1.0e-9 * size,
                            "{curve:?}: {height} {distance}"
                        );
                    }
                }
            }
            assert!(kinds[1] > 0 && kinds[3] > 0, "{kinds:?}");
            let circles_and_parabolas = if ratio == 1.0 { [3, 3] } else { [0, 1] };
            assert_eq!([kinds[0], kinds[2]], circles_and_parabolas);
        }
    }

    #[test]
    fn a_plane_through_the_apex_has_no_conic() {
        let cone = ConeSurface::try_new(
            Point3::new(0.0, 0.0, 2.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("a cone");
        for normal in [
            unit(0.0, 0.0, 1.0),
            unit(1.0, 0.0, 3.0),
            unit(1.0, 0.0, 1.0),
            unit(1.0, 0.5, 0.0),
        ] {
            assert_eq!(
                plane_cone((Point3::new(0.0, 0.0, 0.0), normal), &cone, 1.0e-10),
                None
            );
        }
    }

    #[test]
    fn the_ellipses_of_equal_cylinders_lie_on_both() {
        let center = Point3::new(3.0, -2.0, 7.0);
        for (x, z, radius) in [(1.0, 0.0, 2.0), (2.0, 1.0, 50.0), (0.3, -4.0, 0.25)] {
            let axes = [unit(0.0, 0.0, 1.0), unit(x, 0.4, z)];
            let origins = [
                center.translated(*axes[0].as_raw(), -11.0),
                center.translated(*axes[1].as_raw(), 5.0),
            ];
            let crossing = equal_cylinders((origins[0], axes[0]), (origins[1], axes[1]), 1.0e-9)
                .expect("crossing");
            assert_near(crossing.center, center);
            assert!(crossing.gap <= 1.0e-14);
            for ellipse in crossing.ellipses {
                for step in 0..8 {
                    let angle = f64::from(step) * 0.75 - 3.0;
                    let point = crossing
                        .center
                        .translated(
                            *ellipse.major_direction.as_raw(),
                            radius * ellipse.stretch * angle.cos(),
                        )
                        .translated(*crossing.minor_direction.as_raw(), radius * angle.sin());
                    for (origin, axis) in origins.into_iter().zip(axes) {
                        let offset = point.vector_from(origin);
                        let distance = axis.perpendicular_part(offset).norm();
                        assert!((distance - radius).abs() <= 1.0e-12 * radius.max(1.0));
                    }
                    let found = crossing
                        .angle(&ellipse, point, radius, 1.0e-10)
                        .expect("a point of the ellipse");
                    assert!((found - angle).abs() <= 1.0e-10);
                }
            }
        }
    }

    #[test]
    fn axes_that_pass_each_other_have_a_gap_and_parallel_axes_no_crossing() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let along_x = (Point3::new(0.0, 0.0, 0.5), unit(1.0, 0.0, 0.0));
        let crossing =
            equal_cylinders((origin, unit(0.0, 1.0, 0.0)), along_x, 1.0e-9).expect("crossing");
        assert_near(crossing.center, Point3::new(0.0, 0.0, 0.25));
        assert_eq!(crossing.gap, 0.5);
        let off_plane = Point3::new(1.0, 0.0, 0.25);
        assert_eq!(
            crossing.angle(&crossing.ellipses[0], off_plane, 1.0, 1.0e-3),
            None
        );
        assert_eq!(
            equal_cylinders((origin, unit(1.0, 1.0e-10, 0.0)), along_x, 1.0e-9),
            None
        );
    }
}
