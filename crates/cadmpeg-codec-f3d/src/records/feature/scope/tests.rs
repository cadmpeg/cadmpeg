// SPDX-License-Identifier: Apache-2.0
//! Absence spellings of the flattened scope-record readers, and the
//! suppression a scope tail states.

use crate::records::feature::test_support::absent_after_refusing_null_keys;
use crate::test_support::read_emboss_construction;
use cadmpeg_core::serde_erase::json;

#[test]
fn clear_state_bytes_of_a_joint_scope_state_no_suppression() {
    use super::{DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags};

    let stated = |kind, suppression| {
        let mut scope = DesignParameterScope::empty("f3d:test:design-parameter-scope#11", kind, 11);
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
fn each_assumption_on_the_state_bytes_of_a_tail_is_a_loss_that_names_its_feature() {
    use super::DesignScopeTailFlags;
    use crate::loss::F3dLossCode;

    let clear = DesignScopeTailFlags {
        suppression: [false; 2],
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result: false,
        rolled_back: false,
        no_result_offset: 3,
        envelope_offset: None,
    };
    let unevaluated = DesignScopeTailFlags {
        unevaluated: true,
        no_result: true,
        ..clear
    };
    let wide = DesignScopeTailFlags {
        suppression: [true, false],
        wide_state: Some([2, 0, 0].into()),
        no_result: true,
        ..clear
    };
    for (flags, code, text) in [
        (
            unevaluated,
            F3dLossCode::FeatureUnevaluatedStateAssumed,
            "active feature with no current result",
        ),
        (
            wide,
            F3dLossCode::FeatureStateByteAboveOne,
            "stores 2 at state byte 0;",
        ),
    ] {
        let notes = flags.assumption_notes("feature f3d:model:feature#7", false);
        let [note] = notes.as_slice() else {
            panic!("one note: {notes:?}")
        };
        assert_eq!(note.code, code.kind());
        assert!(
            note.message.starts_with("feature f3d:model:feature#7 ") && note.message.contains(text),
            "{}",
            note.message
        );
    }
    assert!(!unevaluated.suppressed());
    assert!(wide.suppressed());
    assert_eq!(wide.stored_state(), [2, 0, 0]);
    assert!(clear.assumption_notes("feature", false).is_empty());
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
fn sketch_entity_binding_borrowed_wire_matches_owned_wire_bytes() {
    let binding: super::DesignSketchEntityBinding = serde_json::from_str(
        r#"{"entity_id":"0_35","entity_suffix":35,"entity_reference_offset":12}"#,
    )
    .unwrap();
    let owned = super::DesignSketchEntityBindingWire::from(binding.clone());
    assert_eq!(
        json::to_vec(&binding).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn sketch_entity_binding_native_retained_limit_refuses_before_record_clone() {
    let binding: super::DesignSketchEntityBinding = serde_json::from_str(
        r#"{"entity_id":"0_35","entity_suffix":35,"entity_reference_offset":12}"#,
    )
    .unwrap();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:sketch-binding#0",
        &binding,
        "design_parameter_scopes",
        &super::SKETCH_ENTITY_BINDING_CLONE_COUNT,
    );
}

#[test]
fn parameter_scope_borrowed_wire_matches_owned_json_bytes() {
    let scope = super::DesignParameterScope::empty(
        "f3d:design:scope#1",
        super::DesignScopePayload::WorkPoint(None),
        1,
    );
    let owned = super::DesignParameterScopeSerde::from(scope.clone());
    assert_eq!(
        json::to_vec(&scope).expect("borrowed scope wire"),
        json::to_vec(&owned).expect("owned scope wire")
    );
}

#[test]
fn parameter_scope_native_writer_refuses_retained_limit_before_outer_clone() {
    let scope = super::DesignParameterScope::empty(
        "f3d:design:scope#1",
        super::DesignScopePayload::WorkPoint(None),
        1,
    );
    let expected = json::to_value(super::DesignParameterScopeSerde::from(scope.clone()))
        .expect("owned scope wire");
    super::SCOPE_CLONE_COUNT.with(|count| count.set(0));
    cadmpeg_test_support::native_serialization::assert_native_limit(&scope, expected);
    super::SCOPE_CLONE_COUNT.with(|count| assert_eq!(count.get(), 0));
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
    let mut scope = super::DesignParameterScope::empty(
        "f3d:design:scope#1",
        super::DesignScopePayload::WorkPoint(None),
        1,
    );
    if let super::DesignScopePayloadMut::WorkPoint(slot) = scope.payload_mut() {
        *slot = Some(DesignWorkPointConstruction {
            point_record_index: 21,
            point_record_byte_offset: 0,
            position: crate::test_support::reals([4.0, 3.0, 0.0]),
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
    super::SCOPE_CLONE_COUNT.with(|count| count.set(0));
    crate::records::feature::work_geometry::WORK_GEOMETRY_CLONE_COUNT.with(|count| count.set(0));
    cadmpeg_test_support::native_serialization::assert_native_limit(
        &scope,
        json::to_value(owned).expect("owned scope value"),
    );
    super::SCOPE_CLONE_COUNT.with(|count| assert_eq!(count.get(), 0));
    crate::records::feature::work_geometry::WORK_GEOMETRY_CLONE_COUNT
        .with(|count| assert_eq!(count.get(), 0));
}

#[test]
fn work_plane_frame_wire_refuses_a_null_key() {
    #[derive(serde::Deserialize)]
    struct Probe {
        #[serde(flatten, deserialize_with = "super::deserialize_work_plane_frame")]
        frame: Option<super::DesignWorkPlaneTransform>,
    }
    let absent: Probe = absent_after_refusing_null_keys(&[
        "work_plane_transform",
        "work_plane_transform_offset",
        "work_plane_reference",
        "work_plane_reference_offset",
        "work_plane_construction",
        "work_plane_input_selections",
        "work_plane_entity",
    ]);
    assert!(absent.frame.is_none());
}

#[test]
fn work_plane_input_selections_round_trip_through_the_borrowed_writer() {
    #[derive(serde::Deserialize)]
    struct Probe {
        #[serde(flatten, deserialize_with = "super::deserialize_work_plane_frame")]
        _frame: Option<super::DesignWorkPlaneTransform>,
    }
    let scope = super::DesignParameterScope::empty(
        "f3d:design:scope#plane",
        super::DesignScopePayload::WorkPlane(Some(super::DesignWorkPlaneTransform {
            work_plane_transform: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
            work_plane_transform_offset: 0,
            reference: None,
            work_plane_construction: None,
            input_selections: Some(vec![
                super::DesignWorkPlaneInput::Entity(super::DesignWorkPlaneInputSelection {
                    record_index: 7,
                    primary_identity: 12,
                    primary_identity_offset: 90,
                }),
                super::DesignWorkPlaneInput::Entity(super::DesignWorkPlaneInputSelection {
                    record_index: 11,
                    primary_identity: 16,
                    primary_identity_offset: 140,
                }),
                super::DesignWorkPlaneInput::Recipe(super::DesignWorkPlaneRecipeInput {
                    record_index: 15,
                    recipe_id: "f3d:Design/BulkStream.dat:construction-recipe#300".to_owned(),
                    recipe_kind: crate::records::recipes::ConstructionRecipeKind::Face,
                }),
            ]),
            work_plane_entity: Some(6),
        })),
        1,
    );
    let owned = super::DesignParameterScopeSerde::from(scope.clone());
    assert_eq!(json::to_vec(&scope).unwrap(), json::to_vec(&owned).unwrap());
    let wire = json::to_value(&scope).unwrap();
    assert_eq!(
        wire["work_plane_input_selections"][1]["primary_identity"],
        cadmpeg_core::json!(16)
    );
    assert_eq!(
        wire["work_plane_input_selections"][2],
        cadmpeg_core::json!({
            "record_index": 15,
            "recipe_id": "f3d:Design/BulkStream.dat:construction-recipe#300",
            "recipe_kind": "face"
        })
    );
    assert_eq!(wire["work_plane_entity"], cadmpeg_core::json!(6));
    let restored: super::DesignParameterScope = json::from_value(wire.clone()).unwrap();
    assert_eq!(restored, scope);
    let mut mixed = wire.clone();
    mixed["work_plane_input_selections"][2]["primary_identity"] = cadmpeg_core::json!(16);
    assert!(json::from_value::<super::DesignParameterScope>(mixed).is_err());
    let mut orphan = cadmpeg_core::json!({});
    orphan["work_plane_input_selections"] = wire["work_plane_input_selections"].clone();
    assert!(json::from_value::<Probe>(orphan).is_err());
}

#[test]
fn joint_origin_frame_wire_refuses_a_null_key() {
    #[derive(serde::Deserialize)]
    struct Probe {
        #[serde(flatten, deserialize_with = "super::deserialize_joint_origin_frame")]
        frame: Option<super::DesignJointOriginTransform>,
    }
    let absent: Probe = absent_after_refusing_null_keys(&[
        "joint_origin_transform",
        "joint_origin_transform_offset",
        "joint_origin_reference",
        "joint_origin_reference_offset",
    ]);
    assert!(absent.frame.is_none());
}

#[test]
fn sketch_entity_wire_refuses_a_null_key() {
    #[derive(serde::Deserialize)]
    struct Probe {
        #[serde(flatten, deserialize_with = "super::deserialize_sketch_entity")]
        entity: Option<super::DesignSketchEntityBinding>,
    }
    let absent: Probe =
        absent_after_refusing_null_keys(&["entity_id", "entity_suffix", "entity_reference_offset"]);
    assert!(absent.entity.is_none());
}

/// Every flattened scope reader names the key it refuses.
///
/// Serde buffers a flattened field's keys into its own content map before the
/// reader runs, so no path a surrounding deserializer tracks reaches inside
/// one. The key reaches the refusal because the reading declaration states it.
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

#[test]
fn a_stored_scope_renames_its_nested_identities_and_keeps_its_tokens() {
    use crate::records::feature::work_geometry::{
        DesignVertexRecipe, DesignWorkPlaneConstruction, DesignWorkPointConstruction,
        DesignWorkPointInput, DesignWorkPointInputCarrier, DesignWorkPointRule,
        DesignWorkPointRuleForm,
    };
    let reference = cadmpeg_core::json!({
        "selector": 1, "selector_offset": 1, "token": "f3d:model:face#one", "token_offset": 2,
        "design_reference": 1, "design_reference_offset": 3,
        "candidate_faces": ["f3d:model:face#one"], "candidate_edges": ["f3d:model:edge#one"],
        "alternate_selector_faces": ["f3d:model:face#one"], "alternate_selector_edges": ["f3d:model:edge#one"]
    });
    let recipe: DesignVertexRecipe = json::from_value(cadmpeg_core::json!({
        "record_index": 2, "byte_offset": 10, "class_tag": "369", "paired_byte_offset": 20,
        "paired_class_tag": "261", "recipe_record_index": 5, "recipe_record_byte_offset": 30,
        "recipe_id": "f3d:design:recipe#1", "recipe_prefix_offset": 41,
        "recipe_prefix_bytes": "00ff", "recipe_references": [reference],
        "recipe_program_offset": 43, "recipe_program": [0], "next_record_index": 7, "next_byte_offset": 50
    })).unwrap();
    let plane = DesignWorkPlaneConstruction::try_new(
        21,
        Box::new([recipe.clone(), recipe.clone(), recipe.clone()]),
    )
    .unwrap();
    let plane_scope = super::DesignParameterScope::empty(
        "f3d:design:scope#plane",
        super::DesignScopePayload::WorkPlane(Some(super::DesignWorkPlaneTransform {
            work_plane_transform: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
            work_plane_transform_offset: 0,
            reference: None,
            work_plane_construction: Some(plane),
            input_selections: None,
            work_plane_entity: None,
        })),
        1,
    );
    let input = DesignWorkPointInput::try_new(
        2,
        12,
        Some(Box::new(DesignWorkPointInputCarrier::VertexRecipe {
            recipe,
        })),
    )
    .unwrap();
    let rule = DesignWorkPointRule::try_from(DesignWorkPointRuleForm::Vertex { input }).unwrap();
    let mut scope = super::DesignParameterScope::empty(
        "f3d:design:scope#1",
        super::DesignScopePayload::WorkPoint(None),
        1,
    );
    if let super::DesignScopePayloadMut::WorkPoint(slot) = scope.payload_mut() {
        *slot = Some(DesignWorkPointConstruction {
            point_record_index: 21,
            point_record_byte_offset: 0,
            position: crate::test_support::reals([4.0, 3.0, 0.0]),
            position_offset: 0,
            rule,
            reference_type_offset: 0,
        });
    }
    scope.placed_occurrences = Some(
        json::from_value(cadmpeg_core::json!({
            "occurrences": ["f3d:model:occurrence#one"], "unjoined": []
        }))
        .unwrap(),
    );
    scope.form_cages = vec![cadmpeg_ir::ids::SubdId::mint("f3d:model:subd#one").unwrap()];
    scope.output_bodies = vec![cadmpeg_ir::ids::BodyId::mint("f3d:model:body#one").unwrap()];
    let regions = cadmpeg_core::json!({
        "sketch": "f3d:model:sketch#one",
        "regions": [{
            "outer": [{"entity": "f3d:model:sketch-entity#one"}],
            "holes": [[{"entity": "f3d:model:sketch-entity#two"}]]
        }]
    });
    scope.profile_regions =
        json::from_value(cadmpeg_core::json!([{"record_index": 5, "selected": regions}])).unwrap();
    scope.input_states = vec![crate::records::feature::input_state::DesignInputState {
        state_id: 4,
        empty: true,
        entities: Vec::new(),
    }];
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let renamed = |record: &cadmpeg_ir::NativeRecord| {
        crate::f3z::native_ids::rescope_record(&ctx, record, "design_parameter_scopes", &|id| {
            id.strip_prefix("f3d:model:")
                .map(|local| format!("f3d:occurrence:{local}"))
        })
        .unwrap()
        .fields()
        .unwrap()
    };
    for profile in [
        cadmpeg_core::json!({"kind": "sketch", "value": "f3d:model:sketch#one"}),
        cadmpeg_core::json!({"kind": "regions", "value": regions}),
        cadmpeg_core::json!({"kind": "entities", "value": ["f3d:model:sketch-entity#one"]}),
    ] {
        let mut scope = scope.clone();
        scope.swept_selection =
            json::from_value(cadmpeg_core::json!({"profile": profile})).unwrap();
        let stored = json::to_value(&scope).unwrap();
        let reread: super::DesignParameterScope = json::from_value(stored.clone()).unwrap();
        assert_eq!(json::to_value(&reread).unwrap(), stored);
        let mut native = cadmpeg_ir::native::NativeNamespace::default();
        native
            .set_arena(
                &ctx,
                "design_parameter_scopes",
                std::slice::from_ref(&scope),
            )
            .unwrap();
        let record = &native.arenas()["design_parameter_scopes"][0];
        let fields = renamed(record);
        for name in [
            "placed_occurrences",
            "swept_selection",
            "form_cages",
            "input_states",
            "output_bodies",
            "profile_regions",
        ] {
            let expected = json::to_string(&stored[name])
                .unwrap()
                .replace("f3d:model:", "f3d:occurrence:");
            assert_eq!(json::to_string(&fields[name]).unwrap(), expected, "{name}");
        }
    }
    let mut native = cadmpeg_ir::native::NativeNamespace::default();
    native
        .set_arena(
            &ctx,
            "design_parameter_scopes",
            std::slice::from_ref(&scope),
        )
        .unwrap();
    let record = &native.arenas()["design_parameter_scopes"][0];
    let fields = renamed(record);
    assert_eq!(
        fields["work_point_construction"]["rule"]["input"]["carrier"]["recipe"]
            ["recipe_references"][0]["token"],
        "f3d:model:face#one"
    );
    assert_eq!(
        fields["work_point_construction"]["rule"]["input"]["carrier"]["recipe"]
            ["recipe_references"][0]["candidate_faces"][0],
        "f3d:occurrence:face#one"
    );
    native
        .set_arena(
            &ctx,
            "design_parameter_scopes",
            std::slice::from_ref(&plane_scope),
        )
        .unwrap();
    let record = &native.arenas()["design_parameter_scopes"][0];
    let fields = renamed(record);
    for input in fields["work_plane_construction"]["inputs"]
        .as_array()
        .unwrap()
    {
        assert_eq!(
            input["recipe_references"][0]["candidate_faces"][0],
            "f3d:occurrence:face#one"
        );
        assert_eq!(input["recipe_references"][0]["token"], "f3d:model:face#one");
    }
    ctx.finish_session().unwrap();
}

fn emboss_scope() -> super::DesignParameterScope {
    let mut scope = super::DesignParameterScope::empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
        super::DesignFeatureKind::Emboss,
        40,
    );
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
fn emboss_scope_wire_refuses_another_family_and_invalid_owner_links() {
    let source = json::to_value(emboss_scope()).unwrap();
    let mut wrong_kind = source.clone();
    wrong_kind["kind"] = cadmpeg_core::json!("Thread");
    assert!(json::from_value::<super::DesignParameterScope>(wrong_kind).is_err());
    for field in ["depth_owner", "face_group", "profile_group"] {
        let mut changed = source.clone();
        changed["emboss_construction"][field]["value"] = cadmpeg_core::json!(90);
        assert!(json::from_value::<super::DesignParameterScope>(changed).is_err());
    }
    let mut wrong_offset = source.clone();
    wrong_offset["emboss_construction"]["depth_owner"]["offset"] = cadmpeg_core::json!(30);
    assert!(json::from_value::<super::DesignParameterScope>(wrong_offset).is_err());
    let mut null_profile = source;
    null_profile["emboss_construction"]["sketch_profile"] = serde_json::Value::Null;
    assert!(json::from_value::<super::DesignParameterScope>(null_profile).is_err());
}

#[test]
fn emboss_scope_wire_refuses_a_typed_reference_table() {
    let scope = emboss_scope();
    let mut draft = scope.clone().into_draft();
    draft.reference_members = crate::records::identity::ReferenceRun::located(
        scope
            .reference_members()
            .values()
            .copied()
            .enumerate()
            .map(|(ordinal, value)| crate::records::identity::Located {
                value,
                offset: 240 + 51 * cadmpeg_core::decode::u64_from_index(ordinal),
            })
            .collect(),
    );
    draft.kind_offset = 706;
    draft.frame_length = 1000;
    draft.paired_byte_offset = 1000;
    draft.feature_ordinal_offset = draft.paired_byte_offset
        - cadmpeg_core::decode::u64_from_index(
            crate::layout::typed_reference_parameter_scope_tail::LEN,
        );
    assert!(super::DesignParameterScope::try_new(draft.clone()).is_err());
    draft.payload = super::DesignScopePayload::Emboss(None);
    assert!(super::DesignParameterScope::try_new(draft).is_ok());
}

#[test]
fn rigid_group_history_offsets_follow_both_tail_choices() {
    for (frame, tail, admitted) in [
        (257, 76, &[30][..]),
        (258, 77, &[30, 31]),
        (259, 78, &[31]),
        (268, 87, &[41]),
        (269, 88, &[41]),
        (261, 76, &[30]),
        (262, 77, &[30, 31]),
        (263, 78, &[31]),
        (272, 87, &[41]),
        (273, 88, &[41]),
    ] {
        let mut scope = super::DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#3",
            super::DesignFeatureKind::AsBuilt,
            3,
        );
        for previous in admitted {
            scope
                .try_edit(|draft| {
                    crate::design::test_support::lengthen_scope_frame(draft, frame);
                    draft.reference_count_offset = draft.byte_offset + frame - tail - 28;
                    draft.reference_members =
                        crate::records::identity::ReferenceRun::unlocated(Vec::new());
                    draft.layout_fixture_references();
                    draft.feature_ordinal_offset = draft.paired_byte_offset - tail;
                    draft.previous_history_state_id = Some(1);
                    draft.previous_history_state_id_offset =
                        Some(draft.feature_ordinal_offset + previous);
                })
                .unwrap();
        }
        for refused in [admitted[0] - 1, admitted[admitted.len() - 1] + 1] {
            assert!(scope
                .try_edit(|draft| {
                    draft.previous_history_state_id_offset =
                        Some(draft.feature_ordinal_offset + refused);
                })
                .is_err());
        }
    }
}

#[test]
fn hole_extent_without_point_carrier_round_trips_and_checks_kind() {
    use super::{DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut};
    for control in [0, 1] {
        let mut scope = DesignParameterScope::empty("f3d:scope#1", DesignFeatureKind::Hole, 1);
        if let DesignScopePayloadMut::Hole(slot) = scope.payload_mut() {
            slot.extent = Some(crate::records::feature::hole::DesignHoleExtent {
                leading_word: None,
                extent_control: Some(control),
                saved_non_distance_depth: None,
                direction_control: None,
                standard: None,
                hole_type: None,
            });
        }
        let wire = json::to_value(&scope).unwrap();
        let decoded: DesignParameterScope = json::from_value(wire.clone()).unwrap();
        assert_eq!(decoded.hole_extent(), scope.hole_extent());
        assert!(decoded.hole_construction().is_none());
        let mut invalid = wire.clone();
        invalid["hole_extent"]["extent_control"] = cadmpeg_core::json!(2);
        assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
        let mut invalid = wire.clone();
        invalid["kind"] = cadmpeg_core::json!("Thread");
        assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
        let mut invalid = wire;
        invalid["hole_extent"] = serde_json::Value::Null;
        assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
    }
}

#[test]
fn occurrence_transfer_intent_wire_accepts_absence_and_partial_value_but_refuses_null() {
    let scope = super::DesignParameterScope::empty(
        "f3d:scope#1",
        super::DesignScopePayload::CopyPaste(None),
        1,
    );
    let mut wire = json::to_value(&scope).unwrap();
    assert!(wire.get("occurrence_transfer_intent").is_none());
    let loaded: super::DesignParameterScope = json::from_value(wire.clone()).unwrap();
    assert!(loaded.occurrence_transfer_intent.is_none());
    let partial = cadmpeg_core::json!({
        "mode": "copy",
        "relation_record_index": null,
        "occurrence_record_index": null,
        "component_record_index": null,
        "source_owner_component_record_index": null,
        "target_owner_component_record_index": null,
        "source_transform": null,
        "target_transform": null
    });
    wire["occurrence_transfer_intent"] = partial.clone();
    let loaded: super::DesignParameterScope = json::from_value(wire.clone()).unwrap();
    assert_eq!(
        json::to_value(loaded).unwrap()["occurrence_transfer_intent"],
        partial
    );
    wire["occurrence_transfer_intent"] = serde_json::Value::Null;
    let error = json::from_value::<super::DesignParameterScope>(wire).unwrap_err();
    assert!(error.to_string().contains("occurrence_transfer_intent"));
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
        let mut wire = json::to_value(super::DesignParameterScope::empty(
            "f3d:scope#1",
            payload,
            1,
        ))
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
fn native_profile_wire_round_trips_and_rejects_null() {
    use super::DesignParameterScope;
    let (archive, mut scope, headers, entities) =
        crate::test_support::multiple_profiles::fixture(2);
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::design::decode::operands::sketch_profiles::bind_sketch_profiles(
            scan,
            std::slice::from_mut(&mut scope),
            &headers,
            &entities,
            &mut Vec::new(),
        )
        .unwrap();
        let wire = json::to_value(&scope).unwrap();
        let loaded: DesignParameterScope = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(loaded).unwrap(), wire);
        let mut invalid = wire;
        invalid["extrude_native_profiles"] = serde_json::Value::Null;
        assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
    });
}

#[test]
fn fillet_sets_round_trip_and_belong_to_fillet_scopes() {
    use super::{DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut};
    use crate::records::feature::fillet_set::{
        DesignFilletSet, DesignFilletSetLaw, DesignFilletSetList, DesignFilletSetListForm,
    };
    let mut scope = DesignParameterScope::empty("f3d:scope#1", DesignFeatureKind::Fillet, 1);
    if let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() {
        slot.sets = Some(DesignFilletSetList {
            form: DesignFilletSetListForm::Current,
            rolling_ball_corner: true,
            sets: vec![DesignFilletSet {
                record_index: 2,
                byte_offset: 300,
                frame_length: 97,
                group_record_index: 3,
                law: DesignFilletSetLaw::Constant {
                    radius_owner_record_index: 4,
                },
                tangency_weight_owner_record_index: Some(5),
                tangent_chain: Some(false),
                curvature_continuity: None,
            }],
        });
    }
    let wire = json::to_value(&scope).unwrap();
    assert_eq!(wire["fillet_sets"]["sets"][0]["group_record_index"], 3);
    let decoded: DesignParameterScope = json::from_value(wire.clone()).unwrap();
    assert_eq!(decoded.fillet_sets(), scope.fillet_sets());
    assert!(!decoded.payload().is_uninterpreted());
    let mut invalid = wire.clone();
    invalid["kind"] = cadmpeg_core::json!("Chamfer");
    assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
    let mut invalid = wire;
    invalid["fillet_sets"] = serde_json::Value::Null;
    assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
}

#[test]
fn fillet_full_rounds_round_trip_and_belong_to_fillet_scopes() {
    use super::{DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut};
    use crate::records::feature::full_round::{
        DesignFullRound, DesignFullRoundFace, DesignFullRoundList, DesignFullRoundSelection,
    };
    use cadmpeg_ir::scalar::FiniteReal;
    let real = |value| FiniteReal::new(value).unwrap();
    let face = |record_index: u32| DesignFullRoundFace {
        record_index,
        byte_offset: 0,
        recipe_record_index: record_index - 1,
        parameters: [real(0.25), real(0.5)],
        point: [real(1.0), real(2.0), real(3.0)],
    };
    let list = DesignFullRoundList::try_new(vec![DesignFullRound {
        record_index: 2,
        byte_offset: 300,
        group_record_index: 3,
        selection: DesignFullRoundSelection {
            record_index: 6,
            byte_offset: 500,
            asset_id: "00000000-0000-0000-0000-00000000000a"
                .to_owned()
                .try_into()
                .unwrap(),
            context_id: "00000000-0000-0000-0000-00000000000b"
                .to_owned()
                .try_into()
                .unwrap(),
            identity_record_indices: vec![40, 41],
            tail_record_index: 42,
            tail_word: 7,
            tail_scalar: real(0.125),
            center: face(10),
            sides: [face(12), face(14)],
        },
    }])
    .unwrap();
    let mut scope = DesignParameterScope::empty("f3d:scope#1", DesignFeatureKind::Fillet, 1);
    if let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() {
        slot.full_rounds = Some(list);
    }
    let wire = json::to_value(&scope).unwrap();
    assert_eq!(
        wire["fillet_full_rounds"]["rounds"][0]["group_record_index"],
        3
    );
    let decoded: DesignParameterScope = json::from_value(wire.clone()).unwrap();
    assert_eq!(decoded.full_rounds(), scope.full_rounds());
    assert!(!decoded.payload().is_uninterpreted());
    let mut invalid = wire.clone();
    invalid["kind"] = cadmpeg_core::json!("Chamfer");
    assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
    let mut invalid = wire;
    invalid["fillet_full_rounds"] = serde_json::Value::Null;
    assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
}

#[test]
fn chamfer_sets_round_trip_and_belong_to_chamfer_scopes() {
    use super::{DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut};
    use crate::records::feature::chamfer_set::{
        DesignChamferCornerType, DesignChamferSet, DesignChamferSetList, DesignChamferSetSpec,
        DesignChamferSpecification,
    };
    let mut scope = DesignParameterScope::empty("f3d:scope#1", DesignFeatureKind::Chamfer, 1);
    if let DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() {
        slot.sets = Some(DesignChamferSetList {
            corner_type: DesignChamferCornerType::Chamfer,
            flag: true,
            entry_keys: (1..=6).collect(),
            sets: vec![DesignChamferSet {
                record_index: 2,
                byte_offset: 300,
                frame_length: 82,
                group_record_index: Some(3),
                face_group_record_index: None,
                spec: DesignChamferSetSpec::EqualDistance {
                    distance_owner_record_index: 4,
                },
                auxiliary_record_index: 5,
                entry_count: 1,
                tangent_chain: true,
                distance_reversed: Some(false),
                no_result: false,
                rolled_back: false,
            }],
        });
        slot.specification = Some(DesignChamferSpecification {
            spec: DesignChamferSetSpec::EqualDistance {
                distance_owner_record_index: 4,
            },
            group_record_index: 3,
        });
    }
    let wire = json::to_value(&scope).unwrap();
    assert_eq!(wire["chamfer_sets"]["sets"][0]["group_record_index"], 3);
    let decoded: DesignParameterScope = json::from_value(wire.clone()).unwrap();
    assert_eq!(decoded.chamfer_sets(), scope.chamfer_sets());
    assert_eq!(
        decoded.chamfer_specification(),
        scope.chamfer_specification()
    );
    assert!(!decoded.payload().is_uninterpreted());
    let mut invalid = wire.clone();
    invalid["kind"] = cadmpeg_core::json!("Fillet");
    assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
    let mut invalid = wire;
    invalid["chamfer_sets"] = serde_json::Value::Null;
    assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
}

#[test]
fn work_plane_scope_display_name_wire_validates_bounds_and_kind() {
    use super::{DesignFeatureKind, DesignParameterScope, DesignParameterScopeSerde};
    let mut scope = crate::test_support::work_plane::scope_referencing(&[73]);
    scope.display_name = Some("Body Split".into());
    scope.configured_suppression = Some(true);
    scope.linked_scopes = vec![74, 75];
    scope.result_sketches = vec![76];
    scope.identity_history = Some("body.smbh".into());
    scope.inserted_body_kind = Some(cadmpeg_ir::topology::BodyKind::Sheet);
    let wire = json::to_value(&scope).unwrap();
    let owned = json::to_value(DesignParameterScopeSerde::from(scope.clone())).unwrap();
    assert_eq!(wire, owned);
    let loaded: DesignParameterScope = json::from_value(wire.clone()).unwrap();
    assert_eq!(loaded, scope);

    for bad in ["", "   ", "Bad\nName", &"x".repeat(257)] {
        let mut invalid = wire.clone();
        invalid["display_name"] = cadmpeg_core::json!(bad);
        assert!(json::from_value::<DesignParameterScope>(invalid).is_err());
    }

    let mut non_work_plane = DesignParameterScope::empty("scope", DesignFeatureKind::Extrude, 1);
    non_work_plane.display_name = Some("Body Split".into());
    let bad_kind = json::to_value(&non_work_plane).unwrap();
    assert!(json::from_value::<DesignParameterScope>(bad_kind).is_err());
}

#[test]
fn captured_position_scope_wire_checks_exact_row_extent_and_offsets() {
    let (_, mut scope, _) = crate::test_support::position::fixture(&[
        None,
        Some(cadmpeg_ir::transform::Transform::identity().rows()),
    ]);
    scope.captured_positions = Some(
        json::from_value(cadmpeg_core::json!({
            "class_version": 6,
            "prefix": {},
            "rows": [
                {"target": {"value": 700, "offset": 35}},
                {"target": {"value": 703, "offset": 48}, "matrix": {
                    "value": [1.0,0.0,0.0,0.0, 0.0,1.0,0.0,0.0, 0.0,0.0,1.0,0.0, 0.0,0.0,0.0,1.0],
                    "offset": 59
                }}
            ], "paths": []
        }))
        .unwrap(),
    );
    let wire = json::to_value(&scope).unwrap();
    let decoded = json::from_value::<super::DesignParameterScope>(wire.clone()).unwrap();
    assert_eq!(decoded, scope);
    assert_eq!(
        json::to_value(super::DesignParameterScopeSerde::from(scope)).unwrap(),
        wire
    );
    for field in ["target", "matrix"] {
        let mut invalid = wire.clone();
        invalid["captured_positions"]["rows"][1][field]["offset"] = cadmpeg_core::json!(1);
        assert!(json::from_value::<super::DesignParameterScope>(invalid)
            .unwrap_err()
            .to_string()
            .contains("captured_positions"));
    }
    let mut invalid = wire.clone();
    invalid["captured_positions"]["rows"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert!(json::from_value::<super::DesignParameterScope>(invalid).is_err());
    let mut invalid = wire;
    invalid["captured_positions"] = serde_json::Value::Null;
    assert!(json::from_value::<super::DesignParameterScope>(invalid)
        .unwrap_err()
        .to_string()
        .contains("captured_positions"));
}

#[test]
fn a_chamfer_scope_with_fixed_lanes_and_a_set_list_round_trips_as_one_payload() {
    let chamfer = |extra: serde_json::Value| {
        let mut value = cadmpeg_core::json!({
            "id": "f3d:test/Design/BulkStream.dat:scope", "byte_offset": 0, "class_tag": "300",
            "record_index": 1, "frame_length": 200, "kind": "Chamfer", "kind_offset": 32,
            "feature_ordinal": 1, "feature_ordinal_offset": 128,
            "history_state_id": 8, "history_state_id_offset": 24,
            "previous_history_state_id": 7, "previous_history_state_id_offset": 158,
            "reference_count_offset": 9, "reference_members": [283], "reference_member_offsets": [14],
            "fixed_chamfer_parameters": {
                "kind": "equal_distance",
                "distance": {"value": 0.2, "record_index": 202, "value_offset": 2020}
            },
            "chamfer_sets": {
                "corner_type": "miter", "flag": true, "entry_keys": [1],
                "sets": [{
                    "record_index": 290, "byte_offset": 34500, "frame_length": 93,
                    "group_record_index": 283,
                    "spec": {"kind": "distance_angle", "distance_owner_record_index": 292, "angle_owner_record_index": 295},
                    "auxiliary_record_index": 297, "entry_count": 1, "tangent_chain": true,
                    "distance_reversed": false, "no_result": false, "rolled_back": false
                }]
            },
            "paired_class_tag": "261", "paired_byte_offset": 200
        });
        for (key, field) in extra.as_object().unwrap() {
            value[key] = field.clone();
        }
        value
    };
    let value = chamfer(cadmpeg_core::json!({}));
    let scope: super::DesignParameterScope = json::from_value(value.clone()).unwrap();
    assert!(scope.fixed_chamfer_parameters().is_some());
    assert!(scope.chamfer_sets().is_some());
    let written = json::to_value(&scope).unwrap();
    assert_eq!(
        written["fixed_chamfer_parameters"],
        value["fixed_chamfer_parameters"]
    );
    assert_eq!(written["chamfer_sets"], value["chamfer_sets"]);
    let reread: super::DesignParameterScope = json::from_value(written).unwrap();
    assert_eq!(reread.chamfer_sets(), scope.chamfer_sets());

    let mixed = chamfer(cadmpeg_core::json!({
        "fixed_fillet_parameters": { "groups": [{
            "radii": [0.3], "radius_record_indexes": [5], "radius_offsets": [0],
            "intermediate_parameters": [], "intermediate_parameter_record_indexes": [],
            "intermediate_parameter_offsets": []
        }] }
    }));
    let error = json::from_value::<super::DesignParameterScope>(mixed)
        .unwrap_err()
        .to_string();
    assert!(error.contains("more than one payload family: fixed_fillet_parameters, chamfer"));
}

#[test]
fn the_name_of_an_assembly_item_belongs_to_a_scope_of_its_family() {
    let mut wire = json::to_value(super::DesignParameterScope::empty(
        "f3d:scope#1",
        super::DesignScopePayload::Assemble(None),
        1,
    ))
    .unwrap();
    let ordinal = cadmpeg_core::json!({"value": 2, "offset": 40});
    let numbered = |relation: &str, ordinal: &serde_json::Value| cadmpeg_core::json!({"numbered": {"relation": relation, "ordinal": ordinal}});
    let mut admits = |name: serde_json::Value| {
        wire["item_name"] = name.clone();
        match json::from_value::<super::DesignParameterScope>(wire.clone()) {
            Ok(scope) => {
                assert_eq!(json::to_value(scope).unwrap()["item_name"], name);
                true
            }
            Err(_) => false,
        }
    };
    assert!(admits(numbered("rigid", &ordinal)));
    assert!(admits(
        cadmpeg_core::json!({"stored": {"value": "Hinge", "offset": 40}})
    ));
    for refused in [
        numbered("motion_link", &ordinal),
        numbered("rigid", &cadmpeg_core::json!({"value": 0, "offset": 40})),
        cadmpeg_core::json!({"stored": {"value": " ", "offset": 40}}),
        serde_json::Value::Null,
    ] {
        assert!(!admits(refused.clone()), "{refused}");
    }
}
