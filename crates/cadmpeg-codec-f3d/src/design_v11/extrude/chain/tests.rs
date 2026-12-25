// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::design::{arc, line};
use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

use super::{is_open, wall_sides};

fn at(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).expect("a finite point")
}

/// Lines through `points` in order, each drawn from one point to the next.
fn polyline(points: &[[f64; 2]]) -> Vec<PlanarCurve> {
    points
        .windows(2)
        .map(|pair| line(pair[0], pair[1]))
        .collect()
}

/// The side that Side1 takes, after a check that Side2 takes the other.
fn side(curves: &[PlanarCurve]) -> Option<WallSide> {
    let [one, two] = wall_sides(&curves.iter().collect::<Vec<_>>())?;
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

/// The sign of the area that the chord closes decides the side where the
/// net turn of the chain has the other sense.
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

/// A later curve that runs against the chain counts in the chain's sense.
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

/// An arc adds the area between it and its chord. A chain of collinear
/// chords bounds no area, and its arc then decides the side.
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
    let open = |curves: &[PlanarCurve]| is_open(&curves.iter().collect::<Vec<_>>());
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
