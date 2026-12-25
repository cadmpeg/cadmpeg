// SPDX-License-Identifier: Apache-2.0
//! boundary cases tests.

use super::{
    e5_boundary_curve, e5_circle_carriers_have_same_ordered_sweep, equivalent_e5_curve_carriers,
    finite_pair, fixture_carrier, fixture_pcurve_on_surface, jet_pcurve, positive,
    quintic_jet_pcurve, rational_pcurve_arc, CurveGeometry, E5Pcurve, PcurveGeometry, PcurveNurbs,
    Point2, Point3, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry, Vector3,
    EPS_E5_DECODE_EXACT_GEOMETRY,
};

#[test]
fn e5_boundary_line_rejects_overflowing_uv_end() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("finite plane"),
    ));
    let native = E5Pcurve::Line {
        surface: 0,
        origin: finite_pair([f64::MAX, 0.0]),
        direction: finite_pair([f64::MAX * 0.5, 0.0]),
        range: finite_pair([0.0, 1.0]),
    };
    let pcurve = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(f64::MAX, 0.0),
            Point2::new(f64::MAX * 0.5, 0.0),
        )
        .expect("finite line pcurve"),
    );
    assert!(
        crate::test_support::with_service_context(|ctx| e5_boundary_curve(
            ctx,
            &fixture_carrier(&surface, finite_pair([1.0, 1.0])),
            &native,
            &pcurve,
            (
                [0.0, 1.0],
                [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)]
            ),
            &mut crate::nurbs::LaneRefusals::new()
        ))
        .expect("build the E5 boundary curve")
        .is_none()
    );
}

#[test]
fn e5_plane_boundary_line_keeps_finite_wide_parameter_endpoints() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("finite plane"),
    ));
    let direction = 1.0e-7;
    let range = [-f64::MAX, f64::MAX];
    let native = E5Pcurve::Line {
        surface: 0,
        origin: finite_pair([0.0, 0.0]),
        direction: finite_pair([direction, 0.0]),
        range: finite_pair(range),
    };
    let pcurve = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(direction, 0.0),
        )
        .expect("finite line pcurve"),
    );
    let bound = f64::MAX * direction;
    let (curve, curve_range) = crate::test_support::with_service_context(|ctx| {
        e5_boundary_curve(
            ctx,
            &fixture_carrier(&surface, finite_pair([1.0, 1.0])),
            &native,
            &pcurve,
            (
                range,
                [Point3::new(-bound, 0.0, 0.0), Point3::new(bound, 0.0, 0.0)],
            ),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("build the E5 boundary curve")
    .expect("finite line carrier across a wide parameter range");
    assert!(matches!(
        curve,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    ));
    assert_eq!(curve_range, [0.0, 2.0 * bound]);
}

#[test]
fn e5_boundary_line_normalizes_subnormal_chord() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let tiny = f64::from_bits(1);
    let native = E5Pcurve::Line {
        surface: 0,
        origin: finite_pair([0.0, 0.0]),
        direction: finite_pair([tiny, 0.0]),
        range: finite_pair([0.0, 1.0]),
    };
    let pcurve = PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
        )
        .expect("valid LinePcurve fixture"),
    );
    let (curve, range) = crate::test_support::with_service_context(|ctx| {
        e5_boundary_curve(
            ctx,
            &fixture_carrier(&surface, finite_pair([1.0, 1.0])),
            &native,
            &pcurve,
            (
                [0.0, tiny],
                [Point3::new(0.0, 0.0, 0.0), Point3::new(tiny, 0.0, 0.0)],
            ),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("build the E5 boundary curve")
    .expect("subnormal line chord");
    assert_eq!(range, [0.0, tiny]);
    assert!(
        matches!(curve, CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve))
        if {
            let direction = *line_curve.direction().as_raw();
            direction == Vector3::new(1.0, 0.0, 0.0)
        })
    );
}

#[test]
fn e5_plane_circle_boundary_lifts_to_world_circle_carrier() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let native = crate::families::e5::graph::E5Pcurve::Circle {
        surface: 0,
        center: finite_pair([4.0, 5.0]),
        arcs: [1, 1],
        radius: positive(2.0),
        range: finite_pair([0.0, std::f64::consts::PI]),
        tail: finite_pair([0.0, 0.0]),
    };
    let pcurve = rational_pcurve_arc(
        [4.0, 5.0],
        2.0,
        [0.0, std::f64::consts::FRAC_PI_2],
        &mut crate::nurbs::LaneRefusals::new(),
        "test record",
    )
    .expect("plane pcurve");
    let (curve, range) = crate::test_support::with_service_context(|ctx| {
        e5_boundary_curve(
            ctx,
            &fixture_carrier(&surface, finite_pair([1.0, 1.0])),
            &native,
            &pcurve,
            (
                [0.0, std::f64::consts::FRAC_PI_2],
                [Point3::new(7.0, 7.0, 3.0), Point3::new(5.0, 9.0, 3.0)],
            ),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("build the E5 boundary curve")
    .expect("plane boundary circle");
    assert_eq!(range, [0.0, std::f64::consts::FRAC_PI_2]);
    assert!(
        matches!(curve, CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))
                if {
                    let center = circle_curve.center().get();
        let axis = circle_curve.frame().axis().as_raw();
        let ref_direction = circle_curve.frame().reference().as_raw();
        let radius = circle_curve.radius().get();
                    center == Point3::new(5.0, 7.0, 3.0)
                        && *axis == Vector3::new(0.0, 0.0, 1.0)
                        && *ref_direction == Vector3::new(1.0, 0.0, 0.0)
                        && radius == 2.0
                })
    );

    let (curve, range) = crate::test_support::with_service_context(|ctx| {
        e5_boundary_curve(
            ctx,
            &fixture_carrier(&surface, finite_pair([-1.0, -1.0])),
            &native,
            &pcurve,
            (
                [0.0, std::f64::consts::FRAC_PI_2],
                [Point3::new(-5.0, -3.0, 3.0), Point3::new(-3.0, -5.0, 3.0)],
            ),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("build the E5 boundary curve")
    .expect("reflected plane boundary circle");
    assert_eq!(range, [0.0, std::f64::consts::FRAC_PI_2]);
    assert!(
        matches!(curve, CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))
                if {
                    let center = circle_curve.center().get();
        let axis = circle_curve.frame().axis().as_raw();
        let ref_direction = circle_curve.frame().reference().as_raw();
        let radius = circle_curve.radius().get();
                    center == Point3::new(-3.0, -3.0, 3.0)
                        && *axis == Vector3::new(0.0, 0.0, 1.0)
                        && *ref_direction == Vector3::new(-1.0, 0.0, 0.0)
                        && radius == 2.0
                })
    );
}

#[test]
fn e5_plane_jet_boundary_lifts_control_net_affinely() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let points = vec![[0.0, 0.0], [1.0, 2.0]];
    let first = vec![[1.0, 2.0], [1.0, 2.0]];
    let second = vec![[0.0, 0.0], [0.0, 0.0]];
    let native = jet_pcurve(
        0,
        vec![0.0, 1.0],
        vec![6, 6],
        points.clone(),
        first.clone(),
        second.clone(),
        [0.0, 1.0],
    );
    let pcurve = quintic_jet_pcurve(
        5,
        &[0.0, 1.0],
        &points,
        (&first, &second),
        &mut crate::nurbs::LaneRefusals::new(),
        "test record",
    )
    .expect("quintic pcurve");
    let (curve, range) = crate::test_support::with_service_context(|ctx| {
        e5_boundary_curve(
            ctx,
            &fixture_carrier(&surface, finite_pair([1.0, 1.0])),
            &native,
            &pcurve,
            (
                [0.0, 1.0],
                [Point3::new(1.0, 2.0, 3.0), Point3::new(2.0, 4.0, 3.0)],
            ),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("build the E5 boundary curve")
    .expect("plane jet curve");
    assert_eq!(range, [0.0, 1.0]);
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = curve else {
        panic!("expected NURBS curve");
    };
    assert_eq!(
        nurbs.pole_rows().raw_points().first(),
        Some(&Point3::new(1.0, 2.0, 3.0))
    );
    assert_eq!(
        nurbs.pole_rows().raw_points().last(),
        Some(&Point3::new(2.0, 4.0, 3.0))
    );
}

#[test]
fn e5_plane_jet_boundary_rejects_nonfinite_world_poles() {
    let large = f64::MAX * 0.75;
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(large, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let native = E5Pcurve::Jet {
        surface: 0,
        first_arc: 0,
        sites: Vec::new(),
        range: finite_pair([0.0, 1.0]),
    };
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(large, 0.0), Point2::new(large, 1.0)],
            None,
            false,
        )
        .expect("valid finite pcurve carrier"),
    };
    assert!(
        crate::test_support::with_service_context(|ctx| e5_boundary_curve(
            ctx,
            &fixture_carrier(&surface, finite_pair([1.0, 1.0])),
            &native,
            &pcurve,
            (
                [0.0, 1.0],
                [
                    Point3::new(f64::MAX, 0.0, 0.0),
                    Point3::new(f64::MAX, 1.0, 0.0)
                ]
            ),
            &mut crate::nurbs::LaneRefusals::new()
        ))
        .expect("build the E5 boundary curve")
        .is_none()
    );
}

#[test]
fn e5_intersection_requires_equivalent_two_sided_carriers() {
    let left = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
        )
        .expect("valid CircleCurve fixture"),
    ));
    let right = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
        )
        .expect("valid CircleCurve fixture"),
    ));
    assert!(equivalent_e5_curve_carriers(&left, &right));
    let reversed_axis = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
        )
        .expect("valid CircleCurve fixture"),
    ));
    assert!(!equivalent_e5_curve_carriers(&left, &reversed_axis));
    let shifted_reference = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
            4.0,
        )
        .expect("valid CircleCurve fixture"),
    ));
    assert!(!equivalent_e5_curve_carriers(&left, &shifted_reference));
    assert!(crate::test_support::with_service_context(|ctx| {
        e5_circle_carriers_have_same_ordered_sweep(
            ctx,
            &left,
            [0.0, std::f64::consts::PI],
            &shifted_reference,
            [-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2],
        )
    })
    .expect("check E5 circle carriers have same ordered sweep"));
    assert!(!crate::test_support::with_service_context(|ctx| {
        e5_circle_carriers_have_same_ordered_sweep(
            ctx,
            &left,
            [0.0, std::f64::consts::PI],
            &shifted_reference,
            [std::f64::consts::FRAC_PI_2, -std::f64::consts::FRAC_PI_2],
        )
    })
    .expect("check E5 circle carriers have same ordered sweep"));
    let displaced = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(1.0, 2.0, 3.01),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
        )
        .expect("valid CircleCurve fixture"),
    ));
    assert!(!equivalent_e5_curve_carriers(&left, &displaced));

    let line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid LineCurve fixture"),
    ));
    let parallel_line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid LineCurve fixture"),
    ));
    assert!(equivalent_e5_curve_carriers(&line, &parallel_line));
    let reversed_line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(-1.0, 0.0, 0.0),
        )
        .expect("valid LineCurve fixture"),
    ));
    assert!(!equivalent_e5_curve_carriers(&line, &reversed_line));
}

#[test]
fn e5_cone_jet_uses_the_carrier_chart_for_positions_and_derivatives() {
    let half_angle = std::f64::consts::FRAC_PI_4;
    let surface = crate::families::e5::records::E5Surface {
        pos: 0,
        record_id: 7,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
            cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
                1.0,
                half_angle,
            )
            .expect("valid ConeSurface fixture"),
        )),
        uv_scale: finite_pair([0.5, half_angle.cos() / 4.0]),
        procedure: None,
        assumed_form: false,
    };
    let pcurve = jet_pcurve(
        7,
        vec![0.0, 1.0],
        vec![6, 6],
        vec![[0.0, 4.0], [std::f64::consts::PI, 4.0]],
        vec![[std::f64::consts::PI, 4.0], [std::f64::consts::PI, 4.0]],
        vec![[0.0, 0.0], [0.0, 0.0]],
        [0.0, 1.0],
    );

    let (geometry, range, endpoints) =
        fixture_pcurve_on_surface(&pcurve, &surface, &mut crate::nurbs::LaneRefusals::new())
            .expect("normalized cone jet");
    assert_eq!(range, [0.0, 1.0]);
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        panic!("expected NURBS pcurve");
    };
    let control_points = nurbs.pole_rows().raw_points();
    assert_eq!(
        control_points.first(),
        Some(&Point2::new(0.0, half_angle.cos()))
    );
    assert_eq!(
        control_points.last(),
        Some(&Point2::new(std::f64::consts::FRAC_PI_2, half_angle.cos()))
    );
    let first_control = control_points.get(1).expect("first derivative control");
    assert!((first_control.u - std::f64::consts::PI / 10.0).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
    assert!((first_control.v - half_angle.cos() * 1.2).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
    let last_control = control_points.get(4).expect("last derivative control");
    assert!(
        (last_control.u - 2.0 * std::f64::consts::PI / 5.0).abs() < EPS_E5_DECODE_EXACT_GEOMETRY
    );
    assert!((last_control.v - half_angle.cos() * 0.8).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
    let expected = [
        Point3::new(
            2.0 + half_angle.tan() * half_angle.cos(),
            0.0,
            half_angle.cos(),
        ),
        Point3::new(
            0.0,
            2.0 + half_angle.tan() * half_angle.cos(),
            half_angle.cos(),
        ),
    ];
    assert!(endpoints[0].distance(expected[0]) < EPS_E5_DECODE_EXACT_GEOMETRY);
    assert!(endpoints[1].distance(expected[1]) < EPS_E5_DECODE_EXACT_GEOMETRY);
}

#[test]
fn e5_pcurve_on_surface_rejects_nonfinite_scaled_circle() {
    let surface = crate::families::e5::records::E5Surface {
        pos: 0,
        record_id: 7,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        uv_scale: finite_pair([f64::MAX, 1.0]),
        procedure: None,
        assumed_form: false,
    };
    let pcurve = crate::families::e5::graph::E5Pcurve::Circle {
        surface: 7,
        center: finite_pair([2.0, 0.0]),
        arcs: [1, 1],
        radius: positive(1.0),
        range: finite_pair([0.0, 1.0]),
        tail: finite_pair([0.0, 0.0]),
    };
    assert!(
        fixture_pcurve_on_surface(&pcurve, &surface, &mut crate::nurbs::LaneRefusals::new())
            .is_none()
    );
}

#[test]
fn e5_boundary_circle_rejects_nonfinite_center() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(f64::MAX, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let native = crate::families::e5::graph::E5Pcurve::Circle {
        surface: 0,
        center: finite_pair([f64::MAX, 0.0]),
        arcs: [1, 1],
        radius: positive(1.0),
        range: finite_pair([0.0, 1.0]),
        tail: finite_pair([0.0, 0.0]),
    };
    let pcurve = rational_pcurve_arc(
        [f64::MAX, 0.0],
        1.0,
        [0.0, 1.0],
        &mut crate::nurbs::LaneRefusals::new(),
        "test record",
    )
    .expect("finite native circle");
    assert!(
        crate::test_support::with_service_context(|ctx| e5_boundary_curve(
            ctx,
            &fixture_carrier(&surface, finite_pair([1.0, 1.0])),
            &native,
            &pcurve,
            (
                [0.0, 1.0],
                [
                    Point3::new(f64::MAX, 0.0, 0.0),
                    Point3::new(f64::MAX, 1.0, 0.0)
                ]
            ),
            &mut crate::nurbs::LaneRefusals::new()
        ))
        .expect("build the E5 boundary curve")
        .is_none()
    );
}

#[test]
fn e5_nonplanar_circle_scales_its_rational_uv_control_net() {
    let surface = crate::families::e5::records::E5Surface {
        pos: 0,
        record_id: 7,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
                2.0,
            )
            .expect("valid TorusSurface fixture"),
        )),
        uv_scale: finite_pair([0.2, 0.5]),
        procedure: None,
        assumed_form: false,
    };
    let pcurve = crate::families::e5::graph::E5Pcurve::Circle {
        surface: 7,
        center: finite_pair([10.0, 4.0]),
        arcs: [1, 1],
        radius: positive(2.0),
        range: finite_pair([0.0, std::f64::consts::PI]),
        tail: finite_pair([0.0, 0.0]),
    };
    let (geometry, range, endpoints) =
        fixture_pcurve_on_surface(&pcurve, &surface, &mut crate::nurbs::LaneRefusals::new())
            .expect("normalized torus circle");
    assert_eq!(range, [0.0, std::f64::consts::FRAC_PI_2]);
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        panic!("expected rational NURBS pcurve");
    };
    let control_points = nurbs.control_points();
    let first = control_points.first().expect("first control");
    let last = control_points.last().expect("last control");
    assert!(
        (first.u - 2.4).abs() < EPS_E5_DECODE_EXACT_GEOMETRY
            && (first.v - 2.0).abs() < EPS_E5_DECODE_EXACT_GEOMETRY
    );
    assert!(
        (last.u - 2.0).abs() < EPS_E5_DECODE_EXACT_GEOMETRY
            && (last.v - 3.0).abs() < EPS_E5_DECODE_EXACT_GEOMETRY
    );
    let expected = [Point2::new(2.4, 2.0), Point2::new(2.0, 3.0)].map(|uv| {
        cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &surface.geometry,
            uv.u,
            uv.v,
        )
        .expect("torus point")
        .get()
    });
    assert!(endpoints[0].distance(expected[0]) < EPS_E5_DECODE_EXACT_GEOMETRY);
    assert!(endpoints[1].distance(expected[1]) < EPS_E5_DECODE_EXACT_GEOMETRY);
}

#[test]
fn e5_sampled_inverse_is_not_farther_than_its_nearest_sample() {
    let surface = super::plane_surface();
    let pcurve = E5Pcurve::Nurbs {
        surface: 7,
        degree: 1,
        knots: vec![
            super::finite(0.0),
            super::finite(0.0),
            super::finite(0.427_415_083),
            super::finite(0.439_318_400_9),
            super::finite(0.713_047_158_1),
            super::finite(0.885_943_668_9),
            super::finite(0.888_836_142_5),
            super::finite(1.0),
            super::finite(1.0),
        ],
        control_points: vec![
            finite_pair([-0.572_457_802_7, 1.325_019_368_2]),
            finite_pair([1.056_328_213_9, 1.524_104_085_4]),
            finite_pair([0.817_587_836_7, -1.493_822_871_3]),
            finite_pair([1.102_071_506_1, -1.179_710_147_2]),
            finite_pair([0.818_100_982_9, -0.932_918_921]),
            finite_pair([0.997_274_380_3, -0.486_816_883]),
            finite_pair([-0.900_183_988_5, -1.344_784_610_5]),
        ],
        weights: None,
        range: finite_pair([0.0, 1.0]),
    };
    let point = Point3::new(0.967_063_793_262, -0.501_303_262_642, 0.0);
    let recovered = crate::test_support::with_service_context(|ctx| {
        super::super::e5_sampled_parameter_of_point(
            ctx,
            &pcurve,
            &surface,
            (point, super::super::E5_ENDPOINT_MATCH_TOLERANCE),
        )
    })
    .expect("invert the NURBS occurrence")
    .expect("in-tolerance grid parameter");
    let distance = |parameter| {
        crate::test_support::with_service_context(|ctx| {
            super::super::e5_lift_pcurve_at(ctx, &pcurve, &surface, parameter)
        })
        .expect("lift the parameter")
        .expect("finite lift")
        .distance(point)
    };
    assert!(distance(0.890_625) <= super::super::E5_ENDPOINT_MATCH_TOLERANCE);
    assert!(distance(recovered) <= distance(0.890_625));
}
