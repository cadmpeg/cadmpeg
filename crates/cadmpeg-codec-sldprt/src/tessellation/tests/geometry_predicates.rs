// SPDX-License-Identifier: Apache-2.0

use super::super::{
    chordal_hole_constraint, circular_outer_and_holes, planar_arc_segments, polygon_contains,
    triangle_crosses_hole, triangulate_polygon, CircularHole, PlanarHole, TrimPolygon,
    EPS_DISPLAY_QUANTIZATION, MAX_PLANAR_TRIM_ARC_SEGMENTS,
};
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segments_intersect;
const EPS_DISTANCE: f64 = 1e-7;
#[test]
fn numerical_audit_tessellation_keeps_small_crossings_and_triangles() {
    for d in [1., 1e-4] {
        assert!(segments_intersect(
            Point2::new(-d, 0.),
            Point2::new(d, 0.),
            Point2::new(0., -d),
            Point2::new(0., d),
            EPS_DISTANCE
        ));
        let p = [Point2::new(0., 0.), Point2::new(d, 0.), Point2::new(0., d)];
        assert!(TrimPolygon::new(p.to_vec()).is_simple(EPS_DISTANCE));
        assert_eq!(
            triangulate_polygon(
                &TrimPolygon::new(p.to_vec()),
                EPS_DISTANCE,
                &WorkBudget::new(usize::MAX)
            ),
            Some(vec![p])
        );
        let square = [
            Point2::new(0., 0.),
            Point2::new(d, 0.),
            Point2::new(d, d),
            Point2::new(0., d),
        ];
        assert_eq!(
            triangulate_polygon(
                &TrimPolygon::new(square.to_vec()),
                EPS_DISTANCE,
                &WorkBudget::new(usize::MAX)
            )
            .unwrap()
            .len(),
            2
        );
    }
}
#[test]
fn numerical_audit_tessellation_keeps_translated_area() {
    for offset in [0., 1e8] {
        let p = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]
            .map(|p| Point2::new(offset + p[0], offset + p[1]));
        assert_eq!(
            cadmpeg_ir::numeric::planar::polygon_area_twice(&p)
                .map(cadmpeg_ir::scalar::FiniteReal::get),
            Some(2.)
        );
        assert!(TrimPolygon::new(p.to_vec()).is_simple(EPS_DISTANCE));
    }
}

#[test]
fn planar_trim_accepts_concave_simple_loops_and_rejects_crossings() {
    const CONTAINMENT_TOLERANCE: f64 = 1.0e-9;
    let concave = vec![
        Point2::new(0.0, 0.0),
        Point2::new(4.0, 0.0),
        Point2::new(4.0, 4.0),
        Point2::new(2.0, 4.0),
        Point2::new(2.0, 2.0),
        Point2::new(0.0, 2.0),
    ];
    assert!(TrimPolygon::new(concave.clone()).is_simple(CONTAINMENT_TOLERANCE));
    assert!(PlanarHole::polygon(
        TrimPolygon::new(concave.clone()),
        CONTAINMENT_TOLERANCE,
        &WorkBudget::new(usize::MAX)
    )
    .is_some());
    assert!(polygon_contains(
        &concave,
        Point2::new(1.0, 1.0),
        CONTAINMENT_TOLERANCE
    ));
    assert!(polygon_contains(
        &concave,
        Point2::new(3.0, 3.0),
        CONTAINMENT_TOLERANCE
    ));
    assert!(!polygon_contains(
        &concave,
        Point2::new(1.0, 3.0),
        CONTAINMENT_TOLERANCE
    ));

    let crossing = [
        Point2::new(0.0, 0.0),
        Point2::new(4.0, 4.0),
        Point2::new(0.0, 4.0),
        Point2::new(4.0, 0.0),
    ];
    assert!(!TrimPolygon::new(crossing.to_vec()).is_simple(CONTAINMENT_TOLERANCE));
}

const EPS_FOLLOWUP_ARC_SAGITTA: f64 = 1e-9;

#[test]
fn numerical_followup_arc_error_retains_the_sagitta_at_the_segment_cap() {
    let (segments, error) =
        planar_arc_segments(1e-5, 1e12, EPS_FOLLOWUP_ARC_SAGITTA).expect("segment count is exact");
    assert_eq!(segments, MAX_PLANAR_TRIM_ARC_SEGMENTS);
    let expected = 2e12
        * (1e-5
            / (4.0
                * cadmpeg_core::convert::f64_from_index(segments)
                    .expect("segment count is exact")))
        .sin()
        .powi(2);
    assert!(error > EPS_FOLLOWUP_ARC_SAGITTA);
    assert!((error / expected - 1.0).abs() <= 4.0 * f64::EPSILON);
}

#[test]
fn a_triangle_between_the_chords_and_the_circle_of_a_hole_does_not_cross_it() {
    let hole = CircularHole {
        center: Point2::new(0.0, 0.0),
        radius: 1.0,
    };
    let corner = |index: u32| {
        let angle = f64::from(index) * std::f64::consts::TAU / 6.0;
        Point2::new(angle.cos(), angle.sin())
    };
    let (start, next) = (corner(0), corner(1));
    let beyond = Point2::new(
        start.u + 3.0 * (next.u - start.u) + 0.1,
        start.v + 3.0 * (next.v - start.v) + 0.1,
    );
    let outside = Point2::new(3.0, 0.0);
    let mut points = (0..6).map(corner).collect::<Vec<_>>();
    points.extend([beyond, outside]);
    let (exclusion, boundary) =
        chordal_hole_constraint(hole, &points, EPS_DISPLAY_QUANTIZATION).unwrap();
    let crosses =
        |triangle| triangle_crosses_hole(triangle, exclusion, boundary, EPS_DISPLAY_QUANTIZATION);
    assert!(!crosses([start, beyond, outside]));
    assert!(crosses([start, beyond, Point2::new(-3.0, 0.5)]));
}

#[test]
fn chordal_hole_constraint_uses_the_boundary_sampling_sagitta() {
    let hole = CircularHole {
        center: Point2::new(0.0, 0.0),
        radius: 1.0,
    };
    let boundary = (0..6)
        .map(|index| {
            let angle = f64::from(index) * std::f64::consts::TAU / 6.0;
            Point2::new(angle.cos(), angle.sin())
        })
        .collect::<Vec<_>>();
    let mut chordal = boundary.clone();
    let angle = std::f64::consts::PI / 6.0;
    chordal.push(Point2::new(0.9 * angle.cos(), 0.9 * angle.sin()));
    let (exclusion, boundary_circle) =
        chordal_hole_constraint(hole, &chordal, EPS_DISPLAY_QUANTIZATION).unwrap();
    assert_eq!(boundary_circle.radius, hole.radius);
    assert!(exclusion.radius < hole.radius);
    assert!(exclusion.radius > 0.8);

    let mut deep = boundary;
    deep.push(Point2::new(0.7 * angle.cos(), 0.7 * angle.sin()));
    assert!(chordal_hole_constraint(hole, &deep, EPS_DISPLAY_QUANTIZATION).is_none());

    let interior = vec![Point2::new(0.5, 0.0), Point2::new(0.0, 0.5)];
    assert!(chordal_hole_constraint(hole, &interior, EPS_DISPLAY_QUANTIZATION).is_none());
}

#[test]
fn circular_planar_bounds_choose_one_enclosing_outer() {
    let circles = vec![
        CircularHole {
            center: Point2::new(0.0, 0.0),
            radius: 10.0,
        },
        CircularHole {
            center: Point2::new(6.0, 0.0),
            radius: 2.0,
        },
        CircularHole {
            center: Point2::new(-6.0, 0.0),
            radius: 2.0,
        },
    ];
    let (outer, holes) = circular_outer_and_holes(&circles, EPS_DISPLAY_QUANTIZATION).unwrap();
    assert_eq!(outer.radius, 10.0);
    assert_eq!(holes.len(), 2);

    let ambiguous = vec![
        CircularHole {
            center: Point2::new(0.0, 0.0),
            radius: 10.0,
        },
        CircularHole {
            center: Point2::new(0.0, 0.0),
            radius: 10.0,
        },
    ];
    assert!(circular_outer_and_holes(&ambiguous, EPS_DISPLAY_QUANTIZATION).is_none());
}

#[test]
fn boundaries_meet_where_an_edge_pair_intersects() {
    let ring = |center: Point2, radius: f64, ripple: f64, count: u32| {
        (0..count)
            .map(|index| {
                let angle = f64::from(index) * std::f64::consts::TAU / f64::from(count);
                let reach = radius * (1.0 + ripple * (5.0 * angle).sin());
                Point2::new(
                    center.u + reach * angle.cos(),
                    center.v + reach * angle.sin(),
                )
            })
            .collect::<Vec<_>>()
    };
    let first = ring(Point2::new(0.0, 0.0), 1.0, 0.2, 37);
    let mut answers = [0, 0];
    for step in 0..24_u32 {
        for radius in [0.1, 0.5, 1.0, 1.4, 3.0] {
            let center = Point2::new(f64::from(step) * 0.11, f64::from(step) * 0.07);
            let second = ring(center, radius, 0.1, 23);
            for tolerance in [0.0, EPS_DISTANCE, 0.05] {
                let edges = |ring: &[Point2]| {
                    (0..ring.len())
                        .map(|index| [ring[index], ring[(index + 1) % ring.len()]])
                        .collect::<Vec<_>>()
                };
                let expected = edges(&first).iter().any(|[a, b]| {
                    edges(&second)
                        .iter()
                        .any(|[c, d]| segments_intersect(*a, *b, *c, *d, tolerance))
                });
                assert_eq!(
                    super::super::boundaries_meet(
                        &TrimPolygon::new(first.clone()),
                        &TrimPolygon::new(second.clone()),
                        tolerance,
                        &WorkBudget::new(first.len() * second.len() + first.len() + second.len()),
                    ),
                    Some(expected)
                );
                answers[usize::from(expected)] += 1;
            }
        }
    }
    assert!(answers.iter().all(|count| *count > 0));
}

#[test]
fn triangulate_polygon_tracks_prev_edge_blocker_and_clips_cleanly() {
    let polygon = [
        Point2::new(-1.0, -1.0),
        Point2::new(4.0, -3.0),
        Point2::new(-1.0, 5.0),
        Point2::new(-1.0, 2.0),
        Point2::new(-6.0, 7.0),
        Point2::new(-7.0, -7.0),
        Point2::new(-6.0, -3.0),
    ];
    let trim = TrimPolygon::new(polygon.to_vec());
    assert!(trim.is_simple(EPS_DISTANCE));
    let triangles = triangulate_polygon(&trim, EPS_DISTANCE, &WorkBudget::new(10_000))
        .expect("simple polygon triangulates");
    assert_eq!(triangles.len(), polygon.len() - 2);
}
