// SPDX-License-Identifier: Apache-2.0
use crate::geometry::nurbs::homogeneous::HomogeneousSpline;
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::Point2;

const FIVE: [[f64; 2]; 5] = [[0.0, 0.0], [1.0, 2.0], [3.0, 1.0], [4.0, 4.0], [6.0, 3.0]];

fn chords(points: &[[f64; 2]]) -> Vec<f64> {
    points
        .windows(2)
        .map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]))
        .collect()
}

fn through(points: &[[f64; 2]], spans: &[f64]) -> Option<PcurveNurbs> {
    let points: Vec<_> = points.iter().map(|&[u, v]| Point2::new(u, v)).collect();
    PcurveNurbs::natural_cubic(&points, spans)
}

/// The four Bezier points of each span of the spline.
fn pieces(points: &[[f64; 2]], spans: &[f64]) -> Vec<[[f64; 2]; 4]> {
    let curve = through(points, spans).expect("a spline through the points");
    HomogeneousSpline::from(&curve)
        .bezier_spans()
        .expect("Bezier spans")
        .iter()
        .map(|span| std::array::from_fn(|i| [span.controls[i][0], span.controls[i][1]]))
        .collect()
}

fn assert_near(a: [f64; 2], b: [f64; 2]) {
    assert!(
        (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-12,
        "{a:?} is not {b:?}"
    );
}

fn second_derivative_at_start(piece: &[[f64; 2]; 4]) -> [f64; 2] {
    std::array::from_fn(|axis| piece[0][axis] - 2.0 * piece[1][axis] + piece[2][axis])
}

fn second_derivative_at_end(piece: &[[f64; 2]; 4]) -> [f64; 2] {
    std::array::from_fn(|axis| piece[1][axis] - 2.0 * piece[2][axis] + piece[3][axis])
}

#[test]
fn the_pieces_join_the_points_in_order() {
    let points = [[0.0, 0.0], [1.0, 2.0], [3.0, 1.0], [4.0, 4.0]];
    let pieces = pieces(&points, &chords(&points));
    assert_eq!(pieces.len(), 3);
    for (index, piece) in pieces.iter().enumerate() {
        assert_near(piece[0], points[index]);
        assert_near(piece[3], points[index + 1]);
    }
}

#[test]
fn the_ends_have_zero_curvature() {
    let pieces = pieces(&FIVE, &chords(&FIVE));
    let first = second_derivative_at_start(&pieces[0]);
    let last = second_derivative_at_end(&pieces[pieces.len() - 1]);
    for component in 0..2 {
        assert!(first[component].abs() < 1e-9);
        assert!(last[component].abs() < 1e-9);
    }
}

#[test]
fn the_second_derivative_is_continuous_at_each_point() {
    let spans = chords(&FIVE);
    for (index, join) in pieces(&FIVE, &spans).windows(2).enumerate() {
        let before = second_derivative_at_end(&join[0]);
        let after = second_derivative_at_start(&join[1]);
        for component in 0..2 {
            let left = before[component] / spans[index].powi(2);
            let right = after[component] / spans[index + 1].powi(2);
            assert!((left - right).abs() < 1e-9);
        }
    }
}

#[test]
fn two_points_give_one_straight_span() {
    let points = [[0.0, 0.0], [3.0, 3.0]];
    let pieces = pieces(&points, &chords(&points));
    assert_eq!(pieces.len(), 1);
    assert_near(pieces[0][1], [1.0, 1.0]);
    assert_near(pieces[0][2], [2.0, 2.0]);
}

#[test]
fn one_point_has_no_span() {
    assert!(through(&[[0.0, 0.0]], &[]).is_none());
}

#[test]
fn each_inner_point_is_one_knot_at_its_chord_length() {
    let points = [[0.0, 0.0], [3.0, 4.0], [6.0, 0.0]];
    let curve = through(&points, &chords(&points)).expect("a spline through the points");
    assert_eq!(
        curve.knots().as_slice(),
        [0.0, 0.0, 0.0, 0.0, 5.0, 10.0, 10.0, 10.0, 10.0]
    );
    assert_eq!(curve.control_points().len(), points.len() + 2);
}

#[test]
fn a_very_short_span_keeps_the_points() {
    let points = [[100.0, 0.0], [110.0, 20.0], [110.0, 20.0], [130.0, 10.0]];
    let mut spans = chords(&points);
    spans[1] = 1e-9;
    for (index, piece) in pieces(&points, &spans).iter().enumerate() {
        assert_near(piece[0], points[index]);
        assert_near(piece[3], points[index + 1]);
    }
}

#[test]
fn a_span_of_no_length_has_no_spline() {
    assert!(through(&FIVE, &[1.0, 1.0, 0.0, 1.0]).is_none());
}
