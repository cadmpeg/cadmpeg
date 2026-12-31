use crate::test_support::circle_geometry;
use crate::test_support::cylinder_geometry;
use crate::test_support::model_surface;
use crate::test_support::plane_geometry;
use crate::test_support::sphere_geometry;
use crate::test_support::torus_geometry;

use super::{
    solve_pcurve_vertex_domains, solve_pcurve_vertex_domains_with_authoritative_points,
    ContradictedVertex,
};
use crate::decode::analytic::pcurve_geometry::{
    pieces_between_poles, planar_curve_pcurve, revolved_curve_pcurve,
};
use crate::decode::analytic::pcurves::{
    directed_pcurve_points, linear_pcurve_carrier, mapped_pcurve_endpoints,
    unique_oriented_native_pcurve, OrientedNativePcurve,
};
use crate::lane_refusal::LaneRefusals;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    nurbs::NurbsCurve, pcurve::PcurveGeometry, CurveGeometry, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use std::collections::BTreeMap;

const EPS_LATITUDE_RADIUS: f64 = 1.0e-12;

#[track_caller]
fn line_pcurve_frame(pcurve: &PcurveGeometry) -> (Point2, Point2) {
    let PcurveGeometry::Line(line) = pcurve else {
        panic!("line pcurve: {pcurve:#?}");
    };
    (*line.origin().as_raw(), *line.direction().as_raw())
}

#[test]
fn reconciles_pcurve_endpoints_across_evaluable_face_charts() {
    let mut ir = CadIr::empty();
    for (id, normal, u_axis) in [
        (1, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        (2, [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
    ] {
        ir.geometry.surfaces.push(model_surface(
            id,
            SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::from(normal),
                    Vector3::from(u_axis),
                )
                .expect("valid PlaneSurface fixture"),
            ),
        ));
    }
    assert_eq!(
        mapped_pcurve_endpoints(
            &ir,
            [1, 2],
            [[[1.0, 2.0], [3.0, 4.0]], [[2.0, 1.0], [4.0, 3.0]]],
        )
        .expect("evaluator allocation succeeds"),
        Some([[1.0, 2.0, 0.0], [3.0, 4.0, 0.0]])
    );
    assert!(mapped_pcurve_endpoints(
        &ir,
        [1, 2],
        [[[1.0, 2.0], [3.0, 4.0]], [[2.0, 1.0], [5.0, 3.0]]],
    )
    .expect("evaluator allocation succeeds")
    .is_none());
}

#[test]
fn maps_linear_pcurves_to_exact_analytic_carriers() {
    let plane = SurfaceGeometry::Solved(plane_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    let cylinder = SurfaceGeometry::Solved(cylinder_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
    ));
    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            0.5,
            0.25,
        )
        .expect("valid ConeSurface fixture"),
    ));
    let sphere = SurfaceGeometry::Solved(sphere_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
    ));

    let carrier = |surface: &SurfaceGeometry, endpoints| {
        let Some(CurveGeometry::Solved(curve)) = linear_pcurve_carrier(surface, endpoints) else {
            return None;
        };
        Some(curve)
    };
    let radius = |surface: &SurfaceGeometry, endpoints| match carrier(surface, endpoints) {
        Some(SolvedCurveGeometry::Circle(circle)) => circle.radius().get(),
        other => panic!("circle carrier: {other:?}"),
    };
    let line = |surface: &SurfaceGeometry, endpoints| match carrier(surface, endpoints) {
        Some(SolvedCurveGeometry::Line(line)) => line,
        other => panic!("line carrier: {other:?}"),
    };

    let diagonal = line(&plane, [[1.0, 2.0], [3.0, 4.0]]);
    assert_eq!(diagonal.origin().get(), Point3::new(1.0, 2.0, 0.0));
    let axis = Vector3::new(0.0, 0.0, 1.0);
    for endpoints in [[[1.0, 2.0], [1.0, 4.0]], [[1.0, 2.0], [1.0, -4.0]]] {
        let ruling = line(&cylinder, endpoints);
        assert_eq!(ruling.origin().z, 2.0);
        assert_eq!(*ruling.direction().as_raw(), axis);
        let ruling = line(&cone, endpoints);
        assert_eq!(ruling.origin().z, 2.0);
        assert!(ruling.direction().as_raw().dot(axis) > 0.0);
    }
    assert_eq!(radius(&cylinder, [[1.0, 2.0], [2.0, 2.0]]), 2.0);
    assert_eq!(radius(&cylinder, [[1.0, 2.0], [2.0, 2.0 + 1.0e-12]]), 2.0);
    assert!(matches!(
        carrier(&cone, [[1.0, 2.0], [2.0, 2.0]]),
        Some(SolvedCurveGeometry::Ellipse(ellipse))
            if ellipse.major_radius().get() > ellipse.minor_radius().get()
    ));
    assert!(carrier(&cylinder, [[1.0, 2.0], [2.0, 4.0]]).is_none());
    assert_eq!(radius(&sphere, [[1.0, 2.0], [1.0, 4.0]]), 2.0);
    let latitude = radius(&sphere, [[1.0, 0.25], [2.0, 0.25]]);
    assert!((latitude - 2.0 * 0.25_f64.cos()).abs() <= EPS_LATITUDE_RADIUS);

    let torus = SurfaceGeometry::Solved(torus_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        3.0,
        1.0,
    ));
    assert_eq!(radius(&torus, [[0.5, 0.0], [0.5, 1.0]]), 1.0);
    assert_eq!(radius(&torus, [[0.5, 0.0], [1.0, 0.0]]), 4.0);
}

#[test]
fn propagates_unique_pcurve_endpoints_through_a_vertex_component() {
    let a = [1.0, 0.0, 0.0];
    let b = [2.0, 0.0, 0.0];
    let c = [3.0, 0.0, 0.0];
    let constraints = [([1, 2], [a, b]), ([2, 3], [c, b])];
    assert_eq!(
        solve_pcurve_vertex_domains(
            &constraints,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
        ),
        BTreeMap::from([(1, a), (2, b), (3, c)])
    );
    assert!(solve_pcurve_vertex_domains(
        &constraints[..1],
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
    .is_empty());
    assert!(solve_pcurve_vertex_domains(
        &constraints,
        &BTreeMap::from([(2, [9.0, 0.0, 0.0])]),
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
    .is_empty());

    let line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::from(a),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .expect("valid LineCurve fixture"),
    ));
    assert_eq!(
        solve_pcurve_vertex_domains(
            &constraints[..1],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::from([(1, vec![&line])]),
        ),
        BTreeMap::from([(1, a), (2, b)])
    );

    let analytic_domains = BTreeMap::from([(1, vec![a, c])]);
    assert!(solve_pcurve_vertex_domains(
        &[],
        &BTreeMap::new(),
        &analytic_domains,
        &BTreeMap::new(),
    )
    .is_empty());
    assert_eq!(
        solve_pcurve_vertex_domains(
            &constraints[..1],
            &BTreeMap::new(),
            &analytic_domains,
            &BTreeMap::new(),
        ),
        BTreeMap::from([(1, a), (2, b)])
    );
}

#[test]
fn a_contradicted_vertex_leaves_its_neighbors_solved() {
    let a = [1.0, 0.0, 0.0];
    let b = [2.0, 0.0, 0.0];
    let c = [3.0, 0.0, 0.0];
    let elsewhere = [9.0, 0.0, 0.0];
    let constraints = [([1, 2], [a, b]), ([2, 3], [b, c]), ([3, 4], [elsewhere, a])];
    let fixed = BTreeMap::from([(1, a), (2, b), (4, a)]);
    let solved = |contradicted| {
        solve_pcurve_vertex_domains_with_authoritative_points(
            &constraints,
            &fixed,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            contradicted,
        )
    };
    assert_eq!(
        solved(ContradictedVertex::StaysApart),
        BTreeMap::from([(1, a), (2, b), (4, a)])
    );
    assert!(solved(ContradictedVertex::OpensNeighbors).is_empty());
}

#[test]
fn stored_endpoint_within_sample_precision_survives_analytic_domain() {
    let witness = [1.0, 0.0, 0.0];
    let adjacent = [2.0, 0.0, 0.0];
    let constraints = [([1, 2], [witness, adjacent])];
    let near = BTreeMap::from([(1, vec![[1.0 + 5.0e-8, 0.0, 0.0]])]);
    assert_eq!(
        solve_pcurve_vertex_domains(&constraints, &BTreeMap::new(), &near, &BTreeMap::new(),),
        BTreeMap::from([(1, witness), (2, adjacent)])
    );
    let far = BTreeMap::from([(1, vec![[1.0 + 1.0e-4, 0.0, 0.0]])]);
    assert!(
        solve_pcurve_vertex_domains(&constraints, &BTreeMap::new(), &far, &BTreeMap::new(),)
            .is_empty()
    );
}

#[test]
fn authoritative_native_endpoint_survives_conflicting_inferred_domain() {
    let witness = [1.0, 0.0, 0.0];
    let adjacent = [2.0, 0.0, 0.0];
    let inferred = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(9.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid LineCurve fixture"),
    ));
    let constraints = [([1, 2], [witness, adjacent])];
    let analytic_domains = BTreeMap::from([(1, vec![[9.0, 0.0, 0.0]])]);
    let incident_curves = BTreeMap::from([(1, vec![&inferred])]);

    assert!(solve_pcurve_vertex_domains(
        &constraints,
        &BTreeMap::new(),
        &analytic_domains,
        &incident_curves,
    )
    .is_empty());
    assert_eq!(
        solve_pcurve_vertex_domains_with_authoritative_points(
            &constraints,
            &BTreeMap::from([(1, witness), (2, adjacent)]),
            &analytic_domains,
            &incident_curves,
            &BTreeMap::from([(1, witness)]),
            ContradictedVertex::OpensNeighbors,
        ),
        BTreeMap::from([(1, witness), (2, adjacent)])
    );
}

#[test]
fn pcurve_direction_flags_assign_endpoint_order() {
    let points = [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]];
    assert_eq!(directed_pcurve_points([0x01, 0xf6], points), Some(points));
    assert_eq!(
        directed_pcurve_points([0xf6, 0x01], points),
        Some([points[1], points[0]])
    );
    assert_eq!(directed_pcurve_points([0x01, 0x01], points), None);
}

fn plane() -> SurfaceGeometry {
    SurfaceGeometry::Solved(plane_geometry(
        [0.0, 0.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ))
}

#[track_caller]
fn tagged_pcurve(surface: &SurfaceGeometry, curve: &CurveGeometry, tag: &str) -> PcurveGeometry {
    let (pcurve, construction) = revolved_curve_pcurve(surface, curve, 0.0).expect(tag);
    assert_eq!(construction, tag);
    pcurve
}

fn assert_pcurve_matches_curve(
    surface: &SurfaceGeometry,
    curve: &CurveGeometry,
    pcurve: &PcurveGeometry,
    parameters: &[f64],
) {
    for parameter in parameters {
        let uv = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            pcurve,
            *parameter,
        )
        .expect("pcurve point");
        let mapped = cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            surface,
            uv.u,
            uv.v,
        )
        .expect("surface point");
        let expected = cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            curve,
            *parameter,
        )
        .expect("curve point");
        assert!((mapped.x - expected.x).abs() <= 1.0e-10);
        assert!((mapped.y - expected.y).abs() <= 1.0e-10);
        assert!((mapped.z - expected.z).abs() <= 1.0e-10);
    }
}

#[test]
fn reconciles_agreeing_source_forms_and_rejects_competing_paths() {
    let evaluation_arena = cadmpeg_core::decode::DecodeArena::new();
    let evaluation_policy = cadmpeg_core::decode::DecodePolicy::service();
    let (evaluation_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &evaluation_arena,
        &evaluation_policy,
    )
    .expect("evaluation root");

    let traversal = [[2.0, 4.0, 3.0], [5.0, 7.0, 3.0]];
    let endpoints = [[2.0, 4.0], [5.0, 7.0]];
    assert_eq!(
        unique_oriented_native_pcurve(
            &evaluation_ctx,
            &plane(),
            &[(endpoints, 20), ([endpoints[1], endpoints[0]], 10)],
            traversal,
        )
        .expect("compute the unique oriented native pcurve"),
        Some(OrientedNativePcurve {
            endpoints,
            offset: 10,
        })
    );
    assert_eq!(
        unique_oriented_native_pcurve(
            &evaluation_ctx,
            &plane(),
            &[(endpoints, 20), ([[2.0, 4.0], [5.0, 8.0]], 10)],
            traversal,
        )
        .expect("compute the unique oriented native pcurve"),
        Some(OrientedNativePcurve {
            endpoints,
            offset: 20,
        })
    );

    let cylinder = SurfaceGeometry::Solved(cylinder_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        1.0,
    ));
    assert_eq!(
        unique_oriented_native_pcurve(
            &evaluation_ctx,
            &cylinder,
            &[
                ([[0.0, 0.0], [std::f64::consts::FRAC_PI_2, 0.0]], 10),
                (
                    [
                        [std::f64::consts::TAU, 0.0],
                        [std::f64::consts::TAU + std::f64::consts::FRAC_PI_2, 0.0],
                    ],
                    20,
                ),
            ],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        )
        .expect("compute the unique oriented native pcurve"),
        None
    );
}

#[test]
fn projects_exact_planar_carriers_without_changing_parameters() {
    let circle = CurveGeometry::Solved(circle_geometry(
        [2.0, 4.0, 3.0],
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0],
        2.0,
    ));
    assert!(
        matches!(planar_curve_pcurve(&plane(), &circle, &"circle fixture", &mut LaneRefusals::new()), Some(PcurveGeometry::Circle(circle_pcurve))
                if {
                    let center = circle_pcurve.center();
        let x_axis = circle_pcurve.x_axis();
        let y_axis = circle_pcurve.y_axis();
        let radius = circle_pcurve.radius();
                    *center == Point2::new(2.0, 4.0)
                        && *x_axis == Point2::new(0.0, 1.0)
                        && *y_axis == Point2::new(-1.0, 0.0)
                        && radius.get() == 2.0
                })
    );

    let nurbs = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![2.0, 2.0, 5.0, 5.0],
            vec![Point3::new(2.0, 4.0, 3.0), Point3::new(5.0, 7.0, 3.0)],
            Some(vec![2.0, 1.0]),
            false,
        )
        .expect("valid planar NURBS"),
    ));
    assert!(matches!(
        planar_curve_pcurve(&plane(), &nurbs, &"nurbs fixture", &mut LaneRefusals::new()),
        Some(PcurveGeometry::Nurbs { nurbs })
            if nurbs.degree() == 1
                && nurbs.knots().as_slice() == [2.0, 2.0, 5.0, 5.0]
                && nurbs.control_points()
                    == [Point2::new(2.0, 4.0), Point2::new(5.0, 7.0)]
                && nurbs.pole_rows().weights() == Some(vec![2.0, 1.0])
                && !nurbs.periodic()
    ));

    let off_plane = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 0.0, 3.1),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid LineCurve fixture"),
    ));
    assert!(planar_curve_pcurve(
        &plane(),
        &off_plane,
        &"off-plane fixture",
        &mut LaneRefusals::new()
    )
    .is_none());
}

#[test]
fn projects_a_coaxial_cylinder_circle_with_its_native_angle() {
    let surface = SurfaceGeometry::Solved(cylinder_geometry(
        [1.0, 2.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
    ));
    let circle = CurveGeometry::Solved(circle_geometry(
        [1.0, 2.0, 8.0],
        [0.0, 0.0, -1.0],
        [0.0, 1.0, 0.0],
        2.0,
    ));
    let pcurve = tagged_pcurve(&surface, &circle, "projected_parallel_conic_pcurve");
    let (origin, direction) = line_pcurve_frame(&pcurve);
    assert!((origin.u - std::f64::consts::FRAC_PI_2).abs() <= 1.0e-12);
    assert!((origin.v - 5.0).abs() <= 1.0e-12);
    assert_eq!(direction, Point2::new(-1.0, 0.0));
    assert_pcurve_matches_curve(&surface, &circle, &pcurve, &[-2.0, 0.0, 1.25, 4.0]);

    let off_axis = CurveGeometry::Solved(circle_geometry(
        [1.1, 2.0, 8.0],
        [0.0, 0.0, -1.0],
        [0.0, 1.0, 0.0],
        2.0,
    ));
    assert!(revolved_curve_pcurve(&surface, &off_axis, 0.0).is_none());
}

#[test]
fn projects_cone_parallel_conics_on_either_side_of_the_apex() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("valid ConeSurface fixture"),
    ));
    for (height, radius, expected_phase) in [(3.0, 5.0, 0.0), (-3.0, 1.0, std::f64::consts::PI)] {
        let circle = CurveGeometry::Solved(circle_geometry(
            [0.0, 0.0, height],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            radius,
        ));
        let pcurve = tagged_pcurve(&surface, &circle, "projected_parallel_conic_pcurve");
        let (origin, direction) = line_pcurve_frame(&pcurve);
        assert!((origin.u - expected_phase).sin().abs() <= 1.0e-12);
        assert!(((origin.u - expected_phase).cos() - 1.0).abs() <= 1.0e-12);
        assert!((origin.v - height).abs() <= 1.0e-12);
        assert_eq!(direction, Point2::new(1.0, 0.0));
        assert_pcurve_matches_curve(&surface, &circle, &pcurve, &[-1.0, 0.0, 2.0]);
    }

    let elliptical = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            0.5,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("valid ConeSurface fixture"),
    ));
    let circle = CurveGeometry::Solved(circle_geometry(
        [0.0, 0.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        5.0,
    ));
    assert!(revolved_curve_pcurve(&elliptical, &circle, 0.0).is_none());
    for (height, major_radius, minor_radius, expected_phase) in
        [(3.0, 5.0, 2.5, 0.0), (-3.0, 1.0, 0.5, std::f64::consts::PI)]
    {
        let ellipse = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
            cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
                Point3::new(0.0, 0.0, height),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                major_radius,
                minor_radius,
            )
            .expect("valid EllipseCurve fixture"),
        ));
        let pcurve = tagged_pcurve(&elliptical, &ellipse, "projected_parallel_conic_pcurve");
        let (origin, direction) = line_pcurve_frame(&pcurve);
        assert!((origin.u - expected_phase).sin().abs() <= 1.0e-12);
        assert!(((origin.u - expected_phase).cos() - 1.0).abs() <= 1.0e-12);
        assert!((origin.v - height).abs() <= 1.0e-12);
        assert_eq!(direction, Point2::new(1.0, 0.0));
        assert_pcurve_matches_curve(&elliptical, &ellipse, &pcurve, &[-1.0, 0.0, 2.0]);
    }
}

#[test]
fn projects_sphere_latitude_circles_to_the_canonical_polar_chart() {
    let surface = SurfaceGeometry::Solved(sphere_geometry(
        [1.0, 2.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        5.0,
    ));
    for axial in [-3.0, 3.0] {
        let circle = CurveGeometry::Solved(circle_geometry(
            [1.0, 2.0, 3.0 + axial],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
            4.0,
        ));
        let pcurve = tagged_pcurve(&surface, &circle, "projected_parallel_conic_pcurve");
        let (origin, direction) = line_pcurve_frame(&pcurve);
        assert!((origin.u - std::f64::consts::FRAC_PI_2).abs() <= 1.0e-12);
        assert!((origin.v - axial.atan2(4.0)).abs() <= 1.0e-12);
        assert_eq!(direction, Point2::new(1.0, 0.0));
        assert_pcurve_matches_curve(&surface, &circle, &pcurve, &[-1.0, 0.0, 2.0]);
    }

    let invalid_circle = CurveGeometry::Solved(circle_geometry(
        [1.0, 2.0, 6.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        4.1,
    ));
    assert!(revolved_curve_pcurve(&surface, &invalid_circle, 0.0).is_none());
}

#[test]
fn projects_torus_parallel_circles_with_signed_ring_branches() {
    for (major_radius, minor_radius, polar, circle_radius, expected_phase) in [
        (4.0, 1.0, std::f64::consts::FRAC_PI_2, 4.0, 0.0),
        (1.0, 2.0, std::f64::consts::PI, 1.0, std::f64::consts::PI),
    ] {
        let surface = SurfaceGeometry::Solved(torus_geometry(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            major_radius,
            minor_radius,
        ));
        let circle = CurveGeometry::Solved(circle_geometry(
            [0.0, 0.0, minor_radius * polar.sin()],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            circle_radius,
        ));
        let pcurve = tagged_pcurve(&surface, &circle, "projected_parallel_conic_pcurve");
        let (origin, direction) = line_pcurve_frame(&pcurve);
        assert!((origin.u - expected_phase).sin().abs() <= 1.0e-12);
        assert!(((origin.u - expected_phase).cos() - 1.0).abs() <= 1.0e-12);
        assert!((origin.v - polar).sin().abs() <= 1.0e-12);
        assert!(((origin.v - polar).cos() - 1.0).abs() <= 1.0e-12);
        assert_eq!(direction, Point2::new(1.0, 0.0));
        assert_pcurve_matches_curve(&surface, &circle, &pcurve, &[-1.0, 0.0, 2.0]);
    }
}

#[test]
fn projects_torus_meridian_circles_with_native_angle_phase() {
    let surface = SurfaceGeometry::Solved(torus_geometry(
        [1.0, 2.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        4.0,
        1.5,
    ));
    let circle = CurveGeometry::Solved(circle_geometry(
        [1.0, 6.0, 3.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        1.5,
    ));
    let pcurve = tagged_pcurve(&surface, &circle, "projected_meridian_pcurve");
    let (origin, direction) = line_pcurve_frame(&pcurve);
    assert!((origin.u - std::f64::consts::FRAC_PI_2).abs() <= 1.0e-12);
    assert!((origin.v - std::f64::consts::FRAC_PI_2).abs() <= 1.0e-12);
    assert_eq!(direction, Point2::new(0.0, 1.0));
    assert_pcurve_matches_curve(&surface, &circle, &pcurve, &[-1.0, 0.0, 2.0]);

    let displaced = CurveGeometry::Solved(circle_geometry(
        [1.1, 6.0, 3.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        1.5,
    ));
    assert!(revolved_curve_pcurve(&surface, &displaced, 0.0).is_none());
}

#[test]
fn projects_sphere_meridians_through_both_poles() {
    let surface = SurfaceGeometry::Solved(sphere_geometry(
        [1.0, 2.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        5.0,
    ));
    let circle = CurveGeometry::Solved(circle_geometry(
        [1.0, 2.0, 3.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        5.0,
    ));
    let pcurve = tagged_pcurve(&surface, &circle, "projected_meridian_pcurve");
    let (origin, direction) = line_pcurve_frame(&pcurve);
    assert!(origin.u.abs() <= 1.0e-12);
    assert!((origin.v - std::f64::consts::FRAC_PI_2).abs() <= 1.0e-12);
    assert_eq!(direction, Point2::new(0.0, -1.0));
    assert_pcurve_matches_curve(
        &surface,
        &circle,
        &pcurve,
        &[
            -std::f64::consts::PI,
            -std::f64::consts::FRAC_PI_2,
            0.0,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
        ],
    );

    let small_circle = CurveGeometry::Solved(circle_geometry(
        [1.0, 2.0, 3.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        4.0,
    ));
    assert!(revolved_curve_pcurve(&surface, &small_circle, 0.0).is_none());
}

#[test]
fn a_sphere_meridian_through_a_pole_keeps_its_latitude_within_the_poles() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let surface = SurfaceGeometry::Solved(sphere_geometry(
        [1.0, 2.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        5.0,
    ));
    let circle = CurveGeometry::Solved(circle_geometry(
        [1.0, 2.0, 3.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        5.0,
    ));
    for (range, ends) in [
        ([-1.0, 2.0], vec![-1.0, 0.0, 2.0]),
        ([0.0, 2.0 * PI], vec![0.0, PI, 2.0 * PI]),
        ([0.5, 2.5], vec![0.5, 2.5]),
        (
            [PI - 5.0e-10, PI + 5.0e-10],
            vec![PI - 5.0e-10, PI + 5.0e-10],
        ),
    ] {
        let middle = f64::midpoint(range[0], range[1]);
        let (pcurve, _) = revolved_curve_pcurve(&surface, &circle, middle).expect("meridian");
        let pieces = pieces_between_poles(&surface, pcurve, Some(range));
        assert_eq!(pieces.len(), ends.len() - 1, "{range:?}");
        for ((pcurve, piece), ends) in pieces.iter().zip(ends.windows(2)) {
            let piece = piece.expect("a piece has a range");
            for (parameter, expected) in piece.iter().zip(ends) {
                assert!((parameter - expected).abs() <= 1.0e-12);
            }
            let (origin, direction) = line_pcurve_frame(pcurve);
            for parameter in piece {
                let latitude = origin.v + parameter * direction.v;
                assert!(latitude.abs() <= FRAC_PI_2 + 1.0e-9, "{latitude}");
            }
            let middle = f64::midpoint(piece[0], piece[1]);
            assert_pcurve_matches_curve(&surface, &circle, pcurve, &[piece[0], middle, piece[1]]);
        }
    }
}

#[test]
fn projects_cylinder_and_cone_generators_with_native_line_parameters() {
    let cylinder = SurfaceGeometry::Solved(cylinder_geometry(
        [1.0, 2.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
    ));
    let cylinder_line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(1.0, 4.0, 8.0),
            Vector3::new(0.0, 0.0, -2.0)
                .unit()
                .expect("nonzero fixture direction"),
        )
        .expect("valid LineCurve fixture"),
    ));
    let pcurve = tagged_pcurve(
        &cylinder,
        &cylinder_line,
        "projected_ruled_generator_pcurve",
    );
    let (origin, direction) = line_pcurve_frame(&pcurve);
    assert!((origin.u - std::f64::consts::FRAC_PI_2).abs() <= 1.0e-12);
    assert!((origin.v - 5.0).abs() <= 1.0e-12);
    assert_eq!(direction, Point2::new(0.0, -1.0));
    assert_pcurve_matches_curve(&cylinder, &cylinder_line, &pcurve, &[-1.0, 0.0, 2.0]);
    let tiny_skew = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(1.0, 4.0, 8.0),
            Vector3::new(1e-13, 0.0, 1e-13)
                .unit()
                .expect("nonzero fixture direction"),
        )
        .expect("valid LineCurve fixture"),
    ));
    assert!(revolved_curve_pcurve(&cylinder, &tiny_skew, 0.0).is_none());

    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("valid ConeSurface fixture"),
    ));
    let cone_line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 5.0, 3.0),
            Vector3::new(0.0, 2.0, 2.0)
                .unit()
                .expect("nonzero fixture direction"),
        )
        .expect("valid LineCurve fixture"),
    ));
    let pcurve = tagged_pcurve(&cone, &cone_line, "projected_ruled_generator_pcurve");
    let (origin, direction) = line_pcurve_frame(&pcurve);
    assert!((origin.u - std::f64::consts::FRAC_PI_2).abs() <= 1.0e-12);
    assert!((origin.v - 3.0).abs() <= 1.0e-12);
    assert!(direction.u.abs() <= 1.0e-12);
    assert!((direction.v - std::f64::consts::FRAC_1_SQRT_2).abs() <= 1.0e-12);
    assert_pcurve_matches_curve(&cone, &cone_line, &pcurve, &[-1.0, 0.0, 2.0]);

    let elliptical_cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            0.5,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("valid ConeSurface fixture"),
    ));
    let root_half = std::f64::consts::FRAC_1_SQRT_2;
    let elliptical_generator = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(5.0 * root_half, 2.5 * root_half, 3.0),
            Vector3::new(2.0 * root_half, root_half, 2.0)
                .unit()
                .expect("nonzero fixture direction"),
        )
        .expect("valid LineCurve fixture"),
    ));
    let pcurve = tagged_pcurve(
        &elliptical_cone,
        &elliptical_generator,
        "projected_ruled_generator_pcurve",
    );
    let (origin, direction) = line_pcurve_frame(&pcurve);
    assert!((origin.u - std::f64::consts::FRAC_PI_4).abs() <= 1.0e-12);
    assert!((origin.v - 3.0).abs() <= 1.0e-12);
    assert!(direction.u.abs() <= 1.0e-12);
    assert!((direction.v - 2.0 / 6.5_f64.sqrt()).abs() <= 1.0e-12);
    assert_pcurve_matches_curve(
        &elliptical_cone,
        &elliptical_generator,
        &pcurve,
        &[-3.0, 0.0, 2.0],
    );

    let skew = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 5.0, 3.0),
            Vector3::new(0.1, 2.0, 2.0)
                .unit()
                .expect("nonzero fixture direction"),
        )
        .expect("valid LineCurve fixture"),
    ));
    assert!(revolved_curve_pcurve(&cone, &skew, 0.0).is_none());
}

fn plane_with_one_native_pcurve() -> (crate::container::ContainerScan<'static>, CadIr) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 7,
        faces: [std::num::NonZeroU32::new(10), None],
        face_0_endpoints: [[0.0, 0.0], [1.0, 0.0]],
        face_1_endpoints: [[0.0; 2]; 2],
        offset: 0,
    });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(model_surface(
        10,
        plane_geometry([0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ));
    (scan, ir)
}

/// Whether the native pcurve of plane 10 places its edge. A plane that refuses
/// it states one loss.
fn native_chart_is_admitted(
    scan: &crate::container::ContainerScan<'_>,
    ir: &CadIr,
    carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> bool {
    let losses = super::unresolved_pcurve_chart_losses(scan, carriers);
    let (evidence, _) = crate::decode::with_service_context(|ctx| {
        super::pcurve_edge_endpoint_evidence_with_carriers(
            ctx,
            scan,
            ir,
            &BTreeMap::new(),
            carriers,
        )
    })
    .expect("map the native chart");
    let admitted = evidence.contains_key(&7);
    assert_eq!(losses.len(), usize::from(!admitted));
    assert!(losses
        .iter()
        .all(|loss| loss.code == crate::loss::CreoLossCode::PcurveChartUnresolved.kind()));
    admitted
}

fn plane_10() -> cadmpeg_ir::ids::SurfaceId {
    cadmpeg_ir::ids::SurfaceId::compose(&crate::identity::VISIBGEOM_SURFACE, 10_u32)
}

#[test]
fn an_outline_plane_does_not_supply_a_native_parameter_chart() {
    let (mut scan, ir) = plane_with_one_native_pcurve();
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    scan.planes
        .outlines
        .push(crate::test_support::z_outline_plane(10, 2.0, 0));
    assert!(!native_chart_is_admitted(&scan, &ir, &carriers));
}

#[test]
fn a_complete_local_system_supplies_the_chart_that_positional_corners_do_not() {
    let (mut scan, ir) = plane_with_one_native_pcurve();
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    scan.planes
        .positional_frames
        .push(crate::test_support::z_outline_plane(10, 2.0, 0));
    assert!(!native_chart_is_admitted(&scan, &ir, &carriers));
    scan.planes
        .local_systems
        .push(crate::surface::PlaneLocalSystem {
            surface_id: 10,
            body: Vec::new(),
            slots: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0].map(Some),
            layout: Some(crate::scalar::PlaneSupportFrameLayout::CompactRotation),
            classification: crate::surface::LocalSystemClassification::Simple,
            row_offset: 0,
            offset: 0,
        });
    assert!(native_chart_is_admitted(&scan, &ir, &carriers));
}

#[test]
fn a_named_prototype_frame_supplies_the_chart_of_its_outline_plane() {
    let (mut scan, ir) = plane_with_one_native_pcurve();
    scan.planes
        .outlines
        .push(crate::test_support::z_outline_plane(10, 2.0, 0));
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    carriers.mark_prototype_plane(plane_10());
    assert!(native_chart_is_admitted(&scan, &ir, &carriers));
    let mut surface = ir.geometry.surfaces[0].clone();
    let geometry = surface.geometry.clone();
    crate::decode::with_service_context(|ctx| {
        carriers.replace_surface_geometry(ctx, &mut surface, geometry, "test_plane")
    })
    .expect("replaced plane geometry");
    assert!(!native_chart_is_admitted(&scan, &ir, &carriers));
}

#[test]
fn a_plane_placed_from_its_boundary_does_not_supply_a_native_parameter_chart() {
    let (scan, ir) = plane_with_one_native_pcurve();
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    assert!(native_chart_is_admitted(&scan, &ir, &carriers));
    carriers.mark_topology_bound_plane(plane_10());
    assert!(!native_chart_is_admitted(&scan, &ir, &carriers));
}
