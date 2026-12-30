// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_owned::{
    owned_test_file_with_global_and_directory_fields, OwnedTestEntity,
};
use crate::test_support::{decode, GLOBAL_V4_0};

#[test]
fn decode_v4_flow_uses_the_table_use_flag_and_ignores_structure() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let decode = |status: &'static str| {
        decode(owned_test_file_with_global_and_directory_fields(
            &[OwnedTestEntity::new(
                402,
                18,
                "FLOW",
                status,
                "402,2,0,0,0,0,0,0,0,0;",
            )],
            GLOBAL_V4,
            &[],
            &[],
            &[],
            &[],
            &[(1, 99)],
        ))
    };
    let valid = decode("00000300");
    assert!(!valid.report().losses.iter().any(|loss| {
        loss.message
            .contains("flow class counts, flags, typed links")
    }));
    let invalid = decode("00000200");
    assert!(invalid.report().losses.iter().any(|loss| {
        loss.message
            .contains("flow class counts, flags, typed links")
    }));
}

#[test]
fn decode_v4_type402_form2_ignores_nonzero_structure() {
    let result = decode(owned_test_file_with_global_and_directory_fields(
        &[OwnedTestEntity::new(
            402,
            2,
            "EXTLOGIC",
            "00000200",
            "402,1,4HNAME,1;",
        )],
        GLOBAL_V4_0,
        &[],
        &[],
        &[],
        &[],
        &[(1, 99)],
    ));

    assert!(result.report().losses.iter().all(|loss| {
        loss.code != crate::loss::IgesLossCode::EntityNotProjected.kind()
            || !loss.message.contains("IGES entity type 402 form 2")
    }));
}
