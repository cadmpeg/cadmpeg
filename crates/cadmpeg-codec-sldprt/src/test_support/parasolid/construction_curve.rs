// SPDX-License-Identifier: Apache-2.0
//! Independent neutral-binary wire-curve fixtures.

use cadmpeg_parasolid::test_support::parasolid::construction_curve::{
    linear_spline_body, spline_body,
};

pub(crate) fn stream(points_mm: &[[f64; 3]]) -> Vec<u8> {
    wrapped(&linear_spline_body(points_mm))
}

/// A construction curve of `degree` whose distinct knots are `knots`, each
/// repeated as `multiplicities` states.
pub(crate) fn stream_spline(
    points_mm: &[[f64; 3]],
    degree: u16,
    multiplicities: &[u16],
    knots: &[f64],
) -> Vec<u8> {
    wrapped(&spline_body(points_mm, degree, multiplicities, knots))
}

fn wrapped(body: &[u8]) -> Vec<u8> {
    super::parasolid_with_body(
        ": TRANSMIT FILE created by test",
        "SCH_3201255_32001_13006",
        body,
    )
}
