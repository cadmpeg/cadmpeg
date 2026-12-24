// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::f64::consts::PI;

/// The angular tolerance of these pieces.
const EPS_SAME_POINT: f64 = 1.0e-7;

fn circle_piece(angles: &[f64], ordinal: u32, count: u32, tolerance: f64) -> Option<[f64; 2]> {
    numbered(&circle_pieces(angles, tolerance), ordinal, count)
}

#[test]
fn a_circle_with_no_node_is_one_piece() {
    assert_eq!(circle_piece(&[], 1, 1, EPS_SAME_POINT), Some([0.0, TAU]));
    assert_eq!(circle_piece(&[], 2, 1, EPS_SAME_POINT), None);
    assert_eq!(circle_piece(&[], 1, 2, EPS_SAME_POINT), None);
}

#[test]
fn circle_pieces_start_with_the_piece_that_holds_angle_zero() {
    let angles = [1.0, 2.0, 4.0, 5.0];
    assert_eq!(
        circle_piece(&angles, 1, 4, EPS_SAME_POINT),
        Some([5.0, 1.0 + TAU])
    );
    assert_eq!(
        circle_piece(&angles, 2, 4, EPS_SAME_POINT),
        Some([1.0, 2.0])
    );
    assert_eq!(
        circle_piece(&angles, 3, 4, EPS_SAME_POINT),
        Some([2.0, 4.0])
    );
    assert_eq!(
        circle_piece(&angles, 4, 4, EPS_SAME_POINT),
        Some([4.0, 5.0])
    );
}

#[test]
fn a_node_at_angle_zero_starts_the_first_circle_piece() {
    let angles = [0.0, PI, 4.0];
    assert_eq!(circle_piece(&angles, 1, 3, EPS_SAME_POINT), Some([0.0, PI]));
    assert_eq!(
        circle_piece(&angles, 3, 3, EPS_SAME_POINT),
        Some([4.0, TAU])
    );
}

#[test]
fn circle_pieces_reject_a_wrong_count_or_ordinal() {
    let angles = [1.0, 2.0, 4.0, 5.0];
    assert_eq!(circle_piece(&angles, 1, 3, EPS_SAME_POINT), None);
    assert_eq!(circle_piece(&angles, 0, 4, EPS_SAME_POINT), None);
    assert_eq!(circle_piece(&angles, 5, 4, EPS_SAME_POINT), None);
}

#[test]
fn nodes_on_both_sides_of_angle_zero_are_one_node() {
    let on_circle = |angle: f64| Point2::new(1.0 + 3.0 * angle.cos(), 2.0 + 3.0 * angle.sin());
    let angles = circle_angles(
        &[on_circle(-1.0e-8), on_circle(PI), on_circle(1.0e-8)],
        Point2::new(1.0, 2.0),
        PositiveLength::try_from(3.0).unwrap(),
        EPS_SAME_POINT,
    );
    assert_eq!(angles.len(), 2);
    assert!(angles[0] <= EPS_SAME_POINT && (angles[1] - PI).abs() <= EPS_SAME_POINT);
}

#[test]
fn numerical_0922b_large_line_split() {
    for scale in [1., 1e200] {
        let line = SketchGeometry::line(Point2::new(0., 0.), Point2::new(scale, 0.)).unwrap();
        let r = split_parameters(&line, [0., 1.], &[Point2::new(0.5 * scale, 0.)], 1.0e-6).unwrap();
        assert_eq!(r, vec![0., 0.5, 1.]);
    }
}
