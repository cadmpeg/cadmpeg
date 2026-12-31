// SPDX-License-Identifier: Apache-2.0
use super::{loop_crosses_itself, loop_lies_inside, loops_cross, polygon_sides};
use crate::math::Point2;
use crate::numeric::planar::segment::PlanarSegment;
use crate::scalar::PositiveLength;

const EPS_TEST: f64 = 1.0e-9;

fn sides(corners: &[[f64; 2]]) -> Vec<PlanarSegment> {
    polygon_sides(
        &corners
            .iter()
            .map(|&at| Point2::from(at))
            .collect::<Vec<_>>(),
    )
}

fn circle(center: [f64; 2], radius: f64) -> Vec<PlanarSegment> {
    vec![PlanarSegment::Arc {
        center: center.into(),
        radius: PositiveLength::new(radius).unwrap(),
        start_angle: 0.0,
        end_angle: std::f64::consts::TAU,
    }]
}

const SQUARE: [[f64; 2]; 4] = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];

#[test]
fn a_touch_between_two_loops_is_not_a_crossing() {
    let square = sides(&SQUARE);
    for hole in [
        // A corner on a side, a shared corner, a shared piece of a side.
        sides(&[[0.0, 2.0], [2.0, 1.0], [2.0, 3.0]]),
        sides(&[[0.0, 0.0], [2.0, 1.0], [1.0, 2.0]]),
        sides(&[[0.0, 1.0], [2.0, 1.0], [2.0, 3.0], [0.0, 3.0]]),
        circle([1.0, 2.0], 1.0),
    ] {
        assert!(!loops_cross(&square, &hole, EPS_TEST), "{hole:?}");
        assert!(loop_lies_inside(&hole, &square, EPS_TEST), "{hole:?}");
        assert!(!loop_lies_inside(&square, &hole, EPS_TEST), "{hole:?}");
    }
    let beside = sides(&[[4.0, 0.0], [6.0, 0.0], [6.0, 4.0], [4.0, 4.0]]);
    assert!(!loops_cross(&square, &beside, EPS_TEST));
    assert!(!loop_lies_inside(&beside, &square, EPS_TEST));
    assert!(!loops_cross(
        &circle([0.0, 0.0], 2.0),
        &circle([1.0, 0.0], 1.0),
        EPS_TEST
    ));
    assert!(!loops_cross(&square, &square, EPS_TEST));
}

#[test]
fn a_loop_with_parts_on_both_sides_of_another_crosses_it() {
    let square = sides(&SQUARE);
    for other in [
        sides(&[[2.0, 1.0], [6.0, 1.0], [6.0, 3.0], [2.0, 3.0]]),
        // Through two corners.
        sides(&[[0.0, 0.0], [6.0, 6.0], [1.0, 3.0]]),
        circle([4.0, 2.0], 1.0),
    ] {
        assert!(loops_cross(&square, &other, EPS_TEST), "{other:?}");
    }
}

#[test]
fn a_pinched_loop_and_a_slit_do_not_cross_themselves() {
    for loop_ in [
        sides(&SQUARE),
        // Two lobes with one shared corner.
        sides(&[
            [0.0, 0.0],
            [1.0, 1.0],
            [2.0, 0.0],
            [2.0, 2.0],
            [1.0, 1.0],
            [0.0, 2.0],
        ]),
        // A corner on a side.
        sides(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [2.0, 0.0], [0.0, 4.0]]),
        // A keyhole slit to a hole.
        sides(&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 4.0],
            [0.0, 4.0],
            [0.0, 2.0],
            [1.0, 2.0],
            [1.0, 3.0],
            [3.0, 3.0],
            [3.0, 1.0],
            [1.0, 1.0],
            [1.0, 2.0],
            [0.0, 2.0],
        ]),
    ] {
        assert!(!loop_crosses_itself(&loop_, EPS_TEST), "{loop_:?}");
    }
}

#[test]
fn sides_that_pass_through_each_other_cross() {
    for loop_ in [
        sides(&[[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 8.0]]),
        // The crossing is a corner of the loop on both passes.
        sides(&[
            [0.0, 0.0],
            [1.0, 1.0],
            [3.0, 3.0],
            [3.0, 0.0],
            [1.0, 1.0],
            [0.0, 3.0],
        ]),
        // The crossing is a corner on one pass.
        sides(&[[0.0, 0.0], [2.0, 2.0], [4.0, 4.0], [4.0, 0.0], [0.0, 4.0]]),
    ] {
        assert!(loop_crosses_itself(&loop_, EPS_TEST), "{loop_:?}");
    }
}
