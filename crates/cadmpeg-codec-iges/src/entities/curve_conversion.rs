// SPDX-License-Identifier: Apache-2.0
//! The limits of a bounded conic that becomes a B-spline.

use cadmpeg_ir::geometry::nurbs::arc::RationalArc;

const EPS_CURVE_CONVERSION_EXACT_GEOMETRY: f64 = 1.0e-12;

/// Angular slack this module allows when bounding or dividing a sweep.
pub(crate) const ANGULAR_TOLERANCE: f64 =
    std::f64::consts::TAU * EPS_CURVE_CONVERSION_EXACT_GEOMETRY;

/// The arcs of one turn, the most that a bounded conic of an IGES file takes.
pub(crate) const TURN_ARCS: u32 = 4;

pub(super) fn angularly_equal(left: f64, right: f64) -> bool {
    (left - right).abs() <= ANGULAR_TOLERANCE
}

/// The arc over an increasing angle `interval` of at most one turn, on knots
/// that are the angles.
pub(crate) fn turn_arc(interval: [f64; 2]) -> Option<RationalArc> {
    (interval[1] - interval[0] <= std::f64::consts::TAU + ANGULAR_TOLERANCE)
        .then(|| RationalArc::circular(interval, interval))
        .flatten()
}

#[cfg(test)]
mod tests;
