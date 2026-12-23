// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_owned::owned_test_file_with_every_display_field;
use crate::test_support::{code_has_text, decode};

use crate::loss::IgesLossCode;
use crate::test_support::test_owned::OwnedTestEntity;

#[test]
fn associativity_definition_ignores_unrelated_directory_fields() {
    let result = decode(owned_test_file_with_every_display_field(
        OwnedTestEntity::new(302, 5001, "DEFIN", "00000200", "302,1,1,1,1,1;"),
    ));

    assert!(!code_has_text(
        result.report(),
        IgesLossCode::EntityNotProjected,
        "associativity definition"
    ));
}

#[test]
fn units_data_ignores_unrelated_directory_fields() {
    let result = decode(owned_test_file_with_every_display_field(
        OwnedTestEntity::new(316, 0, "UNITS", "00000200", "316,1,6HLENGTH,2HKN,1852;"),
    ));

    assert!(!code_has_text(
        result.report(),
        IgesLossCode::EntityNotProjected,
        "units"
    ));
}
