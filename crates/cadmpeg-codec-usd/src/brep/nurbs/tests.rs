// SPDX-License-Identifier: Apache-2.0

use super::Nurbs;

const POINT_TOLERANCE: f64 = 1e-12;
const PARAMETER_TOLERANCE: f64 = 1e-6;

fn close<const N: usize>(a: [f64; N], b: [f64; N]) -> bool {
    a.iter()
        .zip(b)
        .all(|(x, y)| (x - y).abs() <= POINT_TOLERANCE)
}

fn cubic() -> Nurbs<2> {
    Nurbs {
        degree: 3,
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0],
        points: vec![[0.0, 0.0], [1.0, 2.0], [2.0, -1.0], [3.0, 1.0], [4.0, 0.5]],
        weights: vec![1.0, 2.0, 0.5, 1.5, 1.0],
    }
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

#[test]
fn the_nearest_parameter_is_no_farther_than_the_nearest_sample() {
    // Between two samples the curve goes far from the target and comes back
    // less near than the sample is.
    let curve = Nurbs {
        degree: 1,
        knots: vec![0.0, 0.0, 0.495, 0.5, 0.503, 0.506, 1.0, 1.0],
        points: vec![
            [-5.0, 0.0],
            [0.0, 9.0],
            [0.0, 0.1],
            [0.0, 9.0],
            [0.0, 0.2],
            [5.0, 0.0],
        ],
        weights: vec![1.0; 6],
    };
    let seeds = curve.seeds().expect("seeds");
    let ((sample, least), _) = seeds.bracket([0.0, 0.0]);
    assert!((sample - 0.5).abs() < 1e-12);
    let nearest = seeds.nearest([0.0, 0.0]).expect("nearest");
    let point = curve.point_at(nearest).expect("point");
    assert!(super::squared_distance(point, [0.0, 0.0]) <= least);
}

#[test]
fn point_at_returns_none_for_short_knots_without_panicking() {
    let knots = [0.0, 0.0, 0.0, 0.5, 1.0];
    let points = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [3.0, 0.0, 0.0],
    ];
    let weights = [1.0; 4];
    assert!(super::point_at(3, &knots, &points, &weights, 0.5).is_none());
}

#[test]
fn extreme_knot_spans_do_not_overflow_seed_sampling_or_nearest() {
    let line = Nurbs {
        degree: 1,
        knots: vec![-1e308, -1e308, 1e308, 1e308],
        points: vec![[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
        weights: vec![1.0, 1.0],
    };
    let parameter = line.nearest([0.0, 0.0, 0.0]).expect("finite nearest");
    assert!(parameter.is_finite(), "parameter={parameter}");
    let point = line.point_at(parameter).expect("point");
    assert!(close(point, [0.0, 0.0, 0.0]), "{point:?}");
    let owned = line.into_owned_seeds().expect("owned seeds");
    assert!(owned.within([0.0, 0.0, 0.0], 1e-6));
}
