use super::{
    DesignMaterialAssignment, DesignMaterialAssignmentWire, LostEdgeReference,
    LostEdgeReferenceWire, DESIGN_MATERIAL_ASSIGNMENT_CLONE_COUNT, LOST_EDGE_REFERENCE_CLONE_COUNT,
};
use cadmpeg_core::serde_erase::json;

fn lost_edge() -> LostEdgeReference {
    serde_json::from_str(
        r#"{"id":"f3d:native:lost-edge#0","record_byte_offset":152,"class_tag_offset":156,"class_tag":"419","record_index":299,"record_index_offset":159,"byte_offset":181,"next_byte_offset":200,"next_class_tag":"326","next_record_index":300}"#,
    )
    .unwrap()
}

fn material(extra_fields: &str) -> DesignMaterialAssignment {
    let wire = format!(
        r#"{{"id":"f3d:native:material-assignment#0","asm_body_key":42,"asm_body_key_offset":10,"entity_suffix_offset":20,"entity_id":"0_985","entity_id_offset":30,"visual_guid":"11111111-2222-3333-4444-555555555555","visual_guid_offset":40{extra_fields}}}"#
    );
    serde_json::from_str(&wire).unwrap()
}

#[test]
fn lost_edge_reference_borrowed_wire_matches_owned_wire_bytes() {
    let record = lost_edge();
    let owned = LostEdgeReferenceWire::from(record.clone());
    assert_eq!(
        json::to_vec(&record).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn lost_edge_reference_native_retained_limit_refuses_before_record_clone() {
    let record = lost_edge();
    let stored = crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &record,
        "lost_edge_references",
        &LOST_EDGE_REFERENCE_CLONE_COUNT,
    );
    assert_eq!(stored, json::to_value(&record).unwrap());
}

#[test]
fn material_assignment_borrowed_wire_matches_owned_wire_bytes() {
    for extra_fields in [
        "",
        r#", "physical_token":"","physical_token_offset":0"#,
        r#", "visual_preset":"Prism-002","visual_preset_offset":50"#,
        r#", "physical_token":"Mat","physical_token_offset":50,"visual_preset":"Prism-002","visual_preset_offset":80"#,
    ] {
        let record = material(extra_fields);
        let owned = DesignMaterialAssignmentWire::from(record.clone());
        assert_eq!(
            json::to_vec(&record).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn material_assignment_native_retained_limit_refuses_before_record_clone() {
    let record = material(
        r#", "physical_token":"Mat","physical_token_offset":50,"visual_preset":"Prism-002","visual_preset_offset":80"#,
    );
    let stored = crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &record,
        "design_material_assignments",
        &DESIGN_MATERIAL_ASSIGNMENT_CLONE_COUNT,
    );
    assert_eq!(stored, json::to_value(&record).unwrap());
}
