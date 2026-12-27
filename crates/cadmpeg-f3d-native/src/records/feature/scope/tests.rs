// SPDX-License-Identifier: Apache-2.0
//! Absence spellings of the flattened scope-record readers, and the
//! suppression a scope tail states.

use crate::records::test_support::read_emboss_construction;
use cadmpeg_core::serde_erase::json;

#[test]
fn clear_state_bytes_of_a_joint_scope_state_no_suppression() {
    use super::{DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags};

    let stated = |kind, suppression| {
        let mut scope =
            DesignParameterScope::try_empty("f3d:test:design-parameter-scope#11", kind, 11)
                .unwrap();
        scope.tail_flags = Some(DesignScopeTailFlags {
            suppression,
            unevaluated: false,
            wide_state: None,
            state_offset: 0,
            no_result: false,
            rolled_back: false,
            no_result_offset: 3,
            envelope_offset: None,
        });
        scope.stated_suppression()
    };
    for kind in [DesignFeatureKind::Assemble, DesignFeatureKind::AsBuilt] {
        assert_eq!(stated(kind.clone(), [false, false]), None);
        assert_eq!(stated(kind.clone(), [true, false]), Some(true));
        assert_eq!(stated(kind, [false, true]), Some(true));
    }
    assert_eq!(
        stated(DesignFeatureKind::Extrude, [false, false]),
        Some(false)
    );
}

#[test]
fn named_scope_reference_fields_use_omission_for_absence() {
    use super::DesignNamedScopeReferences;
    use crate::records::identity::Located;

    let empty: DesignNamedScopeReferences = json::from_slice(b"{}").unwrap();
    assert_eq!(empty, DesignNamedScopeReferences::default());
    assert_eq!(json::to_vec(&empty).unwrap(), b"{}");

    let populated: DesignNamedScopeReferences = json::from_slice(
        br#"{"middle":{"value":17,"offset":23},"closing":{"value":19,"offset":34}}"#,
    )
    .unwrap();
    assert_eq!(
        populated.middle,
        Some(Located {
            value: 17,
            offset: 23
        })
    );
    assert_eq!(
        populated.closing,
        Some(Located {
            value: 19,
            offset: 34
        })
    );
    let bytes = json::to_vec(&populated).unwrap();
    assert_eq!(
        json::from_slice::<DesignNamedScopeReferences>(&bytes).unwrap(),
        populated
    );
    for (bytes, key) in [
        (br#"{"middle":null}"#.as_slice(), "middle"),
        (br#"{"closing":null}"#.as_slice(), "closing"),
    ] {
        let error = json::from_slice::<DesignNamedScopeReferences>(bytes).unwrap_err();
        assert!(error.to_string().contains(key));
    }
}

#[test]
fn parameter_scope_native_writer_refuses_retained_limit_before_outer_clone() {
    let scope = super::DesignParameterScope::try_empty(
        "f3d:design:scope#1",
        super::DesignScopePayload::WorkPoint(None),
        1,
    )
    .unwrap();
    let expected = json::to_value(super::DesignParameterScopeSerde::from(scope.clone()))
        .expect("owned scope wire");
    cadmpeg_test_support::native_serialization::assert_native_limit(&scope, expected);
}

#[test]
fn parameter_scope_nested_vertex_recipe_streams_without_cloning() {
    use crate::records::feature::work_geometry::{
        DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
        DesignWorkPointRule, DesignWorkPointRuleForm,
    };

    let recipe = json::from_value(cadmpeg_core::json!({
        "record_index": 2,
        "byte_offset": 10,
        "class_tag": "369",
        "paired_byte_offset": 20,
        "paired_class_tag": "261",
        "recipe_record_index": 5,
        "recipe_record_byte_offset": 30,
        "recipe_id": "f3d:design:recipe#1",
        "recipe_prefix_offset": 41,
        "recipe_prefix_bytes": "00ff",
        "recipe_references": [],
        "recipe_program_offset": 43,
        "recipe_program": [0],
        "next_record_index": 7,
        "next_byte_offset": 50
    }))
    .expect("vertex recipe wire");
    let input = DesignWorkPointInput::try_new(
        2,
        12,
        Some(Box::new(DesignWorkPointInputCarrier::VertexRecipe {
            recipe,
        })),
    )
    .expect("work point input");
    let rule = DesignWorkPointRule::try_from(DesignWorkPointRuleForm::Vertex { input })
        .expect("vertex work point rule");
    let mut scope = super::DesignParameterScope::try_empty(
        "f3d:design:scope#1",
        super::DesignScopePayload::WorkPoint(None),
        1,
    )
    .unwrap();
    if let super::DesignScopePayloadMut::WorkPoint(slot) = scope.payload_mut() {
        *slot = Some(DesignWorkPointConstruction {
            point_record_index: 21,
            point_record_byte_offset: 0,
            position: crate::bytes::test_support::reals([4.0, 3.0, 0.0]),
            position_offset: 0,
            rule,
            reference_type_offset: 0,
        });
    }
    let owned = super::DesignParameterScopeSerde::from(scope.clone());
    assert_eq!(
        json::to_vec(&scope).expect("borrowed scope wire"),
        json::to_vec(&owned).expect("owned scope wire")
    );
    cadmpeg_test_support::native_serialization::assert_native_limit(
        &scope,
        json::to_value(owned).expect("owned scope value"),
    );
}

#[test]
fn a_flattened_scope_reader_names_the_null_key_it_refuses() {
    use cadmpeg_test_support::refusal::refusal;

    #[derive(serde::Deserialize)]
    struct WorkPlane {
        #[serde(flatten, deserialize_with = "super::deserialize_work_plane_frame")]
        #[allow(dead_code)]
        value: Option<super::DesignWorkPlaneTransform>,
    }
    #[derive(serde::Deserialize)]
    struct JointOrigin {
        #[serde(flatten, deserialize_with = "super::deserialize_joint_origin_frame")]
        #[allow(dead_code)]
        value: Option<super::DesignJointOriginTransform>,
    }
    #[derive(serde::Deserialize)]
    struct SketchEntity {
        #[serde(flatten, deserialize_with = "super::deserialize_sketch_entity")]
        #[allow(dead_code)]
        value: Option<super::DesignSketchEntityBinding>,
    }

    let refusals = [
        (
            "work_plane_transform",
            refusal::<WorkPlane>("work_plane_transform"),
        ),
        (
            "work_plane_transform_offset",
            refusal::<WorkPlane>("work_plane_transform_offset"),
        ),
        (
            "work_plane_reference",
            refusal::<WorkPlane>("work_plane_reference"),
        ),
        (
            "work_plane_reference_offset",
            refusal::<WorkPlane>("work_plane_reference_offset"),
        ),
        (
            "work_plane_construction",
            refusal::<WorkPlane>("work_plane_construction"),
        ),
        (
            "joint_origin_transform",
            refusal::<JointOrigin>("joint_origin_transform"),
        ),
        (
            "joint_origin_transform_offset",
            refusal::<JointOrigin>("joint_origin_transform_offset"),
        ),
        (
            "joint_origin_reference",
            refusal::<JointOrigin>("joint_origin_reference"),
        ),
        (
            "joint_origin_reference_offset",
            refusal::<JointOrigin>("joint_origin_reference_offset"),
        ),
        ("entity_id", refusal::<SketchEntity>("entity_id")),
        ("entity_suffix", refusal::<SketchEntity>("entity_suffix")),
        (
            "entity_reference_offset",
            refusal::<SketchEntity>("entity_reference_offset"),
        ),
    ];
    for (key, message) in refusals {
        assert!(
            message.starts_with(&format!("{key}: ")),
            "the refusal of a null {key} states {message}"
        );
        assert!(
            message.contains("it does not state null"),
            "the refusal of a null {key} states {message}"
        );
    }
}

fn emboss_scope() -> super::DesignParameterScope {
    let mut scope = super::DesignParameterScope::try_empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
        super::DesignFeatureKind::Emboss,
        40,
    )
    .unwrap();
    read_emboss_construction(&mut scope, [7, 9]);
    scope
}

#[test]
fn emboss_scope_wire_retains_native_controls_and_matches_the_borrowed_writer() {
    let scope = emboss_scope();
    assert!(scope.payload().is_uninterpreted());
    let owned = super::DesignParameterScopeSerde::from(scope.clone());
    assert_eq!(json::to_vec(&scope).unwrap(), json::to_vec(&owned).unwrap());
    let json = json::to_value(&scope).unwrap();
    let restored: super::DesignParameterScope = json::from_value(json).unwrap();
    assert_eq!(restored, scope);
}

#[test]
fn extrude_scope_wire_retains_the_wall_block() {
    use crate::records::feature::extrude::{
        DesignExtrudeWall, DesignExtrudeWallLocation, DesignExtrudeWalls,
    };

    let walls = DesignExtrudeWalls {
        thin: true,
        thin_offset: 70,
        sides: [
            DesignExtrudeWall {
                location: DesignExtrudeWallLocation::Center,
                location_offset: 71,
                owner: Some(9),
            },
            DesignExtrudeWall {
                location: DesignExtrudeWallLocation::Side2,
                location_offset: 86,
                owner: None,
            },
        ],
    };
    let scope = super::DesignParameterScope::try_empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
        super::DesignScopePayload::Extrude(Some(super::DesignExtrudeScope {
            extrude_walls: Some(walls),
            ..super::DesignExtrudeScope::default()
        })),
        40,
    )
    .unwrap();
    let owned = super::DesignParameterScopeSerde::from(scope.clone());
    let stored = json::to_value(&scope).unwrap();
    assert_eq!(stored, json::to_value(&owned).unwrap());
    let restored: super::DesignParameterScope = json::from_value(stored).unwrap();
    assert_eq!(
        restored.extrude().and_then(|extrude| extrude.extrude_walls),
        Some(walls)
    );
}

#[test]
fn a_component_pattern_wire_holds_one_copy_of_each_seed_at_distinct_keys() {
    let seed = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeee0";
    let copy = |step: u32| {
        cadmpeg_core::json!({
            "step_record_index": step,
            "occurrence_guid": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeee1"
        })
    };
    let wire = |payload: super::DesignScopePayload, instances: serde_json::Value| {
        let mut wire = json::to_value(
            super::DesignParameterScope::try_empty("f3d:scope#1", payload, 1).unwrap(),
        )
        .unwrap();
        assert!(wire.get("component_pattern").is_none());
        wire["component_pattern"] =
            cadmpeg_core::json!({ "seeds": [seed], "instances": instances });
        wire
    };
    let circular = || super::DesignScopePayload::CPattern(None);
    let whole = cadmpeg_core::json!([{ "key": 2, "copies": [copy(5)] }]);
    let stored = wire(circular(), whole.clone());
    let loaded: super::DesignParameterScope = json::from_value(stored.clone()).unwrap();
    assert_eq!(json::to_value(loaded).unwrap(), stored);
    for refused in [
        wire(super::DesignScopePayload::CopyPaste(None), whole),
        wire(
            circular(),
            cadmpeg_core::json!([{ "key": 1, "copies": [copy(5)] }]),
        ),
        wire(
            circular(),
            cadmpeg_core::json!([{ "key": 2, "copies": [copy(5), copy(6)] }]),
        ),
    ] {
        let error = json::from_value::<super::DesignParameterScope>(refused).unwrap_err();
        assert!(error.to_string().contains("component_pattern"));
    }
}

#[test]
fn a_path_pattern_scope_keeps_its_settings_without_a_source_spelling() {
    use crate::records::feature::patterns::DesignPathPatternSettings;

    let mut scope = super::DesignParameterScope::try_empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
        super::DesignFeatureKind::PathPattern,
        40,
    )
    .unwrap();
    if let super::DesignScopePayloadMut::PathPattern(slot) = scope.payload_mut() {
        *slot = Some(DesignPathPatternSettings::default());
    }
    let restored = json::from_value::<super::DesignParameterScope>(json::to_value(&scope).unwrap());
    assert_eq!(restored.ok(), Some(scope));
}

#[test]
fn a_native_scope_with_the_name_of_a_typed_family_stays_native() {
    for name in ["PathPattern", "SilhouetteSplit"] {
        let scope = super::DesignParameterScope::try_empty(
            "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
            super::DesignFeatureKind::native(name),
            40,
        )
        .unwrap();
        let restored: super::DesignParameterScope =
            json::from_value(json::to_value(&scope).unwrap()).unwrap();
        assert_eq!(restored.kind(), super::DesignFeatureKind::native(name));
    }
}

#[test]
fn a_scope_refuses_every_payload_of_another_family() {
    let mut stored = json::to_value(
        super::DesignParameterScope::try_empty(
            "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
            super::DesignFeatureKind::Mirror,
            40,
        )
        .unwrap(),
    )
    .unwrap();
    stored["replace_face_operation"] = cadmpeg_core::json!({
        "tangent_chain": false,
        "replacement_group_record_indices": [1],
        "target_group_record_indices": [2],
        "trailing_identity": "11111111-1111-4111-8111-111111111111"
    });
    let refused = |stored: &serde_json::Value| {
        json::from_value::<super::DesignParameterScope>(stored.clone())
            .unwrap_err()
            .to_string()
    };
    assert!(refused(&stored).contains("payload disagrees with kind"));
    stored["contour_flange_operation"] =
        cadmpeg_core::json!({"operation": {"value": 4, "offset": 0}});
    assert!(refused(&stored).contains("contour_flange_operation, replace_face_operation"));
}

#[test]
fn a_fixed_scope_tail_has_a_stated_length() {
    use crate::records::feature::scope_layout::parameter_scope_tail_length_is_valid as valid;

    for kind in ["Extrude", "Hole", "Assemble", "CopyPasteBodies"] {
        for length in [72, 76, 77, 78, 87, 88] {
            assert!(valid(kind, length), "{kind} {length}");
        }
        for length in [80, 90, 112, 300, 588] {
            assert!(!valid(kind, length), "{kind} {length}");
        }
    }
    assert!(valid("Hole", 109) && !valid("Extrude", 109));
    assert!(valid("Assemble", 99) && !valid("Extrude", 99));
}

#[test]
fn a_scope_without_references_can_end_with_the_typed_tail() {
    use crate::layout::move_face_marker_zero_prologue as prologue;
    use crate::layout::typed_reference_parameter_scope_tail as typed_tail;
    use cadmpeg_core::decode::u64_from_index;

    let tailed = |length: usize, previous: Option<usize>| {
        let mut scope = super::DesignParameterScope::try_empty(
            "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
            super::DesignFeatureKind::MoveFace,
            40,
        )
        .unwrap();
        scope.try_edit(|draft| {
            draft.reference_members = super::ReferenceRun::located(Vec::new());
            draft.reference_count_offset = u64_from_index(prologue::REFERENCE_COUNT);
            draft.kind_offset = draft.reference_count_offset + 12;
            draft.feature_ordinal_offset = draft.kind_offset + 20;
            draft.paired_byte_offset = draft.feature_ordinal_offset + u64_from_index(length);
            draft.frame_length = draft.paired_byte_offset;
            draft.history_state_id = previous.map(|_| 2);
            draft.previous_history_state_id = previous.map(|_| 1);
            draft.previous_history_state_id_offset =
                previous.map(|at| draft.feature_ordinal_offset + u64_from_index(at));
        })
    };
    tailed(typed_tail::LEN, None).unwrap();
    tailed(typed_tail::LEN, Some(typed_tail::PREVIOUS_HISTORY_STATE_ID)).unwrap();
    assert!(tailed(typed_tail::LEN, Some(30)).is_err());
    assert!(tailed(typed_tail::LEN + 2, None).is_err());
}
