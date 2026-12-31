// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;

use super::{arc_distance, SweptCarrier};
use crate::test_support::test_b5::point;

const ALLOWANCE: f64 = 1.0e-9;

fn directrix() -> CurveId {
    CurveId::mint("catia:test:curve#0").expect("curve id")
}

fn holds(
    definition: ProceduralSurfaceDefinition,
    profile: SolvedCurveGeometry,
    points: &[(Point3, bool)],
) {
    let construction = ProceduralSurfaceId::mint("catia:test:construction#0").expect("surface id");
    let mut ir = CadIr::empty();
    ir.geometry
        .curves
        .push(Curve::new(directrix(), CurveGeometry::Solved(profile)));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        None,
    ));
    let geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    crate::test_support::with_service_context(|ctx| {
        let topology = crate::display_mesh::TopologyIndex::new(&ir);
        let carrier = SweptCarrier::new(ctx, &topology, &geometry)
            .expect("sample the carrier")
            .expect("swept carrier");
        let far = Point3::new(1.0e6, -2.0e6, 0.0);
        let distances = carrier
            .sections
            .iter()
            .map(|(_, section)| carrier.sweep.distance(section, far))
            .collect::<Vec<_>>();
        assert!(carrier
            .refined_minima(&distances, Some(ALLOWANCE))
            .is_empty());
        assert!(!carrier.refined_minima(&distances, None).is_empty());
        for (point, expected) in points {
            let held = carrier.holds(ctx, *point, ALLOWANCE);
            assert_eq!(held.expect("test the point"), *expected, "{point:?}");
            let distance = carrier.distance(ctx, *point).expect("measure the point");
            assert_eq!(distance <= ALLOWANCE, *expected, "{point:?}");
        }
    });
}

#[test]
fn an_extrusion_holds_the_points_of_its_translated_profile() {
    let circle = CircleCurve::try_new(
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    )
    .expect("circle");
    let sweep = LinearSweepSurfaceConstruction::try_new(directrix(), Vector3::new(0.0, 0.0, 1.0))
        .expect("sweep");
    let (sine, cosine) = 1.234_f64.sin_cos();
    let at = |radius: f64| Point3::new(1.0 + radius * cosine, 2.0 + radius * sine, -40.0);
    holds(
        ProceduralSurfaceDefinition::LinearSweep(sweep),
        SolvedCurveGeometry::Circle(circle),
        &[(at(2.0), true), (at(2.001), false), (at(1.999), false)],
    );
}

#[test]
fn an_extrusion_with_non_unit_direction_holds_its_translated_profile() {
    let circle = CircleCurve::try_new(
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    )
    .expect("circle");
    let sweep = LinearSweepSurfaceConstruction::try_new(directrix(), Vector3::new(0.0, 0.0, 2.0))
        .expect("sweep");
    let (sine, cosine) = 1.234_f64.sin_cos();
    let at = |radius: f64| Point3::new(1.0 + radius * cosine, 2.0 + radius * sine, -40.0);
    holds(
        ProceduralSurfaceDefinition::LinearSweep(sweep),
        SolvedCurveGeometry::Circle(circle),
        &[(at(2.0), true), (at(2.001), false), (at(1.999), false)],
    );
}

#[test]
fn a_revolution_holds_the_points_of_its_turned_profile() {
    let profile = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 1.0),
            Point3::new(2.0, 0.0, 2.0),
        ],
        None,
        false,
    )
    .expect("profile");
    let sweep = AxisRevolutionSurfaceConstruction::from_parts(
        directrix(),
        point([0.0, 0.0, 0.0]),
        UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("unit axis"),
    );
    let t = 0.3;
    let radius = 2.0 + 4.0 * t * (1.0 - t);
    let (sine, cosine) = 2.5_f64.sin_cos();
    let at = |radius: f64| Point3::new(radius * cosine, radius * sine, 2.0 * t);
    holds(
        ProceduralSurfaceDefinition::AxisRevolution(sweep),
        SolvedCurveGeometry::Nurbs(profile),
        &[(at(radius), true), (at(radius + 0.01), false)],
    );
}

#[test]
fn an_arc_measures_its_ends_outside_its_opening() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let arc = [
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(half, half, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ];
    for (point, distance) in [
        (Point3::new(3.0 * half, 3.0 * half, 0.0), 2.0),
        (Point3::new(half, half, 2.0), 2.0),
        (Point3::new(1.0, -1.0, 0.0), 1.0),
        (Point3::new(-1.0, 1.0, 0.0), 1.0),
    ] {
        assert!((arc_distance(arc, point) - distance).abs() < 1.0e-12);
    }
}

#[test]
fn an_offset_sweep_handles_self_intersection_and_endpoints() {
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    )
    .expect("circle");
    let line_motion = cadmpeg_ir::eval::swept::SweepMotion::Line(Vector3::new(0.0, 0.0, 1.0));
    let circle_profile = SolvedCurveGeometry::Circle(circle);
    crate::test_support::with_service_context(|ctx| {
        // Inward offset past center of curvature (R=2, offset=-3 -> offset radius 1).
        // At t=0, base=(2,0) is the farthest base point from (-1,0), so minimizing
        // unsigned base distance would pick t=pi (gap=2) instead of t=0 (gap=0).
        let offset_circle = SweptCarrier::from_profile(ctx, &circle_profile, line_motion, -3.0)
            .expect("sample offset circle")
            .expect("offset circle carrier");
        let on = Point3::new(-1.0, 0.0, 5.0);
        let off = Point3::new(-1.01, 0.0, 5.0);
        assert!(offset_circle.holds(ctx, on, ALLOWANCE).expect("on offset"));
        assert!(!offset_circle
            .holds(ctx, off, ALLOWANCE)
            .expect("off offset"));
        assert!((offset_circle.distance(ctx, off).expect("distance") - 0.01).abs() < 1.0e-6);

        let segment = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("segment");
        let seg_profile = SolvedCurveGeometry::Nurbs(segment);
        let offset_seg = SweptCarrier::from_profile(ctx, &seg_profile, line_motion, 2.0)
            .expect("sample offset segment")
            .expect("offset segment carrier");
        assert!(offset_seg
            .holds(ctx, Point3::new(0.5, -2.0, 4.0), ALLOWANCE)
            .expect("on segment offset"));
        let past_end = Point3::new(3.0, -2.0, 4.0);
        assert!(!offset_seg
            .holds(ctx, past_end, ALLOWANCE)
            .expect("past endpoint"));
        assert!((offset_seg.distance(ctx, past_end).expect("end distance") - 2.0).abs() < 1.0e-6);

        // Inward offset revolution past its axis (r=2, offset=-3 -> radius 1).
        let line = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 0.0, 1.0)],
            None,
            false,
        )
        .expect("line");
        let line_profile = SolvedCurveGeometry::Nurbs(line);
        let turn_motion = cadmpeg_ir::eval::swept::SweepMotion::Turn {
            origin: Point3::new(0.0, 0.0, 0.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        };
        let offset_rev = SweptCarrier::from_profile(ctx, &line_profile, turn_motion, -3.0)
            .expect("sample offset revolution")
            .expect("offset revolution carrier");
        let (sine, cosine) = 1.0_f64.sin_cos();
        assert!(offset_rev
            .holds(ctx, Point3::new(cosine, sine, 0.5), ALLOWANCE)
            .expect("on offset revolution"));
        assert!(
            (offset_rev
                .distance(ctx, Point3::new(2.0 * cosine, 2.0 * sine, 0.5))
                .expect("rev distance")
                - 1.0)
                .abs()
                < 1.0e-6
        );
    });
}

#[test]
fn an_arc_through_collinear_samples_is_measured_along_its_chord() {
    for scale in [1.0, 1.0e70] {
        let arc = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(scale, 1.0e-15 * scale, 0.0),
            Point3::new(2.0 * scale, 0.0, 0.0),
        ];
        let measured = arc_distance(arc, Point3::new(scale, scale, 0.0));
        assert!(
            (measured / scale - 1.0).abs() < 1.0e-12,
            "{scale}: {measured}"
        );
    }
}

#[test]
fn an_arc_of_an_extreme_radius_is_measured_from_its_circle() {
    let scale = 1.0e70;
    let half = std::f64::consts::FRAC_1_SQRT_2 * scale;
    let arc = [
        Point3::new(scale, 0.0, 0.0),
        Point3::new(half, half, 0.0),
        Point3::new(0.0, scale, 0.0),
    ];
    let measured = arc_distance(arc, Point3::new(3.0 * half, 3.0 * half, 0.0));
    assert!((measured / scale - 2.0).abs() < 1.0e-12, "{measured}");
}
