// SPDX-License-Identifier: Apache-2.0
//! Face operands, source groups and the face-recipe postlude.

use crate::test_support::assert_wire_preserved;
use crate::test_support::assert_wire_refused;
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

#[test]
fn face_source_rows_preserve_wire_and_reject_unequal_offsets() {
    let prefix = r#"{"id":"face-source","scope_record_index":1,"carrier_reference_ordinal":0,"carrier_record_index":2,"carrier_byte_offset":0,"carrier_class_tag":"302","carrier_frame_length":80,"paired_record_index":3,"paired_byte_offset":80,"paired_class_tag":"303""#;
    let member = r#"{"record_index":100,"byte_offset":1000,"class_tag":"304","persistent_identity":{"local_id":1,"local_id_offset":1021,"asset_id":"AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE","asset_id_offset":1033,"context_id":"11111111-2222-4333-8444-555555555555","context_id_offset":1109,"tail_slot_present":false,"tail_slot_offset":1185,"next_record_index":101,"next_byte_offset":1190}}"#;
    for (members, offsets) in [
        ("[]".to_owned(), "[]"),
        (format!("[{member}]"), "[25]"),
        (format!("[{member},{member}]"), "[25,36]"),
    ] {
        let wire = format!(
            "{prefix},\"source_reference_offsets\":{offsets},\"source_members\":{members}}}"
        );
        assert_wire_preserved::<super::DesignFaceSourceGroup>(&wire);
        let invalid = wire.replace(
            &format!("\"source_reference_offsets\":{offsets}"),
            "\"source_reference_offsets\":[25,36,47]",
        );
        assert_wire_refused::<super::DesignFaceSourceGroup>(
            &invalid,
            &["source_members", "source_reference_offsets"],
        );
    }
}

#[test]
fn face_source_span_rejects_empty_reversed_and_conflicting_lengths() {
    let wire = r#"{"id":"face-source","scope_record_index":1,"carrier_reference_ordinal":0,"carrier_record_index":2,"carrier_byte_offset":10,"carrier_class_tag":"302","carrier_frame_length":80,"paired_record_index":3,"paired_byte_offset":90,"paired_class_tag":"303","source_reference_offsets":[],"source_members":[]}"#;
    for (field, value) in [
        ("paired_byte_offset", 10),
        ("paired_byte_offset", 9),
        ("carrier_frame_length", 79),
    ] {
        let mut invalid: serde_json::Value = serde_json::from_str(wire).expect("Face source wire");
        invalid[field] = value.into();
        let error = json::from_value::<super::DesignFaceSourceGroup>(invalid)
            .expect_err("invalid carrier span")
            .to_string();
        assert!(error.contains(field));
    }
    let group: super::DesignFaceSourceGroup =
        serde_json::from_str(wire).expect("positive carrier span");
    assert_eq!(json::to_string(&group).expect("Face source wire"), wire);
}

#[test]
fn face_operand_wire_derives_node_offsets() {
    for count in [0_u32, 1, 3] {
        let offsets: Vec<_> = (0..count).map(|index| 100 + index * 16).collect();
        let nodes: Vec<_> = offsets
            .iter()
            .map(|offset| {
                cadmpeg_core::json!({
                    "byte_offset": offset, "end_byte_offset": offset + 16,
                    "program": [-1, -1, 2, 7], "recipe_structure": null
                })
            })
            .collect();
        let base = cadmpeg_core::json!({
            "id": "face", "scope_record_index": 1, "scope_reference_ordinal": 0,
            "record_index": 2, "byte_offset": 10, "class_tag": "346",
            "paired_byte_offset": 20, "paired_class_tag": "262",
            "recipe_record_index": 5, "recipe_record_byte_offset": 30,
            "recipe_id": "recipe", "recipe_prefix_offset": 41, "recipe_prefix_bytes": "",
            "recipe_references": [], "recipe_kind": "bounded_face",
            "recipe_program_offset": 50, "recipe_program": [0, -1, 1],
            "recipe_node_offsets": offsets, "recipe_nodes": nodes,
            "next_record_index": 4, "next_byte_offset": 200
        });
        for grouped in [false, true] {
            let mut wire = base.clone();
            if grouped {
                wire["group_record_index"] = cadmpeg_core::json!(5);
                wire["group_member_ordinal"] = cadmpeg_core::json!(0);
            }
            for field in ["group_record_index", "group_member_ordinal"] {
                let mut invalid = wire.clone();
                invalid
                    .as_object_mut()
                    .unwrap()
                    .remove("group_record_index");
                invalid
                    .as_object_mut()
                    .unwrap()
                    .remove("group_member_ordinal");
                invalid[field] = cadmpeg_core::json!(5);
                let error = json::from_value::<super::DesignFaceOperand>(invalid)
                    .unwrap_err()
                    .to_string();
                assert!(error.contains("group_record_index"));
                assert!(error.contains("group_member_ordinal"));
            }
            let operand: super::DesignFaceOperand = json::from_value(wire.clone()).unwrap();
            assert_eq!(json::to_value(&operand).unwrap(), wire);
            let mut invalid = wire.clone();
            invalid["recipe_node_offsets"]
                .as_array_mut()
                .unwrap()
                .push(cadmpeg_core::json!(999));
            assert!(json::from_value::<super::DesignFaceOperand>(invalid)
                .unwrap_err()
                .to_string()
                .contains("recipe_node_offsets"));
            if count != 0 {
                let mut invalid = wire;
                invalid["recipe_node_offsets"][0] = cadmpeg_core::json!(999);
                assert!(json::from_value::<super::DesignFaceOperand>(invalid)
                    .unwrap_err()
                    .to_string()
                    .contains("recipe_node_offsets"));
            }
        }
    }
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
fn a_face_operand_keeps_the_distance_to_its_recipe_record() {
    let base = json::to_value(face_operand_for_borrowed(true)).unwrap();
    for recipe_record_index in [4_u32, 5, 6, 40] {
        let mut wire = base.clone();
        wire["recipe_record_index"] = recipe_record_index.into();
        wire["next_record_index"] = (recipe_record_index + 1).into();
        let operand: super::DesignFaceOperand = json::from_value(wire.clone()).unwrap();
        assert_eq!(operand.recipe_record_index(), recipe_record_index);
        assert_eq!(json::to_value(&operand).unwrap(), wire);
    }
    let mut wire = base;
    wire["recipe_record_index"] = 3.into();
    assert!(json::from_value::<super::DesignFaceOperand>(wire).is_err());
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

#[test]
fn face_recipe_postlude_derives_delimiters_and_rejects_other_programs() {
    let side = r#"{"field_count":2,"header_value":0,"scalars":[0],"payload_prefix":[0],"payload_entry_count":0,"entries":[]}"#;
    let prefix = format!(r#"{{"root":0,"prelude":[1,2],"sides":[{side},{side}]"#);
    for value in [i32::MIN, -1, 0, 4, i32::MAX] {
        let wire = format!(r#"{prefix},"postlude":[-1,{value},-1,0,0,-1]}}"#);
        let structure: super::DesignFaceRecipeStructure = assert_wire_preserved(&wire);
        assert_eq!(structure.postlude_value, Some(value));
    }
    let omitted = format!("{prefix}}}");
    for wire in [omitted.clone(), format!(r#"{prefix},"postlude":[]}}"#)] {
        let structure: super::DesignFaceRecipeStructure = serde_json::from_str(&wire).unwrap();
        assert_eq!(structure.postlude_value, None);
        assert_eq!(json::to_string(&structure).unwrap(), omitted);
    }
    for postlude in [
        "[-1]",
        "[-1,4,-1,0,0]",
        "[0,4,-1,0,0,-1]",
        "[-1,4,-1,0,1,-1]",
    ] {
        let wire = format!(r#"{prefix},"postlude":{postlude}}}"#);
        assert!(
            serde_json::from_str::<super::DesignFaceRecipeStructure>(&wire)
                .unwrap_err()
                .to_string()
                .contains("postlude")
        );
    }
}

#[test]
fn face_recipe_ordinals_keep_zero_and_group_design_references() {
    let mut references = Vec::new();
    for (offset, design_reference) in [(100, 418), (100, 419), (125, 418), (150, 418), (175, 418)] {
        references.push(json::from_value::<crate::records::dimensions::DesignRecipeReference>(
            cadmpeg_core::json!({"selector":1,"selector_offset":offset,"token":"2","token_offset":offset+8,"design_reference":design_reference,"design_reference_offset":offset+17}),
        ).unwrap());
    }
    let side = |fan: [i32; 3]| super::DesignTopologyRecipeSide {
        header_value: fan[0],
        scalars: fan[1..].to_vec(),
        payload_prefix: vec![0],
        entries: Vec::new(),
    };
    let structure = super::DesignFaceRecipeStructure {
        root: 0,
        prelude: [0, 2],
        sides: vec![side([1, 0, 0]), side([2, 0, 0])],
        postlude_value: None,
    };
    assert!(structure.has_valid_operand_ordinals(&references));
    let wire = json::to_value(&structure).unwrap();
    assert_eq!(wire["sides"][0]["field_count"], 3);
    assert_eq!(wire["sides"][0]["scalars"], cadmpeg_core::json!([0, 0]));
    for pair in [[1, 0], [3, 0], [0, 1], [0, 2]] {
        let mut valid = structure.clone();
        valid.root = pair[0];
        valid.prelude[0] = pair[1];
        assert!(valid.has_valid_operand_ordinals(&references));
    }
    for value in [-1, 4, 5, i32::MAX] {
        let mut invalid = structure.clone();
        invalid.root = value;
        assert!(!invalid.has_valid_operand_ordinals(&references));
        invalid = structure.clone();
        invalid.prelude[0] = value;
        assert!(!invalid.has_valid_operand_ordinals(&references));
        invalid = structure.clone();
        invalid.sides[0].header_value = value;
        assert!(!invalid.has_valid_operand_ordinals(&references));
        invalid = structure.clone();
        invalid.sides[1].scalars[1] = value;
        assert!(!invalid.has_valid_operand_ordinals(&references));
    }
    let mut invalid = structure.clone();
    invalid.prelude[1] = 3;
    assert!(!invalid.has_valid_operand_ordinals(&references));
    assert!(!structure.has_valid_operand_ordinals(&[]));
}

#[test]
fn a_face_recipe_node_with_one_endpoint_clause_has_valid_boundary_edge_ordinals() {
    let references = [recipe_reference(100, 108), recipe_reference(125, 133)];
    let mut structure = recipe_structure(1);
    structure.prelude[1] = 1;
    structure.sides.truncate(1);
    structure.sides[0].scalars.truncate(1);
    assert!(structure.has_valid_boundary_edge_ordinals(&references));
    assert!(!structure.has_valid_operand_ordinals(&references));
    structure.prelude[1] = 2;
    assert!(!structure.has_valid_boundary_edge_ordinals(&references));
    structure.prelude[1] = 0;
    structure.sides.clear();
    assert!(!structure.has_valid_boundary_edge_ordinals(&references));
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
fn a_repeated_field_keeps_its_ordinal_after_other_fields() {
    let references = [
        recipe_reference(100, 108),
        recipe_reference(125, 133),
        recipe_reference(100, 108),
        recipe_reference(150, 154),
        recipe_reference(175, 183),
    ];
    assert_eq!(
        super::prefix_operand_ordinals(&references),
        Some(vec![0, 1, 0, 0, 2])
    );
    assert_eq!(super::prefix_operand_count(&[0, 1, 0, 0, 2]), 3);
    assert_eq!(super::prefix_operand_count(&[]), 0);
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

#[test]
fn a_leading_packed_token_reference_states_no_prefix_operands() {
    let references = [recipe_reference(100, 104), recipe_reference(125, 133)];
    assert_eq!(super::prefix_operand_ordinals(&references), None);
    assert!(!recipe_structure(0).has_valid_operand_ordinals(&references));
}

#[test]
fn a_face_recipe_node_has_two_side_clauses_only_with_a_two_side_structure() {
    let side = super::DesignTopologyRecipeSide {
        header_value: 0,
        scalars: vec![1],
        payload_prefix: vec![0],
        entries: Vec::new(),
    };
    let mut node = super::DesignFaceRecipeNode {
        byte_offset: 0,
        end_byte_offset: 12,
        program: vec![-1, -1, 2],
        recipe_structure: None,
    };
    assert!(!node.has_two_side_clauses());
    node.recipe_structure = Some(super::DesignFaceRecipeStructure {
        root: 1,
        prelude: [0, 1],
        sides: vec![side.clone()],
        postlude_value: None,
    });
    assert!(!node.has_two_side_clauses());
    let structure = node.recipe_structure.as_mut().unwrap();
    structure.prelude[1] = 2;
    structure.sides.push(side);
    assert!(node.has_two_side_clauses());
}

#[test]
fn hole_placement_face_survives_native_record_serialization() {
    let mut operand = crate::test_support::history::bounded_face_operand(Vec::new());
    assert!(json::to_value(&operand)
        .unwrap()
        .get("placement_face")
        .is_none());
    let placed = crate::records::feature::hole::DesignPlacementFace {
        slot: 3,
        drilled: true,
    };
    operand.placement_face = Some(placed);
    let cloned = operand.clone();
    assert_eq!(cloned.placement_face, Some(placed));
    let wire = super::DesignFaceOperandWire::from(cloned);
    assert_eq!(
        json::to_vec(&operand).unwrap(),
        json::to_vec(&wire).unwrap()
    );
    let value = json::to_value(&operand).unwrap();
    assert_eq!(
        value["placement_face"],
        cadmpeg_core::json!({"slot": 3, "drilled": true})
    );
    let restored: super::DesignFaceOperand = json::from_value(value).unwrap();
    assert_eq!(restored.placement_face, Some(placed));
}
