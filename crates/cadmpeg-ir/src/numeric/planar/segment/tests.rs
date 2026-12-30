// SPDX-License-Identifier: Apache-2.0
use super::super::line_circle_intersections;
use super::*;

fn positive_radius(value: f64) -> PositiveLength {
    PositiveLength::new(value).expect("radius")
}

const EPS_CHORD_DISTANCE: f64 = 1.0e-12;

#[test]
fn numerical_audit_line_arc_does_not_keep_outside_root() {
    let arc = PlanarSegment::Arc {
        center: Point2::new(0., 0.),
        radius: positive_radius(0.001),
        start_angle: 0.,
        end_angle: std::f64::consts::TAU,
    };
    for start in [-1., -1e20] {
        assert_eq!(
            arc.chord_crossings((Point2::new(start, 0.), Point2::new(0., 0.)))
                .map(|points| points.into_iter().flatten().collect::<Vec<_>>()),
            Some(vec![Point2::new(-0.001, 0.)])
        );
    }
}

#[test]
fn chord_arc_distance_takes_the_nearest_end_or_normal_pair() {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

    let unit_arc = |start_angle, end_angle| PlanarSegment::Arc {
        center: Point2::new(0., 0.),
        radius: positive_radius(1.),
        start_angle,
        end_angle,
    };
    let below = (Point2::new(-2., -3.), Point2::new(2., -3.));
    for (chord, arc, expected) in [
        (below, unit_arc(0., TAU), 2.),
        (below, unit_arc(0., PI), 3.),
        (below, unit_arc(PI, 0.), 3.),
        (
            (Point2::new(0., 1.5), Point2::new(0., 3.)),
            unit_arc(0., TAU),
            0.5,
        ),
        (
            (Point2::new(1.2, -1.), Point2::new(1.2, 1.)),
            unit_arc(FRAC_PI_4, FRAC_PI_2),
            1.2 - FRAC_PI_4.cos(),
        ),
        (
            (Point2::new(0., 0.), Point2::new(2., 0.)),
            unit_arc(0., TAU),
            0.,
        ),
        (
            (Point2::new(-0.5, 0.), Point2::new(0.5, 0.)),
            unit_arc(0., TAU),
            0.5,
        ),
    ] {
        let distance = arc.chord_distance(chord);
        assert!(
            (distance - expected).abs() <= EPS_CHORD_DISTANCE,
            "{distance} != {expected}"
        );
    }
    let line = PlanarSegment::Line {
        start: Point2::new(-1., 1.),
        end: Point2::new(1., 1.),
    };
    assert_eq!(line.chord_distance(below), 4.);
}

#[test]
fn numerical_audit_line_circle_intersections_are_scale_invariant() {
    for radius in [1.0e-150, 1.0e-4, 1.0, 1.0e150] {
        let circle = PlanarSegment::Arc {
            center: Point2::new(0.0, 0.0),
            radius: positive_radius(radius),
            start_angle: 0.0,
            end_angle: std::f64::consts::TAU,
        };
        assert!(circle
            .chord_crossings((
                Point2::new(-radius, 2.0 * radius),
                Point2::new(radius, 2.0 * radius)
            ))
            .unwrap()
            .iter()
            .all(Option::is_none));
        let tangent = circle
            .chord_crossings((Point2::new(-radius, radius), Point2::new(radius, radius)))
            .unwrap();
        assert_eq!(
            tangent.into_iter().flatten().collect::<Vec<_>>(),
            vec![Point2::new(0.0, radius)]
        );
    }
}

#[test]
fn disparate_segment_and_point_scales_preserve_distance() {
    let segment = (Point2::new(0., 0.), Point2::new(1e-200, 0.));
    assert_eq!(point_chord_distance(Point2::new(0., 1e200), segment), 1e200);
    let arc = PlanarSegment::Arc {
        center: Point2::new(0., 0.),
        radius: positive_radius(1e-6),
        start_angle: 0.,
        end_angle: std::f64::consts::TAU,
    };
    assert!(arc
        .chord_crossings((Point2::new(-1e200, 1.), Point2::new(1e200, 1.)))
        .unwrap()
        .iter()
        .all(Option::is_none));
}

#[test]
fn numerical_0922b_line_arc_crossings() {
    let arc = PlanarSegment::Arc {
        center: Point2::new(0., 0.),
        radius: positive_radius(0.001),
        start_angle: 0.,
        end_angle: std::f64::consts::TAU,
    };
    for half in [0.001, 1., 1e4] {
        let points = arc
            .chord_crossings((Point2::new(-half, 0.), Point2::new(half, 0.)))
            .unwrap();
        assert_eq!(
            points.into_iter().flatten().collect::<Vec<_>>(),
            vec![Point2::new(-0.001, 0.), Point2::new(0.001, 0.)]
        );
    }
}

#[test]
fn numerical_0922b_wide_segment_incidence() {
    for scale in [1., 1e308] {
        let r = point_chord_distance(
            Point2::new(0., 0.),
            (Point2::new(-scale, 0.), Point2::new(scale, 0.)),
        );
        assert_eq!(r, 0.);
    }
}

#[test]
fn an_arc_box_reaches_the_axis_points_that_the_arc_passes() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let arc = |start_angle, end_angle| PlanarSegment::Arc {
        center: Point2::new(1.0, 2.0),
        radius: positive_radius(1.0),
        start_angle,
        end_angle,
    };
    for segment in [arc(-0.25 * PI, 0.75 * PI), arc(0.75 * PI, -0.25 * PI)] {
        let [low, high] = segment.bounds();
        for (found, wanted) in [
            (low.u, 1.0 - half),
            (low.v, 2.0 - half),
            (high.u, 2.0),
            (high.v, 3.0),
        ] {
            assert!((found - wanted).abs() <= EPS_CHORD_DISTANCE, "{segment:?}");
        }
    }
    let [low, high] = arc(6.0, 1.0 + TAU).bounds();
    assert_eq!(high.u, 2.0);
    assert!(low.u > 1.5 && low.v < 2.0 && high.v > 2.8);
    assert_eq!(
        arc(0.3, 0.3 + TAU).bounds(),
        [Point2::new(0.0, 1.0), Point2::new(2.0, 3.0)]
    );
}

#[test]
fn an_arc_of_a_whole_turn_passes_each_angle_also_when_its_end_is_rounded() {
    use std::f64::consts::TAU;
    for start in [0.0, 0.1, 0.7, 2.9, -3.0] {
        for end in [start + TAU, start - TAU] {
            let arc = PlanarSegment::Arc {
                center: Point2::new(1.0, 2.0),
                radius: positive_radius(2.0),
                start_angle: start,
                end_angle: end,
            };
            assert!((arc.distance(Point2::new(1.0, 5.0)) - 1.0).abs() < EPS_CHORD_DISTANCE);
        }
        assert!((counterclockwise_sweep(start, start + TAU) - TAU).abs() < 1.0e-12);
    }
}

#[test]
fn a_counterclockwise_sweep_crosses_the_seam_of_the_angles() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    for (start, end, sweep) in [
        (0.0, FRAC_PI_2, FRAC_PI_2),
        (PI, FRAC_PI_2, 1.5 * PI),
        (1.5 * PI, 2.5 * PI, PI),
        (PI, -PI, 0.0),
        (1.0, 1.0, 0.0),
        (0.0, TAU + 1.0, 1.0),
    ] {
        let found = counterclockwise_sweep(start, end);
        assert!((found - sweep).abs() < 1.0e-12, "{start} to {end}: {found}");
    }
}

#[test]
fn a_sweep_holds_its_ends_and_the_slack_beyond_them() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    const SLACK: f64 = 1.0e-6;
    for [start, end] in [[0.0, FRAC_PI_2], [FRAC_PI_2, 0.0], [-FRAC_PI_2, PI]] {
        let outward = if end > start { 1.0 } else { -1.0 };
        for (angle, outward) in [(start, -outward), (end, outward)] {
            for turns in [-1.0, 0.0, 2.0] {
                for (factor, within) in [(-50.0, true), (0.0, true), (0.5, true), (1.5, false)] {
                    let angle = angle + turns * TAU + outward * factor * SLACK;
                    assert_eq!(
                        angle_in_sweep(angle, start, end, SLACK),
                        within,
                        "{angle} in [{start}, {end}]"
                    );
                }
            }
        }
    }
    assert!(angle_in_sweep(3.0, 1.0, 1.0 + TAU, 0.0));
}

#[test]
fn a_ray_through_a_common_end_crosses_the_loop_once() {
    use std::f64::consts::{PI, TAU};
    let arc = |start_angle, end_angle| PlanarSegment::Arc {
        center: Point2::new(0.0, 0.0),
        radius: positive_radius(4.0),
        start_angle,
        end_angle,
    };
    let line = |start: (f64, f64), end: (f64, f64)| PlanarSegment::Line {
        start: Point2::new(start.0, start.1),
        end: Point2::new(end.0, end.1),
    };
    let loops = [
        (1, vec![arc(0.0, TAU)]),
        (1, vec![arc(0.0, PI), arc(PI, TAU)]),
        (-1, vec![arc(0.0, -PI), arc(PI, 0.0)]),
        (
            1,
            vec![
                arc(PI, TAU),
                line((4.0, 0.0), (4.0, 6.0)),
                line((4.0, 6.0), (-4.0, 6.0)),
                line((-4.0, 6.0), (-4.0, 0.0)),
            ],
        ),
    ];
    for (turns, segments) in loops {
        for v in [0.0, 1.0e-16, -1.0e-16, 1.0e-15, -1.0e-15, 1.0e-12, -1.0e-12] {
            for (u, inside) in [
                (-9.0, false),
                (-1.0, true),
                (0.0, true),
                (3.0, true),
                (9.0, false),
            ] {
                assert_eq!(
                    loop_winding(Point2::new(u, v), segments.iter().copied()),
                    if inside { turns } else { 0 },
                    "({u}, {v}) in {segments:?}"
                );
            }
        }
    }
}

#[test]
fn the_area_of_a_loop_does_not_depend_on_the_point_it_is_measured_from() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let corner = Point2::new(3.0, 1.0);
    let quarter = [
        PlanarSegment::Line {
            start: corner,
            end: Point2::new(5.0, 1.0),
        },
        PlanarSegment::Arc {
            center: corner,
            radius: positive_radius(2.0),
            start_angle: 0.0,
            end_angle: FRAC_PI_2,
        },
        PlanarSegment::Line {
            start: Point2::new(3.0, 3.0),
            end: corner,
        },
    ];
    for about in [corner, Point2::new(0.0, 0.0), Point2::new(-7.0, 40.0)] {
        let doubled = quarter
            .iter()
            .map(|segment| segment.doubled_area(about))
            .sum::<f64>();
        assert!((doubled - 2.0 * PI).abs() < 1.0e-12, "{doubled}");
    }
}

#[test]
fn an_arc_turns_by_its_chord_and_the_cap_it_bounds() {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let arc = |center: (f64, f64), radius: f64, start_angle: f64, sweep: f64| PlanarSegment::Arc {
        center: Point2::new(center.0, center.1),
        radius: positive_radius(radius),
        start_angle,
        end_angle: start_angle + sweep,
    };
    let radius = 0.5_f64.sqrt();
    let upper = arc((0.5, -0.5), radius, FRAC_PI_4, FRAC_PI_2);
    let inside =
        |center: (f64, f64), point: Point2| (point.u - center.0).hypot(point.v - center.1) < radius;
    let lens = [upper, arc((0.5, 0.5), radius, -3.0 * FRAC_PI_4, FRAC_PI_2)];
    let crescent = [upper, arc((0.5, 0.5), radius, -3.0 * FRAC_PI_4, -1.5 * PI)];
    for i in 0..=40 {
        for j in 0..=40 {
            let point = Point2::new(
                f64::from(i).mul_add(0.05, -0.5),
                f64::from(j).mul_add(0.05, -1.0),
            );
            let [lower_disc, upper_disc] = [(0.5, -0.5), (0.5, 0.5)].map(|at| inside(at, point));
            let on_a_circle = [lens[0], lens[1], crescent[1]]
                .iter()
                .any(|arc| arc.distance(point) < 1.0e-9);
            if on_a_circle {
                continue;
            }
            assert_eq!(
                loop_winding(point, lens) != 0,
                lower_disc && upper_disc,
                "{point:?}"
            );
            assert_eq!(
                loop_winding(point, crescent) != 0,
                upper_disc && !lower_disc,
                "{point:?}"
            );
        }
    }
    let crescent = [
        arc((0.5, 0.726), 0.882, -2.174, 1.206),
        arc((0.5, -0.417), 0.651, 0.695, -4.531),
    ];
    assert_eq!(loop_winding(Point2::new(0.898, 0.053), crescent), 0);
}

#[test]
fn two_segments_have_the_same_points_in_either_direction() {
    use std::f64::consts::{PI, TAU};
    let within = |a: Point2, b: Point2| (a.u - b.u).hypot(a.v - b.v) <= 1.0e-6;
    let line = |start: (f64, f64), end: (f64, f64)| PlanarSegment::Line {
        start: Point2::new(start.0, start.1),
        end: Point2::new(end.0, end.1),
    };
    let arc = |start_angle: f64, end_angle: f64| PlanarSegment::Arc {
        center: Point2::new(3.0, 4.0),
        radius: positive_radius(2.0),
        start_angle,
        end_angle,
    };
    let rule = line((0.0, 0.0), (0.0, 5.0));
    assert!(rule.same_points(&line((5.0e-7, 5.0), (0.0, 0.0)), within));
    assert!(!rule.same_points(&line((2.0e-6, 5.0), (0.0, 0.0)), within));
    let quarter = arc(0.5, 2.0);
    assert!(quarter.same_points(&quarter.reversed(), within));
    assert!(quarter.same_points(&arc(0.5 + TAU, 2.0 + TAU), within));
    let (start, end) = quarter.ends();
    assert!(!quarter.same_points(&PlanarSegment::Line { start, end }, within));
    // The other half of the circle has the same ends.
    assert!(!arc(0.0, PI).same_points(&arc(PI, TAU), within));
    assert!(!arc(0.0, PI).same_points(&arc(0.0, -PI), within));
    // Mirrored about the line v = 4, one half is the other.
    let mirrored = |a: Point2, b: Point2| within(Point2::new(a.u, 8.0 - a.v), b);
    assert!(arc(0.0, PI).same_points(&arc(PI, TAU), mirrored));
}

/// The slack of the cover tests.
const EPS_COVER: f64 = 1.0e-7;

fn arc_of(center: (f64, f64), radius: f64, start_angle: f64, end_angle: f64) -> PlanarSegment {
    PlanarSegment::Arc {
        center: Point2::new(center.0, center.1),
        radius: positive_radius(radius),
        start_angle,
        end_angle,
    }
}

fn line_of(start: (f64, f64), end: (f64, f64)) -> PlanarSegment {
    PlanarSegment::Line {
        start: Point2::new(start.0, start.1),
        end: Point2::new(end.0, end.1),
    }
}

#[test]
fn arcs_on_its_circle_cover_an_arc() {
    let arc = |start, end| arc_of((1.0, 2.0), 3.0, start, end);
    let quarter = arc(FRAC_PI_2, PI);
    // Two arcs that meet cover it, in either direction.
    assert!(quarter.covered_by(&[arc(FRAC_PI_2, 2.0), arc(PI, 2.0)], EPS_COVER));
    assert!(!quarter.covered_by(&[arc(FRAC_PI_2, 2.0), arc(2.5, PI)], EPS_COVER));
    // An arc that passes the angle origin, and a whole circle from another seam.
    assert!(arc(-1.0, 1.0).covered_by(&[arc(TAU - 2.0, TAU + 2.0)], EPS_COVER));
    assert!(arc(0.0, TAU).covered_by(&[arc(1.0, 1.0 - TAU)], EPS_COVER));
    for other in [
        arc_of((1.0, 2.0), 4.0, FRAC_PI_2, PI),
        arc_of((1.5, 2.0), 3.0, FRAC_PI_2, PI),
        line_of((1.0, 5.0), (-2.0, 2.0)),
    ] {
        assert!(!quarter.covered_by(&[other], EPS_COVER));
    }
}

#[test]
fn collinear_lines_cover_a_line() {
    let line = line_of((0.0, 0.0), (4.0, 0.0));
    assert!(line.covered_by(
        &[
            line_of((3.0, 0.0), (1.0, 0.0)),
            line_of((-1.0, 0.0), (1.5, 0.0)),
            line_of((2.0, 0.0), (5.0, 0.0)),
        ],
        EPS_COVER
    ));
    assert!(!line.covered_by(
        &[
            line_of((0.0, 0.0), (1.0, 0.0)),
            line_of((2.0, 0.0), (4.0, 0.0)),
        ],
        EPS_COVER
    ));
    assert!(!line.covered_by(&[line_of((0.0, 1.0), (4.0, 1.0))], EPS_COVER));
}

#[test]
fn short_segments_cover_and_are_not_covered() {
    // A chain of lines that are each shorter than the slack covers their sum.
    let slack = 0.25;
    let chain: Vec<_> = (0..10)
        .map(|index| f64::from(index) * 0.2)
        .map(|at| line_of((at, 0.0), (at + 0.2, 0.0)))
        .collect();
    assert!(line_of((0.0, 0.0), (2.0, 0.0)).covered_by(&chain, slack));
    // A segment not longer than the slack is not covered, not even by itself.
    let short = [
        line_of((0.0, 0.0), (0.2, 0.0)),
        arc_of((0.0, 0.0), 2.0, 0.0, 0.1),
    ];
    for segment in &short {
        assert!(!segment.covered_by([segment], slack));
    }
}

/// Offsets that keep every input of the crossing tests exact.
const FAR: [(f64, f64); 4] = [(0.0, 0.0), (712.0, -944.0), (-601.0, 803.0), (936.0, 488.0)];

/// The gap of a near miss.
const NEAR_MISS: f64 = 1.0e-9;

const CROSSING_RADIUS: f64 = 0.5;

fn crossings(arc: &PlanarSegment, chord: (Point2, Point2)) -> Vec<Point2> {
    arc.chord_crossings(chord)
        .expect("arc")
        .into_iter()
        .flatten()
        .collect()
}

fn chord_at((u, v): (f64, f64)) -> (Point2, Point2) {
    (
        Point2::new(u - 1.5, v - 0.5),
        Point2::new(u + 1.5, v + 0.75),
    )
}

#[test]
fn a_small_arc_far_from_the_origin_keeps_its_crossings() {
    let near = crossings(
        &arc_of((0.0, 0.0), CROSSING_RADIUS, 0.0, TAU),
        chord_at((0.0, 0.0)),
    );
    assert_eq!(near.len(), 2);
    for (u, v) in FAR {
        let circle = arc_of((u, v), CROSSING_RADIUS, 0.0, TAU);
        let far = crossings(&circle, chord_at((u, v)));
        assert_eq!(far.len(), 2, "({u}, {v})");
        for (far, near) in far.iter().zip(&near) {
            let error = (far.u - u - near.u).hypot(far.v - v - near.v);
            assert!(error <= EPS_CHORD_DISTANCE, "{far:?}");
        }
        assert_eq!(circle.chord_distance(chord_at((u, v))), 0.0);
        for (start, end) in [(-1.0, 1.0), (1.0, -1.0)] {
            let half = arc_of((u, v), CROSSING_RADIUS, start, end);
            assert_eq!(crossings(&half, chord_at((u, v))).len(), 1, "({u}, {v})");
        }
    }
}

#[test]
fn a_near_miss_is_no_crossing_far_from_the_origin() {
    let circle = arc_of((0.0, 0.0), CROSSING_RADIUS, 0.0, TAU);
    let last = crossings(&circle, chord_at((0.0, 0.0)))[1];
    let angle = last.v.atan2(last.u);
    let along = 1.25_f64.atan2(3.0);
    for (u, v) in FAR {
        let (_, end) = chord_at((u, v));
        for (miss, found) in [(NEAR_MISS, 0), (-NEAR_MISS, 1)] {
            let circle = arc_of((u, v), CROSSING_RADIUS, 0.0, TAU);
            let short = Point2::new(
                u + last.u + miss * along.cos(),
                v + last.v + miss * along.sin(),
            );
            assert_eq!(crossings(&circle, (short, end)).len(), found, "({u}, {v})");
            let open = arc_of((u, v), CROSSING_RADIUS, 0.0, angle - miss / CROSSING_RADIUS);
            assert_eq!(
                crossings(&open, chord_at((u, v))).len(),
                found,
                "({u}, {v})"
            );
        }
    }
}

#[test]
fn a_chord_that_ends_some_representable_steps_before_an_arc_does_not_cross_it() {
    let circle = arc_of((1024.0, 0.0), CROSSING_RADIUS, 0.0, TAU);
    let mut end = 1024.0 + CROSSING_RADIUS;
    for _ in 0..4 {
        end = end.next_down();
    }
    let chord = |end| (Point2::new(1024.0, 0.0), Point2::new(end, 0.0));
    assert!(crossings(&circle, chord(end)).is_empty());
    assert_eq!(
        crossings(&circle, chord(1025.0)),
        [Point2::new(1024.0 + CROSSING_RADIUS, 0.0)]
    );
}

#[test]
fn a_tangent_far_from_the_origin_has_no_pair_of_crossings() {
    for (u, v) in FAR {
        let touch = Point2::new(u + 0.1875, v + 0.25);
        let chord = (
            Point2::new(touch.u - 4.0, touch.v + 3.0),
            Point2::new(touch.u + 4.0, touch.v - 3.0),
        );
        let circle = arc_of((u, v), 0.3125, 0.0, TAU);
        assert_eq!(crossings(&circle, chord), [touch]);
    }
    // The rounded ends of this tangent put it inside the circle.
    let circle = arc_of((591.8, -860.7), 0.75, 0.0, TAU);
    let chord = (
        Point2::new(590.122_753_623_637_4, -862.022_627_911_764_5),
        Point2::new(592.194_005_629_249_9, -858.600_652_586_130_9),
    );
    assert!(
        line_circle_intersections(chord.0, chord.1, Point2::new(591.8, -860.7), 0.75).is_some()
    );
    assert!(crossings(&circle, chord).is_empty());
}

#[test]
fn chord_crossings_keeps_crossing_rounded_just_outside_arc_end() {
    let start_angle = 0.3_f64;
    let end_angle = 1.2_f64;
    let arc = arc_of((0.0, 0.0), 1.0, start_angle, end_angle);
    let slightly_before_start = on_circle(Point2::new(0.0, 0.0), 1.0, start_angle - 1.0e-15);
    let chord = (
        Point2::new(0.0, 0.0),
        Point2::new(slightly_before_start.u * 2.0, slightly_before_start.v * 2.0),
    );
    assert_eq!(crossings(&arc, chord).len(), 1);
}

#[test]
fn segment_circle_crossings_treats_both_sides_of_tangent_within_tolerance_as_touch() {
    let circle = arc_of((0.0, 0.0), 1.0, 0.0, TAU);
    // EPS_CROSSING is 128 * f64::EPSILON (~2.84e-14), so +/-1e-14 lies inside contact.
    for y in [1.0 + 1.0e-14, 1.0 - 1.0e-14] {
        let found = crossings(&circle, (Point2::new(-2.0, y), Point2::new(2.0, y)));
        assert_eq!(found.len(), 1, "y={y}: {found:?}");
    }
}
