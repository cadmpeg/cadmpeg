// SPDX-License-Identifier: Apache-2.0

use super::Isoline;
use crate::eval::admission::EvaluationAdmission;
use crate::eval::{decode, surface_isocurve};
use crate::geometry::analytic::{
    ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
};
use crate::geometry::nurbs::{
    NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes, SurfaceParameterAxis,
};
use crate::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::math::{Point3, Vector3};

const ORIGIN: Point3 = Point3 {
    x: 3.0,
    y: -2.0,
    z: 5.0,
};
const AXIS: Vector3 = Vector3 {
    x: 0.6,
    y: 0.0,
    z: 0.8,
};
const REFERENCE: Vector3 = Vector3 {
    x: 0.8,
    y: 0.0,
    z: -0.6,
};

fn cone(ratio: f64) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(ORIGIN, AXIS, REFERENCE, 1.5, ratio, 0.4).expect("cone"),
    )
}

fn torus(major: f64, minor: f64) -> TorusSurface {
    TorusSurface::try_new(ORIGIN, AXIS, REFERENCE, major, minor).expect("torus")
}

fn surfaces() -> Vec<SolvedSurfaceGeometry> {
    let sphere = |radius| {
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(ORIGIN, AXIS, REFERENCE, radius).expect("sphere"),
        )
    };
    let ring = torus(4.0, 1.0);
    let reversed = TorusSurface::with_parameter_frame_reversed(
        ring.center(),
        *ring.frame(),
        ring.major_radius(),
        ring.minor_radius(),
        true,
    );
    vec![
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(ORIGIN, AXIS, REFERENCE).expect("plane"),
        ),
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(ORIGIN, AXIS, REFERENCE, 2.0).expect("cylinder"),
        ),
        cone(1.0),
        cone(0.5),
        cone(2.0),
        sphere(2.0),
        sphere(-2.0),
        SolvedSurfaceGeometry::Torus(ring),
        SolvedSurfaceGeometry::Torus(torus(1.0, 4.0)),
        SolvedSurfaceGeometry::Torus(reversed),
        SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![-9.0, -9.0, 9.0, 9.0], false),
                NurbsSurfaceAxis::new(1, vec![-9.0, -9.0, 9.0, 9.0], false),
                NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 3.0, 0.0)],
                        vec![Point3::new(2.0, 0.0, 1.0), Point3::new(2.0, 3.0, 4.0)],
                    ],
                    Some(vec![vec![1.0, 2.0], vec![3.0, 4.0]]),
                ),
                false,
            )
            .expect("spline surface"),
        ),
    ]
}

#[test]
fn an_isocurve_has_the_points_of_its_surface() {
    for surface in surfaces() {
        for fixed in [SurfaceParameterAxis::U, SurfaceParameterAxis::V] {
            // Past the apex of the cones the radius is negative.
            for at in [-7.5, -0.4, 0.0, 1.1, 2.9] {
                let isoline = Isoline::of(&surface, fixed, at);
                let curve =
                    surface_isocurve(EvaluationAdmission::Standard, &surface, fixed, at, 0.7)
                        .expect("no limit")
                        .expect("isocurve");
                let geometry = CurveGeometry::Solved(curve.geometry.clone());
                for t in [-6.0, -1.3, 0.0, 0.7, 2.2, 8.0] {
                    let (u, v) = match fixed {
                        SurfaceParameterAxis::U => (at, t),
                        SurfaceParameterAxis::V => (t, at),
                    };
                    let admission = EvaluationAdmission::Standard;
                    let expected = decode::surface_point_solved(admission, &surface, u, v)
                        .expect("surface point")
                        .get();
                    let point = decode::curve_point(admission, &geometry, curve.parameter(t))
                        .expect("curve point")
                        .get();
                    let context = format!("{surface:?} {fixed:?} {at} {t}");
                    assert!(point.distance(expected) < 1.0e-11, "{context}");
                    if let Some(isoline) = isoline {
                        assert!(isoline.point(t).distance(expected) < 1.0e-11, "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_line_starts_at_the_stated_parameter() {
    for surface in [cone(0.5), cone(1.0)] {
        let isoline = Isoline::of(&surface, SurfaceParameterAxis::U, 0.8).expect("ruling");
        let curve = isoline.curve(2.5).expect("line");
        let SolvedCurveGeometry::Line(line) = curve.geometry else {
            panic!("line: {curve:?}");
        };
        assert_eq!(line.origin().get(), isoline.point(2.5));
        assert_eq!(curve.parameter(2.5), 0.0);
        // The parameter of a line is its length.
        let length = isoline.point(4.5).distance(isoline.point(2.5));
        assert!((curve.parameter(4.5) - length).abs() < 1.0e-12);
    }
}

#[test]
fn a_section_of_an_elliptic_cone_is_an_ellipse_and_one_of_radius_zero_is_no_curve() {
    let section = |surface: &SolvedSurfaceGeometry, at| {
        Isoline::of(surface, SurfaceParameterAxis::V, at)
            .expect("section")
            .curve(0.0)
            .map(|curve| curve.geometry)
    };
    for ratio in [0.5, 2.0] {
        let Some(SolvedCurveGeometry::Ellipse(ellipse)) = section(&cone(ratio), 0.0) else {
            panic!("ellipse");
        };
        let radii = [ellipse.major_radius().get(), ellipse.minor_radius().get()];
        assert_eq!(radii, [1.5 * ratio.max(1.0), 1.5 * ratio.min(1.0)]);
    }
    // A torus that touches its axis has a section of radius zero there.
    let horn = SolvedSurfaceGeometry::Torus(torus(1.0, 1.0));
    assert!(section(&horn, std::f64::consts::PI).is_none());
    assert!(Isoline::of(
        &SolvedSurfaceGeometry::Unknown { record: None },
        SurfaceParameterAxis::U,
        0.0
    )
    .is_none());
}
