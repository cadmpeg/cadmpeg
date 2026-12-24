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
