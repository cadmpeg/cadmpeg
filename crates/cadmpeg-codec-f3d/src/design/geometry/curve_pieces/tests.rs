// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::f64::consts::PI;

const EPS_SAME_POINT: f64 = 1.0e-7;

fn circle_piece(angles: &[f64], ordinal: u32, count: u32, tolerance: f64) -> Option<[f64; 2]> {
    numbered(&circle_pieces(angles, tolerance), ordinal, count)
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

#[test]
fn both_parts_of_the_piece_through_the_ends_of_a_closed_spline_have_numbers() {
    let pieces = |ranges: &[[f64; 2]]| CurvePieces {
        ranges: ranges.to_vec(),
        parameter_tolerance: EPS_SAME_POINT,
        periodic: false,
        closed_spline: true,
    };
    let two = pieces(&[[0.0, 1.0], [1.0, 4.0], [4.0, 6.0]]);
    assert_eq!(two.numbered_through_ends(1, 2, |_| true), Some([0.0, 1.0]));
    assert_eq!(two.numbered_through_ends(2, 2, |_| true), Some([4.0, 6.0]));
    assert_eq!(two.numbered_through_ends(2, 2, |_| false), Some([1.0, 4.0]));

    let three = pieces(&[[0.0, 1.0], [1.0, 2.0], [2.0, 4.0], [4.0, 6.0]]);
    assert_eq!(
        three.numbered_through_ends(2, 3, |_| true),
        Some([4.0, 6.0])
    );
    assert_eq!(
        three.numbered_through_ends(2, 3, |_| false),
        Some([1.0, 2.0])
    );
    assert_eq!(
        three.numbered_through_ends(3, 3, |_| true),
        Some([2.0, 4.0])
    );

    let open = CurvePieces {
        closed_spline: false,
        ..pieces(&[[0.0, 1.0], [1.0, 4.0], [4.0, 6.0]])
    };
    assert_eq!(open.numbered_through_ends(1, 2, |_| true), None);
}
