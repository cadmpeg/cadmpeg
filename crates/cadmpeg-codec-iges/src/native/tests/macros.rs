// SPDX-License-Identifier: Apache-2.0

use crate::test_support::decode;
use cadmpeg_core::json;

use crate::loss::IgesLossCode;
use crate::test_support::test_owned::{
    owned_test_file_with_global_and_directory_fields, OwnedTestEntity,
};

const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
const GLOBAL_V5_3: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";

fn macro_entities() -> Vec<OwnedTestEntity> {
    vec![
        OwnedTestEntity::new(
            306,
            0,
            "MACRODEF",
            "00000000",
            "306,MACRO,621,X,Y;LET Z=0;ENDM;",
        ),
        OwnedTestEntity::new(621, 0, "MACRO", "00000000", "621,1.0,2.0;"),
    ]
}

#[test]
fn macro_definition_and_instance_are_retained_in_v4_and_v5_profiles() {
    for global in [GLOBAL_V4, GLOBAL_V5_0, GLOBAL_V5_3] {
        let bytes = owned_test_file_with_global_and_directory_fields(
            &macro_entities(),
            global,
            &[],
            &[],
            &[],
            &[],
            &[(3, -1)],
        );
        let result = decode(bytes);
        let native = result.ir().native.namespace_any("iges").unwrap();
        let definitions = &native.arenas()["macro_definitions"];
        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0].fields().unwrap()["defined_entity_type"], 621);
        assert_eq!(
            definitions[0].fields().unwrap()["macro_statement"],
            json!(cadmpeg_ir::native::bytes::NativeBytes::from(
                b"306,MACRO,621,X,Y".as_slice()
            ))
        );
        assert_eq!(
            definitions[0].fields().unwrap()["language_statements"],
            json!([cadmpeg_ir::native::bytes::NativeBytes::from(
                b"LET Z=0".as_slice()
            )])
        );
        assert_eq!(
            definitions[0].fields().unwrap()["end_statement"],
            json!(cadmpeg_ir::native::bytes::NativeBytes::from(
                b"ENDM".as_slice()
            ))
        );

        let instances = &native.arenas()["macro_instances"];
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].fields().unwrap()["entity_type"], 621);
        assert_eq!(
            instances[0].fields().unwrap()["macro_definition"],
            "iges:entity:directory#1"
        );
        assert!(instances[0].fields().unwrap()["macro_library"].is_null());
        assert_eq!(
            instances[0].fields().unwrap()["parameters"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(!result.ir().native.namespace_any("iges").unwrap().arenas()["entities"].is_empty());
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::EntityOutsideEnvelope.kind()));
    }
}

#[test]
fn malformed_macro_definition_is_quarantined_without_outside_envelope_loss() {
    let bytes = owned_test_file_with_global_and_directory_fields(
        &[OwnedTestEntity::new(
            306,
            0,
            "BADMACRO",
            "00000000",
            "306,MACRO,621,X;",
        )],
        GLOBAL_V5_0,
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    let result = decode(bytes);
    let native = result.ir().native.namespace_any("iges").unwrap();
    assert!(!native.arenas().contains_key("macro_definitions"));
    crate::test_support::given_up_part_bytes(&result, ("parameter-data", 1));
    assert!(result.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::ParameterDataQuarantined)
            && loss.message.contains("no ENDM statement")
    }));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::EntityOutsideEnvelope.kind()));
}

#[test]
fn macro_instance_retains_a_type416_library_reference() {
    let bytes = owned_test_file_with_global_and_directory_fields(
        &[
            OwnedTestEntity::new(621, 7, "LIBMACRO", "00000000", "621,1.0;"),
            OwnedTestEntity::new(416, 0, "LIBRARY", "00000000", "416,0H;"),
        ],
        GLOBAL_V5_0,
        &[],
        &[],
        &[],
        &[],
        &[(1, -3)],
    );
    let result = decode(bytes);
    let instances = &result.ir().native.namespace_any("iges").unwrap().arenas()["macro_instances"];
    assert_eq!(instances.len(), 1);
    assert!(instances[0].fields().unwrap()["macro_definition"].is_null());
    assert_eq!(
        instances[0].fields().unwrap()["macro_library"],
        "iges:entity:directory#3"
    );
}
