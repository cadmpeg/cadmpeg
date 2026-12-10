// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{ContainerId, EvaluationId, FeatureId};
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, Identity, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{Edge, Face};
use cadmpeg_ir::validate::validate_neutral;
use cadmpeg_ir::Exactness;

use super::{entity_matches_slot, resolve};
use crate::design_v11::body::tests::{group, scope_at, SCOPE, STREAM};
use crate::design_v11::exactness::Mark;
use crate::design_v11::records::Records;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::recipes::ConstructionRecipeKind;
use crate::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
    DesignOperandOwner,
};
use crate::records::topology::construction::{DesignGroupEntity, DesignGroupSelection};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::{DesignFaceOperand, DesignFaceOperandDraft};

fn body_recipe(record: u32, ordinal: u32, body_slot: Option<i64>) -> DesignBodyRecipeOperand {
    DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
        id: format!("{STREAM}:design-body-recipe-operand#{record}"),
        scope_record_index: SCOPE,
        owner: DesignOperandOwner::ScopeReference {
            scope_reference_ordinal: ordinal,
        },
        record_index: record,
        byte_offset: 0,
        class_tag: "312".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 56,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 132,
        selector_tail: None,
        references: vec![DesignBodyRecipeReference {
            design_reference: 301,
            design_reference_offset: 25,
            form: 33,
            form_offset: 33,
            candidate_faces: Vec::new(),
            preceding_candidate_faces: Vec::new(),
            preceding_body_slots: body_slot.into_iter().collect(),
        }],
        nested_record_index: u64::from(record + 3),
        nested_record_index_offset: 38,
        recipe_id: format!("{STREAM}:recipe#{record}"),
        resolved_face_slot: None,
        resolved_body_state_id: Some(1),
        resolved_body_slot: body_slot,
        resolved_body_face_slots: Vec::new(),
        next_record_index: record + 4,
        next_byte_offset: 300,
    })
    .unwrap()
}

fn face_operand(record: u32, ordinal: u32, slots: Vec<i64>) -> DesignFaceOperand {
    DesignFaceOperand::try_new(DesignFaceOperandDraft {
        id: format!("{STREAM}:face-operand#{record}"),
        scope_record_index: SCOPE,
        scope_reference_ordinal: ordinal,
        group: None,
        record_index: record,
        byte_offset: 10,
        class_tag: "256".to_owned().try_into().unwrap(),
        paired_byte_offset: 30,
        paired_class_tag: "257".to_owned().try_into().unwrap(),
        recipe_record_index: record + 3,
        recipe_record_byte_offset: 40,
        recipe_id: format!("{STREAM}:construction-recipe#{}", record + 3),
        recipe_prefix_offset: 51,
        recipe_prefix_bytes: Vec::new(),
        recipe_references: Vec::new(),
        recipe_kind: ConstructionRecipeKind::Face,
        recipe_program_offset: 60,
        recipe_program: vec![0, -1],
        recipe_nodes: Vec::new(),
        candidate_faces: Vec::new(),
        unreferenced_candidate_faces: Vec::new(),
        alternate_selector_candidate_faces: Vec::new(),
        preceding_candidate_faces: Vec::new(),
        changed_candidate_faces: Vec::new(),
        historical_support_contexts: Vec::new(),
        resolved_face_slots: slots,
        resolved_active_face: None,
        next_record_index: record + 4,
        next_byte_offset: 70,
    })
    .unwrap()
}

fn bare_face(id: &str) -> Face {
    let mut face = cadmpeg_ir::examples::unit_cube()
        .unwrap()
        .geometry
        .faces
        .remove(0);
    face.id = FaceId::mint(id).unwrap();
    face
}

fn bare_edge(id: &str) -> Edge {
    let mut edge = cadmpeg_ir::examples::unit_cube()
        .unwrap()
        .geometry
        .edges
        .remove(0);
    edge.id = EdgeId::mint(id).unwrap();
    edge
}

fn base_ir(
    features: Vec<Feature>,
    eval_after: Option<(&FeatureId, Topology)>,
) -> (CadIr, ProductDefinitionId) {
    let scope_def = ProductDefinitionId::mint("f3d:model:product-definition#root").unwrap();
    let container_id = ContainerId::mint("f3d:design:timeline#root").unwrap();
    let mut ir = CadIr::empty();
    ir.model
        .product_definitions
        .push(ProductDefinition::new(scope_def.clone(), Storage::Embedded));
    let members: Vec<_> = features
        .iter()
        .map(|feature| cadmpeg_core::json!({"kind": "feature", "value": feature.id}))
        .collect();
    let container: Container = json::from_value(cadmpeg_core::json!({
        "kind": "ordered",
        "value": {
            "id": container_id,
            "kind": "timeline",
            "members": members,
            "folders": [],
            "rollback": {"kind": "end"}
        }
    }))
    .unwrap();
    ir.design.containers.push(container);
    ir.design.scopes.push(DesignScope {
        definition: scope_def.clone(),
        roots: vec![container_id],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir.design.features = features;
    if let Some((after_feature, records)) = eval_after {
        ir.design.evaluations.push(Evaluation {
            id: EvaluationId::mint("f3d:eval:evaluation#after-1").unwrap(),
            scope: scope_def.clone(),
            of: Evaluated::State(Position::After(Member::Feature(after_feature.clone()))),
            configuration: None,
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records,
                    ..StateDelta::default()
                },
            }),
            native_ref: None,
        });
    }
    (ir, scope_def)
}

fn feature(id: &str, native_ref: Option<&str>, operation: FeatureOperation) -> Feature {
    let mut feat: Feature = json::from_value(cadmpeg_core::json!({
        "id": id,
        "definition": {
            "operation": FeatureOperation::unresolved(OperationFamily::Extrude)
        }
    }))
    .unwrap();
    feat.definition.operation = operation;
    feat.native_ref = native_ref.map(|r| Identity::new(r).unwrap());
    feat
}

#[test]
fn entity_matches_slot_handles_root_member_and_multi_blob_ids() {
    assert!(entity_matches_slot("f3d:brep:entity#42", "", None, 42));
    assert!(!entity_matches_slot("f3d:brep:entity#42", "", None, 43));
    assert!(!entity_matches_slot(
        "f3d:part.f3d@brep:entity#42",
        "",
        None,
        42
    ));
    assert!(entity_matches_slot(
        "f3d:part.f3d@brep:entity#42",
        "part.f3d@",
        None,
        42
    ));
    assert!(entity_matches_slot(
        "f3d:brep/a.smbh/brep:entity#7",
        "",
        Some("a.smbh"),
        7
    ));
    assert!(!entity_matches_slot(
        "f3d:brep/b.smbh/brep:entity#7",
        "",
        Some("a.smbh"),
        7
    ));
    assert!(entity_matches_slot(
        "f3d:part.f3d@brep/a.smbh/brep:entity#7",
        "part.f3d@",
        Some("a.smbh"),
        7
    ));
}

#[test]
fn resolves_combine_body_picks_across_stateless_feature_and_refreshes_loss() {
    let extrude = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let datum = feature(
        "f3d:model:feature#plane-1",
        None,
        json::from_value(cadmpeg_core::json!({
            "kind": "datum",
            "value": {
                "element": {"kind": "plane", "value": {
                    "inputs": [{
                        "role": {"subject": "whole", "relation": {"kind": "coincident"}},
                        "reference": {"kind": "picks", "value": {
                            "at": {"kind": "input"},
                            "picks": {"kind": "named", "value": [
                                {"target": {"kind": "principal", "value": {"entity": "xy_plane"}}}
                            ]}
                        }}
                    }],
                    "after": [],
                    "resolved_in": {}
                }},
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap(),
    );
    let combine_scope = scope_at(DesignFeatureKind::Combine, SCOPE);
    let combine_id = FeatureId::mint("f3d:model:feature#combine-1").unwrap();
    let combine = feature(
        combine_id.as_str(),
        Some(&combine_scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "combine",
            "value": {
                "target": {
                    "at": {"kind": "input"},
                    "picks": {"kind": "named", "value": [{
                        "target": {"kind": "native", "value": {}},
                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [101]}}
                    }]}
                },
                "tools": {
                    "at": {"kind": "input"},
                    "picks": {"kind": "named", "value": [{
                        "target": {"kind": "native", "value": {}},
                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [102]}}
                    }]}
                },
                "op": {"kind": "join"},
                "tools_after": "consumed",
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap(),
    );

    let body_1 = BodyId::mint("f3d:brep:entity#1").unwrap();
    let body_2 = BodyId::mint("f3d:brep:entity#2").unwrap();
    let cube_json = json::to_string(&cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap();
    let cube_1: Topology =
        serde_json::from_str(&cube_json.replace("synthetic:cube:body#0", body_1.as_str())).unwrap();
    let cube_2: Topology = serde_json::from_str(
        &cube_json
            .replace("synthetic:cube:body#0", body_2.as_str())
            .replace("synthetic:cube:", "synthetic:cube2:"),
    )
    .unwrap();
    let mut eval_topology = cube_1;
    eval_topology.bodies.extend(cube_2.bodies);
    eval_topology.regions.extend(cube_2.regions);
    eval_topology.shells.extend(cube_2.shells);
    eval_topology.faces.extend(cube_2.faces);
    eval_topology.loops.extend(cube_2.loops);
    eval_topology.coedges.extend(cube_2.coedges);
    eval_topology.edges.extend(cube_2.edges);
    eval_topology.vertices.extend(cube_2.vertices);
    eval_topology.points.extend(cube_2.points);
    eval_topology.surfaces.extend(cube_2.surfaces);
    eval_topology.curves.extend(cube_2.curves);
    eval_topology.pcurves.extend(cube_2.pcurves);
    eval_topology.bodies.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.regions.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.shells.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.faces.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.loops.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.coedges.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.edges.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.vertices.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.points.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.surfaces.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.curves.sort_by(|a, b| a.id.cmp(&b.id));
    eval_topology.pcurves.sort_by(|a, b| a.id.cmp(&b.id));

    let extrude_id = extrude.id.clone();
    let (mut ir, scope_def) = base_ir(
        vec![extrude, datum, combine],
        Some((&extrude_id, eval_topology)),
    );
    ir.design.features.sort_by(|a, b| a.id.cmp(&b.id));
    cadmpeg_ir::examples::add_document_root(&mut ir);

    let mut records = Records::default();
    records.design_parameter_scopes.push(combine_scope);
    records
        .design_body_recipe_operands
        .push(body_recipe(101, 0, Some(1)));
    records
        .design_body_recipe_operands
        .push(body_recipe(102, 1, Some(2)));

    let mut marks: Vec<Mark> = Vec::new();
    let mut losses = vec![F3dLossCode::FeatureDesignOperandNative.note(format!(
        "feature {combine_id}: the design operation states all or part of target, tools in the terms of the source alone."
    ))];

    resolve(
        &mut ir,
        &records,
        &scope_def,
        &HashMap::new(),
        &BTreeSet::new(),
        &mut marks,
        &mut losses,
    )
    .unwrap();

    let combine_feat = ir
        .design
        .features
        .iter()
        .find(|f| f.id == combine_id)
        .unwrap();
    let FeatureOperation::Combine(resolved) = &combine_feat.definition.operation else {
        panic!("expected combine");
    };
    let Picks::Named(target) = &resolved.target.as_ref().unwrap().picks else {
        panic!("expected named target");
    };
    let Picks::Named(tools) = &resolved.tools.picks else {
        panic!("expected named tools");
    };
    assert_eq!(
        target.as_slice()[0].resolved.as_deref(),
        Some(&[EntityRef::Body(body_1)][..])
    );
    assert_eq!(
        tools.as_slice()[0].resolved.as_deref(),
        Some(&[EntityRef::Body(body_2)][..])
    );
    assert_eq!(marks.len(), 2);
    assert!(marks
        .iter()
        .all(|mark| mark.exactness == Exactness::Derived));
    assert!(
        losses.is_empty(),
        "expected native loss cleared: {losses:?}"
    );

    for feat in &mut ir.design.features {
        feat.native_ref = None;
    }
    let report = validate_neutral(&ir).unwrap();
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "expected clean IR, got: {errors:#?}");
}

#[test]
fn resolves_rule_picks_with_face_seeds_and_inferred_together_edges() {
    let extrude = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let fillet_scope = scope_at(DesignFeatureKind::Fillet, SCOPE);
    let fillet = feature(
        "f3d:model:feature#fillet-1",
        Some(&fillet_scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "fillet",
            "value": {
                "sets": [{
                    "kind": "edges",
                    "edges": {
                        "at": {"kind": "input"},
                        "picks": {
                            "kind": "rule",
                            "value": {
                                "terms": [{
                                    "rule": {"kind": "of", "value": {"kind": "edge"}},
                                    "seeds": [{
                                        "target": {"kind": "native", "value": {}},
                                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [201]}}
                                    }]
                                }],
                                "excluded": [],
                                "resolved": [
                                    {
                                        "target": {"kind": "native", "value": {}},
                                        "witness": {"point": {"x": 0.0, "y": 0.0, "z": 0.0}, "curves": []}
                                    },
                                    {
                                        "target": {"kind": "native", "value": {}},
                                        "witness": {"point": {"x": 1.0, "y": 0.0, "z": 0.0}, "curves": []}
                                    }
                                ]
                            }
                        }
                    },
                    "section": {},
                    "hold": [null, null]
                }],
                "controls": {"corners": [], "limits": [], "transitions": []},
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap(),
    );

    let mut topology = Topology::default();
    topology.faces.push(bare_face("f3d:brep:entity#10"));
    topology.edges.push(bare_edge("f3d:brep:entity#20"));
    topology.edges.push(bare_edge("f3d:brep:entity#21"));

    let extrude_id = extrude.id.clone();
    let (mut ir, scope_def) = base_ir(vec![extrude, fillet], Some((&extrude_id, topology)));

    let mut records = Records::default();
    records.design_parameter_scopes.push(fillet_scope);
    records
        .design_face_operands
        .push(face_operand(201, 0, vec![10]));
    let mut grp = group(0, 200, &[201], DesignOperandRole::ROLE_0X9);
    grp.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 1,
        slots: vec![20, 21],
        member_slots: vec![None],
        inferred: true,
    });
    records.design_construction_operand_groups.push(grp);

    let mut marks = Vec::new();
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &scope_def,
        &HashMap::new(),
        &BTreeSet::new(),
        &mut marks,
        &mut losses,
    )
    .unwrap();

    let FeatureOperation::Fillet(fillet) = &ir.design.features[1].definition.operation else {
        panic!("expected fillet");
    };
    let FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
        panic!("expected edge fillet");
    };
    let Picks::Rule {
        terms, resolved, ..
    } = &edges.picks
    else {
        panic!("expected rule picks");
    };
    assert_eq!(
        terms[0].seeds.as_slice()[0].resolved.as_deref(),
        Some(&[EntityRef::Face(FaceId::mint("f3d:brep:entity#10").unwrap())][..])
    );
    let together = resolved.as_ref().unwrap().as_slice();
    assert_eq!(
        together[0].resolved.as_deref(),
        Some(&[EntityRef::Edge(EdgeId::mint("f3d:brep:entity#20").unwrap())][..])
    );
    assert_eq!(
        together[1].resolved.as_deref(),
        Some(&[EntityRef::Edge(EdgeId::mint("f3d:brep:entity#21").unwrap())][..])
    );
    assert!(marks
        .iter()
        .any(|mark| mark.field.contains("terms.0.seeds.0.resolved")
            && mark.exactness == Exactness::Derived));
    assert!(marks
        .iter()
        .any(|mark| mark.field.contains("resolved.0.resolved")
            && mark.exactness == Exactness::Inferred));
}

#[test]
fn resolves_move_faces_direct_slots_and_disambiguates_multi_blob_states() {
    let extrude = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let move_scope = scope_at(DesignFeatureKind::MoveFace, SCOPE);
    let move_id = FeatureId::mint("f3d:model:feature#move-1").unwrap();
    let move_faces = feature(
        move_id.as_str(),
        Some(&move_scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "move_faces",
            "value": {
                "faces": {
                    "at": {"kind": "input"},
                    "picks": {"kind": "named", "value": [{
                        "target": {"kind": "native", "value": {}},
                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [15]}}
                    }]}
                },
                "transformation": {"steps": []},
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap(),
    );

    let mut topology = Topology::default();
    topology
        .faces
        .push(bare_face("f3d:brep/a.smbh/brep:entity#15"));
    topology
        .faces
        .push(bare_face("f3d:brep/b.smbh/brep:entity#15"));

    let extrude_id = extrude.id.clone();
    let (ir_template, scope_def) =
        base_ir(vec![extrude, move_faces], Some((&extrude_id, topology)));

    let mut records = Records::default();
    records.design_parameter_scopes.push(move_scope.clone());
    let bound = BTreeSet::from([move_id.clone()]);

    // Without scope_histories disambiguation, two blobs match slot 15 -> stays None.
    let mut ambiguous = ir_template.clone();
    resolve(
        &mut ambiguous,
        &records,
        &scope_def,
        &HashMap::new(),
        &bound,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    let FeatureOperation::MoveFaces(op) = &ambiguous.design.features[1].definition.operation else {
        panic!("expected move faces");
    };
    let Picks::Named(picks) = &op.faces.picks else {
        panic!("expected named picks");
    };
    assert!(picks.as_slice()[0].resolved.is_none());

    // With scope_histories pointing at a.smbh, slot 15 resolves uniquely.
    let mut disambiguated = ir_template.clone();
    let histories = HashMap::from([(
        move_scope.id.clone(),
        "f3d:asset/Breps.BlobParts/BREP.a.smbh:asm-history#1".to_owned(),
    )]);
    resolve(
        &mut disambiguated,
        &records,
        &scope_def,
        &histories,
        &bound,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    let FeatureOperation::MoveFaces(op) = &disambiguated.design.features[1].definition.operation
    else {
        panic!("expected move faces");
    };
    let Picks::Named(picks) = &op.faces.picks else {
        panic!("expected named picks");
    };
    assert_eq!(
        picks.as_slice()[0].resolved.as_deref(),
        Some(
            &[EntityRef::Face(
                FaceId::mint("f3d:brep/a.smbh/brep:entity#15").unwrap()
            )][..]
        )
    );

    // Without any stored entering state, resolved stays None.
    let mut unstored = ir_template;
    unstored.design.evaluations.clear();
    resolve(
        &mut unstored,
        &records,
        &scope_def,
        &histories,
        &bound,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    let FeatureOperation::MoveFaces(op) = &unstored.design.features[1].definition.operation else {
        panic!("expected move faces");
    };
    let Picks::Named(picks) = &op.faces.picks else {
        panic!("expected named picks");
    };
    assert!(picks.as_slice()[0].resolved.is_none());
}
