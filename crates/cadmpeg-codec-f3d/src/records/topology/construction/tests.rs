// SPDX-License-Identifier: Apache-2.0
//! Construction operand groups, frames, paths and identities on the wire.

use super::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupFrame,
    DesignConstructionOperandGroupFrameWire, DesignConstructionPersistentIdentity,
    DesignConstructionTrackingPath,
};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::refusal::{refusal, states_the_key};
fn frame_wire() -> DesignConstructionOperandGroupFrameWire {
    let matrix = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    json::from_value(json!({
        "member_count_offset": 21,
        "opaque_index": 1, "opaque_index_offset": 118,
        "opaque_scalar": 0.0, "opaque_scalar_offset": 122, "variant": false,
        "trailing_record_indices": [300], "trailing_record_offsets": [90],
        "trailing_flags": [{"record_index":300,"byte_offset":1000,"class_tag":"277","value":false,"value_offset":1022}],
        "trailing_transforms": [{"record_index":300,"byte_offset":1000,"class_tag":"277","transform":matrix,"transform_offset":1022,"following_record_index":301,"following_byte_offset":1152,"following_class_tag":"278"}],
        "trailing_dual_transforms": [{"record_index":300,"byte_offset":1000,"class_tag":"277","first_transform":matrix,"first_transform_offset":1021,"second_transform":matrix,"second_transform_offset":1149}],
        "auxiliary_paths": [{"record_index":400,"byte_offset":2000,"class_tag":"277","entity_ref":1,"entity_ref_offset":2022,"compact_variant":false,"scope_record_index":7,"scope_record_index_offset":2035,"nested_record_index":402,"nested_record_index_offset":2046,"following_record_index":401,"following_byte_offset":2062,"following_class_tag":"278"}]
    })).unwrap()
}

#[test]
fn construction_transform_borrowed_wire_matches_owned_wire_bytes() {
    let transform = frame_wire().trailing_transforms.into_iter().next().unwrap();
    let owned = super::DesignConstructionOperandTransformDraft::from(transform.clone());
    assert_eq!(
        json::to_vec(&transform).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn construction_transform_native_retained_limit_refuses_before_clone() {
    let transform = frame_wire().trailing_transforms.into_iter().next().unwrap();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:construction-transform#0",
        &transform,
        "design_parameter_scopes",
        &super::CONSTRUCTION_TRANSFORM_CLONE_COUNT,
    );
}

#[test]
fn construction_frame_borrowed_wire_matches_owned_wire_bytes() {
    for wire in [
        cadmpeg_core::json!({
            "member_count_offset": 20,
            "opaque_index": 1, "opaque_index_offset": 80,
            "opaque_scalar": 0.0, "opaque_scalar_offset": 84, "variant": false
        }),
        json::to_value(frame_wire()).unwrap(),
    ] {
        let frame: DesignConstructionOperandGroupFrame = json::from_value(wire).unwrap();
        let owned = DesignConstructionOperandGroupFrameWire::from(frame.clone());
        assert_eq!(json::to_vec(&frame).unwrap(), json::to_vec(&owned).unwrap());
    }
}

#[test]
fn construction_frame_native_retained_limit_refuses_before_clone() {
    let frame = DesignConstructionOperandGroupFrame::try_from(frame_wire()).unwrap();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:construction-frame#0",
        &frame,
        "design_construction_operand_groups",
        &super::CONSTRUCTION_FRAME_CLONE_COUNT,
    );
}

#[test]
fn construction_group_borrowed_wire_matches_owned_wire_bytes() {
    let wire = json!({
        "id":"f3d:native:construction-group#0", "scope_record_index":7,
        "scope_reference_ordinal":0, "record_index":9,"byte_offset":0,
        "class_tag":"277", "members":[10,11],"member_offsets":[26,37],
        "lost_edge_references":["edge#1"], "frame":frame_wire(),
        "role":0,"role_offset":100,"paired_class_tag":"278","paired_byte_offset":200
    });
    let mut group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
    for role in [
        super::DesignConstructionOperandRole::Other(super::DesignOperandRole::from_raw(0)),
        super::DesignConstructionOperandRole::ExtrudeBodiesA,
        super::DesignConstructionOperandRole::ExtrudeProfile,
        super::DesignConstructionOperandRole::ExtrudeFaces {
            encoding: super::DesignExtrudeFaceEncoding::SelectedStart,
            usage: super::DesignExtrudeFaceRole::Start,
        },
    ] {
        group.operand_role = role;
        let owned = super::DesignConstructionOperandGroupSerde::from(group.clone());
        assert_eq!(json::to_vec(&group).unwrap(), json::to_vec(&owned).unwrap());
    }
}

#[test]
fn construction_group_native_retained_limit_refuses_before_clone() {
    let wire = json!({
        "id":"f3d:native:construction-group#0", "scope_record_index":7,
        "scope_reference_ordinal":0, "record_index":9,"byte_offset":0,
        "class_tag":"277", "members":[10,11],"member_offsets":[26,37],
        "frame":frame_wire(), "role":0,"role_offset":100,
        "paired_class_tag":"278","paired_byte_offset":200
    });
    let group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &group,
        "design_construction_operand_groups",
        &super::CONSTRUCTION_GROUP_CLONE_COUNT,
    );
}

#[test]
fn construction_tracking_path_borrowed_wire_matches_owned_wire_bytes() {
    let prefix = r#"{"wrapper_record_index":300,"wrapper_byte_offset":0,"wrapper_class_tag":"361","carrier_record_index":301,"carrier_byte_offset":33,"carrier_class_tag":"362","primary_identity":268,"primary_identity_offset":70,"selector":1,"selector_offset":90,"kind":3,"kind_offset":94"#;
    for (fields, end) in [
        ("", 114),
        (",\"first_related_identity\":113,\"first_related_identity_offset\":110,\"second_related_identity\":119,\"second_related_identity_offset\":122", 130),
    ] {
        let wire = format!("{prefix}{fields},\"following_record_index\":302,\"following_byte_offset\":{end},\"following_class_tag\":\"363\"}}");
        let path: DesignConstructionTrackingPath = serde_json::from_str(&wire).unwrap();
        let owned = super::DesignConstructionTrackingPathWire::from(path.clone());
        assert_eq!(json::to_vec(&path).unwrap(), json::to_vec(&owned).unwrap());
    }
}

#[test]
fn construction_tracking_path_native_retained_limit_refuses_before_clone() {
    let wire = r#"{"wrapper_record_index":300,"wrapper_byte_offset":0,"wrapper_class_tag":"361","carrier_record_index":301,"carrier_byte_offset":33,"carrier_class_tag":"362","primary_identity":268,"primary_identity_offset":70,"selector":1,"selector_offset":90,"kind":3,"kind_offset":94,"following_record_index":302,"following_byte_offset":114,"following_class_tag":"363"}"#;
    let path: DesignConstructionTrackingPath = serde_json::from_str(wire).unwrap();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:tracking-path#0",
        &path,
        "design_parameter_scopes",
        &super::CONSTRUCTION_TRACKING_PATH_CLONE_COUNT,
    );
}

#[test]
fn construction_path_borrowed_wire_matches_owned_wire_bytes() {
    for wire in [
        r#"{"record_index":100,"byte_offset":0,"class_tag":"304","entity_ref":174,"entity_ref_offset":22,"compact_variant":false,"scope_record_index":90,"scope_record_index_offset":35,"nested_record_index":102,"nested_record_index_offset":46,"following_record_index":101,"following_byte_offset":62,"following_class_tag":"390"}"#,
        r#"{"record_index":100,"byte_offset":0,"class_tag":"304","entity_ref":174,"entity_ref_offset":22,"transform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],"transform_offset":33,"scope_record_index":90,"scope_record_index_offset":163,"nested_record_index":102,"nested_record_index_offset":174,"following_record_index":101,"following_byte_offset":190,"following_class_tag":"390"}"#,
    ] {
        let path: super::DesignConstructionOperandPath = serde_json::from_str(wire).unwrap();
        let owned = super::DesignConstructionOperandPathWire::from(path.clone());
        assert_eq!(json::to_vec(&path).unwrap(), json::to_vec(&owned).unwrap());
    }
}

#[test]
fn construction_path_native_retained_limit_refuses_before_clone() {
    let path: super::DesignConstructionOperandPath = serde_json::from_str(
        r#"{"record_index":100,"byte_offset":0,"class_tag":"304","entity_ref":174,"entity_ref_offset":22,"compact_variant":false,"scope_record_index":90,"scope_record_index_offset":35,"nested_record_index":102,"nested_record_index_offset":46,"following_record_index":101,"following_byte_offset":62,"following_class_tag":"390"}"#
    ).unwrap();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:construction-path#0",
        &path,
        "design_construction_operand_identities",
        &super::CONSTRUCTION_PATH_CLONE_COUNT,
    );
}

#[test]
fn construction_identity_borrowed_wire_matches_owned_wire_bytes() {
    for count in 0..=2 {
        let indices = ["[]", "[300]", "[300,305]"][count];
        let offsets = ["[]", "[0]", "[0,24]"][count];
        let tags = ["[]", "[\"384\"]", "[\"384\",\"289\"]"][count];
        let following_byte_offset = count * 24;
        let wire = format!(
            r#"{{"id":"f3d:native:construction-identity#0","group_record_index":200,"wrapper_record_indices":{indices},"wrapper_byte_offsets":{offsets},"wrapper_class_tags":{tags},"following_record_index":310,"following_byte_offset":{following_byte_offset},"following_class_tag":"304"}}"#
        );
        let identity: super::DesignConstructionOperandIdentity =
            serde_json::from_str(&wire).unwrap();
        let owned = super::DesignConstructionOperandIdentityWire::from(identity.clone());
        assert_eq!(
            json::to_vec(&identity).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn construction_identity_native_retained_limit_refuses_before_clone() {
    let identity: super::DesignConstructionOperandIdentity = serde_json::from_str(
        r#"{"id":"f3d:native:construction-identity#0","group_record_index":200,"wrapper_record_indices":[300,305],"wrapper_byte_offsets":[0,24],"wrapper_class_tags":["384","289"],"following_record_index":310,"following_byte_offset":48,"following_class_tag":"304"}"#
    ).unwrap();
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &identity,
        "design_construction_operand_identities",
        &super::CONSTRUCTION_IDENTITY_CLONE_COUNT,
    );
}

#[test]
fn persistent_identity_borrowed_wire_matches_owned_wire_bytes() {
    for (tail, next) in [(0, 190), (185, 200)] {
        let value: DesignConstructionPersistentIdentity = json::from_value(json!({
            "local_id": 1, "local_id_offset": 21,
            "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", "asset_id_offset": 33,
            "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", "context_id_offset": 109,
            "tail_slot_present": false, "tail_slot_offset": tail,
            "next_record_index": 0, "next_byte_offset": next
        }))
        .unwrap();
        let owned = super::DesignConstructionPersistentIdentityDraft::from(value.clone());
        assert_eq!(json::to_vec(&value).unwrap(), json::to_vec(&owned).unwrap());
    }
}

#[test]
fn persistent_identity_native_retained_limit_refuses_before_clone() {
    let value: DesignConstructionPersistentIdentity = json::from_value(json!({
        "local_id": 1, "local_id_offset": 21,
        "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", "asset_id_offset": 33,
        "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e", "context_id_offset": 109,
        "tail_slot_present": false, "tail_slot_offset": 0,
        "next_record_index": 0, "next_byte_offset": 190
    }))
    .unwrap();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:persistent-identity#0",
        &value,
        "design_parameter_scopes",
        &super::PERSISTENT_IDENTITY_CLONE_COUNT,
    );
}

/// A top-level optional key on a topology record names itself in its refusal.
#[test]
fn a_top_level_topology_key_names_itself_in_its_refusal() {
    for key in ["transform", "transform_offset", "compact_variant"] {
        states_the_key(
            key,
            &refusal::<super::DesignConstructionOperandPathWire>(key),
        );
    }
    for key in ["first_related_identity", "second_related_identity"] {
        states_the_key(
            key,
            &refusal::<super::DesignConstructionTrackingPathWire>(key),
        );
    }
}
