// SPDX-License-Identifier: Apache-2.0
use super::rescope_record;
use cadmpeg_core::serde_erase::to_json_string;
use cadmpeg_ir::NativeRecord;
use serde_json::{Map, Value};

const ID: &str = "f3d:Design/BulkStream.dat:record#1";

fn member(text: &str) -> Option<String> {
    cadmpeg_f3d_native::ids::qualify(text, "member-1")
}

fn record(id: &str, fields: &Value) -> NativeRecord {
    NativeRecord::new(id.try_into().unwrap(), fields.as_object().unwrap().clone()).unwrap()
}

fn rescoped(arena: &str, fields: &Value) -> NativeRecord {
    crate::test_support::with_decode_context(|ctx| {
        rescope_record(ctx, &record(ID, fields), arena, &member).unwrap()
    })
}

fn every_identity_renamed(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(member(text).unwrap_or_else(|| text.clone())),
        Value::Array(values) => values.iter().map(every_identity_renamed).collect(),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), every_identity_renamed(value)))
                .collect::<Map<_, _>>(),
        ),
        _ => value.clone(),
    }
}

fn samples() -> Vec<(&'static str, Value)> {
    vec![
        (
            "body_visibilities",
            cadmpeg_core::json!({
                "body": "f3d:brep:entity#1",
                "stream": "Design/BulkStream.dat",
                "byte_offset": 10,
                "asm_body_key_offset": 12,
                "asm_body_key": 7,
                "entity_suffix": 8,
                "browser_node_entity": 9,
                "visible": true
            }),
        ),
        (
            "creation_timestamps",
            cadmpeg_core::json!({
                "target": {"kind": "body", "value": "f3d:brep:entity#2"},
                "record_index": 5,
                "unix_microseconds": 123_456
            }),
        ),
        (
            "design_body_bindings",
            cadmpeg_core::json!({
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
        ),
        (
            "design_body_recipe_operands",
            cadmpeg_core::json!({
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
        ),
        (
            "design_dimension_recipe_records",
            cadmpeg_core::json!({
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
        ),
        (
            "design_edge_operands",
            cadmpeg_core::json!({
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
        ),
        (
            "design_edge_treatment_vertex_operands",
            cadmpeg_core::json!({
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
        ),
        (
            "design_face_operands",
            cadmpeg_core::json!({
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
                "recipe_id": "f3d:Design/BulkStream.dat:recipe#5"
            }),
        ),
        (
            "design_mesh_features",
            cadmpeg_core::json!({
                "scopes": [],
                "collection": {"tessellation_id": "f3d:model:tess#1"},
                "texture_table": {},
                "collection_owner": {},
                "bodies": [],
                "operation_bodies": []
            }),
        ),
        (
            "design_parameter_scopes",
            cadmpeg_core::json!({
                "placed_occurrences": {
                    "occurrences": ["f3d:model:occurrence#1"],
                    "mirror_seed": "f3d:model:occurrence#4"
                },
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
                "unbound_outputs": ["f3d:brep:entity#53"],
                "history_inferred": true,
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
        ),
        (
            "persistent_design_links",
            cadmpeg_core::json!({
                "target": {"kind": "body", "value": "f3d:brep:entity#60"},
                "design_id": "d",
                "design_reference": 1,
                "ordinal": 0
            }),
        ),
        (
            "persistent_subentity_tags",
            cadmpeg_core::json!({
                "target": {"kind": "face", "value": "f3d:brep:entity#61"},
                "selector": "s",
                "token": "t",
                "design_references": [1],
                "ordinal": 0
            }),
        ),
        (
            "sketch_curve_links",
            cadmpeg_core::json!({
                "target": {"kind": "edge", "value": "f3d:brep:entity#62"},
                "sketch_curve_id": 10,
                "ref_b": 20,
                "role": 1,
                "closure": 0
            }),
        ),
        (
            "sketch_derivations",
            cadmpeg_core::json!({
                "resolved_sketch_source": {
                    "record_id": "f3d:Design/BulkStream.dat:entity#76"
                }
            }),
        ),
        (
            "display_poses",
            cadmpeg_core::json!({
                "binding": {"kind": "bound", "occurrence": "f3d:model:occurrence#3"}
            }),
        ),
        (
            "design_mesh_features",
            cadmpeg_core::json!({
                "texture_table": {"textures": [{"asset": "f3d:model:asset#1"}]}
            }),
        ),
        (
            "edge_ownerships",
            cadmpeg_core::json!({
                "edge": "f3d:brep:entity#77",
                "owner_coedge": "f3d:brep:entity#78"
            }),
        ),
        (
            "design_body_bounds",
            cadmpeg_core::json!({
                "body_binding_ids": [
                    "f3d:Design/BulkStream.dat:body-binding#1",
                    "f3d:Design/BulkStream.dat:body-binding#2"
                ],
                "max_x": 12
            }),
        ),
        (
            "persistent_design_links",
            cadmpeg_core::json!({
                "target": {
                    "kind": "record",
                    "value": {
                        "arena": "design_body_bindings",
                        "id": "f3d:Design/BulkStream.dat:binding#\"esc\""
                    }
                }
            }),
        ),
        (
            "persistent_design_links",
            cadmpeg_core::json!({
                "target": {"kind": "document"},
                "note": "escaped \"value\" \\ and }]"
            }),
        ),
    ]
}

#[test]
fn each_identity_of_a_record_names_its_member() {
    for (arena, fields) in samples() {
        let expected = record(&member(ID).unwrap(), &every_identity_renamed(&fields));
        assert_eq!(
            to_json_string(&rescoped(arena, &fields)).unwrap(),
            to_json_string(&expected).unwrap(),
            "{arena}"
        );
    }
}

#[test]
fn source_text_with_the_form_of_an_identity_is_kept() {
    let transition = cadmpeg_core::json!({
        "id": "f3d:nested#id",
        "parent": "f3d:nested#parent",
        "note": "quoted \"brace } and [ bracket\" \\ end",
        "topology": {"faces": [1, 2, 3], "flags": [true, false, null]}
    });
    let state = rescoped(
        "asm_delta_states",
        &cadmpeg_core::json!({
            "parent": "f3d:history\"\\esc",
            "transition": transition.clone()
        }),
    );
    assert_eq!(state.id(), member(ID).unwrap());
    let fields = state.fields().unwrap();
    assert_eq!(
        fields["parent"],
        Value::String(member("f3d:history\"\\esc").unwrap())
    );
    assert_eq!(fields["transition"], transition);

    let operand = rescoped(
        "design_face_operands",
        &cadmpeg_core::json!({
            "recipe_references": [{
                "token": "f3d:brep:entity#1",
                "candidate_faces": ["f3d:brep:entity#1"]
            }]
        }),
    )
    .fields()
    .unwrap();
    let reference = &operand["recipe_references"][0];
    assert_eq!(reference["token"], "f3d:brep:entity#1");
    assert_eq!(
        reference["candidate_faces"][0],
        Value::String(member("f3d:brep:entity#1").unwrap())
    );
}

#[test]
fn an_arena_without_identity_fields_renames_its_record_alone() {
    let fields = cadmpeg_core::json!({"value": "f3d:brep:entity#1"});
    let renamed = rescoped("design_types", &fields);
    assert_eq!(renamed.id(), member(ID).unwrap());
    assert_eq!(Value::Object(renamed.fields().unwrap()), fields);
}

#[test]
fn cam_operation_renames_setup_and_tool_identities() {
    let fields = cadmpeg_core::json!({
        "setup": "f3d:cam:setup#1",
        "tool": "f3d:cam:tool#2",
        "name": "f3d:cam:setup#1",
        "strategy": "adaptive"
    });
    let renamed = rescoped("cam_operations", &fields);
    let out = renamed.fields().unwrap();
    assert_eq!(
        out["setup"],
        Value::String(member("f3d:cam:setup#1").unwrap())
    );
    assert_eq!(
        out["tool"],
        Value::String(member("f3d:cam:tool#2").unwrap())
    );
    assert_eq!(out["name"], "f3d:cam:setup#1");
    assert_eq!(out["strategy"], "adaptive");
}

#[test]
fn every_f3d_native_arena_is_classified_for_rescoping() {
    for &arena in cadmpeg_f3d_native::native::F3D_ARENA_NAMES {
        assert!(
            super::identity_fields(arena).is_some(),
            "arena {arena:?} is missing from f3z::native_ids::identity_fields"
        );
    }
    assert!(super::identity_fields("unknowns").is_some());
}

fn contains_identity(value: &Value, id: &str) -> bool {
    match value {
        Value::String(text) => text == id,
        Value::Array(items) => items.iter().any(|item| contains_identity(item, id)),
        Value::Object(fields) => fields
            .iter()
            .any(|(key, value)| key != "id" && contains_identity(value, id)),
        _ => false,
    }
}

#[test]
fn cam_definition_arenas_rename_identities_and_preserve_source_text() {
    let cases = [
        (
            "cam_parameters",
            cadmpeg_core::json!({
                "owner": {"kind": "setup", "value": "f3d:cam:setup#1"},
                "native_ref": "f3d:cam:cam_setup#1",
                "name": "f3d:cam:setup#1",
                "definition": {"tokens": [{"kind": "text", "value": "f3d:cam:setup#1"}]}
            }),
            cadmpeg_core::json!({
                "owner": {"kind": "setup", "value": member("f3d:cam:setup#1").unwrap()},
                "native_ref": member("f3d:cam:cam_setup#1").unwrap(),
                "name": "f3d:cam:setup#1",
                "definition": {"tokens": [{"kind": "text", "value": "f3d:cam:setup#1"}]}
            }),
        ),
        (
            "cam_setup_definitions",
            cadmpeg_core::json!({
                "native_ref": "f3d:cam:cam_setup#1",
                "name": "f3d:cam:setup#1",
                "steps": [{"kind": "operation", "value": "f3d:cam:operation#2"}],
                "stock": {
                    "parameters": ["f3d:cam:cam_setup#1/parameter/0"],
                    "value": {
                        "kind": "relative",
                        "value": {
                            "low": [{"kind": "parameter", "value": {"kind": "native", "value": "f3d:cam:cam_setup#1/parameter/1"}}],
                            "high": [{"kind": "parameter", "value": {"kind": "native", "value": "f3d:cam:cam_setup#1/parameter/2"}}]
                        }
                    }
                },
                "wcs": {
                    "origin": {"value": {"kind": "native", "value": "model"}, "parameters": ["f3d:cam:cam_setup#1/parameter/3"]}
                }
            }),
            cadmpeg_core::json!({
                "native_ref": member("f3d:cam:cam_setup#1").unwrap(),
                "name": "f3d:cam:setup#1",
                "steps": [{"kind": "operation", "value": member("f3d:cam:operation#2").unwrap()}],
                "stock": {
                    "parameters": [member("f3d:cam:cam_setup#1/parameter/0").unwrap()],
                    "value": {
                        "kind": "relative",
                        "value": {
                            "low": [{"kind": "parameter", "value": {"kind": "native", "value": member("f3d:cam:cam_setup#1/parameter/1").unwrap()}}],
                            "high": [{"kind": "parameter", "value": {"kind": "native", "value": member("f3d:cam:cam_setup#1/parameter/2").unwrap()}}]
                        }
                    }
                },
                "wcs": {
                    "origin": {"value": {"kind": "native", "value": "model"}, "parameters": [member("f3d:cam:cam_setup#1/parameter/3").unwrap()]}
                }
            }),
        ),
        (
            "cam_tool_definitions",
            cadmpeg_core::json!({
                "native_ref": "f3d:cam:cam_tool#3",
                "catalog": {"vendor": "f3d:cam:cam_tool#3"}
            }),
            cadmpeg_core::json!({
                "native_ref": member("f3d:cam:cam_tool#3").unwrap(),
                "catalog": {"vendor": "f3d:cam:cam_tool#3"}
            }),
        ),
        (
            "cam_operation_definitions",
            cadmpeg_core::json!({
                "native_ref": "f3d:cam:cam_operation#2",
                "name": "f3d:cam:cam_operation#2",
                "tooling": {"kind": "tool", "value": "f3d:cam:tool#3"},
                "technology": {
                    "feeds": [[{"kind": "cutting"}, {"kind": "per_time", "value": {"kind": "parameter", "value": {"kind": "native", "value": "f3d:cam:cam_operation#2/parameter/0"}}}]],
                    "stepover": {"kind": "parameter", "value": {"kind": "native", "value": "f3d:cam:cam_operation#2/parameter/1"}}
                }
            }),
            cadmpeg_core::json!({
                "native_ref": member("f3d:cam:cam_operation#2").unwrap(),
                "name": "f3d:cam:cam_operation#2",
                "tooling": {"kind": "tool", "value": member("f3d:cam:tool#3").unwrap()},
                "technology": {
                    "feeds": [[{"kind": "cutting"}, {"kind": "per_time", "value": {"kind": "parameter", "value": {"kind": "native", "value": member("f3d:cam:cam_operation#2/parameter/0").unwrap()}}}]],
                    "stepover": {"kind": "parameter", "value": {"kind": "native", "value": member("f3d:cam:cam_operation#2/parameter/1").unwrap()}}
                }
            }),
        ),
    ];
    for (arena, input, expected) in cases {
        let rules = super::identity_fields(arena).unwrap();
        assert!(
            !rules.is_empty(),
            "arena {arena:?} carries identity fields and must not be marked Some(&[])"
        );
        let out = rescoped(arena, &input);
        assert_eq!(out.id(), member(ID).unwrap(), "{arena}");
        assert_eq!(Value::Object(out.fields().unwrap()), expected, "{arena}");
    }
}

#[test]
fn arenas_with_non_id_fields_in_samples_have_non_empty_rules() {
    for (arena, fields) in samples() {
        let rules = super::identity_fields(arena).unwrap();
        if contains_identity(&fields, "f3d:brep:entity#1") || fields.to_string().contains("\"f3d:")
        {
            assert!(
                !rules.is_empty(),
                "arena {arena:?} has identity fields in sample but empty rules"
            );
        }
    }
}
