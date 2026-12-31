// SPDX-License-Identifier: Apache-2.0
//! The limits of a bounded conic that becomes a B-spline.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::eval::edge_range::forward_range;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::scalar::IncreasingParameterInterval;

const EPS_CURVE_CONVERSION_EXACT_GEOMETRY: f64 = 1.0e-12;

pub(crate) const ANGULAR_TOLERANCE: f64 =
    std::f64::consts::TAU * EPS_CURVE_CONVERSION_EXACT_GEOMETRY;

pub(crate) const TURN_ARCS: u32 = 4;

pub(super) fn angularly_equal(left: f64, right: f64) -> bool {
    (left - right).abs() <= ANGULAR_TOLERANCE
}

pub(super) fn arc_range([start, end]: [f64; 2]) -> Option<[f64; 2]> {
    let sweep = f64::rem_euclid(end - start, std::f64::consts::TAU);
    let end = if angularly_equal(sweep, 0.0) {
        start
    } else {
        end
    };
    forward_range(
        [start, end],
        IncreasingParameterInterval::TURN,
        ANGULAR_TOLERANCE,
    )
}

pub(crate) fn turn_arc(interval: [f64; 2]) -> Option<RationalArc> {
    (interval[1] - interval[0] <= std::f64::consts::TAU + ANGULAR_TOLERANCE)
        .then(|| RationalArc::circular(interval, interval))
        .flatten()
}

#[cfg(test)]
mod tests;
