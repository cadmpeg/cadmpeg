// SPDX-License-Identifier: Apache-2.0

use super::{nurbs_sense_sample, revolution_boundary_pcurve};
use crate::decode::operation::RevolutionAxis;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

#[test]
fn revolution_nurbs_sense_samples_a_wide_finite_parameter_range() {
    let (parameter, epsilon) = nurbs_sense_sample(-f64::MAX, f64::MAX);
    assert_eq!(parameter, 0.0);
    assert!(epsilon.is_finite());
    assert!((epsilon / f64::MAX - 2.0e-6).abs() <= 4.0 * f64::EPSILON);
}

#[test]
fn spindle_torus_boundary_pcurve_retains_the_signed_ring_branch() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            5.0,
        )
        .expect("valid TorusSurface fixture"),
    ));
    let axis = RevolutionAxis {
        origin: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
            .expect("finite point fixture"),
        direction: cadmpeg_ir::scalar::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0))
            .expect("valid direction fixture"),
    };
    let pcurve = revolution_boundary_pcurve(
        &surface,
        [-3.0, 0.0, 0.0],
        &axis,
        &"revolution boundary fixture",
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("compute the revolution boundary pcurve")
    .expect("spindle boundary");
    for parameter in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let uv = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            parameter,
        )
        .expect("pcurve point");
        let point = cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &surface,
            uv.u,
            uv.v,
        )
        .expect("surface point");
        assert!((point.x.hypot(point.y) - 3.0).abs() < 1.0e-12);
        assert!(point.z.abs() < 1.0e-12);
    }
}

#[test]
fn revolution_boundary_pcurve_scales_on_axis_threshold_at_large_coordinates() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane"),
    ));
    let axis = RevolutionAxis {
        origin: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0e8, 0.0, 0.0))
            .expect("finite origin"),
        direction: cadmpeg_ir::scalar::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0))
            .expect("axis direction"),
    };
    let pcurve = revolution_boundary_pcurve(
        &surface,
        [1.0e8 + 1.0e-7, 0.0, 0.0],
        &axis,
        &"large coordinate revolution boundary",
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("compute pcurve");
    assert!(
        pcurve.is_none(),
        "on-axis roundoff at large coordinates must not emit a microscopic circle pcurve"
    );
}
