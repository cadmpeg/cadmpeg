// SPDX-License-Identifier: Apache-2.0

use super::{faces, segment, winding, Nurbs};

/// The square `[a, b]²` as a loop, counterclockwise when `ccw`.
fn square(a: f64, b: f64, ccw: bool) -> Vec<Nurbs<2>> {
    let corners = [[a, a], [b, a], [b, b], [a, b]];
    let mut curves: Vec<Nurbs<2>> = (0..4)
        .map(|side| segment(corners[side], corners[(side + 1) % 4]))
        .collect();
    if !ccw {
        curves = super::reversed_loop(&curves).unwrap();
    }
    curves
}

#[test]
fn nested_loops_alternate_between_outer_and_inner() {
    let loops = vec![
        square(0.0, 1.0, true),
        square(0.2, 0.8, false),
        square(0.4, 0.6, true),
    ];
    let (faces, assumed) = faces(loops, true).unwrap();
    assert!(!assumed);
    assert_eq!(faces.iter().map(Vec::len).collect::<Vec<_>>(), vec![2, 1]);
    assert!(winding(&faces[0][0]) > 0.0);
    assert!(winding(&faces[0][1]) < 0.0);
    assert!(winding(&faces[1][0]) > 0.0);
}

#[test]
fn loops_of_a_reversed_face_wind_the_other_way() {
    let (faces, assumed) =
        faces(vec![square(0.0, 1.0, true), square(0.2, 0.8, true)], false).unwrap();
    assert!(assumed);
    assert!(winding(&faces[0][0]) < 0.0);
    assert!(winding(&faces[0][1]) > 0.0);
}

#[test]
fn a_loop_with_no_area_is_refused() {
    let flat = vec![
        segment([0.0, 0.0], [1.0, 0.0]),
        segment([1.0, 0.0], [0.0, 0.0]),
    ];
    assert!(faces(vec![flat], true).is_err());
}

#[test]
fn an_inner_loop_joins_the_face_that_holds_it() {
    let loops = vec![
        square(5.0, 6.0, true),
        square(0.0, 1.0, true),
        square(0.2, 0.8, false),
        square(5.2, 5.8, false),
    ];
    let (faces, assumed) = faces(loops.clone(), true).unwrap();
    assert!(!assumed);
    assert_eq!(
        faces,
        [
            vec![loops[0].clone(), loops[3].clone()],
            vec![loops[1].clone(), loops[2].clone()],
        ]
    );
}

#[test]
fn winding_keeps_precision_far_from_origin() {
    let origin = 1.0e7_f64;
    let side = 1.0e-3_f64;
    let ccw = square(origin, origin + side, true);
    let area = winding(&ccw);
    assert!(area > 0.0 && (area - 2.0e-6).abs() < 1.0e-9, "got {area}");
    let cw = square(origin, origin + side, false);
    let reversed = winding(&cw);
    assert!(
        reversed < 0.0 && (reversed + 2.0e-6).abs() < 1.0e-9,
        "got {reversed}"
    );
}

#[test]
fn nesting_checks_all_overlapping_periods_on_a_helical_patch() {
    let ribbon = vec![[0.0, 0.0], [2.0, 0.0], [7.0, 5.0], [5.0, 5.0]];
    let hole = vec![[0.2, 0.05], [0.4, 0.05], [0.4, 0.15], [0.2, 0.15]];
    let found = super::nesting(&[ribbon, hole], [Some(std::f64::consts::TAU), None]).unwrap();
    assert!(found.contains(0, 1));
}

#[test]
fn trim_loops_that_cross_are_refused() {
    let crossing = vec![square(0.0, 0.6, true), square(0.4, 1.0, true)];
    assert!(faces(crossing, true).is_err(), "two loops");
    let corners = [[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.8]];
    let bow: Vec<Nurbs<2>> = (0..4)
        .map(|side| segment(corners[side], corners[(side + 1) % 4]))
        .collect();
    assert!(faces(vec![bow], true).is_err(), "one loop");
}
