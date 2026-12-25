// SPDX-License-Identifier: Apache-2.0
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
fn analytic_intersection_storage_has_fixed_capacity_and_preserves_cardinality() {
    let circle = PlanarSegment::Arc {
        center: Point2::new(0., 0.),
        radius: positive_radius(1.),
        start_angle: 0.,
        end_angle: std::f64::consts::TAU,
    };
    for (height, expected) in [(2., 0), (1., 1), (0., 2)] {
        let points: [Option<Point2>; 2] = circle
            .chord_crossings((Point2::new(-2., height), Point2::new(2., height)))
            .unwrap();
        assert_eq!(points.into_iter().flatten().count(), expected);
    }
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
    // The arc from -pi/4 to 3 pi/4 of the unit circle about (1, 2) passes the
    // points of the circle at the angles 0 and pi/2 only.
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
    // A quarter disc of radius 2 with its corner at (3, 1).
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
    // From (1, 0) over the top to (0, 0), on the circle about (0.5, -0.5).
    let upper = arc((0.5, -0.5), radius, FRAC_PI_4, FRAC_PI_2);
    let inside =
        |center: (f64, f64), point: Point2| (point.u - center.0).hypot(point.v - center.1) < radius;
    // Back along the circle about (0.5, 0.5): a lens, or the long way around.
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
    // A point inside the circle of an arc but on the far side of its chord.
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
