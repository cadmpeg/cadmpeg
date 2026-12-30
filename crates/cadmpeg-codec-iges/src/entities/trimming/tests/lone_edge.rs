// SPDX-License-Identifier: Apache-2.0
//! Boundaries of one closed curve whose ends do not meet exactly.

use crate::loss::IgesLossCode;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::test_support::{code_count, decode};
use cadmpeg_ir::codec::DecodeResult;

fn assert_one_valid_face(result: &DecodeResult) {
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

/// A quadratic spline around a square of side 100 that starts at `start` and
/// ends at `end`.
fn round_spline(status: &'static str, start: &str, end: &str) -> OwnedTestEntity {
    OwnedTestEntity::new(
        126,
        0,
        "ROUND",
        status,
        format!(
            "126,4,2,0,0,1,0,0,0,0,1,2,3,3,3,1,1,1,1,1,{start},0,100,0,0,100,100,0,0,100,0,{end},0,0,3,0,0,1;"
        ),
    )
}

fn plane() -> OwnedTestEntity {
    OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;")
}

#[test]
fn the_gap_of_a_lone_closed_curve_does_not_cover_it() {
    let result = decode(owned_test_file(&[
        plane(),
        round_spline("00010000", "0,0", "0,0.002"),
        OwnedTestEntity::new(142, 0, "ONSURF", "00010000", "142,0,1,0,3,2;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,5;"),
    ]));
    assert_one_valid_face(&result);
    assert_eq!(
        code_count(result.report(), IgesLossCode::BoundaryCurvesApart),
        1
    );
}

/// The ends of the parameter curve meet within the resolution and lie nearer
/// the ends of the model curve in reverse.
#[test]
fn the_nearer_ends_of_a_closed_parameter_curve_do_not_set_its_direction() {
    let result = decode(owned_test_file(&[
        plane(),
        round_spline("00010000", "0,0", "0,0.002"),
        round_spline("00010500", "0,0.0015", "0,0.0007"),
        OwnedTestEntity::new(142, 0, "ONSURF", "00010000", "142,0,1,5,3,3;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,7;"),
    ]));
    assert_one_valid_face(&result);
    assert_eq!(
        code_count(result.report(), IgesLossCode::BoundaryPcurveDisagrees),
        0
    );
    let [coedge] = result.ir().geometry.coedges.as_slice() else {
        panic!("one coedge");
    };
    assert_eq!(coedge.pcurves.len(), 1);
}

/// The support has no value at the first and last points of the parameter
/// curve, which rounding puts below its domain.
#[test]
fn a_parameter_curve_that_starts_outside_the_support_by_rounding_has_its_ends() {
    for (excess, kept) in [("-1.0E-12", 1), ("-0.1", 0)] {
        let result = decode(owned_test_file(&[
            OwnedTestEntity::new(
                128,
                0,
                "SURF",
                "00010000",
                "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,10,0,0,0,10,0,10,10,0,0,1,0,1;",
            ),
            OwnedTestEntity::new(
                106,
                63,
                "MODEL",
                "00010000",
                "106,1,5,0,0,0,10,0,10,10,0,10,0,0;",
            ),
            OwnedTestEntity::new(
                106,
                63,
                "PCURVE",
                "00010500",
                format!("106,1,5,0,{excess},0,1,0,1,1,0,1,{excess},0;"),
            ),
            OwnedTestEntity::new(142, 0, "ONSURF", "00010000", "142,0,1,5,3,3;"),
            OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,7;"),
        ]));
        assert_one_valid_face(&result);
        let pcurves: usize = result
            .ir()
            .geometry
            .coedges
            .iter()
            .map(|coedge| coedge.pcurves.len())
            .sum();
        assert_eq!(pcurves, kept, "excess {excess}");
        assert_eq!(
            code_count(
                result.report(),
                IgesLossCode::BoundaryPcurveOutsideSupportDomain
            ),
            1 - kept
        );
    }
}

/// The first two pieces of a parameter curve are 0.005 of the support parameter apart,
/// more than the resolution in the coordinates of the Type 102. The size of the
/// support gives that step its length.
#[test]
fn the_support_decides_whether_the_pieces_of_a_parameter_curve_join() {
    for (side, apart) in [("0.1", 0), ("10", 1)] {
        let result = decode(owned_test_file(&[
            OwnedTestEntity::new(
                128,
                0,
                "SURF",
                "00010000",
                format!("128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,{side},0,0,0,{side},0,{side},{side},0,0,1,0,1;"),
            ),
            OwnedTestEntity::new(
                106,
                63,
                "MODEL",
                "00010000",
                format!("106,1,5,0,0,0,{side},0,{side},{side},0,{side},0,0;"),
            ),
            OwnedTestEntity::new(106, 11, "FIRST", "00010500", "106,1,3,0,0,0,1,0,1,1;"),
            OwnedTestEntity::new(106, 11, "SECOND", "00010500", "106,1,2,0,0.995,1,0,1;"),
            OwnedTestEntity::new(106, 11, "THIRD", "00010500", "106,1,2,0,0,1,0,0;"),
            OwnedTestEntity::new(102, 0, "PCURVE", "00010500", "102,3,5,7,9;"),
            OwnedTestEntity::new(142, 0, "ONSURF", "00010000", "142,0,1,11,3,3;"),
            OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,13;"),
        ]));
        if apart == 0 {
            assert_one_valid_face(&result);
        }
        assert_eq!(
            code_count(result.report(), IgesLossCode::CompositeCarrierDegraded),
            apart,
            "side {side}"
        );
    }
}
