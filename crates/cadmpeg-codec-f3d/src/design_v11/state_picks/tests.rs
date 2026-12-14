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
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, Identity, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{Edge, Face};
use cadmpeg_ir::validate::validate_neutral;
use cadmpeg_ir::Exactness;

use super::{entity_matches_slot, resolve, Inputs};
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
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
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
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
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
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &bound,
        },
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
        &Inputs {
            scope_histories: &histories,
            body_tails: &[],
            bound_move_faces: &bound,
        },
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
        &Inputs {
            scope_histories: &histories,
            body_tails: &[],
            bound_move_faces: &bound,
        },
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

mod tail_bodies {
    use super::*;
    use crate::design::decode::body_reference_tails::TailBodyNodes;
    use crate::design_v11::body::tests::{picks, Document};
    use crate::history_records::{
        AsmEntityVersion, AsmHistoricalRelation, AsmHistoricalTopology, AsmHistory,
    };
    use crate::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
    use crate::records::feature::combine::DesignCombineBodyNode;
    use crate::records::feature::scope::DesignParameterScope;
    use crate::records::topology::extrude_selection::DesignOperandRole;

    const HISTORY: &str = "f3d:asset/Breps.BlobParts/BREP.a.smbh:asm-history#1";
    const CREATOR: u32 = 3;

    fn topology(bodies: &[i64]) -> AsmHistoricalTopology {
        AsmHistoricalTopology {
            bodies: bodies.to_vec(),
            body_regions: bodies
                .iter()
                .map(|&owner_ref| AsmHistoricalRelation {
                    owner_ref,
                    member_refs: Vec::new(),
                })
                .collect(),
            ..AsmHistoricalTopology::default()
        }
    }

    /// The history whose states 0 and 1 hold `before` and `created`, and whose
    /// state 2 holds `created`.
    fn history(before: &[i64], created: &[i64]) -> AsmHistory {
        let state = |state_id, previous, bodies: &[i64]| {
            let mut state = crate::test_support::history::linked_state(state_id, previous);
            state.1 = Some(topology(bodies));
            state.2 = bodies
                .iter()
                .map(|&entity_ref| AsmEntityVersion {
                    entity_ref,
                    record_ref: entity_ref,
                })
                .collect();
            state
        };
        crate::test_support::history::history(
            HISTORY.into(),
            0,
            None,
            false,
            vec![
                state(2, Some(1), created),
                state(1, Some(0), created),
                state(0, None, before),
            ],
        )
    }

    fn with_states(
        mut scope: DesignParameterScope,
        state: i64,
        previous: i64,
    ) -> DesignParameterScope {
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(state);
                draft.previous_history_state_id = Some(previous);
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope
    }

    fn pair(
        ordinal: u64,
        suffix: u64,
        body: Option<&str>,
        history_only: bool,
    ) -> DesignBodyBinding {
        DesignBodyBinding::try_from(DesignBodyBindingWire {
            component_owner: None,
            component_owner_unresolved: false,
            history_only,
            consumers: Vec::new(),
            id: format!("{STREAM}:design-body-binding#{}", 20 + ordinal * 100),
            stream: "Design/BulkStream.dat".into(),
            pair_count: 4,
            pair_ordinal: u32::try_from(ordinal).unwrap(),
            asm_body_key: 9,
            asm_body_key_offset: 20 + ordinal * 100,
            entity_suffix: suffix,
            entity_suffix_offset: 28 + ordinal * 100,
            blob_name: "BREP.a.smbh".into(),
            blob_name_offset: 40 + ordinal * 100,
            body: body.map(|body| BodyId::mint(body).unwrap()),
        })
        .unwrap()
    }

    /// What a Remove Body that names the browser nodes `nodes`, each a
    /// body entity suffix with its creating scope, leaves in its picks.
    struct Case {
        consumer_state: Option<i64>,
        creator_bound: Option<&'static str>,
        history: AsmHistory,
        nodes: Vec<(u32, u32)>,
        pairs: Vec<DesignBodyBinding>,
        held: Vec<&'static str>,
        /// An item with no stored state lies between the creating scope and
        /// the Remove Body.
        gap: bool,
    }

    struct Outcome {
        at: Anchor,
        /// The rules of the errors that the validator finds in the picks.
        pick_errors: Vec<String>,
        resolved: Vec<Option<Vec<EntityRef>>>,
        losses: Vec<crate::loss::F3dLossCode>,
        marks: Vec<Mark>,
        messages: Vec<String>,
    }

    impl Case {
        fn new(history: AsmHistory) -> Self {
            Self {
                consumer_state: Some(2),
                creator_bound: Some(HISTORY),
                history,
                nodes: vec![(31, 7)],
                pairs: Vec::new(),
                held: vec!["f3d:brep:entity#5", "f3d:brep:entity#6"],
                gap: false,
            }
        }

        fn run(self) -> Outcome {
            let consumer = match self.consumer_state {
                Some(state) => {
                    with_states(scope_at(DesignFeatureKind::RemoveBody, SCOPE), state, 1)
                }
                None => scope_at(DesignFeatureKind::RemoveBody, SCOPE),
            };
            let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
            let members = self
                .nodes
                .iter()
                .map(|(node, _)| node - 10)
                .collect::<Vec<_>>();
            let mut document = Document::new([consumer.clone(), creator.clone()]).groups([group(
                0,
                100,
                &members,
                DesignOperandRole::BODIES_A,
            )]);
            document.body_tails = self
                .nodes
                .iter()
                .map(|&(node, suffix)| TailBodyNodes {
                    tail_id: format!("{STREAM}:design-body-reference-tail#{}", node - 10),
                    tail_record_index: u64::from(node - 10),
                    nodes: vec![DesignCombineBodyNode {
                        record_index: node,
                        body_entity_suffix: suffix,
                        creating_scope_record_index: CREATOR,
                    }],
                })
                .collect();
            document.records.design_body_bindings = self.pairs;
            let operation = document.stated().operation;
            let creator_id = crate::ids::neutral_feature_id(&creator);
            let mut held = Topology::default();
            for id in &self.held {
                let mut body = cadmpeg_ir::examples::unit_cube()
                    .unwrap()
                    .geometry
                    .bodies
                    .remove(0);
                body.id = BodyId::mint(*id).unwrap();
                held.bodies.push(body);
            }
            let mut features = vec![feature(
                creator_id.as_str(),
                Some(&creator.id),
                FeatureOperation::unresolved(OperationFamily::Extrude),
            )];
            if self.gap {
                features.push(feature(
                    "f3d:model:feature#unstated",
                    None,
                    FeatureOperation::unresolved(OperationFamily::Extrude),
                ));
            }
            features.push(feature(
                crate::ids::neutral_feature_id(&consumer).as_str(),
                Some(&consumer.id),
                operation,
            ));
            let (mut ir, scope_def) = base_ir(features, Some((&creator_id, held)));
            let mut records = document.records;
            records.histories.push(self.history);
            let mut scope_histories = HashMap::new();
            if self.consumer_state.is_some() {
                scope_histories.insert(consumer.id.clone(), HISTORY.to_owned());
            }
            if let Some(bound) = self.creator_bound {
                scope_histories.insert(creator.id.clone(), bound.to_owned());
            }
            let mut marks = Vec::new();
            let mut losses = Vec::new();
            resolve(
                &mut ir,
                &records,
                &scope_def,
                &Inputs {
                    scope_histories: &scope_histories,
                    body_tails: &document.body_tails,
                    bound_move_faces: &BTreeSet::new(),
                },
                &mut marks,
                &mut losses,
            )
            .unwrap();
            let FeatureOperation::DeleteBodies(delete) =
                &ir.design.features.last().unwrap().definition.operation
            else {
                panic!("expected DeleteBodies")
            };
            Outcome {
                at: delete.bodies.at.clone(),
                pick_errors: unstored::pick_errors(&ir),
                resolved: picks(&delete.bodies)
                    .iter()
                    .map(|pick| pick.resolved.clone())
                    .collect(),
                losses: [
                    F3dLossCode::FeatureBodyTailSlotAssumed,
                    F3dLossCode::FeatureBodyTailUnbound,
                ]
                .into_iter()
                .filter(|code| losses.iter().any(|loss| loss.code == code.kind()))
                .collect(),
                messages: losses.into_iter().map(|loss| loss.message).collect(),
                marks,
            }
        }
    }

    fn body(slot: i64) -> Vec<EntityRef> {
        vec![EntityRef::Body(
            BodyId::mint(format!("f3d:brep:entity#{slot}")).unwrap(),
        )]
    }

    #[test]
    fn the_one_body_that_the_creating_transition_inserts_binds_with_a_loss() {
        let outcome = Case::new(history(&[5], &[5, 6])).run();
        assert_eq!(outcome.resolved, [Some(body(6))]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailSlotAssumed]);
        assert!(
            outcome
                .marks
                .iter()
                .any(|mark| mark.field.ends_with(".resolved")
                    && mark.exactness == Exactness::Inferred)
        );
    }

    #[test]
    fn the_solved_body_of_the_pair_picks_among_several_inserted_bodies() {
        for (solved, slot) in [("f3d:brep:entity#5", 5), ("f3d:brep:entity#6", 6)] {
            let mut case = Case::new(history(&[], &[5, 6]));
            case.pairs = vec![pair(0, 7, Some(solved), false)];
            let outcome = case.run();
            assert_eq!(outcome.resolved, [Some(body(slot))]);
            assert!(outcome.losses.is_empty());
            assert!(outcome
                .marks
                .iter()
                .any(|mark| mark.field.ends_with(".resolved")
                    && mark.exactness == Exactness::Derived));
        }
    }

    #[test]
    fn several_inserted_bodies_without_a_solved_pair_stay_native_with_a_loss() {
        for pairs in [Vec::new(), vec![pair(0, 7, None, true)]] {
            let mut case = Case::new(history(&[], &[5, 6]));
            case.pairs = pairs;
            let outcome = case.run();
            assert_eq!(outcome.resolved, [None]);
            assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailUnbound]);
        }
    }

    #[test]
    fn a_node_whose_entering_state_is_not_stored_pins_the_state_after_its_creator() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.consumer_state = None;
        case.pairs = vec![pair(0, 7, None, true)];
        case.gap = true;
        let outcome = case.run();
        assert_eq!(
            outcome.at,
            Anchor::Pinned(Position::After(Member::Feature(
                crate::ids::neutral_feature_id(&scope_at(DesignFeatureKind::Split, CREATOR))
            )))
        );
        assert_eq!(outcome.resolved, [Some(body(6))]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailSlotAssumed]);
        assert!(outcome.pick_errors.is_empty(), "{:?}", outcome.pick_errors);
    }

    #[test]
    fn a_solved_pair_that_disagrees_with_the_one_inserted_body_binds_nothing() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.pairs = vec![pair(0, 7, Some("f3d:brep:entity#5"), false)];
        let outcome = case.run();
        assert_eq!(outcome.resolved, [None]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailUnbound]);
    }

    #[test]
    fn a_slot_that_the_entering_state_does_not_hold_stays_native() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.held = vec!["f3d:brep:entity#5"];
        let outcome = case.run();
        assert_eq!(outcome.resolved, [None]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailUnbound]);
    }

    #[test]
    fn a_creating_scope_bound_to_another_history_binds_nothing() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.creator_bound = Some("f3d:asset/Breps.BlobParts/BREP.b.smbh:asm-history#1");
        let outcome = case.run();
        assert_eq!(outcome.resolved, [None]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailUnbound]);
    }

    #[test]
    fn two_nodes_that_name_one_slot_bind_nothing() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.nodes = vec![(31, 7), (32, 8)];
        let outcome = case.run();
        assert_eq!(outcome.resolved, [None, None]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailUnbound]);
        assert!(outcome
            .messages
            .iter()
            .any(|message| message.contains("2 body browser nodes")));
    }

    #[test]
    fn a_history_only_pair_of_a_stateless_scope_binds_the_body_its_creator_generates() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.consumer_state = None;
        case.pairs = vec![pair(0, 7, None, true)];
        let outcome = case.run();
        assert_eq!(outcome.resolved, [Some(body(6))]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailSlotAssumed]);
    }

    #[test]
    fn a_stateless_scope_binds_only_a_history_only_pair() {
        for pairs in [Vec::new(), vec![pair(0, 7, None, false)]] {
            let mut case = Case::new(history(&[5], &[5, 6]));
            case.consumer_state = None;
            case.pairs = pairs;
            let outcome = case.run();
            assert_eq!(outcome.resolved, [None]);
            assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailUnbound]);
        }
    }

    #[test]
    fn a_history_only_pair_whose_creator_binds_no_history_stays_native() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.consumer_state = None;
        case.creator_bound = None;
        case.pairs = vec![pair(0, 7, None, true)];
        let outcome = case.run();
        assert_eq!(outcome.resolved, [None]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailUnbound]);
    }
}

mod loft_sections;
mod unstored;

fn reverse_normal_body_pick(
    entering_slot: Option<i64>,
    existing: Option<BodyId>,
) -> (cadmpeg_ir::design::selection::Picked, Vec<Mark>) {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::ReverseNormal, SCOPE);
    let mut pick = super::super::read::named(
        cadmpeg_ir::design::selection::PickTarget::Native { within: None },
        101,
    );
    pick.resolved = existing.map(|body| vec![EntityRef::Body(body)]);
    let bodies = super::super::selections::selection(vec![pick]).unwrap();
    let reverse = feature(
        "f3d:model:feature#reverse",
        Some(&scope.id),
        FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("f3d:reverse_shape"),
            native_options: BTreeMap::from([(
                cadmpeg_ir::codec_name!("f3d:bodies"),
                cadmpeg_ir::design::options::NativeOption::Selection(bodies),
            )]),
            source_settings: BTreeMap::new(),
        },
    );
    let mut topology = Topology::default();
    if let Some(slot) = entering_slot {
        let mut body = cadmpeg_ir::examples::unit_cube()
            .unwrap()
            .geometry
            .bodies
            .remove(0);
        body.id = BodyId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
        topology.bodies.push(body);
    }
    let base_id = base.id.clone();
    let (mut ir, definition) = base_ir(
        vec![base, reverse],
        entering_slot.map(|_| (&base_id, topology)),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records
        .design_body_recipe_operands
        .push(body_recipe(101, 0, Some(1)));
    let mut marks = Vec::new();
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut Vec::new(),
    )
    .unwrap();
    let FeatureOperation::Native { native_options, .. } =
        &ir.design.features[1].definition.operation
    else {
        panic!("expected native operation")
    };
    let cadmpeg_ir::design::options::NativeOption::Selection(selection) =
        &native_options[&cadmpeg_ir::codec_name!("f3d:bodies")]
    else {
        panic!("expected body selection")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named bodies")
    };
    (picks.as_slice()[0].clone(), marks)
}

#[test]
fn reverse_normal_binds_body_recipe_to_entering_body() {
    let (pick, marks) = reverse_normal_body_pick(Some(1), None);
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Body(
            BodyId::mint("f3d:brep:entity#1").unwrap()
        )])
    );
    assert!(pick.native.is_some());
    assert_eq!(marks.len(), 1);
    assert_eq!(
        marks[0].field,
        "value.native_options.f3d:bodies.value.picks.value.0.resolved"
    );
    assert_eq!(marks[0].exactness, Exactness::Derived);
}

#[test]
fn reverse_normal_keeps_native_body_without_matching_entering_state() {
    for slot in [None, Some(2)] {
        let (pick, marks) = reverse_normal_body_pick(slot, None);
        assert!(pick.resolved.is_none());
        assert!(pick.native.is_some());
        assert!(marks.is_empty());
    }
}

#[test]
fn reverse_normal_preserves_existing_body_binding() {
    let body = BodyId::mint("f3d:model:body#existing").unwrap();
    let (pick, marks) = reverse_normal_body_pick(Some(1), Some(body.clone()));
    assert_eq!(pick.resolved, Some(vec![EntityRef::Body(body)]));
    assert!(marks.is_empty());
}

mod extrude_extents {
    use super::*;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::ExtrudeOrigin;
    use cadmpeg_ir::design::selection::Picked;
    use cadmpeg_ir::report::loss::LossNote;

    fn native(record: u32) -> serde_json::Value {
        cadmpeg_core::json!({
            "target": {"kind": "native", "value": {}},
            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}
        })
    }

    fn faces(records: &[u32]) -> serde_json::Value {
        let picks: Vec<_> = records.iter().map(|&record| native(record)).collect();
        cadmpeg_core::json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}})
    }

    /// Resolve an Extrude whose start face is operand 101, whose span starts
    /// at the body of operand 104 and ends at operands 102 and 103. The state
    /// before it, when `stored`, holds faces 7, 8 and 9 and body 1.
    fn extrude(stored: bool) -> (Vec<Picked>, Vec<LossNote>) {
        let base = feature(
            "f3d:model:feature#extrude-1",
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        );
        let scope = scope_at(DesignFeatureKind::Extrude, SCOPE);
        let operation = json::from_value(cadmpeg_core::json!({
            "kind": "extrude",
            "value": {
                "profile": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
                "direction": {"kind": "profile_normal"},
                "origin": {"kind": "faces", "value": {"faces": faces(&[101])}},
                "span": {
                    "kind": "between",
                    "start": {"kind": "to_geometry", "value": {"target": faces(&[104])}},
                    "end": {"kind": "to_geometry", "value": {"target": faces(&[102, 103])}}
                },
                "output": {"body": {"kind": "solid"}},
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap();
        let extrude = feature("f3d:model:feature#extrude-2", Some(&scope.id), operation);
        let mut topology = Topology::default();
        for slot in [7, 8, 9] {
            topology
                .faces
                .push(bare_face(&format!("f3d:brep:entity#{slot}")));
        }
        let mut body = cadmpeg_ir::examples::unit_cube()
            .unwrap()
            .geometry
            .bodies
            .remove(0);
        body.id = BodyId::mint("f3d:brep:entity#1").unwrap();
        topology.bodies.push(body);
        let base_id = base.id.clone();
        let (mut ir, definition) = base_ir(vec![base, extrude], Some((&base_id, topology)));
        if !stored {
            let Evaluated::State(Position::After(Member::Feature(after))) =
                &mut ir.design.evaluations[0].of
            else {
                panic!("expected a state after a feature")
            };
            *after = ir.design.features[1].id.clone();
        }
        let mut records = Records::default();
        records.design_parameter_scopes.push(scope);
        let mut multiple = face_operand(102, 1, Vec::new());
        multiple.recipe_face_bindings = Some(vec![8, 9]);
        records.design_face_operands.extend([
            face_operand(101, 0, vec![7]),
            multiple,
            face_operand(103, 2, vec![99]),
        ]);
        records
            .design_body_recipe_operands
            .push(body_recipe(104, 3, Some(1)));
        let mut losses = Vec::new();
        resolve(
            &mut ir,
            &records,
            &definition,
            &Inputs {
                scope_histories: &HashMap::new(),
                body_tails: &[],
                bound_move_faces: &BTreeSet::new(),
            },
            &mut Vec::new(),
            &mut losses,
        )
        .unwrap();
        let FeatureOperation::Extrude(extrude) = &ir.design.features[1].definition.operation else {
            panic!("expected an extrude")
        };
        let Some(ExtrudeOrigin::Faces { faces, .. }) = &extrude.origin else {
            panic!("expected start faces")
        };
        let Some(Span::Between { start, end }) = &extrude.span else {
            panic!("expected a span")
        };
        let mut picks = Vec::new();
        for selection in [Some(faces), target(start), target(end)]
            .into_iter()
            .flatten()
        {
            let Picks::Named(members) = &selection.picks else {
                panic!("expected named picks")
            };
            picks.extend(members.as_slice().iter().cloned());
        }
        (picks, losses)
    }

    fn target<Q>(limit: &Limit<Q>) -> Option<&cadmpeg_ir::design::selection::SetSelection> {
        match limit {
            Limit::ToGeometry { target, .. } => Some(target),
            _ => None,
        }
    }

    fn unresolved(losses: &[LossNote]) -> Vec<&str> {
        losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureExtrudeLimitFaceUnresolved.kind())
            .map(|loss| loss.message.as_str())
            .collect()
    }

    #[test]
    fn start_and_end_picks_bind_the_one_matching_entity_of_the_input_state() {
        let (picks, losses) = extrude(true);
        let resolved: Vec<_> = picks.iter().map(|pick| pick.resolved.clone()).collect();
        assert_eq!(
            resolved,
            [
                Some(vec![EntityRef::Face(
                    FaceId::mint("f3d:brep:entity#7").unwrap()
                )]),
                Some(vec![EntityRef::Body(
                    BodyId::mint("f3d:brep:entity#1").unwrap()
                )]),
                None,
                None,
            ]
        );
        assert!(picks.iter().all(|pick| pick.native.is_some()));
        assert_eq!(
            unresolved(&losses),
            [
                "feature f3d:model:feature#extrude-2: its span end pick 102 keeps its native identity: its bounded-face recipe binds 2 faces of the state before the feature, slots [8, 9].",
                "feature f3d:model:feature#extrude-2: its span end pick 103 keeps its native identity: face slot 99 matches 0 faces of the input state.",
            ]
        );
    }

    #[test]
    fn picks_without_a_stored_input_state_keep_their_native_identity() {
        let (picks, losses) = extrude(false);
        assert!(picks.iter().all(|pick| pick.resolved.is_none()));
        let messages = unresolved(&losses);
        assert_eq!(messages.len(), 4);
        assert!(messages
            .iter()
            .all(|message| message
                .ends_with("the decoded design holds no input state for the feature.")));
    }
}

mod shell_removed_face_picks {
    use super::*;
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::dressup::{BlendControls, Chamfer, ChamferSet, ShellFeature};
    use cadmpeg_ir::design::options::{Thickness, WallSide};
    use cadmpeg_ir::design::selection::{Anchor, PickTarget};
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::topology::Body;

    fn bare_body(id: &str) -> Body {
        let mut body = cadmpeg_ir::examples::unit_cube()
            .unwrap()
            .geometry
            .bodies
            .remove(0);
        body.id = BodyId::mint(id).unwrap();
        body
    }

    fn named_picks(records: &[u32]) -> cadmpeg_ir::design::selection::SetSelection {
        let picks: Vec<_> = records
            .iter()
            .map(|&record| cadmpeg_core::json!({
                "target": {"kind": "native", "value": {}},
                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [i64::from(record)]}}
            }))
            .collect();
        json::from_value(cadmpeg_core::json!({
            "at": Anchor::Input,
            "picks": {"kind": "named", "value": picks}
        }))
        .unwrap()
    }

    fn chamfer(edge_record: u32) -> FeatureOperation {
        FeatureOperation::Chamfer(Box::new(Chamfer {
            sets: vec![ChamferSet {
                edges: json::from_value(cadmpeg_core::json!({
                    "at": Anchor::Input,
                    "picks": {"kind": "named", "value": [{
                        "target": {"kind": "native", "value": {}},
                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [i64::from(edge_record)]}}
                    }]}
                }))
                .unwrap(),
                size: None,
                reference: None,
                flip: None,
                measure: None,
            }],
            controls: BlendControls {
                corner_style: None,
                corners: Vec::new(),
                limits: Vec::new(),
                keep: None,
                transitions: Vec::new(),
                overflow: None,
                keep_features: None,
                round_corners: None,
            },
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        }))
    }

    fn shell_op(
        bodies: Option<&[u32]>,
        removed: &[u32],
        mm: f64,
        side: WallSide,
    ) -> FeatureOperation {
        FeatureOperation::Shell(Box::new(ShellFeature {
            bodies: bodies.map(named_picks),
            removed: named_picks(removed),
            thickness: Some(Thickness::OneSide {
                value: PositiveLength::new(mm).map(Dimension::Literal),
                side: Some(side),
            }),
            faces: Vec::new(),
            join: None,
            face_meeting: None,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        }))
    }

    #[test]
    fn box_extrude_shell_removing_top_face_and_two_edge_chamfers_resolve_against_input_states() {
        let box_id = FeatureId::mint("f3d:model:feature#box-extrude").unwrap();
        let shell_id = FeatureId::mint("f3d:model:feature#shell-1").unwrap();
        let chamfer_1_id = FeatureId::mint("f3d:model:feature#chamfer-1").unwrap();
        let chamfer_2_id = FeatureId::mint("f3d:model:feature#chamfer-2").unwrap();

        let extrude = feature(
            box_id.as_str(),
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        );
        let shell = feature(
            shell_id.as_str(),
            Some(&format!("{STREAM}:design-parameter-scope#{SCOPE}")),
            shell_op(Some(&[101]), &[201], 2.0, WallSide::Inside),
        );
        let chamfer_1 = feature(
            chamfer_1_id.as_str(),
            Some(&format!("{STREAM}:design-parameter-scope#20")),
            chamfer(301),
        );
        let chamfer_2 = feature(
            chamfer_2_id.as_str(),
            Some(&format!("{STREAM}:design-parameter-scope#30")),
            chamfer(401),
        );

        let box_topology = Topology {
            bodies: vec![bare_body("f3d:brep:entity#1")],
            faces: vec![
                bare_face("f3d:brep:entity#1"),
                bare_face("f3d:brep:entity#2"),
            ],
            ..Topology::default()
        };
        let (mut ir, definition) = base_ir(
            vec![extrude, shell, chamfer_1, chamfer_2],
            Some((&box_id, box_topology)),
        );
        let shell_topology = Topology {
            bodies: vec![bare_body("f3d:brep:entity#1")],
            faces: vec![bare_face("f3d:brep:entity#1")],
            edges: vec![
                bare_edge("f3d:brep:entity#21"),
                bare_edge("f3d:brep:entity#22"),
            ],
            ..Topology::default()
        };
        let chamfer_1_topology = Topology {
            bodies: vec![bare_body("f3d:brep:entity#1")],
            faces: vec![bare_face("f3d:brep:entity#1")],
            edges: vec![bare_edge("f3d:brep:entity#22")],
            ..Topology::default()
        };
        for (idx, (feat, records)) in [
            (&shell_id, shell_topology),
            (&chamfer_1_id, chamfer_1_topology),
        ]
        .into_iter()
        .enumerate()
        {
            ir.design.evaluations.push(Evaluation {
                id: EvaluationId::mint(format!("f3d:eval:evaluation#shell-{idx}")).unwrap(),
                scope: definition.clone(),
                of: Evaluated::State(Position::After(Member::Feature(feat.clone()))),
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

        let mut records = Records::default();
        records
            .design_parameter_scopes
            .push(crate::design_v11::body::tests::scope(
                DesignFeatureKind::Shell,
            ));
        records
            .design_parameter_scopes
            .push(scope_at(DesignFeatureKind::Chamfer, 20));
        records
            .design_parameter_scopes
            .push(scope_at(DesignFeatureKind::Chamfer, 30));
        records
            .design_body_recipe_operands
            .push(body_recipe(101, 0, Some(1)));
        let mut removed_group = group(1, 200, &[201], DesignOperandRole::ROLE_0X10);
        removed_group.selected = Some(DesignGroupSelection {
            entity: DesignGroupEntity::Face,
            state_id: 1,
            slots: vec![2],
            member_slots: vec![Some(2)],
            inferred: false,
        });
        records
            .design_construction_operand_groups
            .push(removed_group);

        let mut edge_op = |scope_rec: u32, rec: u32, slot: i64| {
            let mut grp = group(0, rec - 1, &[rec], DesignOperandRole::BODIES_B);
            grp.scope_record_index = scope_rec;
            grp.selected = Some(DesignGroupSelection {
                entity: DesignGroupEntity::Edge,
                state_id: i64::from(scope_rec),
                slots: vec![slot],
                member_slots: vec![Some(slot)],
                inferred: false,
            });
            records.design_construction_operand_groups.push(grp);
        };
        edge_op(20, 301, 21);
        edge_op(30, 401, 22);

        let mut marks = Vec::new();
        let mut losses = Vec::new();
        resolve(
            &mut ir,
            &records,
            &definition,
            &Inputs {
                scope_histories: &HashMap::new(),
                body_tails: &[],
                bound_move_faces: &BTreeSet::new(),
            },
            &mut marks,
            &mut losses,
        )
        .unwrap();

        let FeatureOperation::Shell(shell) = &ir.design.features[1].definition.operation else {
            panic!("expected a Shell operation")
        };
        assert_eq!(
            shell.thickness,
            Some(Thickness::OneSide {
                value: PositiveLength::new(2.0).map(Dimension::Literal),
                side: Some(WallSide::Inside),
            })
        );
        let Picks::Named(body_picks) = &shell.bodies.as_ref().unwrap().picks else {
            panic!("expected named body picks")
        };
        assert_eq!(
            body_picks.as_slice()[0].resolved,
            Some(vec![EntityRef::Body(
                BodyId::mint("f3d:brep:entity#1").unwrap()
            )])
        );
        let Picks::Named(removed_picks) = &shell.removed.picks else {
            panic!("expected named removed face picks")
        };
        assert_eq!(
            removed_picks.as_slice()[0].resolved,
            Some(vec![EntityRef::Face(
                FaceId::mint("f3d:brep:entity#2").unwrap()
            )])
        );
        assert!(
            !losses.iter().any(|loss| {
                loss.code == F3dLossCode::FeatureShellRemovedFaceUnresolved.kind()
                    || loss.code == F3dLossCode::FeatureDesignOperandNative.kind()
            }),
            "unexpected losses: {losses:#?}"
        );

        for (index, expected_edge) in [(2, "f3d:brep:entity#21"), (3, "f3d:brep:entity#22")] {
            let FeatureOperation::Chamfer(chamfer) =
                &ir.design.features[index].definition.operation
            else {
                panic!("expected Chamfer at index {index}")
            };
            let Picks::Named(edge_picks) = &chamfer.sets[0].edges.picks else {
                panic!("expected named chamfer edges")
            };
            assert_eq!(
                edge_picks.as_slice()[0].resolved,
                Some(vec![EntityRef::Edge(EdgeId::mint(expected_edge).unwrap())])
            );
        }
    }

    #[test]
    fn shell_outside_thickness_and_unresolved_removed_faces_report_explicit_losses() {
        for with_input_state in [true, false] {
            let box_id = FeatureId::mint("f3d:model:feature#box-extrude").unwrap();
            let shell_id = FeatureId::mint("f3d:model:feature#shell-1").unwrap();
            let extrude = feature(
                box_id.as_str(),
                None,
                FeatureOperation::unresolved(OperationFamily::Extrude),
            );
            let shell = feature(
                shell_id.as_str(),
                Some(&format!("{STREAM}:design-parameter-scope#{SCOPE}")),
                shell_op(None, &[201, 202], 1.5, WallSide::Outside),
            );
            let anchor = if with_input_state { &box_id } else { &shell_id };
            let (mut ir, definition) = base_ir(
                vec![extrude, shell],
                Some((
                    anchor,
                    Topology {
                        faces: vec![bare_face("f3d:brep:entity#2")],
                        ..Topology::default()
                    },
                )),
            );
            let mut records = Records::default();
            records
                .design_parameter_scopes
                .push(crate::design_v11::body::tests::scope(
                    DesignFeatureKind::Shell,
                ));
            let mut multi_boundary = face_operand(201, 0, Vec::new());
            multi_boundary.recipe_face_bindings = Some(vec![8, 9]);
            records
                .design_face_operands
                .extend([multi_boundary, face_operand(202, 1, vec![99])]);

            let mut losses = Vec::new();
            resolve(
                &mut ir,
                &records,
                &definition,
                &Inputs {
                    scope_histories: &HashMap::new(),
                    body_tails: &[],
                    bound_move_faces: &BTreeSet::new(),
                },
                &mut Vec::new(),
                &mut losses,
            )
            .unwrap();

            let FeatureOperation::Shell(shell) = &ir.design.features[1].definition.operation else {
                panic!("expected a Shell")
            };
            assert_eq!(
                shell.thickness,
                Some(Thickness::OneSide {
                    value: PositiveLength::new(1.5).map(Dimension::Literal),
                    side: Some(WallSide::Outside),
                })
            );
            let Picks::Named(picks) = &shell.removed.picks else {
                panic!("expected named picks")
            };
            assert!(picks.as_slice().iter().all(|pick| pick.resolved.is_none()
                && pick.target == (PickTarget::Native { within: None })));

            let unresolved: Vec<_> = losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::FeatureShellRemovedFaceUnresolved.kind())
                .map(|loss| loss.message.as_str())
                .collect();
            if with_input_state {
                assert_eq!(
                    unresolved,
                    [
                        "feature f3d:model:feature#shell-1: its removed face pick 201 keeps its native identity: its bounded-face recipe binds 2 faces of the state before the feature, slots [8, 9].",
                        "feature f3d:model:feature#shell-1: its removed face pick 202 keeps its native identity: face slot 99 matches 0 faces of the input state.",
                    ]
                );
            } else {
                assert_eq!(unresolved.len(), 2);
                assert!(unresolved
                    .iter()
                    .all(|msg| msg
                        .ends_with("the decoded design holds no input state for the feature.")));
            }
        }
    }
}
