use crate::decode::analytic::edges::{
    direct_line_edge_carrier, full_periodic_conic_edge_parameter_range,
    full_periodic_nurbs_edge_parameter_range, line_edge_parameter_range,
    nonperiodic_conic_parameter, nonperiodic_nurbs_edge_parameters,
    orient_nonperiodic_conic_edge_carrier, orient_nonperiodic_nurbs_edge_carrier,
    orient_periodic_conic_edge_carrier, orient_periodic_conic_edge_carrier_within,
    periodic_conic_edge_parameter_range, periodic_conic_edge_parameter_range_containing,
};
use crate::decode::analytic::pcurves::{
    native_pcurve_midpoint, pcurve_backed_periodic_conic_parameter_range, ModelSurfacePositions,
    NativePcurveCandidates,
};
use crate::decode::surfaces::intersection_resolve::{
    curve_contains_points, resolve_curve_candidates,
};
use crate::decode::surfaces::transfer_curves::analytic_curve_branches;
use crate::decode::with_service_context;
use cadmpeg_ir::geometry::{
    nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;

fn circle() -> CurveGeometry {
    CurveGeometry::Solved(cadmpeg_test_support::model::xy_circle(2.0))
}

fn ellipse() -> CurveGeometry {
    CurveGeometry::Solved(cadmpeg_test_support::model::xy_ellipse(
        Point3::new(0.0, 0.0, 0.0),
        4.0,
        2.0,
    ))
}

fn parabola() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
        cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("valid ParabolaCurve fixture"),
    ))
}

fn hyperbola() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
        cadmpeg_ir::geometry::analytic::HyperbolaCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            2.0,
        )
        .expect("valid HyperbolaCurve fixture"),
    ))
}

fn evaluated(geometry: &CurveGeometry, parameter: f64) -> [f64; 3] {
    let point = cadmpeg_ir::eval::decode::curve_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        geometry,
        parameter,
    )
    .expect("conic point");
    [point.x, point.y, point.z]
}

fn nurbs_curve(
    degree: u32,
    knots: Vec<f64>,
    control_points: Vec<Point3>,
    weights: Option<Vec<f64>>,
    periodic: bool,
) -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(degree, knots, control_points, weights, periodic)
            .expect("cardinality-valid test curve"),
    ))
}

#[track_caller]
fn periodic_range(
    curve: &CurveGeometry,
    points: [[f64; 3]; 2],
    midpoint: [f64; 3],
) -> Option<[f64; 2]> {
    with_service_context(|ctx| periodic_conic_edge_parameter_range(ctx, curve, points, midpoint))
        .expect("find the periodic conic edge parameter range")
}

fn edge_parameters(geometry: &CurveGeometry, points: [[f64; 3]; 2]) -> Option<[f64; 2]> {
    with_service_context(|ctx| nonperiodic_nurbs_edge_parameters(ctx, geometry, points))
        .expect("find the parameters of the edge")
        .map(FiniteReal::raw_array)
}

fn unit_x_line() -> CurveGeometry {
    CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(2.0, 0.0, 0.0)
                .unit()
                .expect("nonzero fixture direction"),
        )
        .expect("valid LineCurve fixture"),
    ))
}

#[test]
fn a_line_keeps_its_parameters_unless_the_edge_runs_against_it() {
    let ends = [[-3.0, 2.0, 3.0], [7.0, 2.0, 3.0]];
    let mut line = unit_x_line();
    assert_eq!(
        line_edge_parameter_range(&mut line, ends),
        Some([-4.0, 6.0])
    );
    assert_eq!(line, unit_x_line());

    assert_eq!(
        line_edge_parameter_range(&mut line, [ends[1], ends[0]]),
        Some([0.0, 10.0])
    );
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(turned)) = line else {
        panic!("the edge stays on a line");
    };
    assert_eq!(turned.origin().get(), Point3::from(ends[1]));
    assert_eq!(turned.direction().as_raw().x, -1.0);
}

#[test]
fn withholds_parameters_for_points_off_the_line() {
    let mut line = unit_x_line();
    assert_eq!(
        line_edge_parameter_range(&mut line, [[7.0, 2.0, 3.0], [-3.0, 2.1, 3.0]]),
        None
    );
}

#[test]
fn full_nonperiodic_nurbs_recovers_its_intrinsic_domain() {
    let nurbs = nurbs_curve(
        2,
        vec![2.0, 2.0, 2.0, 5.0, 5.0, 5.0],
        vec![
            Point3::new(1.0, 2.0, 3.0),
            Point3::new(4.0, 7.0, 3.0),
            Point3::new(9.0, 8.0, 3.0),
        ],
        Some(vec![1.0, 0.5, 1.0]),
        false,
    );
    assert_eq!(
        edge_parameters(&nurbs, [[9.0, 8.0, 3.0], [1.0, 2.0, 3.0]]),
        Some([5.0, 2.0])
    );
    assert_eq!(
        edge_parameters(&nurbs, [[9.0, 8.0, 3.0], [1.0, 2.1, 3.0]]),
        None
    );
}

#[test]
fn orients_reversed_nonperiodic_nurbs_edges_with_increasing_ranges() {
    let mut nurbs = nurbs_curve(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)],
        Some(vec![2.0, 3.0]),
        false,
    );

    assert_eq!(
        with_service_context(|ctx| orient_nonperiodic_nurbs_edge_carrier(
            ctx,
            &mut nurbs,
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]
        ))
        .expect("orient nonperiodic NURBS edge carrier"),
        Some([0.0, 1.0])
    );
    assert_eq!(evaluated(&nurbs, 0.0), [0.0, 0.0, 0.0]);
    assert_eq!(evaluated(&nurbs, 1.0), [1.0, 0.0, 0.0]);
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = nurbs else {
        panic!("NURBS carrier");
    };
    assert_eq!(nurbs.pole_rows().weights(), Some(vec![3.0, 2.0]));
}

#[test]
fn degree_one_nurbs_recovers_unique_bounded_parameters() {
    let nurbs = nurbs_curve(
        1,
        vec![2.0, 2.0, 5.0, 9.0, 9.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(3.0, 0.0, 0.0),
            Point3::new(3.0, 4.0, 0.0),
        ],
        Some(vec![2.0, 1.0, 3.0]),
        false,
    );
    assert_eq!(
        edge_parameters(&nurbs, [[3.0, 3.0, 0.0], [1.0, 0.0, 0.0]]),
        Some([7.0, 3.5])
    );
    assert_eq!(
        edge_parameters(&nurbs, [[3.0, 3.0, 0.0], [1.0, 0.1, 0.0]]),
        None
    );

    let translated = nurbs_curve(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![
            Point3::new(100_000_000.0, 0.0, 0.0),
            Point3::new(100_000_004.0, 0.0, 0.0),
        ],
        None,
        false,
    );
    assert_eq!(
        edge_parameters(
            &translated,
            [[100_000_001.0, 0.01, 0.0], [100_000_003.0, 0.0, 0.0]]
        ),
        None
    );

    let self_intersecting = nurbs_curve(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 2.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ],
        None,
        false,
    );
    assert_eq!(
        edge_parameters(&self_intersecting, [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0]]),
        None
    );

    let constant_span = nurbs_curve(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
        ],
        None,
        false,
    );
    assert_eq!(
        edge_parameters(&constant_span, [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0]]),
        Some([1.0, 3.0])
    );
}

#[test]
fn periodic_nurbs_does_not_imply_a_full_edge_trim() {
    let nurbs = nurbs_curve(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        true,
    );
    assert_eq!(
        edge_parameters(&nurbs, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]),
        None
    );

    let closed = nurbs_curve(
        1,
        vec![2.0, 2.0, 4.0, 7.0, 9.0, 9.0],
        vec![
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(-1.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        ],
        None,
        true,
    );
    assert_eq!(
        with_service_context(|ctx| full_periodic_nurbs_edge_parameter_range(
            ctx,
            &closed,
            [1.0, 0.0, 0.0]
        ))
        .expect("compute the full periodic NURBS edge parameter range"),
        Some([2.0, 9.0])
    );
    assert_eq!(
        with_service_context(|ctx| full_periodic_nurbs_edge_parameter_range(
            ctx,
            &closed,
            [0.0, 1.0, 0.0]
        ))
        .expect("compute the full periodic NURBS edge parameter range"),
        None
    );
}

#[test]
fn pcurve_midpoint_selects_minor_major_and_full_circle_intervals() {
    let circle = circle();
    let points = [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
    let root_two = std::f64::consts::SQRT_2;
    assert_eq!(
        periodic_range(&circle, points, [root_two, root_two, 0.0]),
        Some([0.0, std::f64::consts::FRAC_PI_2])
    );
    assert_eq!(
        periodic_range(&circle, points, [-root_two, -root_two, 0.0]),
        Some([std::f64::consts::FRAC_PI_2, std::f64::consts::TAU])
    );
    assert_eq!(
        periodic_range(&circle, [points[0], points[0]], [-2.0, 0.0, 0.0]),
        Some([0.0, std::f64::consts::TAU])
    );
    assert_eq!(
        periodic_range(&circle, [points[0], points[0]], points[0]),
        None
    );
}

#[test]
fn conic_parameters_preserve_ellipse_axis_scales() {
    let ellipse = ellipse();
    let points = [[4.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
    let root_two = std::f64::consts::SQRT_2;
    assert!(curve_contains_points(&ellipse, points));
    assert!(!curve_contains_points(
        &ellipse,
        [points[0], [0.0, 4.0, 0.0]],
    ));
    assert_eq!(
        periodic_range(&ellipse, points, [2.0 * root_two, root_two, 0.0]),
        Some([0.0, std::f64::consts::FRAC_PI_2])
    );
    assert_eq!(
        periodic_range(&ellipse, points, [-2.0 * root_two, -root_two, 0.0]),
        Some([std::f64::consts::FRAC_PI_2, std::f64::consts::TAU])
    );
    assert_eq!(
        periodic_range(&ellipse, [points[0], points[0]], [-4.0, 0.0, 0.0]),
        Some([0.0, std::f64::consts::TAU])
    );
}

#[test]
fn closed_periodic_conic_uses_one_full_period_from_its_seam() {
    let circle = circle();
    let range = full_periodic_conic_edge_parameter_range(&circle, [0.0, 2.0, 0.0])
        .expect("full circle range");
    assert!((range[0] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    assert!((range[1] - (std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU)).abs() < 1.0e-12);

    let ellipse = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
            2.0,
        )
        .expect("valid EllipseCurve fixture"),
    ));
    assert_eq!(
        full_periodic_conic_edge_parameter_range(&ellipse, [4.0, 0.0, 0.0]),
        Some([0.0, std::f64::consts::TAU])
    );
    assert_eq!(
        full_periodic_conic_edge_parameter_range(&ellipse, [4.0, 0.1, 0.0]),
        None
    );
}

#[test]
fn nonperiodic_conics_recover_their_native_parameters() {
    let parabola = parabola();
    let parabola_points = [evaluated(&parabola, -2.0), evaluated(&parabola, 3.0)];
    let mut oriented = parabola.clone();
    assert_eq!(
        orient_nonperiodic_conic_edge_carrier(&mut oriented, parabola_points),
        Some([-2.0, 3.0])
    );
    assert_eq!(oriented, parabola);
    assert_eq!(
        nonperiodic_conic_parameter(&parabola, [1.0, 6.0, 3.0]),
        None
    );

    let hyperbola = hyperbola();
    let hyperbola_points = [evaluated(&hyperbola, -1.0), evaluated(&hyperbola, 2.0)];
    let range = orient_nonperiodic_conic_edge_carrier(&mut hyperbola.clone(), hyperbola_points)
        .expect("hyperbola range");
    assert!((range[0] + 1.0).abs() <= 1.0e-12);
    assert!((range[1] - 2.0).abs() <= 1.0e-12);
    assert_eq!(
        nonperiodic_conic_parameter(&hyperbola, [-2.0, 2.0, 3.0]),
        None
    );
}

#[test]
fn solved_endpoints_select_one_hyperbola_branch() {
    let hyperbola = CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
        cadmpeg_ir::geometry::analytic::HyperbolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            2.0,
        )
        .expect("valid HyperbolaCurve fixture"),
    ));
    let branches = { analytic_curve_branches(&hyperbola, "hyperbola") };
    let points = [
        evaluated(&branches[1].0, -1.0),
        evaluated(&branches[1].0, 2.0),
    ];
    let selected = resolve_curve_candidates(branches, Some(points)).expect("one branch");
    let CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(hyperbola_curve)) = selected.0 else {
        panic!("hyperbola branch");
    };
    let major_direction = *hyperbola_curve.frame().reference().as_raw();
    assert_eq!(major_direction, Vector3::new(-1.0, 0.0, 0.0));
}

#[test]
fn surface_pcurve_midpoint_retains_periodic_path() {
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    let midpoint = with_service_context(|ctx| {
        native_pcurve_midpoint(
            ctx,
            &cylinder,
            [[0.0, 0.0], [-3.0 * std::f64::consts::FRAC_PI_2, 0.0]],
            [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
        )
    })
    .expect("compute the native pcurve midpoint")
    .expect("periodic midpoint");
    assert!((midpoint[0] + std::f64::consts::SQRT_2).abs() <= 1.0e-12);
    assert!((midpoint[1] + std::f64::consts::SQRT_2).abs() <= 1.0e-12);
}

#[test]
fn adjacent_face_pcurves_must_select_the_same_circle_arc() {
    let surface_geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    let surfaces = [10, 11]
        .map(|face| {
            Surface::new(
                SurfaceId::mint(format!("creo:visibgeom:surface#{face}"))
                    .expect("identity grammar"),
                surface_geometry.clone(),
            )
        })
        .to_vec();
    let points = [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
    let mut candidates = NativePcurveCandidates::new();
    candidates.insert(
        (7, 10),
        vec![([[0.0, 0.0], [std::f64::consts::FRAC_PI_2, 0.0]], 10)],
    );
    candidates.insert(
        (7, 11),
        vec![([[0.0, 0.0], [std::f64::consts::FRAC_PI_2, 0.0]], 20)],
    );
    assert_eq!(
        with_service_context(|ctx| pcurve_backed_periodic_conic_parameter_range(
            ctx,
            &mut circle(),
            (7, [10, 11]),
            &candidates,
            (&surfaces, &ModelSurfacePositions::new(&surfaces)),
            points,
            &crate::decode::source_carriers::SourceUnitCarriers::default()
        ))
        .expect("compute the pcurve backed periodic conic parameter range"),
        Some([0.0, std::f64::consts::FRAC_PI_2])
    );

    let mut reversed = circle();
    let reversed_points = [points[1], points[0]];
    let range = with_service_context(|ctx| {
        pcurve_backed_periodic_conic_parameter_range(
            ctx,
            &mut reversed,
            (7, [10, 11]),
            &candidates,
            (&surfaces, &ModelSurfacePositions::new(&surfaces)),
            reversed_points,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("compute reversed range")
    .expect("pcurves establish an arc");
    assert!((0.0..std::f64::consts::TAU).contains(&range[0]));
    for (actual, expected) in range
        .into_iter()
        .map(|t| evaluated(&reversed, t))
        .zip(reversed_points)
    {
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1.0e-12);
        }
    }

    candidates.insert(
        (7, 11),
        vec![([[0.0, 0.0], [-3.0 * std::f64::consts::FRAC_PI_2, 0.0]], 20)],
    );
    assert_eq!(
        with_service_context(|ctx| pcurve_backed_periodic_conic_parameter_range(
            ctx,
            &mut circle(),
            (7, [10, 11]),
            &candidates,
            (&surfaces, &ModelSurfacePositions::new(&surfaces)),
            points,
            &crate::decode::source_carriers::SourceUnitCarriers::default()
        ))
        .expect("compute the pcurve backed periodic conic parameter range"),
        None
    );
}

fn assert_traverses(geometry: &CurveGeometry, range: [f64; 2], points: [[f64; 3]; 2]) {
    for (parameter, point) in range.into_iter().zip(points) {
        let evaluated = evaluated(geometry, parameter);
        assert!(
            evaluated
                .into_iter()
                .zip(point)
                .all(|(evaluated, point)| (evaluated - point).abs() <= 1.0e-12),
            "{evaluated:?} != {point:?}"
        );
    }
}

#[test]
fn a_decreasing_nonperiodic_edge_reverses_its_carrier() {
    let hyperbola = hyperbola();
    let points = [evaluated(&hyperbola, 2.0), evaluated(&hyperbola, -1.0)];
    let mut oriented = hyperbola.clone();
    let range = orient_nonperiodic_conic_edge_carrier(&mut oriented, points).expect("range");
    assert!(range[0] < range[1]);
    assert_traverses(&oriented, range, points);

    let parabola = parabola();
    let points = [evaluated(&parabola, 3.0), evaluated(&parabola, -2.0)];
    let mut oriented = parabola.clone();
    assert_eq!(
        orient_nonperiodic_conic_edge_carrier(&mut oriented, points),
        Some([-3.0, 2.0])
    );
    assert_traverses(&oriented, [-3.0, 2.0], points);
}

#[test]
fn a_periodic_arc_from_the_end_vertex_reverses_its_carrier() {
    let points = [[-2.0, 0.0, 0.0], [2.0, 0.0, 0.0]];
    let mut oriented = circle();
    let range = with_service_context(|ctx| {
        orient_periodic_conic_edge_carrier(ctx, &mut oriented, [0.0, std::f64::consts::PI], points)
    })
    .expect("orient the circle")
    .expect("range");
    assert_eq!(range, [std::f64::consts::PI, std::f64::consts::TAU]);
    assert_traverses(&oriented, range, points);
    let midpoint = evaluated(&oriented, f64::midpoint(range[0], range[1]));
    assert!((midpoint[1] - 2.0).abs() <= 1.0e-12);

    let below_seam = evaluated(&circle(), 6.0);
    let mut seam = circle();
    let range = with_service_context(|ctx| {
        orient_periodic_conic_edge_carrier(
            ctx,
            &mut seam,
            [6.0, std::f64::consts::TAU + 0.5],
            [evaluated(&circle(), 0.5), below_seam],
        )
    })
    .expect("orient the seam arc")
    .expect("range");
    assert!((0.0..std::f64::consts::TAU).contains(&range[0]));
    assert_traverses(&seam, range, [evaluated(&circle(), 0.5), below_seam]);

    let mut forward = circle();
    assert_eq!(
        with_service_context(|ctx| orient_periodic_conic_edge_carrier(
            ctx,
            &mut forward,
            [0.0, std::f64::consts::PI],
            [[2.0, 0.0, 0.0], [-2.0, 0.0, 0.0]]
        ))
        .expect("orient the circle"),
        Some([0.0, std::f64::consts::PI])
    );
    assert_eq!(forward, circle());
}

#[test]
fn a_periodic_arc_accepts_a_stored_sample_endpoint_within_its_tolerance() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("root");
    let mut points = [[-2.0, 0.0, 0.0], [2.0, 0.0, 0.0]];
    points[1][1] = 1.0e-7;
    let mut strict = circle();
    assert_eq!(
        orient_periodic_conic_edge_carrier(&ctx, &mut strict, [0.0, std::f64::consts::PI], points,)
            .expect("orient the circle"),
        None
    );
    let mut tolerant = circle();
    let range = orient_periodic_conic_edge_carrier_within(
        &ctx,
        &mut tolerant,
        [0.0, std::f64::consts::PI],
        points,
        1.0e-5,
    )
    .expect("orient the circle")
    .expect("range");
    assert_eq!(range, [std::f64::consts::PI, std::f64::consts::TAU]);
    let first = evaluated(&tolerant, range[0]);
    assert!(
        (first[0] - points[0][0]).abs() <= 1.0e-12 && (first[1] - points[0][1]).abs() <= 1.0e-12
    );
}

#[test]
fn a_periodic_ellipse_arc_is_selected_by_an_interior_stored_sample() {
    let geometry = ellipse();
    let top = evaluated(&geometry, std::f64::consts::FRAC_PI_2);
    let right = evaluated(&geometry, 0.0);
    let interior = evaluated(&geometry, 0.3);
    assert_eq!(
        periodic_conic_edge_parameter_range_containing(&geometry, [top, right], interior, 1.0e-5,),
        Some([0.0, std::f64::consts::FRAC_PI_2])
    );
    assert_eq!(
        periodic_conic_edge_parameter_range_containing(
            &geometry,
            [top, right],
            evaluated(&geometry, 4.0),
            1.0e-5,
        ),
        Some([std::f64::consts::FRAC_PI_2, std::f64::consts::TAU])
    );
    assert!(
        periodic_conic_edge_parameter_range_containing(&geometry, [top, right], top, 1.0e-5,)
            .is_none()
    );
    assert!(periodic_conic_edge_parameter_range_containing(
        &geometry,
        [top, right],
        [0.0, 2.5, 0.0],
        1.0e-5,
    )
    .is_none());
}

#[test]
fn an_endpoint_just_below_the_seam_starts_the_arc_at_zero() {
    let below_seam = [2.0, -1.0e-17, 0.0];
    assert_eq!(
        with_service_context(|ctx| periodic_conic_edge_parameter_range(
            ctx,
            &circle(),
            [below_seam, [0.0, 2.0, 0.0]],
            [std::f64::consts::SQRT_2, std::f64::consts::SQRT_2, 0.0]
        ))
        .expect("find the periodic conic edge parameter range"),
        Some([0.0, std::f64::consts::FRAC_PI_2])
    );
    assert_eq!(
        full_periodic_conic_edge_parameter_range(&circle(), below_seam),
        Some([0.0, std::f64::consts::TAU])
    );
}

#[test]
fn orients_reversed_nonperiodic_nurbs_edges_within_stored_sample_tolerance() {
    let mut nurbs = nurbs_curve(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ],
        None,
        false,
    );
    assert_eq!(
        with_service_context(|ctx| orient_nonperiodic_nurbs_edge_carrier(
            ctx,
            &mut nurbs,
            [[1.0e-6, 0.0, 0.0], [2.0 - 1.0e-6, 0.0, 0.0]]
        ))
        .expect("orient quadratic NURBS within stored-sample tolerance"),
        Some([0.0, 1.0])
    );
    assert_eq!(evaluated(&nurbs, 0.0), [0.0, 0.0, 0.0]);
    assert_eq!(evaluated(&nurbs, 1.0), [2.0, 0.0, 0.0]);

    assert_eq!(
        with_service_context(|ctx| orient_nonperiodic_nurbs_edge_carrier(
            ctx,
            &mut nurbs,
            [[0.0, 0.0, 0.0], [2.0, 0.1, 0.0]]
        ))
        .expect("refuse mismatched quadratic NURBS"),
        None
    );
}

#[test]
fn orients_subspan_on_degree_three_nonperiodic_nurbs_curve() {
    let mut nurbs = nurbs_curve(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(3.0, 2.0, 0.0),
            Point3::new(4.0, 0.0, 0.0),
        ],
        None,
        false,
    );
    let p_start = evaluated(&nurbs, 0.25);
    let p_end = evaluated(&nurbs, 0.75);
    let range = with_service_context(|ctx| {
        orient_nonperiodic_nurbs_edge_carrier(ctx, &mut nurbs, [p_start, p_end])
    })
    .expect("orient cubic NURBS subspan")
    .expect("subspan range");
    assert!((range[0] - 0.25).abs() < 1.0e-6);
    assert!((range[1] - 0.75).abs() < 1.0e-6);
}

#[test]
fn a_line_off_its_edge_vertices_still_runs_from_start_to_end() {
    let along_x = || {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("line"),
        ))
    };
    // The start lies 2e-5 off the line: no parameter range is exact.
    let backward = [[7.0, 2.00002, 3.0], [-3.0, 2.0, 3.0]];
    let forward = [backward[1], backward[0]];
    for (points, direction) in [(backward, -1.0), (forward, 1.0)] {
        let mut line = along_x();
        assert_eq!(line_edge_parameter_range(&mut line, points), None);
        direct_line_edge_carrier(&mut line, points);
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &line else {
            panic!("line carrier changed family");
        };
        assert_eq!(line.origin().get(), Point3::new(1.0, 2.0, 3.0));
        assert_eq!(
            *line.direction().as_raw(),
            Vector3::new(direction, 0.0, 0.0)
        );
    }
}
