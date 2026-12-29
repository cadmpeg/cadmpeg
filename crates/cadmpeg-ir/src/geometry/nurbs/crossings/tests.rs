// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, TAU};

use super::*;
use crate::scalar::PositiveLength;

const EPS_VALUE: f64 = 1.0e-10;
const EPS_FOUND: f64 = 1.0e-6;
const WORK: usize = 100_000;

fn curve(degree: u32, knots: &[f64], poles: &[(f64, f64)], weights: Option<&[f64]>) -> PlanarSpans {
    let curve = PcurveNurbs::from_lanes(
        degree,
        knots.to_vec(),
        poles.iter().map(|(u, v)| Point2::new(*u, *v)).collect(),
        weights.map(<[f64]>::to_vec),
        false,
    )
    .expect("curve");
    PlanarSpans::build(&curve).expect("spans")
}

fn parabola() -> PlanarSpans {
    parabola_part(0.0, 1.0)
}

fn round() -> PlanarSpans {
    let half = FRAC_1_SQRT_2;
    curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        &[
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (1.0, 0.0),
        ],
        Some(&[1.0, half, 1.0, half, 1.0, half, 1.0, half, 1.0]),
    )
}

fn parabola_part(from: f64, to: f64) -> PlanarSpans {
    curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        &[
            (from, from * from),
            (0.5 * (from + to), from * to),
            (to, to * to),
        ],
        None,
    )
}

fn line(start: (f64, f64), end: (f64, f64)) -> PlanarSpans {
    PlanarSpans::of_segment(&PlanarSegment::Line {
        start: Point2::new(start.0, start.1),
        end: Point2::new(end.0, end.1),
    })
    .expect("line")
}

fn arc(center: (f64, f64), radius: f64, angles: [f64; 2]) -> PlanarSpans {
    PlanarSpans::of_segment(&PlanarSegment::Arc {
        center: Point2::new(center.0, center.1),
        radius: PositiveLength::new(radius).expect("radius"),
        start_angle: angles[0],
        end_angle: angles[1],
    })
    .expect("arc")
}

fn meet(first: &PlanarSpans, second: &PlanarSpans) -> Option<Vec<Point2>> {
    first.crossings(None, second, None, EPS_FOUND, &mut { WORK })
}

#[track_caller]
fn assert_near(found: f64, wanted: f64) {
    assert!(
        (found - wanted).abs() <= EPS_VALUE,
        "{found} against {wanted}"
    );
}

#[track_caller]
fn assert_points(found: Option<Vec<Point2>>, wanted: &[(f64, f64)]) {
    let found = found.expect("crossings");
    assert_eq!(found.len(), wanted.len(), "{found:?} against {wanted:?}");
    for (found, wanted) in found.iter().zip(wanted) {
        let gap = distance(*found, Point2::new(wanted.0, wanted.1));
        assert!(gap <= EPS_FOUND, "{found:?} against {wanted:?}");
    }
}

#[track_caller]
fn assert_parameters(found: &[f64], wanted: &[f64]) {
    assert_eq!(found.len(), wanted.len(), "{found:?} against {wanted:?}");
    for (at, wanted_at) in found.iter().zip(wanted) {
        assert!(
            (at - wanted_at).abs() <= EPS_FOUND,
            "{found:?} against {wanted:?}"
        );
    }
}

#[test]
fn the_area_under_a_curve_is_that_of_its_equation() {
    let origin = Point2::new(0.0, 0.0);
    assert_near(parabola().doubled_area(0.0, 1.0, origin), 1.0 / 3.0);
    assert_near(parabola().doubled_area(1.0, 0.0, origin), -1.0 / 3.0);
    let cubic = curve(
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        &[(0.0, 0.0), (1.0 / 3.0, 0.0), (2.0 / 3.0, 0.0), (1.0, 1.0)],
        None,
    );
    let quarter = |u: f64| 0.5 * u * u * u * u;
    assert_near(
        cubic.doubled_area(0.25, 0.75, origin),
        quarter(0.75) - quarter(0.25),
    );
}

#[test]
fn the_area_of_a_curve_on_the_widest_domain_is_finite() {
    let widest = curve(
        1,
        &[-f64::MAX, -f64::MAX, f64::MAX, f64::MAX],
        &[(1.0, 0.0), (1.0, 1.0)],
        None,
    );
    let area = widest.doubled_area(-f64::MAX, f64::MAX, Point2::new(0.0, 0.0));
    assert_near(area, 1.0);
}

#[test]
fn a_whole_circle_has_its_area_about_any_point() {
    for about in [(0.0, 0.0), (0.3, -0.2), (100.0, 50.0)] {
        let about = Point2::new(about.0, about.1);
        assert_near(round().doubled_area(0.0, 4.0, about), TAU);
    }
}

#[test]
fn a_curve_turns_round_the_points_inside_it_only() {
    let round = round();
    assert_near(round.turned(0.0, 4.0, Point2::new(0.3, -0.2)), TAU);
    assert_near(round.turned(4.0, 0.0, Point2::new(0.3, -0.2)), -TAU);
    assert_near(round.turned(0.0, 4.0, Point2::new(0.8, 0.8)), 0.0);
    assert_near(round.turned(0.0, 4.0, Point2::new(0.6, 0.6)), TAU);
    assert_near(round.turned(1.0, 3.0, Point2::new(0.0, 0.0)), PI);
}

#[test]
fn a_curve_leaves_either_end_along_its_tangent() {
    let round = round();
    let (angle, bend) = round.departure([1.0, 2.0], true).expect("departure");
    assert_near(angle.abs(), PI);
    assert!(matches!(bend, Bend::Curvature(curvature) if (curvature - 1.0).abs() < 1.0e-9));
    let (angle, bend) = round.departure([0.0, 1.0], false).expect("departure");
    assert_near(angle, 0.0);
    assert!(matches!(bend, Bend::Curvature(curvature) if (curvature + 1.0).abs() < 1.0e-9));
    assert_eq!(round.departure([1.0, 1.0], true), None);
}

#[test]
fn a_curve_without_speed_at_an_end_leaves_it_along_its_first_control_leg() {
    let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let poles = [(0.0, 0.0), (0.0, 0.0), (5.0, 0.0), (10.0, 5.0)];
    for weights in [None, Some(&[1.0, 2.0, 3.0, 0.5][..])] {
        let cusp = curve(3, &knots, &poles, weights);
        assert_eq!(
            cusp.departure([0.0, 1.0], true),
            Some((0.0, Bend::Side(1.0)))
        );
        let (angle, bend) = cusp.departure([0.0, 1.0], false).expect("departure");
        assert_near(angle, (-5.0_f64).atan2(-5.0));
        assert!(matches!(bend, Bend::Curvature(curvature) if curvature < 0.0));
    }
}

/// The parameters next to one half.
const BESIDE_HALF: [f64; 2] = [0.5 - f64::EPSILON / 4.0, 0.5 + f64::EPSILON / 2.0];

#[test]
fn a_curve_leaves_a_point_beside_a_knot_as_it_leaves_the_knot() {
    let knots = [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
    let poles = [(1.0, 7.0), (3.0, 2.0), (8.0, 1.0), (9.0, 6.0)];
    for weights in [None, Some(&[1.0, 2.0, 0.5, 1.0][..])] {
        let bent = curve(2, &knots, &poles, weights);
        let [below, above] = BESIDE_HALF;
        for (beside, at_knot, ascending) in [
            ([below, 1.0], [0.5, 1.0], true),
            ([0.0, above], [0.0, 0.5], false),
        ] {
            let (angle, bend) = bent.departure(beside, ascending).expect("departure");
            let (knot_angle, knot_bend) = bent.departure(at_knot, ascending).expect("departure");
            assert_near(angle, knot_angle);
            assert_near(bend.side(), knot_bend.side());
            let (Bend::Curvature(curvature), Bend::Curvature(knot_curvature)) = (bend, knot_bend)
            else {
                panic!("curvatures: {bend:?} {knot_bend:?}");
            };
            assert_near(curvature, knot_curvature);
        }
    }
}

#[test]
fn the_side_that_is_asked_for_gives_the_direction_beside_a_corner() {
    let corner = curve(
        1,
        &[0.0, 0.0, 0.5, 1.0, 1.0],
        &[(2.0, 3.0), (5.0, 3.0), (5.0, 7.0)],
        None,
    );
    let [below, above] = BESIDE_HALF;
    let (angle, _) = corner.departure([below, 1.0], true).expect("departure");
    assert_near(angle, FRAC_PI_2);
    let (angle, _) = corner.departure([0.0, above], false).expect("departure");
    assert_near(angle.abs(), PI);
}

#[test]
fn a_curve_has_no_direction_from_beyond_the_interval() {
    let corner = curve(
        1,
        &[0.0, 0.0, 0.5, 1.0, 1.0],
        &[(2.0, 3.0), (5.0, 3.0), (5.0, 7.0)],
        None,
    );
    let [below, above] = BESIDE_HALF;
    assert_eq!(corner.departure([below, 0.5], true), None);
    assert_eq!(corner.departure([0.5, above], false), None);
    assert_eq!(
        corner.departure([1.0 - f64::EPSILON / 2.0, 1.0], true),
        None
    );
    assert_eq!(corner.departure([-0.5, 0.5], true), None);
    assert_eq!(corner.departure([0.5, 1.5], false), None);
}

#[test]
fn chords_follow_a_curve_within_the_error_and_stop_at_the_limit() {
    let parabola = parabola();
    let chords = parabola.chords(None, 0.01, 8).expect("chords");
    assert_eq!(chords.len(), 8);
    for (at, ((start, end), error)) in chords.iter().enumerate() {
        assert_near(start.u, f64_from_index(at).unwrap() / 8.0);
        assert_near(start.v, start.u * start.u);
        assert_near(end.v, end.u * end.u);
        let middle = 0.5 * (start.u + end.u);
        assert!(0.5 * (start.v + end.v) - middle * middle <= *error);
        assert!(*error <= 0.01);
    }
    assert_eq!(parabola.chords(None, 0.01, 7), None);
    for error in [0.0, -1.0] {
        assert_eq!(parabola.chords(None, error, usize::MAX), None);
    }
}

#[test]
fn a_curve_meets_a_line_and_an_arc_where_their_equations_agree() {
    let parabola = parabola();
    let level = line((-1.0, 0.25), (1.0, 0.25));
    let mut work = WORK;
    let mut met = |range| parabola.crossings(range, &level, None, EPS_FOUND, &mut work);
    assert_points(met(None), &[(0.5, 0.25)]);
    assert_points(met(Some([0.6, 1.0])), &[]);
    assert!(work < WORK);
    assert_points(meet(&parabola, &line((-1.0, 0.25), (0.4, 0.25))), &[]);
    let v = 0.5 * (5.0_f64.sqrt() - 1.0);
    let origin = (0.0, 0.0);
    for angles in [[0.0, TAU], [FRAC_PI_4, 0.0]] {
        assert_points(meet(&parabola, &arc(origin, 1.0, angles)), &[(v.sqrt(), v)]);
    }
    let off = arc(origin, 1.0, [FRAC_PI_4, FRAC_PI_2]);
    assert_points(meet(&parabola, &off), &[]);
}

#[test]
fn a_part_of_a_circle_has_its_points_and_its_area() {
    for (angles, area) in [([0.0, TAU], TAU), ([2.0, 0.5], -1.5), ([0.0, 0.1], 0.1)] {
        let arc = arc((0.0, 0.0), 1.0, angles);
        let [low, high] = arc.domain();
        assert_near(arc.doubled_area(low, high, Point2::new(0.0, 0.0)), area);
        for (at, angle) in [(low, angles[0]), (high, angles[1])] {
            let found = arc.point_at(at);
            assert_near(found.u, angle.cos());
            assert_near(found.v, angle.sin());
        }
    }
}

#[test]
fn curves_that_cross_at_a_small_angle_meet_once() {
    for slope in [1.0e-3, 0.03, 0.1, 0.3] {
        let level = curve(1, &[0.0, 0.0, 1.0, 1.0], &[(-3.1, 0.0), (2.3, 0.0)], None);
        let steep = [(-1.7, -1.7 * slope), (4.4, 4.4 * slope)];
        let steep = curve(1, &[0.0, 0.0, 1.0, 1.0], &steep, None);
        assert_points(meet(&level, &steep), &[(0.0, 0.0)]);
        assert_points(meet(&steep, &level), &[(0.0, 0.0)]);
    }
}

#[test]
fn a_line_that_goes_on_from_a_straight_curve_meets_it_at_the_joint() {
    let straight = |ends: [(f64, f64); 2]| curve(1, &[0.0, 0.0, 1.0, 1.0], &ends, None);
    let both_ways = |[from, to]: [(f64, f64); 2]| [[from, to], [to, from]];
    let steps = (1..=10_i32).flat_map(|joint| (joint + 1..=11).map(move |end| (joint, end)));
    let steps = steps.collect::<Vec<_>>();
    for (u, v) in (1..=5_i32).flat_map(|u| (1..=11_i32).map(move |v| (u, v))) {
        let by_tenth = |step: i32| (f64::from(step * u) / 10.0, f64::from(step * v) / 10.0);
        let by_step = |step: i32| {
            (
                f64::from(step) * by_tenth(1).0,
                f64::from(step) * by_tenth(1).1,
            )
        };
        for &(joint, end) in &steps {
            for before in both_ways([(0.0, 0.0), by_tenth(joint)]).map(straight) {
                for after in [
                    [by_tenth(joint), by_tenth(end)],
                    [by_step(joint), by_step(end)],
                ]
                .into_iter()
                .flat_map(both_ways)
                {
                    let after = line(after[0], after[1]);
                    assert_points(meet(&before, &after), &[by_tenth(joint)]);
                    assert_points(meet(&after, &before), &[by_tenth(joint)]);
                }
            }
        }
    }
}

#[test]
fn curves_that_touch_meet_once() {
    let large = arc((0.0, 0.0), 5.0, [0.0, TAU]);
    for (center, radius) in [((0.0, 1.0), 4.0), ((0.0, 9.0), 4.0)] {
        let small = arc(center, radius, [0.0, TAU]);
        assert_points(meet(&large, &small), &[(0.0, 5.0)]);
        assert_points(meet(&small, &large), &[(0.0, 5.0)]);
    }
    assert_points(
        meet(&parabola_part(-1.0, 1.0), &line((-3.0, 0.0), (4.0, 0.0))),
        &[(0.0, 0.0)],
    );
}

#[test]
fn a_stretch_that_two_curves_share_has_its_ends() {
    let whole = parabola();
    let ends = [(0.25, 0.0625), (0.75, 0.5625)];
    assert_points(meet(&whole, &parabola_part(0.25, 0.75)), &ends);
    assert_points(meet(&whole, &parabola_part(0.75, 0.25)), &ends);
    let parted = curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 3.0, 3.0, 3.0],
        &[
            (0.25, 0.0625),
            (0.375, 0.125),
            (0.5, 0.25),
            (0.625, 0.375),
            (0.75, 0.5625),
        ],
        None,
    );
    assert_points(meet(&whole, &parted), &ends);
    assert_points(meet(&parted, &whole), &ends);
}

#[test]
fn a_curve_that_ends_where_it_starts_is_searched() {
    let drop = curve(
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        &[(0.0, 0.0), (3.0, 3.0), (-3.0, 3.0), (0.0, 0.0)],
        None,
    );
    let wanted = [(0.843_75, 1.6875), (-0.843_75, 1.6875)];
    let found = meet(&drop, &line((-2.0, 1.6875), (2.0, 1.6875)));
    assert_points(found.clone(), &wanted);
    let parameters = drop
        .split_parameters([0.0, 1.0], &found.expect("crossings"), EPS_FOUND)
        .expect("parameters");
    assert_parameters(&parameters, &[0.0, 0.25, 0.75, 1.0]);
}

#[test]
fn a_weighted_line_is_not_even_in_its_parameter() {
    let weighted = curve(
        1,
        &[0.0, 0.0, 1.0, 1.0],
        &[(0.0, 0.0), (4.0, 0.0)],
        Some(&[1.0, 3.0]),
    );
    let found = meet(&weighted, &line((1.0, -1.0), (1.0, 1.0)));
    assert_points(found.clone(), &[(1.0, 0.0)]);
    let parameters = weighted
        .split_parameters([0.0, 1.0], &found.expect("crossings"), EPS_FOUND)
        .expect("parameters");
    assert_parameters(&parameters, &[0.0, 0.1, 1.0]);
}

#[test]
fn two_curves_meet_where_their_equations_agree() {
    let turned = curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        &[(0.0, 0.0), (0.0, 0.5), (1.0, 1.0)],
        None,
    );
    assert_points(meet(&parabola(), &turned), &[(0.0, 0.0), (1.0, 1.0)]);
    assert_points(
        parabola().crossings(Some([0.5, 1.0]), &turned, None, EPS_FOUND, &mut { WORK }),
        &[(1.0, 1.0)],
    );
}

#[test]
fn a_search_beyond_its_work_has_no_answer() {
    let level = line((-1.0, 0.25), (1.0, 0.25));
    assert_eq!(
        parabola().crossings(None, &level, None, EPS_FOUND, &mut 3),
        None
    );
}

#[test]
fn nodes_on_a_curve_divide_its_interval() {
    let on = |u: f64| Point2::new(u, u * u);
    let parameters = parabola()
        .split_parameters(
            [0.0, 1.0],
            &[on(0.75), Point2::new(0.5, 0.5), on(0.25), on(0.0)],
            EPS_FOUND,
        )
        .expect("parameters");
    assert_parameters(&parameters, &[0.0, 0.25, 0.75, 1.0]);
}

#[test]
fn a_closed_curve_keeps_both_ends_of_its_interval() {
    let triangle = curve(
        1,
        &[0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
        &[(0.0, 0.0), (4.0, 0.0), (0.0, 4.0), (0.0, 0.0)],
        None,
    );
    let split = |nodes: &[Point2]| {
        triangle
            .split_parameters([0.0, 3.0], nodes, EPS_FOUND)
            .expect("parameters")
    };
    assert_eq!(split(&[]), [0.0, 3.0]);
    assert_eq!(split(&[Point2::new(0.0, 0.0)]), [0.0, 3.0]);
    assert_parameters(&split(&[Point2::new(4.0, 0.0)]), &[0.0, 1.0, 3.0]);
}

#[test]
fn curves_run_along_each_other_whatever_their_parameters() {
    let backward = curve(
        2,
        &[2.0, 2.0, 2.0, 6.0, 6.0, 6.0],
        &[(1.0, 1.0), (0.5, 0.0), (0.0, 0.0)],
        None,
    );
    let parabola = parabola();
    let along = |range, other| parabola.runs_along(range, &backward, other, EPS_FOUND);
    assert!(along([0.0, 1.0], [2.0, 6.0]));
    assert!(along([0.0, 0.5], [4.0, 6.0]));
    assert!(!along([0.0, 1.0], [4.0, 6.0]));
    assert!(parabola.passes([0.0, 0.5], Point2::new(0.25, 0.0625), EPS_FOUND));
    assert!(!parabola.passes([0.5, 1.0], Point2::new(0.25, 0.0625), EPS_FOUND));
}

#[test]
fn a_periodic_curve_has_no_spans() {
    let periodic = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 1.0, 2.0, 3.0],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        None,
        true,
    )
    .expect("curve");
    assert!(PlanarSpans::build(&periodic).is_none());
}

#[test]
fn a_near_stretch_in_the_middle_gives_both_ends() {
    let tolerance = 1.0e-5;
    let first = curve(
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        &[
            (0.0, 0.0),
            (500.0 / 3.0, 0.0),
            (1000.0 / 3.0, 0.0),
            (500.0, 0.0),
        ],
        None,
    );
    let second = curve(
        3,
        &[
            0.0, 0.0, 0.0, 0.0, 100.0, 100.0, 100.0, 400.0, 400.0, 400.0, 500.0, 500.0, 500.0,
            500.0,
        ],
        &[
            (0.0, 1.0),
            (33.0, 1.0),
            (66.0, 5.0e-6),
            (100.0, 5.0e-6),
            (200.0, 5.0e-6),
            (300.0, 5.0e-6),
            (400.0, 5.0e-6),
            (433.0, 5.0e-6),
            (466.0, 1.0),
            (500.0, 1.0),
        ],
        None,
    );
    let found = first
        .crossings(None, &second, None, tolerance, &mut { WORK })
        .expect("near stretch in the middle must settle with both ends");
    assert_eq!(found.len(), 2, "got {found:?}");
}

#[test]
fn a_span_pair_with_a_near_stretch_and_a_crossing_gives_both() {
    let tolerance = 1.0e-5;
    let first = curve(
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        &[
            (0.0, 0.0),
            (500.0 / 3.0, 500.0 / 3.0),
            (1000.0 / 3.0, 500.0 / 3.0),
            (500.0, 0.0),
        ],
        None,
    );
    let second = curve(
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        &[
            (0.0, -0.000_382_5),
            (500.0 / 3.0, 166.667_284_166_666_66),
            (1000.0 / 3.0, 166.665_867_5),
            (500.0, 0.000_367_5),
        ],
        None,
    );
    let found = first
        .crossings(None, &second, None, tolerance, &mut { WORK })
        .expect("span pair with both near stretch and separate crossing settles");
    assert!(
        found.iter().any(|p| p.u > 400.0 && p.u < 450.0),
        "separate crossing near x=425 missing from {found:?}"
    );
    assert!(
        found.iter().any(|p| p.u > 100.0 && p.u < 200.0),
        "interior near-stretch near x=150 missing from {found:?}"
    );
}
