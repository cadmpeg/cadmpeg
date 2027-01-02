// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn a_stored_scope_renames_its_nested_identities_and_keeps_its_tokens() {
    use cadmpeg_f3d_native::records::feature::work_geometry::{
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
    let plane_scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        "f3d:design:scope#plane",
        cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::WorkPlane(Some(
            cadmpeg_f3d_native::records::feature::scope::DesignWorkPlaneTransform {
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
                work_plane_component_transform: None,
            },
        )),
        1,
    )
    .unwrap();
    let input = DesignWorkPointInput::try_new(
        2,
        12,
        Some(Box::new(DesignWorkPointInputCarrier::VertexRecipe {
            recipe,
        })),
    )
    .unwrap();
    let rule = DesignWorkPointRule::try_from(DesignWorkPointRuleForm::Vertex { input }).unwrap();
    let mut scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        "f3d:design:scope#1",
        cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::WorkPoint(None),
        1,
    )
    .unwrap();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::WorkPoint(slot) =
        scope.payload_mut()
    {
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
    scope.unbound_outputs = vec![cadmpeg_ir::ids::BodyId::mint("f3d:model:body#two").unwrap()];
    scope.history_inferred = true;
    let regions = cadmpeg_core::json!({
        "sketch": "f3d:model:sketch#one",
        "regions": [{
            "outer": [{"entity": "f3d:model:sketch-entity#one"}],
            "holes": [[{"entity": "f3d:model:sketch-entity#two"}]]
        }]
    });
    scope.profile_regions =
        json::from_value(cadmpeg_core::json!([{"record_index": 5, "selected": regions}])).unwrap();
    scope.input_states = vec![
        cadmpeg_f3d_native::records::feature::input_state::DesignInputState {
            state_id: 4,
            empty: true,
            entities: Vec::new(),
        },
    ];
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
        let stored = cadmpeg_f3d_native::native::parameter_scope_to_json_value(&scope).unwrap();
        let reread: cadmpeg_f3d_native::records::feature::scope::DesignParameterScope =
            cadmpeg_f3d_native::native::parameter_scope_from_json_value(stored.clone()).unwrap();
        assert_eq!(
            cadmpeg_f3d_native::native::parameter_scope_to_json_value(&reread).unwrap(),
            stored
        );
        let mut native = cadmpeg_ir::native::NativeNamespace::default();
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(
            &ctx,
            &mut native,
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
            "unbound_outputs",
            "profile_regions",
        ] {
            let expected = json::to_string(&stored[name])
                .unwrap()
                .replace("f3d:model:", "f3d:occurrence:");
            assert_eq!(json::to_string(&fields[name]).unwrap(), expected, "{name}");
        }
    }
    let mut native = cadmpeg_ir::native::NativeNamespace::default();
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(
        &ctx,
        &mut native,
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
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(
        &ctx,
        &mut native,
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
