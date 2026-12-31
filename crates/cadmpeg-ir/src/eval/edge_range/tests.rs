// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{
    arc_runs_forward, bounded_domain, canonical_conic_range, canonical_periodic_range, conic_angle,
    conic_angle_within, directed_range, forward_arc, forward_range, sampled_arc_runs_forward,
    seam_allowance, snap_to_domain, vertex_parameters,
};
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::{Curve, CurveGeometry, PlacedCurve, SolvedCurveGeometry};
use crate::math::Point3;
use crate::scalar::IncreasingParameterInterval;
use crate::topology::Sense;
use crate::transform::Transform;

const TURN: IncreasingParameterInterval = IncreasingParameterInterval::TURN;

const EPS_PARAMETER: f64 = 1.0e-12;

fn unit_circle() -> SolvedCurveGeometry {
    crate::test_support::xy_circle(1.0)
}

fn ellipse() -> SolvedCurveGeometry {
    crate::test_support::xy_ellipse(Point3::new(0.0, 0.0, 0.0), 2.0, 1.0)
}

#[test]
fn periodic_trim_starts_in_the_canonical_turn() {
    let forward = |range, period| forward_range(range, period, 0.0);
    assert_eq!(
        forward([-FRAC_PI_2, FRAC_PI_2], TURN),
        Some([PI + FRAC_PI_2, TAU + FRAC_PI_2])
    );
    assert_eq!(forward([-PI, PI], TURN), Some([PI, PI + TAU]));
    assert_eq!(forward([0.0, TAU], TURN), Some([0.0, TAU]));
    let period = IncreasingParameterInterval::new([5.0, 9.0]).expect("increasing");
    assert_eq!(forward([-1.0, 6.0], period), Some([7.0, 10.0]));
    assert_eq!(forward([-1.0e-17, FRAC_PI_2], TURN), Some([0.0, FRAC_PI_2]));
    assert_eq!(forward([-1.0e-17, TAU], TURN), Some([0.0, TAU]));
}

#[test]
fn a_start_within_the_seam_is_the_lower_end() {
    let below = TAU - 1.0e-10;
    let stored = |seam| canonical_periodic_range([below - TAU, 1.0], TURN, seam);
    assert_eq!(stored(1.0e-9).map(|[start, _]| start), Some(0.0));
    let [start, end] = stored(0.0).expect("range");
    assert!((start - below).abs() < EPS_PARAMETER);
    assert!((end - (1.0 + TAU)).abs() < EPS_PARAMETER);
    assert_eq!(canonical_periodic_range([f64::NAN, 1.0], TURN, 0.0), None);

    assert_eq!(forward_range([below, 1.0], TURN, 1.0e-9), Some([0.0, 1.0]));
    assert_eq!(forward_range([below; 2], TURN, 1.0e-9), Some([0.0, TAU]));
}

#[test]
fn an_arc_starts_at_zero_on_either_side_of_the_seam() {
    for start in [-1.0e-15, 0.0, 1.0e-15] {
        let [first, last] = forward_arc([start, 1.0]).expect("range");
        assert!(first.abs() < EPS_PARAMETER && (last - 1.0).abs() < EPS_PARAMETER);
        let [first, last] = forward_arc([start; 2]).expect("range");
        assert!(first.abs() < EPS_PARAMETER && (last - TAU).abs() < EPS_PARAMETER);
    }
    let [first, _] = forward_arc([-1.0e-6, 1.0]).expect("range");
    assert!((first - (TAU - 1.0e-6)).abs() < EPS_PARAMETER);
}

#[test]
fn the_seam_allowance_is_the_same_part_of_every_period() {
    let period = IncreasingParameterInterval::new([-1.0, 3.0]).expect("increasing");
    let ratio = seam_allowance(period) / seam_allowance(TURN);
    assert!((ratio - 4.0 / TAU).abs() < EPS_PARAMETER);
    let widest = IncreasingParameterInterval::new([-f64::MAX, f64::MAX]).expect("increasing");
    assert!(seam_allowance(widest).is_finite());
}

#[test]
fn an_arc_that_lies_within_the_seam_keeps_its_ends() {
    let start = TAU - 1.0e-10;
    let before = TAU - 1.0e-11;
    assert_eq!(
        forward_range([start, before], TURN, 1.0e-9),
        Some([start, before])
    );
    assert_eq!(
        forward_range([start, 0.0], TURN, 1.0e-9),
        Some([start, TAU])
    );
}

#[test]
fn a_stored_full_turn_keeps_its_phase_and_another_arc_does_not() {
    assert_eq!(canonical_conic_range([-PI, PI], 0.0), Some([-PI, PI]));
    assert_eq!(
        canonical_conic_range([-FRAC_PI_2, 0.0], 0.0),
        Some([TAU - FRAC_PI_2, TAU])
    );
    assert_eq!(
        canonical_conic_range([-1.0e-17, 1.0], 0.0),
        Some([0.0, 1.0])
    );
}

#[test]
fn a_parameter_snaps_only_to_the_domain_end_it_passes_within_the_allowance() {
    let domain = IncreasingParameterInterval::new([2.0, 5.0]).expect("increasing");
    let snap = |parameter| snap_to_domain(parameter, domain, [0.25, 0.5]);
    assert_eq!([1.75, 5.5].map(snap), [2.0, 5.0]);
    assert_eq!([1.5, 5.75].map(snap), [1.5, 5.75]);
    assert_eq!([2.0, 2.1, 4.9, 5.0].map(snap), [2.0, 2.1, 4.9, 5.0]);
}

#[test]
fn a_decreasing_pair_runs_against_a_curve_that_does_not_repeat() {
    assert_eq!(
        directed_range([1.0, 3.0], None),
        Some(([1.0, 3.0], Sense::Forward))
    );
    assert_eq!(
        directed_range([3.0, 1.0], None),
        Some(([1.0, 3.0], Sense::Reversed))
    );
    assert_eq!(directed_range([1.0; 2], None), None);
    assert_eq!(
        directed_range([3.0, 1.0], Some(TURN)),
        Some(([3.0, 1.0 + TAU], Sense::Forward))
    );
}

#[test]
fn a_witness_selects_the_arc_that_passes_it() {
    assert_eq!(arc_runs_forward(0.0, FRAC_PI_2, 1.0, 1.0e-9), Some(true));
    assert_eq!(arc_runs_forward(0.0, FRAC_PI_2, PI, 1.0e-9), Some(false));
    assert_eq!(
        arc_runs_forward(-FRAC_PI_2, FRAC_PI_2, TAU, 0.0),
        Some(true)
    );
    for end in [0.0, FRAC_PI_2, TAU] {
        assert_eq!(arc_runs_forward(0.0, FRAC_PI_2, end, 1.0e-9), None);
    }
}

#[test]
fn ordered_samples_select_the_arc_that_they_follow() {
    const SLACK: f64 = 1.0e-9;
    let runs_forward = |ends, samples: &[f64]| sampled_arc_runs_forward(ends, samples, TAU, SLACK);
    let three_quarters = 3.0 * FRAC_PI_2;
    assert_eq!(
        runs_forward([0.0, three_quarters], &[FRAC_PI_2, PI]),
        Some(true)
    );
    assert_eq!(runs_forward([three_quarters, 0.0], &[PI, 1.0]), Some(false));
    assert_eq!(
        runs_forward([-FRAC_PI_2, FRAC_PI_2], &[-0.5, 0.5]),
        Some(true)
    );
    assert_eq!(
        runs_forward([0.0, PI], &[-0.5 * SLACK, 1.0, 1.0, PI]),
        Some(true)
    );
    assert_eq!(runs_forward([0.0, three_quarters], &[PI, FRAC_PI_2]), None);
    assert_eq!(runs_forward([0.0, PI], &[]), None);
}

#[test]
fn ordered_samples_of_equal_ends_go_around_once() {
    let runs_forward = |samples: &[f64]| sampled_arc_runs_forward([1.0; 2], samples, TAU, 1.0e-9);
    assert_eq!(runs_forward(&[1.0, 2.0, 4.0, 1.0]), Some(true));
    assert_eq!(runs_forward(&[4.0, 2.0]), Some(false));
    assert_eq!(runs_forward(&[2.0]), None);
    assert_eq!(runs_forward(&[2.0, 4.0, 1.0, 2.0]), None);
}

#[test]
fn a_small_step_back_beside_the_start_stays_on_the_arc() {
    const SLACK: f64 = 1.0e-3;
    let near_start = [1.5 * SLACK, 0.8 * SLACK];
    let open = [near_start[0], near_start[1], 1.0, 2.0];
    assert_eq!(
        sampled_arc_runs_forward([0.0, PI], &open, FRAC_PI_2, SLACK),
        Some(true)
    );
    let turn = [near_start[0], near_start[1], 2.0, 4.0];
    assert_eq!(
        sampled_arc_runs_forward([0.0; 2], &turn, TAU, SLACK),
        Some(true)
    );
}

#[test]
fn a_step_beyond_the_largest_one_leaves_the_arc_open() {
    let runs_forward =
        |end, samples: &[f64]| sampled_arc_runs_forward([0.0, end], samples, FRAC_PI_2, 1.0e-9);
    assert_eq!(runs_forward(FRAC_PI_2, &[]), Some(true));
    assert_eq!(runs_forward(-FRAC_PI_2, &[]), Some(false));
    assert_eq!(runs_forward(PI, &[]), None);
    assert_eq!(runs_forward(PI, &[FRAC_PI_2]), Some(true));
}

#[test]
fn a_carrier_angle_is_the_parametric_angle_in_a_whole_turn() {
    use std::f64::consts::FRAC_PI_4;

    let point = Point3::new(2.0_f64.sqrt(), 0.5_f64.sqrt(), 0.0);
    let angle = conic_angle_within(&ellipse(), point, 1e-12).expect("on the ellipse");
    assert!((angle - FRAC_PI_4).abs() < 1e-12);
    let below = Point3::new(0.0, -1.0, 0.0);
    let angle = conic_angle_within(&unit_circle(), below, 1e-12).expect("on the circle");
    assert!((angle - 3.0 * FRAC_PI_2).abs() < 1e-12);
    let center = Point3::new(0.0, 0.0, 0.0);
    assert_eq!(
        conic_angle_within(&unit_circle(), center, f64::INFINITY),
        None
    );
    assert_eq!(conic_angle(&unit_circle(), center), Some(0.0));
}

#[test]
fn an_angle_needs_a_curve_point_within_the_allowance() {
    let off_plane = Point3::new(1.0, 0.0, 0.5);
    assert_eq!(
        conic_angle_within(&unit_circle(), off_plane, 0.5),
        Some(0.0)
    );
    assert_eq!(conic_angle_within(&unit_circle(), off_plane, 0.4), None);
}

#[test]
fn a_placement_keeps_the_domain_of_a_clamped_spline() {
    let spline = |periodic| {
        let nurbs = NurbsCurve::from_lanes(
            1,
            vec![2.0, 2.0, 3.0, 5.0, 5.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 0.0, 0.0),
            ],
            None,
            periodic,
        )
        .expect("spline");
        let placed = PlacedCurve::try_new(
            Box::new(SolvedCurveGeometry::Nurbs(nurbs)),
            Transform::identity(),
        )
        .expect("placed");
        Curve::new(
            crate::ids::CurveId::mint("test:model:curve#c").expect("identity grammar"),
            CurveGeometry::Solved(SolvedCurveGeometry::Transformed(placed)),
        )
    };
    let clamped = spline(false);
    assert_eq!(bounded_domain(&clamped), Some([2.0, 5.0]));
    let periodic = spline(true);
    assert_eq!(bounded_domain(&periodic), None);
    let period = periodic
        .geometry
        .solved()
        .and_then(SolvedCurveGeometry::period);
    assert_eq!(
        period.map(IncreasingParameterInterval::endpoints),
        Some([2.0, 5.0])
    );
}

#[test]
fn nonperiodic_nurbs_endpoint_seed_selects_the_terminal_branch() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

    let nurbs = NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0],
        [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 3.0]
            .map(|x| Point3::new(x, 0.0, 0.0))
            .to_vec(),
        None,
        false,
    )
    .expect("spline");
    let id = crate::ids::CurveId::mint("test:model:curve#c").expect("identity grammar");
    let mut ir = crate::CadIr::empty();
    ir.geometry.curves.push(Curve::new(
        id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
    ));
    let index = crate::index::ModelIndex::new_model_only(&ir);
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let ends = [0.0, 3.0].map(|x| (Point3::new(x, 0.0, 0.0), 1.0e-6));
    let [start, end] = vertex_parameters(&ctx, &index, &id, ends)
        .expect("no resource limit")
        .expect("both vertices lie on the spline");
    assert!(start.abs() < EPS_PARAMETER);
    assert!((end - 1.0).abs() < EPS_PARAMETER);
}

#[test]
fn an_edge_on_a_spline_ends_at_the_feet_of_its_vertices() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

    let half = unit_circle().to_nurbs([0.0, PI], 2).expect("two arcs");
    assert!(half.knots().contains(&FRAC_PI_2));
    let beside_the_knot = [FRAC_PI_2 - 0.003, FRAC_PI_2 + 0.003];
    let on_the_knot = [FRAC_PI_2, 2.1];
    for (height, expected) in [
        (1.001, [0.3, 1.1]),
        (1.001, beside_the_knot),
        (1.0 + 1.0e-12, on_the_knot),
    ] {
        let id = crate::ids::CurveId::mint("test:model:curve#c").expect("identity grammar");
        let mut ir = crate::CadIr::empty();
        ir.geometry.curves.push(Curve::new(
            id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(half.clone())),
        ));
        let index = crate::index::ModelIndex::new_model_only(&ir);
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let ends = expected.map(|parameter| {
            let at = crate::eval::decode::nurbs_curve_point_at(&ctx, &half, parameter)
                .expect("a point of the spline")
                .get();
            (Point3::new(height * at.x, height * at.y, 0.0), 1.0e-2)
        });
        let ranges = vertex_parameters(&ctx, &index, &id, ends)
            .expect("no resource limit")
            .expect("both vertices lie near the spline");
        assert_eq!(ranges[0] == FRAC_PI_2, expected == on_the_knot);
        for (parameter, expected) in ranges.into_iter().zip(expected) {
            assert!(
                (parameter - expected).abs() < 1.0e-9,
                "{parameter}, not {expected}"
            );
        }
    }
}

#[test]
fn a_parameterized_tolerant_intersection_takes_its_parameters_from_its_supports_not_its_cache() {
    use crate::geometry::intersection_curves::{
        TolerantIntersectionConstruction, TolerantIntersectionParameterization,
    };
    use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use crate::geometry::procedural_curves::ProceduralCurveDefinition;
    use crate::geometry::ProceduralCurve;
    use crate::ids::{CurveId, ProceduralCurveId, SurfaceId};
    use crate::math::Point2;

    let mut ir = crate::CadIr::empty();
    let supports = ["test:model:surface#first", "test:model:surface#second"]
        .map(|id| SurfaceId::mint(id).unwrap());
    let pcurve = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    );
    let curve_id = CurveId::mint("test:model:curve#tolerant").unwrap();
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(unit_circle()),
    ));
    ir.geometry
        .add_procedural_curve(
            &curve_id,
            ProceduralCurve::new(
                ProceduralCurveId::mint("test:model:procedural-curve#tolerant").unwrap(),
                ProceduralCurveDefinition::TolerantIntersection {
                    construction: TolerantIntersectionConstruction::try_new(
                        supports,
                        [Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
                        1.0e-6,
                    )
                    .unwrap(),
                    parameterization: Some(
                        TolerantIntersectionParameterization::try_new(
                            [pcurve.clone(), pcurve],
                            [0.0, 2.0],
                        )
                        .unwrap(),
                    ),
                    cache: None,
                },
            ),
        )
        .unwrap();
    assert!(ir.geometry.curves[0].geometry.solved().is_some(), "cached");
    let index = crate::index::ModelIndex::build(&ir);

    assert_eq!(super::model_curve_period(&index, &curve_id), None);
    assert_eq!(
        super::whole_range(&index, &ir.geometry.curves[0]),
        Some([0.0, 2.0])
    );
}
