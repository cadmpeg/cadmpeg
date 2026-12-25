// SPDX-License-Identifier: Apache-2.0
//! Type 126 property flags measured at the minimum resolution and at the
//! stored digits. The Global minimum resolution of the fixture is 0.001.

use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::polynomial_nurbs_curve_file;
use crate::test_support::{assert_lossless, assert_single_loss, decode};

/// A cubic whose control points span the unit square, the last one `height`
/// above it.
fn square_cubic(prop1: u8, height: &str, normal: &str) -> cadmpeg_ir::codec::DecodeResult {
    let parameters = format!(
        "126,3,3,{prop1},0,1,0,0,0,0,0,1,1,1,1,1,1,1,1,\
         0,0,0,1,0,0,1,1,0,0,1,{height},0,1,{normal};"
    );
    decode(polynomial_nurbs_curve_file(parameters.as_bytes()))
}

#[test]
fn a_curve_off_its_plane_by_less_than_the_resolution_may_state_either_planarity() {
    assert_lossless(&square_cubic(0, "0.0005", "0,0,0"));
    assert_lossless(&square_cubic(1, "0.0005", "0,0,1"));
}

#[test]
fn a_planarity_claim_that_no_reading_supports_is_recovered() {
    for (prop1, height, normal) in [(0, "0", "0,0,0"), (1, "0.5", "0,0,1"), (1, "0", "0,1,0")] {
        assert_single_loss(
            &square_cubic(prop1, height, normal),
            IgesLossCode::SplineClaimRecovered,
        );
    }
}

#[test]
fn a_plane_normal_is_a_unit_to_the_resolution_over_the_curve() {
    assert_lossless(&square_cubic(1, "0", "0,0,0.9999"));
    assert_single_loss(
        &square_cubic(1, "0", "0,0,0.99"),
        IgesLossCode::SplineClaimRecovered,
    );
}

#[test]
fn a_nearly_straight_curve_has_no_unique_plane() {
    let line = |prop1: u8, normal: &str| {
        let parameters = format!(
            "126,2,2,{prop1},0,1,0,0,0,0,1,1,1,1,1,1,0,0,0,0.0015,0.0005,0,2,0,0,0,1,{normal};"
        );
        decode(polynomial_nurbs_curve_file(parameters.as_bytes()))
    };
    assert_lossless(&line(0, "0,0,0"));
}

#[test]
fn a_gap_below_the_resolution_may_state_either_closure() {
    let arch = |prop2: u8, end: &str| {
        let parameters =
            format!("126,2,2,1,{prop2},1,0,0,0,0,1,1,1,1,1,1,0,0,0,1,1,0,{end},0,0,0,1,0,0,1;");
        decode(polynomial_nurbs_curve_file(parameters.as_bytes()))
    };
    assert_lossless(&arch(1, "0.0005"));
    assert_lossless(&arch(0, "0.0005"));
    assert_single_loss(&arch(1, "0.5"), IgesLossCode::SplineClaimRecovered);
}

#[test]
fn an_exactly_closed_curve_that_states_open_is_recovered() {
    let result = decode(polynomial_nurbs_curve_file(
        b"126,3,3,1,0,1,0,0,0,0,0,1,1,1,1,1,1,1,1,0,0,0,1,0,0,1,1,0,0,0,0,0,1,0,0,1;",
    ));
    assert_single_loss(&result, IgesLossCode::SplineClaimRecovered);
}
