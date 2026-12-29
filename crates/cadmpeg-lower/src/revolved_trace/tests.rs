// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::revolved_trace;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv, surface_point};
use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, CylinderSurface, SphereSurface};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

const ORIGIN: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};
const X: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
const Z: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const TOLERANCE: f64 = 1e-4;

fn trace(
    surface: &SolvedSurfaceGeometry,
    curve: &SolvedCurveGeometry,
    range: [f64; 2],
) -> Option<PcurveNurbs> {
    revolved_trace(
        EvaluationAdmission::Standard,
        surface,
        curve,
        range,
        TOLERANCE,
    )
    .expect("no refusal")
}

fn assert_follows(surface: &SolvedSurfaceGeometry, curve: &SolvedCurveGeometry, range: [f64; 2]) {
    let nurbs = trace(surface, curve, range).expect("a trace");
    let pcurve = PcurveGeometry::Nurbs { nurbs };
    for step in 0..=100 {
        let t = (range[1] - range[0]).mul_add(f64::from(step) / 100.0, range[0]);
        let uv = pcurve_uv(EvaluationAdmission::Standard, &pcurve, t)
            .expect("a point of the pcurve")
            .get();
        let on_surface = surface_point(EvaluationAdmission::Standard, surface, uv.u, uv.v)
            .expect("a point of the surface");
        let on_edge =
            curve_point(EvaluationAdmission::Standard, curve, t).expect("a point of the edge");
        let miss = on_surface.get().distance(on_edge.get());
        assert!(miss <= TOLERANCE, "{t}: {miss}");
    }
}

fn sphere() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Sphere(SphereSurface::try_new(ORIGIN, Z, X, 5.0).expect("a sphere"))
}

fn great_circle(axis: Vector3, start: Vector3) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(CircleCurve::try_new(ORIGIN, axis, start, 5.0).expect("a circle"))
}

#[test]
fn a_tilted_great_circle_keeps_one_way_around_the_sphere() {
    let circle = great_circle(Vector3::new(0.0, -0.6, 0.8), X);
    assert_follows(&sphere(), &circle, [0.0, TAU]);
    let points = trace(&sphere(), &circle, [0.0, TAU])
        .expect("a trace")
        .pole_rows()
        .raw_points();
    let travel = points[points.len() - 1].u - points[0].u;
    assert!((travel - TAU).abs() < 1e-9, "{travel}");
}

#[test]
fn a_spline_on_a_cone_is_traced_at_its_own_parameter() {
    let cone = ConeSurface::try_new(ORIGIN, Z, X, 10.0, 1.0, 0.3).expect("a cone");
    let surface = SolvedSurfaceGeometry::Cone(cone);
    let section = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 2.0),
        Z,
        X,
        0.3_f64.tan().mul_add(2.0, 10.0),
    );
    let circle = SolvedCurveGeometry::Circle(section.expect("a section"));
    let spline = circle.to_nurbs([0.0, 3.0], 4).expect("a spline");
    assert_follows(&surface, &SolvedCurveGeometry::Nurbs(spline), [0.0, 3.0]);
}

#[test]
fn an_edge_may_end_at_a_pole_but_not_pass_it() {
    let meridian = great_circle(Vector3::new(0.0, -1.0, 0.0), X);
    assert_follows(&sphere(), &meridian, [0.0, FRAC_PI_2]);
    assert_follows(&sphere(), &meridian, [FRAC_PI_2, PI]);
    assert_eq!(trace(&sphere(), &meridian, [0.0, PI]), None);
}

#[test]
fn an_edge_off_the_surface_has_no_trace() {
    let cylinder = CylinderSurface::try_new(ORIGIN, Z, X, 4.0).expect("a cylinder");
    let circle = great_circle(Vector3::new(0.0, -0.6, 0.8), X);
    assert_eq!(
        trace(
            &SolvedSurfaceGeometry::Cylinder(cylinder),
            &circle,
            [0.0, 1.0]
        ),
        None
    );
}
