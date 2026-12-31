// SPDX-License-Identifier: Apache-2.0
//! Unit tests of `SP_CURVE` support evaluation.

use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

fn plane(normal: Vector3) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            normal,
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    )
}

fn ridged() -> cadmpeg_ir::geometry::SurfaceGeometry {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    let mut u_knots = vec![0.0; 4];
    u_knots.extend((1..50).map(|i| 0.02 * f64::from(i)));
    u_knots.extend([1.0; 4]);
    let count = u_knots.len() - 4;
    let mut rows = Vec::new();
    for i in 0..count {
        let greville = (u_knots[i + 1] + u_knots[i + 2] + u_knots[i + 3]) / 3.0;
        let z = if i == 17 { 0.01 } else { 0.0 };
        rows.push(vec![
            Point3::new(100.0 * greville, 0.0, z),
            Point3::new(100.0 * greville, 30.0, z),
        ]);
    }
    cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(3, u_knots, false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(rows, None),
            false,
        )
        .expect("fixture constructor admission"),
    ))
}

fn line(origin: Point2, direction: Point2) -> cadmpeg_ir::geometry::pcurve::PcurveGeometry {
    cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(origin, direction)
            .expect("a line pcurve"),
    )
}

#[test]
fn a_b_surface_support_evaluates_where_surface_point_does() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::SurfaceGeometry;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let rows = [
        [[0.0, 0.0, 0.0], [0.0, 30.0, 5.0]],
        [[10.0, 0.0, 2.0], [10.0, 30.0, 9.0]],
        [[20.0, 0.0, 1.0], [20.0, 30.0, -4.0]],
    ]
    .map(|row| row.map(|[x, y, z]| Point3::new(x, y, z)).to_vec())
    .to_vec();
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(rows, None),
            false,
        )
        .unwrap(),
    ));
    let pcurve = line(Point2::new(0.1, 0.2), Point2::new(0.7, 0.5));
    let on_surface = |u: f64, v: f64| {
        crate::xt::emitted::evaluate::finite(cadmpeg_ir::eval::decode::surface_point(
            &ctx, &surface, u, v,
        ))
        .unwrap()
        .unwrap()
        .get()
    };
    for t in [0.0, 0.37, 1.0] {
        let uv = crate::xt::emitted::evaluate::finite(cadmpeg_ir::eval::decode::pcurve_uv(
            &ctx, &pcurve, t,
        ))
        .unwrap()
        .unwrap()
        .get();
        let expected = on_surface(uv.u, uv.v);
        let point = super::point_at(&ctx, &surface, &pcurve, t)
            .unwrap()
            .unwrap();
        assert!(
            point.distance(expected) < 1e-12,
            "{t}: {point:?} {expected:?}"
        );
    }
    let swapped = on_surface(0.7, 0.45);
    let middle = super::point_at(&ctx, &surface, &pcurve, 0.5)
        .unwrap()
        .unwrap();
    assert!(middle.distance(swapped) > 1.0);
}

#[test]
fn a_span_over_several_b_surface_pieces_is_not_resolved() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let surface = ridged();
    let crosses = |surface: &cadmpeg_ir::geometry::SurfaceGeometry,
                   pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
                   low: f64,
                   high: f64| {
        super::crosses_one_knot_line(&ctx, surface, pcurve, low, high).unwrap()
    };
    let along_u = line(Point2::new(0.0, 0.5), Point2::new(1.0, 0.0));
    assert!(crosses(&surface, &along_u, 0.301, 0.319));
    assert!(crosses(&surface, &along_u, 0.301, 0.339));
    assert!(!crosses(&surface, &along_u, 0.301, 0.341));
    assert!(!crosses(&surface, &along_u, 0.0, 1.0));
    let along_v = line(Point2::new(0.31, 0.0), Point2::new(0.0, 1.0));
    assert!(crosses(&surface, &along_v, 0.0, 1.0));
    let flat = cadmpeg_ir::geometry::SurfaceGeometry::Solved(plane(Vector3::new(0.0, 0.0, 1.0)));
    assert!(crosses(&flat, &along_u, 0.0, 1.0));
}

#[test]
fn a_fit_resolves_a_ridge_narrower_than_its_samples() {
    use crate::xt::emitted::fit::{fit_curve, FIT_TOLERANCE_MM};
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let surface = ridged();
    let pcurve = line(Point2::new(0.0, 0.5), Point2::new(1.0, 0.0));
    let on_support = |t: f64| super::point_at(&ctx, &surface, &pcurve, t);
    let worst = |nurbs: cadmpeg_ir::geometry::nurbs::NurbsCurve| {
        let fitted = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
        (0..=20_011)
            .map(|i| f64::from(i) / 20_011.0)
            .map(|t| {
                crate::xt::emitted::evaluate::finite(cadmpeg_ir::eval::decode::curve_point(
                    &ctx, &fitted, t,
                ))
                .unwrap()
                .unwrap()
                .get()
                .distance(on_support(t).unwrap().unwrap())
            })
            .fold(0.0, f64::max)
    };
    let resolved = fit_curve(on_support, [0.0, 1.0], &[], |low, high| {
        super::crosses_one_knot_line(&ctx, &surface, &pcurve, low, high)
    })
    .unwrap()
    .unwrap();
    let departure = worst(resolved);
    assert!(departure <= FIT_TOLERANCE_MM, "{departure}");
    let sampled = fit_curve(on_support, [0.0, 1.0], &[], |_, _| {
        Ok::<bool, cadmpeg_core::CodecError>(true)
    })
    .unwrap()
    .unwrap();
    assert!(worst(sampled) > 1.0e-3);
}

#[test]
fn the_pieces_of_a_periodic_section_go_on_past_its_seam() {
    let knots = [0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0];
    let within = |values| super::within_two_pieces_of_turns(&knots, [0.0, 1.0], values);
    assert!(within([0.8, 0.9, 1.1]));
    assert!(within([1.3, 1.4, 1.6]));
    assert!(within([-0.1, 0.0, 0.1]));
    assert!(!within([0.6, 0.8, 1.1]));
    assert!(!within([1.0, 1.5, 2.0]));
    assert!(!within([0.1, 1.1, 2.1]));
    assert!(!within([0.1, 0.6, 1.1]));
}

#[test]
fn a_repeated_knot_parts_two_pieces_once() {
    let knots = [0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 3.0, 3.0];
    let within = |values| super::within_two_pieces(&knots, values);
    assert!(within([0.2, 0.5, 1.5]));
    assert!(within([1.0, 1.5, 2.0]));
    assert!(!within([0.9, 1.5, 2.0]));
    assert!(!within([2.5, 1.5, 0.5]));
}
