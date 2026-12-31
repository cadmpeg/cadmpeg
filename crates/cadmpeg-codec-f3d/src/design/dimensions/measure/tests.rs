// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::sketch_measure::{Shape, Straight};
use cadmpeg_ir::math::Vector3;

use super::{only_line_carrier_pair, only_point_and_line, places, separated_by, separation};

fn line(start: [f64; 2], end: [f64; 2]) -> Straight {
    let [start, end] = [start, end].map(|[u, v]| Vector3::new(u, v, 0.0));
    Straight::segment(start, end).unwrap()
}

#[test]
fn only_parallel_lines_are_apart() {
    let first = line([0.0, 0.0], [10.0, 0.0]);
    let apart = |second| separation(Shape::Line(first), Shape::Line(second), 1.0e-6);
    assert_eq!(apart(line([3.0, 2.0], [-1.0, 2.0])), Some(2.0));
    assert_eq!(apart(line([0.0, 0.0], [10.0, 10.0])), None);
    assert_eq!(apart(line([0.0, 2.0], [1.0e-13, 2.0])), None);
}

#[test]
fn points_at_one_place_are_one_operand() {
    let at = |v| Vector3::new(0.0, v, 0.0);
    let points = [("a", at(2.0)), ("b", at(2.0 + 5.0e-7))];
    let lines = [("line", line([0.0, 0.0], [10.0, 0.0]))];
    let is_two = |measured: f64| (measured - 2.0).abs() <= 1.0e-6;
    assert_eq!(
        only_point_and_line(&points, &lines, 1.0e-6, is_two),
        Some(["a", "line"])
    );
    assert_eq!(only_point_and_line(&points, &lines, 0.0, is_two), None);
}

#[test]
fn a_chain_of_near_points_is_one_place() {
    let at = |u| Vector3::new(u, 0.0, 0.0);
    let points = vec![
        ("a", at(0.0)),
        ("c", at(1.6)),
        ("other", at(9.0)),
        ("b", at(0.8)),
    ];
    assert_eq!(places(points, 1.0), [("a", at(0.0)), ("other", at(9.0))]);
}

#[test]
fn the_pieces_of_a_trimmed_line_are_one_carrier() {
    let lines = [
        ("base", line([0.0, 0.0], [10.0, 0.0])),
        ("left", line([0.0, 2.0], [4.0, 2.0])),
        ("right", line([6.0, 2.0], [10.0, 2.0])),
    ];
    let is_two = |measured: f64| (measured - 2.0).abs() <= 1.0e-6;
    assert_eq!(
        only_line_carrier_pair(&lines, 1.0e-6, is_two),
        Some([vec!["base"], vec!["left", "right"]])
    );
    assert_eq!(only_line_carrier_pair(&lines[..2], 1.0e-6, is_two), None);
}

#[test]
fn angle_matches_accepts_reflex_angles() {
    let x = line([0.0, 0.0], [10.0, 0.0]);
    let y = line([0.0, 0.0], [0.0, 10.0]);
    assert!(super::angle_matches(
        x,
        y,
        3.0 * std::f64::consts::FRAC_PI_2,
        1.0e-6
    ));
}

#[test]
fn parallel_lines_are_a_distance_apart_at_both_ends() {
    let first = Shape::Line(line([0.0, 0.0], [1.0e6, 0.0]));
    // The sine is 5e-10: parallel, but 0.5 µm farther at the far end.
    let second = Shape::Line(line([0.0, 10.0], [1.0e6, 10.0005]));
    assert!(!separated_by(first, second, 10.0, 1.0e-4));
}
