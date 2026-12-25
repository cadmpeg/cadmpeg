// SPDX-License-Identifier: Apache-2.0
//! Absence spellings of the flattened scope-record readers, and the
//! suppression a scope tail states.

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
