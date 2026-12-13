// SPDX-License-Identifier: Apache-2.0

use super::{harmonic_arc, Nurbs};

/// Agreement of evaluated points with their closed form.
const POINT_TOLERANCE: f64 = 1e-12;
/// Agreement of a found parameter with the parameter of its point.
const PARAMETER_TOLERANCE: f64 = 1e-6;

fn close<const N: usize>(a: [f64; N], b: [f64; N]) -> bool {
    a.iter()
        .zip(b)
        .all(|(x, y)| (x - y).abs() <= POINT_TOLERANCE)
}

/// A cubic with distinct interior knots and nonuniform weights.
fn cubic() -> Nurbs<2> {
    Nurbs {
        degree: 3,
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0],
        points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.0, 1.0], [4.0, 0.5]],
        weights: vec![1.0, 2.0, 0.5, 1.5, 1.0],
    }
}

#[test]
fn a_harmonic_arc_lies_on_its_ellipse() {
    let (center, cosine, sine) = ([1.0, 2.0], [3.0, 0.0], [0.0, 1.5]);
    let arc = harmonic_arc(center, cosine, sine, 0.25, 4.0).expect("arc");
    let [low, high] = arc.domain().expect("domain");
    for step in 0..=40 {
        let t = low + (high - low) * f64::from(step) / 40.0;
        let point = arc.point_at(t).expect("point");
        let across = (point[0] - center[0]) / cosine[0];
        let along = (point[1] - center[1]) / sine[1];
        assert!(
            (across * across + along * along - 1.0).abs() <= POINT_TOLERANCE,
            "t = {t}"
        );
    }
    let start = arc.point_at(low).expect("start");
    let end = arc.point_at(high).expect("end");
    assert!(close(
        start,
        [1.0 + 3.0 * 0.25_f64.cos(), 2.0 + 1.5 * 0.25_f64.sin()]
    ));
    assert!(close(
        end,
        [1.0 + 3.0 * 4.0_f64.cos(), 2.0 + 1.5 * 4.0_f64.sin()]
    ));
}

#[test]
fn a_reversed_curve_traces_the_same_points_backward() {
    let curve = cubic();
    let reversed = curve.reversed().expect("reversed");
    for step in 0..=20 {
        let t = f64::from(step) / 20.0;
        assert!(close(
            curve.point_at(t).expect("forward"),
            reversed.point_at(1.0 - t).expect("backward")
        ));
    }
}

#[test]
fn a_segment_keeps_the_points_of_its_interval() {
    let curve = cubic();
    let segment = curve.segment(0.2, 0.7).expect("segment");
    assert_eq!(segment.domain(), Some([0.2, 0.7]));
    assert_eq!(
        segment.knots.len(),
        segment.points.len() + segment.degree + 1
    );
    for step in 0..=20 {
        let t = 0.2 + 0.5 * f64::from(step) / 20.0;
        assert!(close(
            curve.point_at(t).expect("curve"),
            segment.point_at(t).expect("segment")
        ));
    }
}

#[test]
fn a_segment_at_the_domain_ends_is_the_curve() {
    let curve = cubic();
    let segment = curve.segment(0.0, 1.0).expect("segment");
    for step in 0..=10 {
        let t = f64::from(step) / 10.0;
        assert!(close(
            curve.point_at(t).expect("curve"),
            segment.point_at(t).expect("segment")
        ));
    }
}

#[test]
fn a_segment_to_the_end_of_an_unclamped_domain_keeps_its_points() {
    let quadratic = Nurbs {
        degree: 2,
        knots: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
        points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.0, 1.0]],
        weights: vec![1.0, 2.0, 0.5, 1.5],
    };
    let cubic = Nurbs {
        degree: 3,
        knots: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0],
        points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.0, 1.0], [4.0, 0.5]],
        weights: vec![1.0, 2.0, 0.5, 1.5, 1.0],
    };
    for (curve, start, end) in [
        (&quadratic, 2.0, 4.0),
        (&quadratic, 2.5, 4.0),
        (&cubic, 3.0, 5.0),
        (&cubic, 4.5, 5.0),
    ] {
        let segment = curve.segment(start, end).expect("segment");
        assert_eq!(segment.domain(), Some([start, end]));
        assert_eq!(
            segment.knots.len(),
            segment.points.len() + segment.degree + 1
        );
        for step in 0..=20 {
            let t = start + (end - start) * f64::from(step) / 20.0;
            assert!(close(
                curve.point_at(t).expect("curve"),
                segment.point_at(t).expect("segment")
            ));
        }
    }
}

#[test]
fn the_distance_bound_meets_the_nearest_curve_point() {
    let curve = cubic();
    let seeds = curve.seeds().expect("seeds");
    let on = curve.point_at(0.63).expect("point");
    assert!(seeds.distance(on).expect("distance") < PARAMETER_TOLERANCE);
    let off = [on[0] + 0.25, on[1] - 0.5];
    let bound = seeds.distance(off).expect("distance");
    let nearest = curve
        .point_at(seeds.nearest(off).expect("nearest"))
        .expect("point");
    let found = super::squared_distance(nearest, off).sqrt();
    assert!(bound <= found + PARAMETER_TOLERANCE && found <= bound + PARAMETER_TOLERANCE);
}

#[test]
fn the_nearest_parameter_finds_a_curve_point() {
    let curve = cubic();
    let target = curve.point_at(0.63).expect("point");
    let found = curve.nearest(target).expect("nearest");
    assert!((found - 0.63).abs() < PARAMETER_TOLERANCE);
}

#[test]
fn within_matches_the_full_distance_search() {
    let mut curves = vec![cubic()];
    let mut signed = cubic();
    signed.weights[1] = -0.01;
    curves.push(signed);
    let mut tiny = cubic();
    tiny.weights[1] = f64::MIN_POSITIVE / 2.0;
    curves.push(tiny);
    for curve in curves {
        let seeds = curve.seeds().expect("seeded curve");
        for step in 0..=40 {
            let point = curve.point_at(f64::from(step) / 40.0).unwrap();
            for target in [point, [point[0] + 0.2, point[1] - 0.1]] {
                for limit in [0.0, 1e-9, 0.01, 0.1, 1.0, f64::INFINITY] {
                    assert_eq!(
                        seeds.within(target, limit),
                        seeds.distance(target).is_some_and(|gap| gap <= limit)
                    );
                }
            }
        }
    }
}
