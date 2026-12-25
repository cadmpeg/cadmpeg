// SPDX-License-Identifier: Apache-2.0
//! Face operands, source groups and the face-recipe postlude.

use cadmpeg_core::serde_erase::json;

#[test]
fn face_source_group_borrowed_wire_matches_owned_wire_bytes() {
    let prefix = r#"{"id":"face-source","scope_record_index":1,"carrier_reference_ordinal":0,"carrier_record_index":2,"carrier_byte_offset":0,"carrier_class_tag":"302","carrier_frame_length":80,"paired_record_index":3,"paired_byte_offset":80,"paired_class_tag":"303""#;
    let member = r#"{"record_index":100,"byte_offset":1000,"class_tag":"304","persistent_identity":{"local_id":1,"local_id_offset":1021,"asset_id":"AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE","asset_id_offset":1033,"context_id":"11111111-2222-4333-8444-555555555555","context_id_offset":1109,"tail_slot_present":false,"tail_slot_offset":1185,"next_record_index":101,"next_byte_offset":1190}}"#;
    for (members, offsets) in [
        ("[]".to_owned(), "[]"),
        (format!("[{member}]"), "[25]"),
        (format!("[{member},{member}]"), "[25,36]"),
    ] {
        let group: super::DesignFaceSourceGroup = serde_json::from_str(&format!(
            "{prefix},\"source_reference_offsets\":{offsets},\"source_members\":{members}}}"
        ))
        .unwrap();
        let owned = super::DesignFaceSourceGroupWire::from(group.clone());
        assert_eq!(json::to_vec(&group).unwrap(), json::to_vec(&owned).unwrap());
    }
}

#[test]
fn face_source_group_native_retained_limit_refuses_before_clone() {
    use crate::records::topology::construction::PERSISTENT_IDENTITY_CLONE_COUNT;

    let wire = r#"{"id":"face-source","scope_record_index":1,"carrier_reference_ordinal":0,"carrier_record_index":2,"carrier_byte_offset":0,"carrier_class_tag":"302","carrier_frame_length":80,"paired_record_index":3,"paired_byte_offset":80,"paired_class_tag":"303","source_reference_offsets":[25],"source_members":[{"record_index":100,"byte_offset":1000,"class_tag":"304","persistent_identity":{"local_id":1,"local_id_offset":1021,"asset_id":"AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE","asset_id_offset":1033,"context_id":"11111111-2222-4333-8444-555555555555","context_id_offset":1109,"tail_slot_present":false,"tail_slot_offset":1185,"next_record_index":101,"next_byte_offset":1190}}]}"#;
    let group: super::DesignFaceSourceGroup = serde_json::from_str(wire).unwrap();
    PERSISTENT_IDENTITY_CLONE_COUNT.with(|count| count.set(0));
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:face-source#0",
        &group,
        "design_parameter_scopes",
        &super::FACE_SOURCE_GROUP_CLONE_COUNT,
    );
    assert_eq!(
        PERSISTENT_IDENTITY_CLONE_COUNT.with(std::cell::Cell::get),
        0
    );
}

fn face_operand_for_borrowed(grouped: bool) -> super::DesignFaceOperand {
    let mut wire = cadmpeg_core::json!({
        "id": "f3d:native:face-operand#0", "scope_record_index": 1,
        "scope_reference_ordinal": 0, "record_index": 2, "byte_offset": 10,
        "class_tag": "346", "paired_byte_offset": 20, "paired_class_tag": "262",
        "recipe_record_index": 5, "recipe_record_byte_offset": 30,
        "recipe_id": "recipe", "recipe_prefix_offset": 41,
        "recipe_prefix_bytes": "", "recipe_references": [],
        "recipe_kind": "bounded_face", "recipe_program_offset": 50,
        "recipe_program": [0, -1, 1], "recipe_node_offsets": [100],
        "recipe_nodes": [{"byte_offset": 100, "end_byte_offset": 116,
            "program": [-1, -1, 2, 7], "recipe_structure": null}],
        "candidate_faces": [], "resolved_face_slots": [],
        "next_record_index": 4, "next_byte_offset": 200
    });
    if grouped {
        wire["group_record_index"] = cadmpeg_core::json!(5);
        wire["group_member_ordinal"] = cadmpeg_core::json!(0);
    }
    json::from_value(wire).unwrap()
}

#[test]
fn face_operand_borrowed_wire_matches_owned_wire_bytes() {
    for grouped in [false, true] {
        let operand = face_operand_for_borrowed(grouped);
        let owned = super::DesignFaceOperandWire::from(operand.clone());
        assert_eq!(
            json::to_vec(&operand).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn registered_recipe_frame_borrowed_and_owned_wire_match() {
    let mut wire = json::to_value(face_operand_for_borrowed(false)).unwrap();
    wire["next_record_index"] = 5.into();
    wire["registered_recipe_frame"] = cadmpeg_core::json!({
        "record_index": 5,
        "primary_offset": 30,
        "secondary_offset": 200,
        "end_offset": 211,
        "next_primary_index": 6
    });
    let operand: super::DesignFaceOperand = json::from_value(wire).unwrap();
    let owned = super::DesignFaceOperandWire::from(operand.clone());
    assert_eq!(
        json::to_vec(&operand).unwrap(),
        json::to_vec(&owned).unwrap()
    );
    let mut null = json::to_value(&operand).unwrap();
    null["registered_recipe_frame"] = serde_json::Value::Null;
    assert!(json::from_value::<super::DesignFaceOperand>(null).is_err());
}

#[test]
fn face_operand_native_retained_limit_refuses_before_clone() {
    let operand = face_operand_for_borrowed(true);
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &operand,
        "design_face_operands",
        &super::FACE_OPERAND_CLONE_COUNT,
    );
}

fn recipe_reference(
    selector_offset: u64,
    token_offset: u64,
) -> crate::records::dimensions::DesignRecipeReference {
    json::from_value(cadmpeg_core::json!({
        "selector": 1, "selector_offset": selector_offset, "token": "2",
        "token_offset": token_offset, "design_reference": 418,
        "design_reference_offset": selector_offset + 17
    }))
    .unwrap()
}

fn recipe_structure(root: i32) -> super::DesignFaceRecipeStructure {
    let side = |fan: [i32; 3]| super::DesignTopologyRecipeSide {
        header_value: fan[0],
        scalars: fan[1..].to_vec(),
        payload_prefix: vec![0],
        entries: Vec::new(),
    };
    super::DesignFaceRecipeStructure {
        root,
        prelude: [0, 2],
        sides: vec![side([0, 0, 0]), side([0, 0, 0])],
        postlude_value: None,
    }
}

#[test]
fn a_packed_token_reference_extends_the_preceding_prefix_operand() {
    let references = [
        recipe_reference(100, 108),
        recipe_reference(100, 108),
        recipe_reference(125, 129),
        recipe_reference(150, 154),
        recipe_reference(175, 183),
        recipe_reference(200, 204),
    ];
    assert_eq!(
        super::prefix_operand_ordinals(&references),
        Some(vec![0, 0, 0, 0, 1, 1])
    );
    assert!(recipe_structure(1).has_valid_operand_ordinals(&references));
    assert!(!recipe_structure(2).has_valid_operand_ordinals(&references));
}

#[test]
fn numbering_fields_compares_each_field_with_a_bounded_number_of_others() {
    thread_local! {
        static COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    struct Field(usize);
    impl PartialEq for Field {
        fn eq(&self, other: &Self) -> bool {
            COMPARISONS.set(COMPARISONS.get() + 1);
            self.0 == other.0
        }
    }
    impl Eq for Field {}
    impl std::hash::Hash for Field {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            self.0.hash(state);
        }
    }
    let count = 4096;
    let ordinals = super::field_ordinals((0..count).chain(0..count).map(|at| (Field(at), false)));
    assert_eq!(ordinals, Some((0..count).chain(0..count).collect()));
    assert!(COMPARISONS.get() <= 8 * count, "{}", COMPARISONS.get());
}
