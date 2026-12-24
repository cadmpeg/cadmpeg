// SPDX-License-Identifier: Apache-2.0
use std::borrow::Cow;
use std::f64::consts::PI;

use crate::eval::admission::EvaluationAdmission;
use crate::eval::decode::surface_point_solved;
use crate::geometry::analytic::{ConeSurface, SphereSurface, TorusSurface};
use crate::geometry::SolvedSurfaceGeometry;
use crate::math::{Point3, Vector3};

const CENTER: Point3 = Point3 {
    x: 1.0,
    y: -2.0,
    z: 3.0,
};
const AXIS: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const REFERENCE: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
/// Bound on the distance between a point and the same point of the unsigned
/// surface.
const SAME_POINT: f64 = 1.0e-12;

fn cone(axis: Vector3, ratio: f64, half_angle: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(CENTER, axis, REFERENCE, 4.0, ratio, half_angle).unwrap(),
    )
}

fn sphere(radius: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Sphere(SphereSurface::try_new(CENTER, AXIS, REFERENCE, radius).unwrap())
}

fn torus(minor: f64, reversed: bool) -> SolvedSurfaceGeometry {
    let torus = TorusSurface::try_new(CENTER, AXIS, REFERENCE, 6.0, minor).unwrap();
    SolvedSurfaceGeometry::Torus(TorusSurface::with_parameter_frame_reversed(
        torus.center(),
        *torus.frame(),
        torus.major_radius(),
        torus.minor_radius(),
        reversed,
    ))
}

fn point(surface: &SolvedSurfaceGeometry, u: f64, v: f64) -> Point3 {
    surface_point_solved(EvaluationAdmission::Standard, surface, u, v)
        .unwrap()
        .get()
}

fn normal(surface: &SolvedSurfaceGeometry, u: f64, v: f64) -> Vector3 {
    const STEP: f64 = 1.0e-6;
    let along_u = point(surface, u + STEP, v).vector_from(point(surface, u, v));
    let along_v = point(surface, u, v + STEP).vector_from(point(surface, u, v));
    along_u.cross(along_v)
}

#[test]
fn a_signed_surface_has_its_points_at_the_mapped_parameters_of_its_unsigned_form() {
    let down = AXIS.scale(-1.0);
    let cases = [
        (cone(AXIS, 1.0, -0.5), cone(down, 1.0, 0.5), false),
        (cone(AXIS, 0.5, -0.5), cone(down, 0.5, 0.5), false),
        (sphere(-5.0), sphere(5.0), true),
        (torus(-2.0, false), torus(2.0, false), false),
        (torus(2.0, true), torus(2.0, false), true),
        (torus(-2.0, true), torus(2.0, false), true),
    ];
    for (signed, expected, reverses) in cases {
        let (unsigned, chart) = signed.unsigned();
        assert_eq!(*unsigned, expected);
        let chart = chart.expect("the parameters change");
        assert_eq!(chart.reverses_normal(), reverses);
        for (u, v) in [(0.0, 0.0), (0.3, 0.7), (-1.2, 1.1), (2.5, -0.4)] {
            let ([mapped_u, _], _) = chart.range(0, [u, u]);
            let ([mapped_v, _], _) = chart.range(1, [v, v]);
            let distance = point(&signed, u, v).distance(point(&unsigned, mapped_u, mapped_v));
            assert!(
                distance < SAME_POINT,
                "{signed:?}: {distance} at ({u}, {v})"
            );
            let agreement = normal(&signed, u, v).dot(normal(&unsigned, mapped_u, mapped_v));
            assert_eq!(agreement < 0.0, reverses, "{signed:?} at ({u}, {v})");
        }
    }
}

#[test]
fn a_cone_angle_past_a_right_angle_folds_into_range_at_the_same_parameters() {
    let folded = cone(AXIS, 1.0, 0.5 + PI);
    let (unsigned, chart) = folded.unsigned();
    assert_eq!(chart, None);
    let SolvedSurfaceGeometry::Cone(cone) = unsigned.as_ref() else {
        panic!("a cone stays a cone");
    };
    assert!((cone.half_angle().get() - 0.5).abs() < 1.0e-15);
    for (u, v) in [(0.0, 0.0), (0.3, 0.7), (2.5, -0.4)] {
        assert!(point(&folded, u, v).distance(point(&unsigned, u, v)) < SAME_POINT);
    }
}

#[test]
fn a_surface_with_positive_numbers_is_its_own_unsigned_form() {
    for surface in [cone(AXIS, 1.0, 0.5), sphere(5.0), torus(2.0, false)] {
        let (unsigned, chart) = surface.unsigned();
        assert!(matches!(unsigned, Cow::Borrowed(same) if std::ptr::eq(same, &surface)));
        assert_eq!(chart, None);
    }
}
