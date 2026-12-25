// SPDX-License-Identifier: Apache-2.0
//! Body-recipe operand wire: optional selector tail, nested frame offsets.

use super::DesignBodyRecipeOperand;
use cadmpeg_core::serde_erase::json;

#[test]
fn body_recipe_operand_borrowed_wire_matches_owned_wire_bytes() {
    let prefix = r#"{"id":"operand","scope_record_index":1,"scope_reference_ordinal":0,"record_index":2,"byte_offset":0,"class_tag":"365","asset_id":"0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d","asset_id_offset":44,"context_id":"1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e","context_id_offset":150"#;
    let suffix = r#", "references":[],"nested_record_index":5,"nested_record_index_offset":26,"recipe_id":"recipe","next_record_index":6,"next_byte_offset":240}"#;
    for fields in [
        "",
        ",\"selector_tail\":\"01000000\",\"selector_tail_offset\":220",
    ] {
        let value: DesignBodyRecipeOperand =
            serde_json::from_str(&format!("{prefix}{fields}{suffix}")).unwrap();
        let owned = super::DesignBodyRecipeOperandWire::from(value.clone());
        assert_eq!(json::to_vec(&value).unwrap(), json::to_vec(&owned).unwrap());
    }
}

#[test]
fn body_recipe_operand_native_retained_limit_refuses_before_clone() {
    let wire = r#"{"id":"operand","scope_record_index":1,"scope_reference_ordinal":0,"record_index":2,"byte_offset":0,"class_tag":"365","asset_id":"0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d","asset_id_offset":44,"context_id":"1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e","context_id_offset":150,"references":[],"nested_record_index":5,"nested_record_index_offset":26,"recipe_id":"recipe","next_record_index":6,"next_byte_offset":240}"#;
    let value: DesignBodyRecipeOperand = serde_json::from_str(wire).unwrap();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:body-recipe#0",
        &value,
        "design_parameter_scopes",
        &super::BODY_RECIPE_OPERAND_CLONE_COUNT,
    );
}
