// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::design::{arc, line};
use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FinitePoint2;

use super::{is_open, wall_sides};

const TOLERANCE: f64 = 1.0e-6;

fn at(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).expect("a finite point")
}

fn polyline(points: &[[f64; 2]]) -> Vec<PlanarCurve> {
    points
        .windows(2)
        .map(|pair| line(pair[0], pair[1]))
        .collect()
}

fn side(curves: &[PlanarCurve]) -> Option<WallSide> {
    let [one, two] = wall_sides(&curves.iter().collect::<Vec<_>>(), TOLERANCE)?;
    let other = match one {
        WallSide::Left => WallSide::Right,
        _ => WallSide::Left,
    };
    assert_eq!(two, other);
    Some(one)
}

#[test]
fn side_one_lies_on_the_side_that_the_chord_closes() {
    for (points, expected) in [
        (&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0]][..], WallSide::Left),
        (
            &[[20.0, 10.0], [20.0, 0.0], [0.0, 0.0]][..],
            WallSide::Right,
        ),
        (
            &[[0.0, 10.0], [0.0, 0.0], [20.0, 0.0], [20.0, 10.0]][..],
            WallSide::Left,
        ),
        (
            &[[20.0, 10.0], [20.0, 0.0], [0.0, 0.0], [0.0, 10.0]][..],
            WallSide::Right,
        ),
    ] {
        assert_eq!(side(&polyline(points)), Some(expected), "{points:?}");
    }
}

#[test]
fn a_chain_that_crosses_its_chord_takes_the_side_of_its_signed_area() {
    for (points, expected) in [
        (
            &[
                [0.0, 0.0],
                [30.0, 0.0],
                [30.0, 10.0],
                [40.0, 10.0],
                [40.0, 8.0],
            ][..],
            WallSide::Left,
        ),
        (
            &[
                [0.0, 0.0],
                [30.0, 0.0],
                [30.0, -10.0],
                [40.0, -10.0],
                [40.0, -8.0],
            ][..],
            WallSide::Right,
        ),
        (
            &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [40.0, 10.0]][..],
            WallSide::Right,
        ),
        (
            &[[0.0, 0.0], [30.0, 0.0], [30.0, 10.0], [40.0, 10.0]][..],
            WallSide::Left,
        ),
    ] {
        assert_eq!(side(&polyline(points)), Some(expected), "{points:?}");
    }
}

/// The last chain sums to a negative rounding residue.
#[test]
fn a_chain_that_bounds_no_area_puts_side_one_on_its_left() {
    for points in [
        &[[0.0, 0.0], [20.0, 0.0]][..],
        &[[20.0, 0.0], [0.0, 0.0]][..],
        &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [20.0, 10.0]][..],
        &[[20.0, 10.0], [10.0, 10.0], [10.0, 0.0], [0.0, 0.0]][..],
        &[[0.2, 0.3], [0.2 + 0.1, 0.3], [0.2 + 0.1, 0.4], [0.4, 0.4]][..],
    ] {
        assert_eq!(side(&polyline(points)), Some(WallSide::Left), "{points:?}");
    }
}

#[test]
fn a_curve_drawn_against_the_chain_follows_the_chain() {
    let curves = [
        line([0.0, 0.0], [20.0, 0.0]),
        line([20.0, 10.0], [20.0, 0.0]),
    ];
    assert_eq!(side(&curves), Some(WallSide::Left));
    let curves = [
        line([20.0, 10.0], [20.0, 0.0]),
        line([0.0, 0.0], [20.0, 0.0]),
    ];
    assert_eq!(side(&curves), Some(WallSide::Right));
}

#[test]
fn an_arc_adds_its_segment_area() {
    let curves = [
        line([0.0, 0.0], [10.0, 0.0]),
        arc([10.0, 10.0], 10.0, -FRAC_PI_2, 0.0),
        line([20.0, 10.0], [20.0, 20.0]),
    ];
    assert_eq!(side(&curves), Some(WallSide::Left));
    let chords = polyline(&[[0.0, 0.0], [10.0, 0.0], [20.0, 10.0], [20.0, 20.0]]);
    assert_eq!(side(&chords), Some(WallSide::Left));
    let bulge = [
        line([0.0, 0.0], [10.0, 0.0]),
        arc([15.0, 0.0], 5.0, std::f64::consts::PI, 0.0),
        line([20.0, 0.0], [30.0, 0.0]),
    ];
    assert_eq!(side(&bulge), Some(WallSide::Left));
    let reversed = [
        line([30.0, 0.0], [20.0, 0.0]),
        arc([15.0, 0.0], 5.0, std::f64::consts::PI, 0.0),
        line([10.0, 0.0], [0.0, 0.0]),
    ];
    assert_eq!(side(&reversed), Some(WallSide::Right));
}

#[test]
fn a_chain_without_one_open_travel_has_no_side() {
    let opposed_first = [
        line([20.0, 0.0], [0.0, 0.0]),
        line([20.0, 0.0], [20.0, 10.0]),
    ];
    let gap = [
        line([0.0, 0.0], [20.0, 0.0]),
        line([21.0, 0.0], [21.0, 10.0]),
    ];
    let closed = polyline(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 0.0]]);
    let point = [PlanarCurve::Point(at(0.0, 0.0))];
    for curves in [&opposed_first[..], &gap[..], &closed[..], &point[..], &[]] {
        assert_eq!(side(curves), None, "{curves:?}");
    }
}

#[test]
fn an_open_chain_is_open_in_any_order_and_sense_of_its_curves() {
    let open = |curves: &[PlanarCurve]| is_open(&curves.iter().collect::<Vec<_>>(), TOLERANCE);
    let [first, second, third] = [
        line([0.0, 0.0], [20.0, 0.0]),
        line([20.0, 10.0], [20.0, 0.0]),
        line([20.0, 10.0], [40.0, 10.0]),
    ];
    for curves in [
        vec![first.clone()],
        vec![first.clone(), second.clone(), third.clone()],
        vec![third.clone(), first.clone(), second.clone()],
        vec![second.clone(), first.clone(), third.clone()],
    ] {
        assert_eq!(open(&curves), Some(true));
    }
    let branch = line([20.0, 0.0], [40.0, 0.0]);
    let closing = line([40.0, 10.0], [0.0, 0.0]);
    for curves in [
        Vec::new(),
        vec![first.clone(), third.clone()],
        vec![first.clone(), second.clone(), branch],
        vec![first, second, third, closing],
    ] {
        assert_eq!(open(&curves), Some(false));
    }
    let triangle = polyline(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 0.0]]);
    let tail = line([0.0, 0.0], [-5.0, 0.0]);
    let there_and_back = polyline(&[[10.0, 0.0], [20.0, 0.0], [10.0, 0.0]]);
    let to_it = line([0.0, 0.0], [10.0, 0.0]);
    let round = arc([5.0, 0.0], 5.0, 0.0, std::f64::consts::TAU);
    let from_it = line([10.0, 0.0], [20.0, 0.0]);
    let apart = line([50.0, 0.0], [60.0, 0.0]);
    for curves in [
        [triangle.clone(), vec![tail]].concat(),
        [there_and_back, vec![to_it]].concat(),
        vec![round, from_it],
        [triangle, vec![apart]].concat(),
    ] {
        assert_eq!(open(&curves), Some(false), "{curves:?}");
    }
    assert_eq!(open(&[PlanarCurve::Point(at(0.0, 0.0))]), None);
}

#[test]
fn closed_loop_with_ellipse_arc_is_not_open() {
    let major = cadmpeg_ir::scalar::UnitVector2::new([1.0, 0.0]).expect("major axis");
    let ellipse_arc = PlanarCurve::Ellipse {
        center: at(0.0, 0.0),
        major,
        radii: [
            cadmpeg_ir::scalar::PositiveLength::new(2.0).unwrap(),
            cadmpeg_ir::scalar::PositiveLength::new(1.0).unwrap(),
        ],
        range: Some([
            cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(std::f64::consts::PI).unwrap(),
        ]),
    };
    let closing = line([-2.0, 0.0], [2.0, 0.0]);
    assert_eq!(is_open(&[&ellipse_arc, &closing], TOLERANCE), Some(false));
}

#[test]
fn wall_sides_ignores_gap_lever_from_origin() {
    let curves = [
        line([1.0e5, 0.0], [1.0e5 + 0.5, -1.0e-5]),
        line([1.0e5 + 0.5, -1.0e-5 + 5.0e-10], [1.0e5 + 1.0, 0.0]),
    ];
    assert_eq!(side(&curves), Some(WallSide::Left));
}

#[test]
fn ends_within_the_document_tolerance_join() {
    let curves = [
        line([0.0, 0.0], [10.0, 0.0]),
        line([10.0 + 1.0e-8, 0.0], [10.0, 10.0]),
    ];
    assert_eq!(
        is_open(&curves.iter().collect::<Vec<_>>(), TOLERANCE),
        Some(true)
    );
    assert_eq!(side(&curves), Some(WallSide::Left));
}

#[test]
fn a_chain_picked_out_of_order_runs_along_the_first_curve() {
    // The chain down, right and up from (0, 10) states Side1 on the left.
    let [down, right, up] = [
        line([0.0, 10.0], [0.0, 0.0]),
        line([0.0, 0.0], [20.0, 0.0]),
        line([20.0, 0.0], [20.0, 10.0]),
    ];
    let listed = [down.clone(), up.clone(), right.clone()];
    assert_eq!(side(&listed), Some(WallSide::Left));
    // The same chain run from its other end.
    let back = line([20.0, 10.0], [20.0, 0.0]);
    let listed = [back, down.clone(), right.clone()];
    assert_eq!(side(&listed), Some(WallSide::Right));
    // A first curve that does not begin the chain states no side.
    for curves in [[right.clone(), up.clone(), down.clone()], [up, down, right]] {
        assert_eq!(side(&curves), None, "{curves:?}");
    }
}

#[test]
fn three_ends_that_weld_only_through_the_middle_one_branch_the_chain() {
    let curves = [
        line([0.0, 0.0], [10.0, 0.0]),
        line([10.0 + 1.6 * TOLERANCE, 0.0], [10.0, 10.0]),
        line([10.0 + 0.8 * TOLERANCE, 0.0], [20.0, 0.0]),
    ];
    assert_eq!(
        is_open(&curves.iter().collect::<Vec<_>>(), TOLERANCE),
        Some(false)
    );
    assert_eq!(side(&curves), None);
}
