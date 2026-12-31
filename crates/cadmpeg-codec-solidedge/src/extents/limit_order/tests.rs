// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::design::regions::chains::Link;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, PositiveLength};

use super::super::{LinearForm, PlanarCurve};
use super::OpenChain;

fn point([u, v]: [f64; 2]) -> FinitePoint2 {
    FinitePoint2::new(Point2 { u, v }).unwrap()
}

fn line(start: [f64; 2], end: [f64; 2]) -> PlanarCurve {
    PlanarCurve::Line {
        start: point(start),
        end: point(end),
    }
}

/// An arc about the origin of the sketch.
fn arc(radius: f64, start: f64, end: f64) -> PlanarCurve {
    PlanarCurve::Arc {
        center: point([0.0; 2]),
        radius: PositiveLength::new(radius).unwrap(),
        start: Angle::new(start).unwrap(),
        end: Angle::new(end).unwrap(),
    }
}

/// Whether the left and the right side of the walk through `curves`, each run
/// forward, keep the sign of `gap`.
fn kept(curves: &[PlanarCurve], against: bool, gap: LinearForm) -> [bool; 2] {
    let links = (0..curves.len())
        .map(|curve| Link {
            curve,
            reversed: false,
        })
        .collect::<Vec<_>>();
    let chain = OpenChain::new(&links, against, curves);
    [false, true].map(|right| chain.keeps_sign(gap, right))
}

/// Negative where `u < -beyond`.
fn falls_before(beyond: f64) -> LinearForm {
    LinearForm {
        constant: beyond,
        slope: [1.0, 0.0],
    }
}

#[test]
fn the_direction_of_the_walk_exchanges_the_sides() {
    // Negative where `u > 30`, on the right of a line along `+v`.
    let gap = LinearForm {
        constant: 30.0,
        slope: [-1.0, 0.0],
    };
    let upright = [line([0.0, 0.0], [0.0, 10.0])];
    assert_eq!(kept(&upright, false, gap), [true, false]);
    assert_eq!(kept(&upright, true, gap), [false, true]);
}

#[test]
fn an_extension_that_cuts_the_top_of_an_arc_meets_the_chain() {
    // The top of the arc is at `v = 100`. An extension 0.01 lower cuts it over
    // an angle of less than two degrees.
    let start = -1.406_25_f64.to_radians();
    let end = 178.593_75_f64.to_radians();
    let at = |angle: f64| [100.0 * angle.cos(), 100.0 * angle.sin()];
    for (height, expected) in [(100.01, [false, true]), (99.99, [false, false])] {
        let chain = [
            line([200.0, -12.0], at(start)),
            arc(100.0, start, end),
            line(at(end), [-200.0, height]),
            line([-200.0, height], [-150.0, height]),
        ];
        assert_eq!(kept(&chain, false, falls_before(300.0)), expected);
    }
}

#[test]
fn a_spline_and_not_its_poles_stops_an_extension() {
    // The poles reach `v = 20` and the curve reaches three quarters of that.
    let spline = PlanarCurve::Nurbs(
        PcurveNurbs::from_lanes(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            [[0.0, 0.0], [0.0, 20.0], [10.0, 20.0], [10.0, 0.0]]
                .map(point)
                .to_vec(),
            None,
            false,
        )
        .unwrap(),
    );
    for (height, expected) in [(18.0, [true, false]), (14.0, [false, false])] {
        let chain = [
            line([-10.0, height], [-20.0, height]),
            line([-20.0, height], [0.0, 0.0]),
            spline.clone(),
            line([10.0, 0.0], [10.0, -20.0]),
        ];
        assert_eq!(kept(&chain, false, falls_before(30.0)), expected);
    }
}

#[test]
fn a_constant_gap_keeps_its_sign_past_an_unsettled_end() {
    let half = [arc(10.0, 0.0, std::f64::consts::PI)];
    let constant = LinearForm {
        constant: 5.0,
        slope: [0.0; 2],
    };
    assert_eq!(kept(&half, false, constant), [true, true]);
    assert_eq!(kept(&half, false, falls_before(30.0)), [false, false]);
}
