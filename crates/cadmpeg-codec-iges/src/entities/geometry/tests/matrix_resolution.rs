// SPDX-License-Identifier: Apache-2.0
//! Type 124 matrices whose roundoff is measured against Global fields 19 and 20.

use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::transformed_circular_arc_file_with_global;
use crate::test_support::test_owned::{
    owned_test_file_with_fields, DirectoryFields, OwnedTestEntity,
};
use crate::test_support::{
    assert_lossless, assert_single_loss, assert_valid_model, decode, mentions,
};
use cadmpeg_ir::unknown::part::Cause;

const ARC: &[u8] = b"100,0,0,0,1,0,0,1;";

/// A unit arc whose center is 1000 mm from the origin of its definition space.
const FAR_ARC: &[u8] = b"100,0,1000,0,1001,0,1000,1;";

const LONG_AXIS: &[u8] = b"124,1.0000001D0,0D0,0D0,0D0,0D0,1D0,0D0,0D0,0D0,0D0,1D0,0D0;";

/// A millimetre Global Section with the given fields 19 and 20.
pub(super) fn global(resolution: &str, maximum_coordinate: &str) -> Vec<u8> {
    format!(
        "1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,\
         15H20260714.000000,{resolution},{maximum_coordinate},6Hauthor,3Horg,11,0,0H,0H;"
    )
    .into_bytes()
}

fn decoded(form: i64, matrix: &[u8], global: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    decode(transformed_circular_arc_file_with_global(
        form, matrix, ARC, global,
    ))
}

fn assert_given_up(result: &cadmpeg_ir::codec::DecodeResult, case: &str) {
    assert!(result.ir().geometry.curves.is_empty(), "{case}");
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == Cause::Undecoded.kind() && loss.message.contains("not orthonormal")
        }),
        "{case}: {:#?}",
        result.report().losses
    );
}

#[test]
fn matrix_roundoff_below_the_minimum_resolution_is_canonicalized() {
    let result = decoded(0, LONG_AXIS, &global("0.001", "1000.0"));

    let circle = super::first_circle(&result);
    assert!((circle.radius().get() - 1.0).abs() < 1.0e-12);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn matrix_roundoff_that_can_move_a_point_of_the_arc_by_the_resolution_is_given_up() {
    for (arc, resolution, decoded) in [
        (ARC, "0.0001", true),
        (ARC, "0.0", false),
        (FAR_ARC, "0.001", true),
        (FAR_ARC, "0.0001", false),
    ] {
        for maximum_coordinate in ["0.0", "1000.0", "100000.0"] {
            let result = decode(transformed_circular_arc_file_with_global(
                0,
                LONG_AXIS,
                arc,
                &global(resolution, maximum_coordinate),
            ));
            let case = format!("resolution={resolution}, maximum={maximum_coordinate}");
            if decoded {
                assert_eq!(result.ir().geometry.curves.len(), 1, "{case}");
                assert_lossless(&result);
                assert_valid_model(result.ir());
            } else {
                assert_given_up(&result, &case);
            }
        }
    }
}

#[test]
fn matrix_roundoff_of_an_entity_without_a_stated_reach_is_measured_at_the_maximum_coordinate() {
    let far_translation: &[u8] =
        b"124,1.0000001D0,0D0,0D0,10000D0,0D0,1D0,0D0,0D0,0D0,0D0,1D0,0D0;";
    for (matrix, resolution, maximum_coordinate, decoded) in [
        (LONG_AXIS, "0.001", "1000.0", true),
        (LONG_AXIS, "0.001", "10000.0", false),
        (LONG_AXIS, "0.0001", "1000.0", false),
        (LONG_AXIS, "0.001", "0.0", false),
        (LONG_AXIS, "0.0", "1000.0", false),
        (far_translation, "0.001", "1000.0", false),
    ] {
        let result = decode(owned_test_file_with_fields(
            &[
                OwnedTestEntity::new(124, 0, "FRAME", "00000000", matrix),
                OwnedTestEntity::new(110, 0, "LINE", "00000000", "110,0,0,0,1,0,0;"),
            ],
            &global(resolution, maximum_coordinate),
            DirectoryFields {
                transforms: &[(3, 1)],
                ..DirectoryFields::default()
            },
        ));
        let case = format!("resolution={resolution}, maximum={maximum_coordinate}");
        if decoded {
            assert_eq!(result.ir().geometry.curves.len(), 1, "{case}");
            assert_lossless(&result);
        } else {
            assert_given_up(&result, &case);
        }
    }
}

#[test]
fn matrix_roundoff_does_not_excuse_the_handedness_of_the_other_form() {
    let result = decoded(1, LONG_AXIS, &global("0.001", "1000.0"));

    assert!(result.ir().geometry.curves.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == Cause::Unreadable.kind()
            && loss.message.contains("determinant disagrees with form 1")
    }));
}

#[test]
fn matrix_roundoff_below_a_parent_matrix_is_given_up() {
    let result = decode(owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(124, 0, "PARENT", "00000000", "124,1,0,0,0,0,1,0,0,0,0,1,0;"),
            OwnedTestEntity::new(124, 0, "FRAME", "00000000", LONG_AXIS),
            OwnedTestEntity::new(100, 0, "ARC", "00000000", ARC),
        ],
        &global("0.001", "1000.0"),
        DirectoryFields {
            transforms: &[(3, 1), (5, 3)],
            ..DirectoryFields::default()
        },
    ));

    assert!(result.ir().geometry.curves.is_empty());
    assert!(mentions(result.report(), "not orthonormal"));
}

#[test]
fn matrix_real_unit_residuals_within_declared_significance_are_admitted() {
    let matrix = b"124,-1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,8.9E-8,0.0,-1.0,0.0;";
    let result = decoded(0, matrix, &global("0.001", "0.0"));

    let circle = super::first_circle(&result);
    assert!((circle.radius().get() - 1.0).abs() < 1.0e-12);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn spline_range_roundoff_below_minimum_resolution_near_zero_knot_is_clamped() {
    let clamped = decode(owned_test_file_with_fields(
        &[OwnedTestEntity::new(
            126,
            0,
            "SPLINE",
            "00000000",
            "126,1,1,1,0,1,0,0.0,0.0,10.0,10.0,1.0,1.0,0.0,0.0,0.0,10.0,0.0,0.0,-1.0E-15,10.0,0.0,0.0,1.0;",
        )],
        &global("0.001", "1000.0"),
        DirectoryFields::default(),
    ));
    assert_lossless(&clamped);
    assert_eq!(clamped.ir().geometry.curves.len(), 1);
    assert_eq!(
        clamped.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([0.0, 10.0])
    );

    let past_the_resolution = decode(owned_test_file_with_fields(
        &[OwnedTestEntity::new(
            126,
            0,
            "SPLINE",
            "00000000",
            "126,1,1,1,0,1,0,0.0,0.0,10.0,10.0,1.0,1.0,0.0,0.0,0.0,10.0,0.0,0.0,-0.01,10.0,0.0,0.0,1.0;",
        )],
        &global("0.001", "1000.0"),
        DirectoryFields::default(),
    ));
    assert_single_loss(&past_the_resolution, IgesLossCode::SplineDomainExtended);
}
