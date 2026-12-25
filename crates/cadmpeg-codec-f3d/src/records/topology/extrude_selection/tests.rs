// SPDX-License-Identifier: Apache-2.0
//! Extrude selection groups: member runs, scalars and derived offsets.

use cadmpeg_core::serde_erase::json;

fn selection_group_wire() -> super::DesignExtrudeSelectionGroupWire {
    let wire = r#"{"id":"group","scope_record_index":7,"scope_reference_ordinal":0,"record_index":9,"byte_offset":0,"class_tag":"277","member_count_offset":32,"members":[10,11],"member_offsets":[37,48],"opaque_index":1,"opaque_index_offset":58,"opaque_scalar":0.0,"opaque_scalar_offset":62,"variant":false,"paired_class_tag":"259","paired_byte_offset":111}"#;
    serde_json::from_str(wire).unwrap()
}

fn selection_group() -> super::DesignExtrudeSelectionGroup {
    selection_group_wire().try_into().unwrap()
}

fn selection_member() -> super::DesignExtrudeSelectionMember {
    let wire = cadmpeg_core::json!({
        "id": "member", "group_record_index": 9, "group_member_ordinal": 0,
        "record_index": 10, "byte_offset": 0, "class_tag": "277",
        "local_id": 12, "local_id_offset": 21,
        "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", "asset_id_offset": 33,
        "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", "context_id_offset": 110,
        "next_record_index": 11, "next_byte_offset": 190
    });
    json::from_value(wire).unwrap()
}

#[test]
fn extrude_selection_group_borrowed_wire_matches_owned_wire_bytes() {
    let group = selection_group();
    let owned = super::DesignExtrudeSelectionGroupWire::from(group.clone());
    assert_eq!(json::to_vec(&group).unwrap(), json::to_vec(&owned).unwrap());
}

#[test]
fn extrude_selection_group_native_retained_limit_refuses_before_clone() {
    let group = selection_group();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:extrude-group#0",
        &group,
        "design_parameter_scopes",
        &super::EXTRUDE_SELECTION_GROUP_CLONE_COUNT,
    );
}

#[test]
fn extrude_selection_member_borrowed_wire_matches_owned_wire_bytes() {
    let mut member = selection_member();
    for identities in [Vec::new(), vec!["identity#1".into(), "identity#2".into()]] {
        member.operand_identity_ids = identities;
        let owned = super::DesignExtrudeSelectionMemberDraft::from(member.clone());
        assert_eq!(
            json::to_vec(&member).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn extrude_selection_member_native_retained_limit_refuses_before_clone() {
    let member = selection_member();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:extrude-member#0",
        &member,
        "design_parameter_scopes",
        &super::EXTRUDE_SELECTION_MEMBER_CLONE_COUNT,
    );
}
