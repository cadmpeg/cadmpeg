// SPDX-License-Identifier: Apache-2.0
//! The typed-reference `Revolve` scope of a join, cut or intersect operation.

use super::super::path_feature::exact_path_feature_construction;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::test_support::lp_utf16;
use crate::test_support::typed_reference_scopes::{parse, typed_reference, typed_scope_frame};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignPathFeatureConstruction, DesignRevolveConstruction, DesignRevolveTravel,
};
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;
use cadmpeg_ir::scalar::PositiveAngle;
use std::f64::consts::FRAC_PI_3;

const SCOPE: u32 = 226;
const BODY_GROUP: u32 = 240;
const PROFILE_GROUP: u32 = 242;
const AXIS_GROUP: u32 = 244;
const ANGLE: u32 = 246;
const START: u32 = 249;
const TABLE: [u32; 8] = [
    BODY_GROUP,
    241,
    PROFILE_GROUP,
    243,
    AXIS_GROUP,
    245,
    ANGLE,
    START,
];
const STREAM: &str = "f3d:Design/BulkStream.dat";

fn frame(operation: u32, solid: u32, table: &[u32]) -> Vec<u8> {
    let u32_field = |bytes: &mut Vec<u8>, value: u32| bytes.extend_from_slice(&value.to_le_bytes());
    let mut body = vec![0; 10];
    u32_field(&mut body, operation);
    u32_field(&mut body, 2);
    body.push(0);
    u32_field(&mut body, solid);
    typed_reference(&mut body, ANGLE);
    typed_reference(&mut body, AXIS_GROUP);
    body.push(0);
    typed_reference(&mut body, START);
    body.push(0);
    u32_field(&mut body, 1);
    typed_reference(&mut body, PROFILE_GROUP);
    body.extend_from_slice(&[0; 8]);
    u32_field(&mut body, 1);
    typed_reference(&mut body, BODY_GROUP);
    lp_utf16(&mut body, "00000000-0000-0000-0000-000000000000");
    body.extend_from_slice(&[0; 3]);
    u32_field(&mut body, u32::try_from(table.len()).unwrap());
    for record in table {
        typed_reference(&mut body, *record);
    }
    let mut bytes = typed_scope_frame(5, "Revolve");
    let two_references = 4 + 2 * cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN;
    bytes.splice(11..21 + two_references, body);
    bytes
}

fn decode(operation: u32, table: &[u32], angle: f64) -> Option<DesignRevolveConstruction> {
    decode_flag(operation, 1, table, angle)
}

fn decode_flag(
    operation: u32,
    solid: u32,
    table: &[u32],
    angle: f64,
) -> Option<DesignRevolveConstruction> {
    let bytes = frame(operation, solid, table);
    let mut scope = parse(&bytes).expect("a typed Revolve scope");
    scope.id = format!("{STREAM}:design-parameter-scope#0");
    let owner = json::from_value::<DesignParameterOwner>(cadmpeg_core::json!({
        "id": format!("{STREAM}:design-parameter-owner#{ANGLE}"),
        "byte_offset": 9000,
        "frame_length": 104,
        "class_tag": "351",
        "record_index": ANGLE,
        "scope_record_index": SCOPE,
        "local_ordinal": 0,
        "evaluated_value": angle,
        "evaluated_value_offset": 9040,
        "parameter_record_index": ANGLE + 1,
        "owned_ordinal": 3,
        "variant": 0,
        "companion_record_index": ANGLE + 2,
    }))
    .unwrap();
    let records = indexed_record_offsets_for_test(&bytes);
    match exact_path_feature_construction(&bytes, &records, &scope, &[owner])? {
        DesignPathFeatureConstruction::Revolve(construction) => Some(construction),
        _ => None,
    }
}

#[test]
fn a_typed_boolean_scope_reads_its_operation_and_its_signed_angle() {
    for (operation, expected, angle) in [
        (1, DesignExtrudeOperation::Join, FRAC_PI_3),
        (2, DesignExtrudeOperation::Cut, FRAC_PI_3),
        (3, DesignExtrudeOperation::Intersect, FRAC_PI_3),
        (2, DesignExtrudeOperation::Cut, -FRAC_PI_3),
    ] {
        assert_eq!(
            decode(operation, &TABLE, angle),
            Some(DesignRevolveConstruction {
                operation: expected,
                operation_offset: 21,
                travel: DesignRevolveTravel::Angle(PositiveAngle::new(FRAC_PI_3).unwrap()),
                angle_record_index: ANGLE,
                angle_offset: 9040,
                opposite_angle: None,
                second_side: None,
                solid: Some(true),
                reversed: angle < 0.0,
            })
        );
    }
}

#[test]
fn a_typed_boolean_table_with_a_new_body_or_another_count_is_refused() {
    assert_eq!(decode(4, &TABLE, FRAC_PI_3), None);
    assert_eq!(decode(2, &TABLE[1..], FRAC_PI_3), None);
    assert_eq!(decode(2, &TABLE, 0.0), None);
}

#[test]
fn a_typed_scope_reads_its_solid_flag_and_refuses_another_value() {
    let solid = |flag| decode_flag(2, flag, &TABLE, FRAC_PI_3).map(|stored| stored.solid);
    assert_eq!(solid(0), Some(Some(false)));
    assert_eq!(solid(1), Some(Some(true)));
    assert_eq!(solid(2), None);
    assert_eq!(solid(0x100), None);
}
