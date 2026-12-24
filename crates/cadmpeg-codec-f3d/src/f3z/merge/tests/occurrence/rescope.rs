// SPDX-License-Identifier: Apache-2.0

#[test]
fn direct_json_rescope_matches_typed_rewrite_fields() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::NativeRecord;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();

    let scope = |id: &str| -> Option<String> { crate::f3z::merge::rescope(id, "member-1") };
    let typed_scope = |id: &str| -> Result<String, cadmpeg_core::CodecError> {
        Ok(scope(id).unwrap_or_else(|| id.to_owned()))
    };

    let sample_cases: Vec<(
        &str,
        NativeRecord,
        serde_json::Map<String, serde_json::Value>,
    )> = {
        let mut cases = Vec::new();
        let mut push_case =
            |arena_name: &'static str,
             record: NativeRecord,
             typed_fields: serde_json::Map<String, serde_json::Value>| {
                cases.push((arena_name, record, typed_fields));
            };

        let make_rec = |id: &str, val: serde_json::Value| -> NativeRecord {
            let mut obj = val.as_object().unwrap().clone();
            obj.remove("id");
            NativeRecord::new(id.try_into().unwrap(), obj).unwrap()
        };

        // 1. body_visibilities
        let r1 = make_rec(
            "f3d:Design/BulkStream.dat:body-visibility#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:body-visibility#1",
                "body": "f3d:brep:entity#1",
                "stream": "Design/BulkStream.dat",
                "byte_offset": 10,
                "asm_body_key_offset": 12,
                "asm_body_key": 7,
                "entity_suffix": 8,
                "browser_node_entity": 9,
                "visible": true
            }),
        );
        let t1 = r1
            .rewrite_fields::<crate::records::bodies::BodyVisibility, _>(&ctx, typed_scope)
            .unwrap();
        push_case("body_visibilities", r1, t1);

        // 2. creation_timestamps
        let r2 = make_rec(
            "f3d:Design/BulkStream.dat:creation-timestamp#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:creation-timestamp#1",
                "target": {"kind": "body", "value": "f3d:brep:entity#2"},
                "record_index": 5,
                "unix_microseconds": 123_456
            }),
        );
        let t2 = r2
            .rewrite_fields::<crate::records::recipes::CreationTimestamp, _>(&ctx, typed_scope)
            .unwrap();
        push_case("creation_timestamps", r2, t2);

        // 3. design_body_bindings
        let r3 = make_rec(
            "f3d:Design/BulkStream.dat:body-binding#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:body-binding#1",
                "stream": "Design/BulkStream.dat",
                "pair_count": 1,
                "pair_ordinal": 0,
                "asm_body_key": 10,
                "asm_body_key_offset": 20,
                "entity_suffix": 30,
                "blob_name": "BREP.0",
                "blob_name_offset": 40,
                "body": "f3d:brep:entity#3"
            }),
        );
        let t3 = r3
            .rewrite_fields::<crate::records::bodies::DesignBodyBinding, _>(&ctx, typed_scope)
            .unwrap();
        push_case("design_body_bindings", r3, t3);

        // 4. design_body_recipe_operands
        let r4 = make_rec(
            "f3d:Design/BulkStream.dat:body-recipe#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:body-recipe#1",
                "scope_record_index": 1,
                "class_tag": "365",
                "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
                "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e",
                "context_id_offset": 10,
                "references": [{
                    "design_reference": 1,
                    "design_reference_offset": 2,
                    "form": 3,
                    "form_offset": 4,
                    "candidate_faces": ["f3d:brep:entity#10"],
                    "preceding_candidate_faces": ["f3d:brep:entity#11"],
                    "preceding_body_slots": [1]
                }],
                "recipe_id": "f3d:Design/BulkStream.dat:recipe#1",
                "next_byte_offset": 200
            }),
        );
        let t4 = r4
            .rewrite_fields::<crate::records::topology::body_recipe::DesignBodyRecipeOperand, _>(
                &ctx,
                typed_scope,
            )
            .unwrap();
        push_case("design_body_recipe_operands", r4, t4);

        // 5. design_dimension_recipe_records
        let r5 = make_rec(
            "f3d:Design/BulkStream.dat:dim-recipe#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:dim-recipe#1",
                "companion_record_index": 1,
                "recipe_ordinal": 0,
                "recipe_id": "f3d:Design/BulkStream.dat:recipe#2",
                "recipe_kind": "dim",
                "byte_offset": 10,
                "class_tag": "264",
                "record_index": 2,
                "frame_length": 50,
                "prefix_offset": 12,
                "prefix_bytes": [],
                "references": [{
                    "selector": "sel",
                    "selector_offset": 14,
                    "token": "tok",
                    "token_offset": 18,
                    "design_reference": 3,
                    "design_reference_offset": 22,
                    "candidate_faces": ["f3d:brep:entity#12"],
                    "candidate_edges": ["f3d:brep:entity#13"],
                    "alternate_selector_faces": ["f3d:brep:entity#14"],
                    "alternate_selector_edges": ["f3d:brep:entity#15"],
                    "operand_offset": 26
                }],
                "program_offset": 30,
                "program": [],
                "matching_edge_operand_ids": ["f3d:Design/BulkStream.dat:edge-op#1"]
            }),
        );
        let t5 = r5
            .rewrite_fields::<crate::records::dimensions::DesignDimensionRecipeRecord, _>(
                &ctx,
                typed_scope,
            )
            .unwrap();
        push_case("design_dimension_recipe_records", r5, t5);

        // 6. design_edge_operands
        let r6 = make_rec(
            "f3d:Design/BulkStream.dat:edge-op#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:edge-op#1",
                "recipe_references": [{
                    "selector": 1,
                    "selector_offset": 1,
                    "token": "tok",
                    "token_offset": 2,
                    "design_reference": 3,
                    "design_reference_offset": 4,
                    "candidate_faces": ["f3d:brep:entity#16"],
                    "candidate_edges": ["f3d:brep:entity#17"],
                    "alternate_selector_faces": ["f3d:brep:entity#18"],
                    "alternate_selector_edges": ["f3d:brep:entity#19"]
                }],
                "candidate_faces": ["f3d:brep:entity#20"],
                "result_candidate_faces": ["f3d:brep:entity#21"],
                "preceding_candidate_faces": ["f3d:brep:entity#22"],
                "terminal_candidate_faces": ["f3d:brep:entity#23"],
                "changed_candidate_faces": ["f3d:brep:entity#24"],
                "changed_boundary_edge_contexts": [{
                    "result_faces": ["f3d:brep:entity#25"],
                    "preceding_faces": ["f3d:brep:entity#26"]
                }],
                "terminal_boundary_edge_contexts": [{
                    "result_faces": ["f3d:brep:entity#27"],
                    "preceding_faces": ["f3d:brep:entity#28"]
                }],
                "recipe_reference_contexts": [{
                    "result_faces": ["f3d:brep:entity#29"],
                    "preceding_faces": ["f3d:brep:entity#30"]
                }],
                "recipe_id": "f3d:Design/BulkStream.dat:recipe#3",
                "result_face_boundary_ids": ["f3d:brep:entity#31"],
                "preceding_face_boundary_ids": ["f3d:brep:entity#32"],
                "preceding_support_face_boundary_ids": ["f3d:brep:entity#33"]
            }),
        );
        let t6 = r6
            .rewrite_fields::<crate::records::topology::edge_identity::DesignEdgeOperand, _>(
                &ctx,
                typed_scope,
            )
            .unwrap();
        push_case("design_edge_operands", r6, t6);

        // 7. design_edge_treatment_vertex_operands
        let r7 = make_rec(
            "f3d:Design/BulkStream.dat:vertex-op#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:vertex-op#1",
                "scope_record_index": 1,
                "scope_reference_ordinal": 0,
                "group_record_index": 2,
                "group_member_ordinal": 0,
                "recipe": {
                    "recipe_id": "f3d:Design/BulkStream.dat:recipe#4",
                    "recipe_references": [{
                        "selector": 1,
                        "selector_offset": 1,
                        "token": "tok",
                        "token_offset": 2,
                        "design_reference": 3,
                        "design_reference_offset": 4,
                        "candidate_faces": ["f3d:brep:entity#34"],
                        "candidate_edges": ["f3d:brep:entity#35"],
                        "alternate_selector_faces": ["f3d:brep:entity#36"],
                        "alternate_selector_edges": ["f3d:brep:entity#37"]
                    }]
                }
            }),
        );
        let t7 = r7
            .rewrite_fields::<
                crate::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand,
                _,
            >(&ctx, typed_scope)
            .unwrap();
        push_case("design_edge_treatment_vertex_operands", r7, t7);

        // 8. design_face_operands
        let r8 = make_rec(
            "f3d:Design/BulkStream.dat:face-op#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:face-op#1",
                "recipe_references": [{
                    "selector": 1,
                    "selector_offset": 1,
                    "token": "tok",
                    "token_offset": 2,
                    "design_reference": 3,
                    "design_reference_offset": 4,
                    "candidate_faces": ["f3d:brep:entity#38"],
                    "candidate_edges": ["f3d:brep:entity#39"],
                    "alternate_selector_faces": ["f3d:brep:entity#50"],
                    "alternate_selector_edges": ["f3d:brep:entity#51"]
                }],
                "candidate_faces": ["f3d:brep:entity#40"],
                "unreferenced_candidate_faces": ["f3d:brep:entity#41"],
                "alternate_selector_candidate_faces": ["f3d:brep:entity#42"],
                "past_candidate_faces": ["f3d:brep:entity#53"],
                "preceding_candidate_faces": ["f3d:brep:entity#43"],
                "changed_candidate_faces": ["f3d:brep:entity#44"],
                "resolved_active_face": "f3d:brep:entity#45",
                "historical_support_contexts": [{
                    "result_faces": ["f3d:brep:entity#46"],
                    "preceding_faces": ["f3d:brep:entity#47"]
                }],
                "first_reference_support_contexts": [{
                    "result_faces": ["f3d:brep:entity#48"],
                    "preceding_faces": ["f3d:brep:entity#49"]
                }],
                "recipe_id": "f3d:Design/BulkStream.dat:recipe#5"
            }),
        );
        let t8 = r8
            .rewrite_fields::<crate::records::topology::face::DesignFaceOperand, _>(
                &ctx,
                typed_scope,
            )
            .unwrap();
        push_case("design_face_operands", r8, t8);

        // 9. design_mesh_features
        let r9 = make_rec(
            "f3d:Design/BulkStream.dat:mesh-feature#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:mesh-feature#1",
                "scopes": [],
                "collection": {"tessellation_id": "f3d:model:tess#1"},
                "texture_table": {},
                "collection_owner": {},
                "bodies": [],
                "operation_bodies": []
            }),
        );
        let t9 = r9
            .rewrite_fields::<crate::records::mesh::DesignMeshFeature, _>(&ctx, typed_scope)
            .unwrap();
        push_case("design_mesh_features", r9, t9);

        // 10. design_parameter_scopes
        let r10 = make_rec(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:design-parameter-scope#10",
                "placed_occurrences": {"occurrences": ["f3d:model:occurrence#1"]},
                "swept_selection": {
                    "profile": {
                        "kind": "regions",
                        "value": {
                            "sketch": "f3d:model:sketch#1",
                            "regions": [{
                                "outer": [{"entity": "f3d:model:sketch-entity#1"}],
                                "holes": [[{"entity": "f3d:model:sketch-entity#2"}]]
                            }]
                        }
                    }
                },
                "mesh_sources": [{"wrapper": null, "group": null, "members": [], "bodies": [1], "complete": true}],
                "mesh_tessellation": {"owners": [null, null, null, null], "operands": [{"record_index": 1, "body": 2}], "deviations": []},
                "form_cages": ["f3d:model:subd#1"],
                "output_bodies": ["f3d:brep:entity#52"],
                "profile_regions": [{
                    "selected": {
                        "sketch": "f3d:model:sketch#3",
                        "regions": [{
                            "outer": [{"entity": "f3d:model:sketch-entity#3"}],
                            "holes": [[{"entity": "f3d:model:sketch-entity#4"}]]
                        }]
                    }
                }],
                "group_profiles": [{
                    "selected": {
                        "kind": "regions",
                        "value": {
                            "sketch": "f3d:model:sketch#4",
                            "regions": [{
                                "outer": [{"entity": "f3d:model:sketch-entity#5"}],
                                "holes": [[{"entity": "f3d:model:sketch-entity#6"}]]
                            }]
                        }
                    }
                }],
                "form_evidence": {
                    "direct_references": ["f3d:Design/BulkStream.dat:ref#1"],
                    "reference_runs": [["f3d:Design/BulkStream.dat:ref#2"]],
                    "lists": [{"source": ["f3d:Design/BulkStream.dat:ref#3"], "members": [{"reference": "f3d:Design/BulkStream.dat:ref#4"}]}],
                    "positions": [{"source": ["f3d:Design/BulkStream.dat:ref#5"]}],
                    "resources": [{"source": "f3d:Design/BulkStream.dat:ref#6"}],
                    "resource_states": [{"resource": {"source": "f3d:Design/BulkStream.dat:ref#7"}}],
                    "references": [{
                        "source": "f3d:Design/BulkStream.dat:ref#8",
                        "target": {"kind": "local", "value": "f3d:Design/BulkStream.dat:ref#9"},
                        "resource": {"source": "f3d:Design/BulkStream.dat:ref#13", "entry": "TSpline.0.tsm"}
                    }],
                    "observations": [{
                        "paths": [["f3d:Design/BulkStream.dat:ref#10"]],
                        "binding": {"kind": "decoded", "value": {"cage": "f3d:model:subd#2", "resource": {"source": "f3d:Design/BulkStream.dat:ref#11"}}}
                    }],
                    "associations": [{"cage": "f3d:model:subd#3", "resource": {"source": "f3d:Design/BulkStream.dat:ref#12"}}]
                },
                "captured_positions": {"rows": [{"occurrence": "f3d:model:occurrence#2"}]},
                "product_owner": {"kind": "component", "value": "f3d:model:product-definition#1"},
                "assembly_alignment": {
                    "legacy_operand_carriers": [
                        {
                            "selection": {
                                "recipe_references": [{
                                    "candidate_faces": ["f3d:brep:entity#53"],
                                    "candidate_edges": ["f3d:brep:entity#54"],
                                    "alternate_selector_faces": ["f3d:brep:entity#55"],
                                    "alternate_selector_edges": ["f3d:brep:entity#56"]
                                }]
                            },
                            "construction": {
                                "kind": "point",
                                "value": {
                                    "rule": {
                                        "kind": "vertex",
                                        "input": {
                                            "carrier": {
                                                "kind": "vertex_recipe",
                                                "recipe": {
                                                    "recipe_references": [{
                                                        "candidate_faces": ["f3d:brep:entity#57"],
                                                        "candidate_edges": ["f3d:brep:entity#58"],
                                                        "alternate_selector_faces": ["f3d:brep:entity#59"],
                                                        "alternate_selector_edges": ["f3d:brep:entity#63"]
                                                    }]
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        },
                        {
                            "selection": {
                                "recipe_references": [{
                                    "candidate_faces": ["f3d:brep:entity#64"],
                                    "candidate_edges": ["f3d:brep:entity#65"],
                                    "alternate_selector_faces": ["f3d:brep:entity#66"],
                                    "alternate_selector_edges": ["f3d:brep:entity#67"]
                                }]
                            }
                        }
                    ]
                },
                "work_plane_construction": {
                    "kind": "three_point",
                    "inputs": [{
                        "recipe_references": [{
                            "candidate_faces": ["f3d:brep:entity#68"],
                            "candidate_edges": ["f3d:brep:entity#69"],
                            "alternate_selector_faces": ["f3d:brep:entity#70"],
                            "alternate_selector_edges": ["f3d:brep:entity#71"]
                        }]
                    }]
                },
                "work_point_construction": {
                    "rule": {
                        "kind": "native",
                        "inputs": [{
                            "carrier": {
                                "kind": "vertex_recipe",
                                "recipe": {
                                    "recipe_references": [{
                                        "candidate_faces": ["f3d:brep:entity#72"],
                                        "candidate_edges": ["f3d:brep:entity#73"],
                                        "alternate_selector_faces": ["f3d:brep:entity#74"],
                                        "alternate_selector_edges": ["f3d:brep:entity#75"]
                                    }]
                                }
                            }
                        }]
                    }
                },
                "history_id": "f3d:Breps.BlobParts/BREP.0",
                "operand_id": "f3d:Design/BulkStream.dat:op#1",
                "point_native_id": "f3d:Design/BulkStream.dat:pt#1",
                "recipe_id": "f3d:Design/BulkStream.dat:recipe#6"
            }),
        );
        let t10 = r10
            .rewrite_fields::<crate::records::feature::scope::DesignParameterScope, _>(
                &ctx,
                typed_scope,
            )
            .unwrap();
        push_case("design_parameter_scopes", r10, t10);

        // 11. persistent_design_links
        let r11 = make_rec(
            "f3d:Design/BulkStream.dat:persistent-design-link#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:persistent-design-link#1",
                "target": {"kind": "body", "value": "f3d:brep:entity#60"},
                "design_id": "d",
                "design_reference": 1,
                "ordinal": 0
            }),
        );
        let t11 = r11
            .rewrite_fields::<crate::records::sketch_links::PersistentDesignLink, _>(
                &ctx,
                typed_scope,
            )
            .unwrap();
        push_case("persistent_design_links", r11, t11);

        // 12. persistent_subentity_tags
        let r12 = make_rec(
            "f3d:Design/BulkStream.dat:persistent-subentity-tag#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:persistent-subentity-tag#1",
                "target": {"kind": "face", "value": "f3d:brep:entity#61"},
                "selector": "s",
                "token": "t",
                "design_references": [1],
                "ordinal": 0
            }),
        );
        let t12 = r12
            .rewrite_fields::<crate::records::sketch_links::PersistentSubentityTag, _>(
                &ctx,
                typed_scope,
            )
            .unwrap();
        push_case("persistent_subentity_tags", r12, t12);

        // 13. sketch_curve_links
        let r13 = make_rec(
            "f3d:Design/BulkStream.dat:sketch-curve-link#1",
            cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:sketch-curve-link#1",
                "target": {"kind": "edge", "value": "f3d:brep:entity#62"},
                "sketch_curve_id": 10,
                "ref_b": 20,
                "role": 1,
                "closure": 0
            }),
        );
        let t13 = r13
            .rewrite_fields::<crate::records::sketch_links::SketchCurveLink, _>(&ctx, typed_scope)
            .unwrap();
        push_case("sketch_curve_links", r13, t13);

        cases
    };

    assert_eq!(sample_cases.len(), 13);
    for (arena_name, record, mut typed_fields) in sample_cases {
        crate::f3z::merge::rescope_native_reference_fields(
            &ctx,
            arena_name,
            &mut typed_fields,
            &scope,
        )
        .unwrap();
        let expected_id = scope(record.id()).unwrap_or_else(|| record.id().to_string());
        let expected = NativeRecord::new(expected_id.try_into().unwrap(), typed_fields).unwrap();
        let actual = crate::f3z::merge::rescope_record(&ctx, &record, arena_name, &scope).unwrap();
        assert_eq!(
            cadmpeg_core::serde_erase::to_json_string(&actual).unwrap(),
            cadmpeg_core::serde_erase::to_json_string(&expected).unwrap(),
            "byte mismatch on typed arena {arena_name}"
        );
    }
}

#[test]
fn rescope_record_zero_dom_fast_path_matches_dom_with_escapes_and_nested_transition() {
    use cadmpeg_core::json;
    use cadmpeg_ir::NativeRecord;
    use serde_json::{Map, Value};
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let scope = |id: &str| -> Option<String> {
        id.strip_prefix("f3d:")
            .map(|rest| format!("f3d:member-1/{rest}"))
    };

    let delta_record = {
        let mut m = Map::new();
        m.insert(
            "parent".to_owned(),
            Value::String("f3d:history\"\\esc".to_owned()),
        );
        m.insert(
            "transition".to_owned(),
            json!({
                "id": "f3d:should_not_rewrite_nested_id",
                "parent": "f3d:should_not_rewrite_nested_parent",
                "note": "quoted \"brace } and [ bracket\" \\\\ end",
                "topology": { "faces": [1, 2, 3], "flags": [true, false, null] }
            }),
        );
        NativeRecord::new(
            "f3d:Design/BulkStream.dat:asm-delta-state#1"
                .try_into()
                .unwrap(),
            m,
        )
        .unwrap()
    };

    let mut dom_delta = delta_record.fields().unwrap();
    crate::f3z::merge::rescope_native_reference_fields(
        &ctx,
        "asm_delta_states",
        &mut dom_delta,
        &scope,
    )
    .unwrap();
    let expected_delta = NativeRecord::new(
        scope(delta_record.id()).unwrap().try_into().unwrap(),
        dom_delta,
    )
    .unwrap();
    let actual_delta =
        crate::f3z::merge::rescope_record(&ctx, &delta_record, "asm_delta_states", &scope).unwrap();
    assert_eq!(
        cadmpeg_core::serde_erase::to_json_string(&actual_delta).unwrap(),
        cadmpeg_core::serde_erase::to_json_string(&expected_delta).unwrap(),
    );

    // Typed scalar arena `body_visibilities` validates Identity and matches DOM byte-for-byte.
    let vis_record = {
        let mut m = Map::new();
        m.insert(
            "body".to_owned(),
            Value::String("f3d:brep:entity#7".to_owned()),
        );
        m.insert("visible".to_owned(), Value::Bool(true));
        NativeRecord::new(
            "f3d:Design/BulkStream.dat:body-visibility#7"
                .try_into()
                .unwrap(),
            m,
        )
        .unwrap()
    };
    let mut dom_vis = vis_record.fields().unwrap();
    crate::f3z::merge::rescope_typed_fields(&ctx, "body_visibilities", &mut dom_vis, &scope)
        .unwrap();
    let expected_vis =
        NativeRecord::new(scope(vis_record.id()).unwrap().try_into().unwrap(), dom_vis).unwrap();
    let actual_vis =
        crate::f3z::merge::rescope_record(&ctx, &vis_record, "body_visibilities", &scope).unwrap();
    assert_eq!(
        cadmpeg_core::serde_erase::to_json_string(&actual_vis).unwrap(),
        cadmpeg_core::serde_erase::to_json_string(&expected_vis).unwrap(),
    );

    // Multi-field scalar arena `edge_ownerships` matches DOM byte-for-byte.
    let edge_record = {
        let mut m = Map::new();
        m.insert("edge".to_owned(), Value::String("f3d:edge#1".to_owned()));
        m.insert(
            "owner_coedge".to_owned(),
            Value::String("f3d:coedge#2".to_owned()),
        );
        NativeRecord::new(
            "f3d:Design/BulkStream.dat:edge-ownership#1"
                .try_into()
                .unwrap(),
            m,
        )
        .unwrap()
    };
    let mut dom_edge = edge_record.fields().unwrap();
    crate::f3z::merge::rescope_native_reference_fields(
        &ctx,
        "edge_ownerships",
        &mut dom_edge,
        &scope,
    )
    .unwrap();
    let expected_edge = NativeRecord::new(
        scope(edge_record.id()).unwrap().try_into().unwrap(),
        dom_edge,
    )
    .unwrap();
    let actual_edge =
        crate::f3z::merge::rescope_record(&ctx, &edge_record, "edge_ownerships", &scope).unwrap();
    assert_eq!(
        cadmpeg_core::serde_erase::to_json_string(&actual_edge).unwrap(),
        cadmpeg_core::serde_erase::to_json_string(&expected_edge).unwrap(),
    );
}

#[test]
fn rescope_record_new_scalar_and_attribute_target_arenas_match_dom_byte_for_byte() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::NativeRecord;
    use serde_json::{Map, Value};

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let scope = |id: &str| -> Option<String> { crate::f3z::merge::rescope(id, "member-1") };

    let assert_matches_dom = |arena_name: &str, record_id: &str, mut fields: Map<String, Value>| {
        let record = NativeRecord::new(record_id.try_into().unwrap(), fields.clone()).unwrap();
        crate::f3z::merge::rescope_typed_fields(&ctx, arena_name, &mut fields, &scope).unwrap();
        crate::f3z::merge::rescope_native_reference_fields(&ctx, arena_name, &mut fields, &scope)
            .unwrap();
        let expected_id = scope(record.id()).unwrap_or_else(|| record.id().to_string());
        let expected = NativeRecord::new(expected_id.try_into().unwrap(), fields).unwrap();
        let actual = crate::f3z::merge::rescope_record(&ctx, &record, arena_name, &scope).unwrap();
        assert_eq!(
            cadmpeg_core::serde_erase::to_json_string(&actual).unwrap(),
            cadmpeg_core::serde_erase::to_json_string(&expected).unwrap(),
            "fast-path mismatch on arena {arena_name} for record {record_id}"
        );
    };

    // 1. design_hidden_occurrences (`stream` native string).
    let mut hidden = Map::new();
    hidden.insert(
        "stream".to_owned(),
        Value::String("Design/BulkStream.dat".to_owned()),
    );
    hidden.insert("occurrence_id".to_owned(), Value::Number(42.into()));
    assert_matches_dom(
        "design_hidden_occurrences",
        "f3d:Design/BulkStream.dat:hidden-occ#1",
        hidden,
    );

    // 2. design_body_bounds (empty and multi-element `body_binding_ids` arrays).
    for bindings in [
        vec![],
        vec![Value::String(
            "f3d:Design/BulkStream.dat:body-binding#1".to_owned(),
        )],
        vec![
            Value::String("f3d:Design/BulkStream.dat:body-binding#1".to_owned()),
            Value::String("f3d:Design/BulkStream.dat:body-binding#2".to_owned()),
        ],
    ] {
        let mut bounds = Map::new();
        bounds.insert("body_binding_ids".to_owned(), Value::Array(bindings));
        bounds.insert("max_x".to_owned(), Value::Number(12.into()));
        assert_matches_dom(
            "design_body_bounds",
            "f3d:Design/BulkStream.dat:body-bound#1",
            bounds,
        );
    }

    // 3-6. Attribute-target arenas across document, record, entity target kinds and escaped strings.
    for arena_name in [
        "creation_timestamps",
        "persistent_design_links",
        "persistent_subentity_tags",
        "sketch_curve_links",
    ] {
        for (tag, target) in [
            ("doc", cadmpeg_core::json!({ "kind": "document" })),
            (
                "rec",
                cadmpeg_core::json!({
                    "kind": "record",
                    "value": {
                        "arena": "design_body_bindings",
                        "id": "f3d:Design/BulkStream.dat:binding#\"esc\""
                    }
                }),
            ),
            (
                "body",
                cadmpeg_core::json!({
                    "kind": "body",
                    "value": "f3d:brep:body#7"
                }),
            ),
            (
                "sketch",
                cadmpeg_core::json!({
                    "kind": "sketch",
                    "value": "f3d:model:sketch#4"
                }),
            ),
        ] {
            let mut m = Map::new();
            m.insert("target".to_owned(), target);
            m.insert(
                "note".to_owned(),
                Value::String(format!("escaped \\\"value\\\" {tag}")),
            );
            assert_matches_dom(
                arena_name,
                &format!("f3d:Design/BulkStream.dat:{arena_name}#{tag}"),
                m,
            );
        }
    }
}
