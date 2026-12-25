// SPDX-License-Identifier: Apache-2.0
//! Type 124 matrices whose roundoff is measured against Global fields 19 and 20.

use crate::test_support::test_curves_and_surfaces::transformed_circular_arc_file_with_global;
use crate::test_support::test_owned::{
    owned_test_file_with_fields, DirectoryFields, OwnedTestEntity,
};
use crate::test_support::{assert_lossless, assert_valid_model, decode, mentions};
use cadmpeg_ir::unknown::part::Cause;

const ARC: &[u8] = b"100,0,0,0,1,0,0,1;";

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

#[test]
fn matrix_roundoff_below_the_minimum_resolution_is_canonicalized() {
    let result = decoded(0, LONG_AXIS, &global("0.001", "1000.0"));

    let circle = super::first_circle(&result);
    assert!((circle.radius().get() - 1.0).abs() < 1.0e-12);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn matrix_roundoff_that_can_move_a_point_by_the_resolution_is_given_up() {
    let far_translation: &[u8] =
        b"124,1.0000001D0,0D0,0D0,10000D0,0D0,1D0,0D0,0D0,0D0,0D0,1D0,0D0;";
    for (matrix, resolution, maximum_coordinate) in [
        (LONG_AXIS, "0.001", "10000.0"),
        (LONG_AXIS, "0.0001", "1000.0"),
        (LONG_AXIS, "0.001", "0.0"),
        (LONG_AXIS, "0.0", "1000.0"),
        (far_translation, "0.001", "1000.0"),
    ] {
        let result = decoded(0, matrix, &global(resolution, maximum_coordinate));
        assert!(result.ir().geometry.curves.is_empty());
        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code == Cause::Undecoded.kind() && loss.message.contains("not orthonormal")
            }),
            "resolution={resolution}, maximum={maximum_coordinate}: {:#?}",
            result.report().losses
        );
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
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 10.0])
    );

    let outside = decode(owned_test_file_with_fields(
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
    assert!(outside.ir().geometry.curves.is_empty());
    assert!(mentions(
        outside.report(),
        "parameter range lies outside the spline knot domain"
    ));
}
