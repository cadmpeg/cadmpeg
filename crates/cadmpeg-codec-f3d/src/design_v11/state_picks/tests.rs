// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::brep::Topology;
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
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, Identity, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{Edge, Face};
use cadmpeg_ir::Exactness;

use self::marked_fields::{resolve, resolve_request, resolve_with_head_consumed};
use super::{entity_matches_slot, Inputs};
use crate::design_v11::body::tests::{face_operand_draft, group, scope_at, SCOPE, STREAM};
use crate::design_v11::exactness::{Mark, MarkOwner};
use crate::design_v11::records::Records;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
    DesignOperandOwner,
};
use cadmpeg_f3d_native::records::topology::construction::{
    DesignGroupEntity, DesignGroupSelection,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::{DesignFaceOperand, DesignFaceOperandDraft};

fn body_recipe(record: u32, ordinal: u32, body_slot: Option<i64>) -> DesignBodyRecipeOperand {
    DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
        owner: DesignOperandOwner::ScopeReference {
            scope_reference_ordinal: ordinal,
        },
        references: vec![DesignBodyRecipeReference {
            preceding_body_slots: body_slot.into_iter().collect(),
            ..crate::design::test_support::body_recipe_reference(301, 33)
        }],
        resolved_body_state_id: Some(1),
        resolved_body_slot: body_slot,
        ..crate::design::test_support::body_recipe_operand_draft(STREAM, SCOPE, record)
    })
    .unwrap()
}

fn face_operand(record: u32, ordinal: u32, slots: Vec<i64>) -> DesignFaceOperand {
    DesignFaceOperand::try_new(DesignFaceOperandDraft {
        resolved_face_slots: slots,
        ..face_operand_draft(record, ordinal)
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
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records,
                    ..StateDelta::default()
                },
            }),
            ..Evaluation::new(
                EvaluationId::mint("f3d:eval:evaluation#after-1").unwrap(),
                scope_def.clone(),
                Evaluated::State(Position::After(Member::Feature(after_feature.clone()))),
                EvaluationStatus::Current,
            )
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

fn combine_resolution(
    tool_slot: Option<i64>,
) -> (
    CadIr,
    FeatureId,
    BTreeSet<FeatureId>,
    Vec<Mark>,
    Vec<LossNote>,
) {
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
        .push(body_recipe(102, 1, tool_slot));

    let mut marks: Vec<Mark> = Vec::new();
    let mut losses = vec![super::native_operand_loss(
        &combine_id,
        &BTreeSet::from(["target".to_owned(), "tools".to_owned()]),
    )];

    let cleared = resolve(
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

    (ir, combine_id, cleared, marks, losses)
}

#[test]
fn resolves_combine_body_picks_across_stateless_feature_and_refreshes_loss() {
    let (mut ir, combine_id, cleared, marks, losses) = combine_resolution(Some(2));
    let body_1 = BodyId::mint("f3d:brep:entity#1").unwrap();
    let body_2 = BodyId::mint("f3d:brep:entity#2").unwrap();
    assert_eq!(cleared, BTreeSet::from([combine_id.clone()]));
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
fn a_combine_whose_tools_stay_native_is_not_returned_as_cleared() {
    let (_, combine_id, cleared, _, losses) = combine_resolution(None);
    assert!(cleared.is_empty(), "{cleared:?}");
    let native = format!(
        "feature {combine_id}: the design operation states all or part of tools in the terms of the source alone."
    );
    assert!(
        losses.iter().any(|loss| loss.message == native),
        "{losses:?}"
    );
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
                                    }, {
                                        "target": {"kind": "native", "value": {}},
                                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [203]}}
                                    }]
                                }],
                                "excluded": [],
                                "resolved": [
                                    {
                                        "target": {"kind": "native", "value": {}},
                                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [1, 20]}},
                                        "witness": {"point": {"x": 0.0, "y": 0.0, "z": 0.0}, "curves": []}
                                    },
                                    {
                                        "target": {"kind": "native", "value": {}},
                                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [1, 21]}},
                                        "witness": {"point": {"x": 1.0, "y": 0.0, "z": 0.0}, "curves": []}
                                    },
                                    {
                                        "target": {"kind": "native", "value": {}},
                                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [1, 22]}},
                                        "witness": {"point": {"x": 2.0, "y": 0.0, "z": 0.0}, "curves": []}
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
    topology.edges.push(bare_edge("f3d:brep:entity#22"));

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
        member_evidence: Vec::new(),
    });
    records.design_construction_operand_groups.push(grp);
    // A second group of the same scope holds the third edge.
    records
        .design_face_operands
        .push(face_operand(203, 0, vec![10]));
    let mut second = group(1, 202, &[203], DesignOperandRole::ROLE_0X9);
    second.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 1,
        slots: vec![22],
        member_slots: vec![None],
        inferred: false,
        member_evidence: Vec::new(),
    });
    records.design_construction_operand_groups.push(second);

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
    assert_eq!(
        together[2].resolved.as_deref(),
        Some(&[EntityRef::Edge(EdgeId::mint("f3d:brep:entity#22").unwrap())][..])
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

fn native(record: u32) -> serde_json::Value {
    cadmpeg_core::json!({
        "target": {"kind": "native", "value": {}},
        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}
    })
}

mod tail_bodies {
    use super::*;
    use crate::design::decode::body_reference_tails::TailBodyNodes;
    use crate::design_v11::body::tests::{picks, Document};
    use crate::test_support::history::bodies_topology;
    use cadmpeg_f3d_native::history_records::{AsmEntityVersion, AsmHistory};
    use cadmpeg_f3d_native::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
    use cadmpeg_f3d_native::records::feature::combine::DesignCombineBodyNode;
    use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
    use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
    use cadmpeg_ir::design::selection::SetSelection;

    pub(super) const HISTORY: &str = "f3d:asset/Breps.BlobParts/BREP.a.smbh:asm-history#1";
    pub(super) const CREATOR: u32 = 3;

    pub(super) fn history(before: &[i64], created: &[i64]) -> AsmHistory {
        history_of_states(&[before, created, created])
    }

    /// The history whose state `n` holds the bodies `held[n]`.
    pub(super) fn history_of_states(held: &[&[i64]]) -> AsmHistory {
        let state = |state_id, previous, bodies: &[i64]| {
            let mut state = crate::test_support::history::linked_state(state_id, previous);
            state.1 = Some(bodies_topology(bodies));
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
            held.iter()
                .enumerate()
                .rev()
                .map(|(index, bodies)| {
                    let state_id = i64::try_from(index).unwrap();
                    state(state_id, (state_id > 0).then_some(state_id - 1), bodies)
                })
                .collect(),
        )
    }

    pub(super) fn with_states(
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

    pub(super) fn pair_wire(ordinal: u64, suffix: u64) -> DesignBodyBindingWire {
        DesignBodyBindingWire {
            component_owner: None,
            component_owner_unresolved: false,
            history_only: false,
            selector_ordinal: false,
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
            body: None,
        }
    }

    pub(super) fn pair(
        ordinal: u64,
        suffix: u64,
        body: Option<&str>,
        history_only: bool,
    ) -> DesignBodyBinding {
        DesignBodyBinding::try_from(DesignBodyBindingWire {
            history_only,
            body: body.map(|body| BodyId::mint(body).unwrap()),
            ..pair_wire(ordinal, suffix)
        })
        .unwrap()
    }

    pub(super) fn tail_document(
        consumer: &DesignParameterScope,
        creator: &DesignParameterScope,
        nodes: &[(u32, u32)],
    ) -> Document {
        let members = nodes.iter().map(|(node, _)| node - 10).collect::<Vec<_>>();
        let mut document = Document::new([consumer.clone(), creator.clone()]).groups([group(
            0,
            100,
            &members,
            DesignOperandRole::BODIES_A,
        )]);
        document.body_tails = nodes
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
        document
    }

    pub(super) fn held_topology(ids: &[&str]) -> Topology {
        let mut held = Topology::default();
        for id in ids {
            let mut body = cadmpeg_ir::examples::unit_cube()
                .unwrap()
                .geometry
                .bodies
                .remove(0);
            body.id = BodyId::mint(*id).unwrap();
            held.bodies.push(body);
        }
        held
    }

    pub(super) fn scope_feature(
        scope: &DesignParameterScope,
        operation: FeatureOperation,
    ) -> Feature {
        feature(
            crate::record_ids::neutral_feature_id(scope).as_str(),
            Some(&scope.id),
            operation,
        )
    }

    #[track_caller]
    pub(super) fn delete_bodies(feature: &Feature) -> &SetSelection {
        let FeatureOperation::DeleteBodies(delete) = &feature.definition.operation else {
            panic!("expected DeleteBodies");
        };
        &delete.bodies
    }

    pub(super) fn resolve_removal(
        ir: &mut CadIr,
        records: &Records,
        scope_definition: &ProductDefinitionId,
        body_tails: &[TailBodyNodes],
        scope_histories: &HashMap<String, String>,
        head_consumed: &BTreeMap<(String, u64), BodyId>,
    ) -> (Vec<Mark>, Vec<LossNote>) {
        let mut marks = Vec::new();
        let mut losses = Vec::new();
        resolve_with_head_consumed(
            ir,
            records,
            scope_definition,
            &Inputs {
                scope_histories,
                body_tails,
                bound_move_faces: &BTreeSet::new(),
            },
            head_consumed,
            &mut marks,
            &mut losses,
        )
        .unwrap();
        (marks, losses)
    }

    pub(super) fn body_ref(slot: i64) -> Vec<EntityRef> {
        vec![EntityRef::Body(
            BodyId::mint(format!("f3d:brep:entity#{slot}")).unwrap(),
        )]
    }
    struct Case {
        consumer_state: Option<i64>,
        creator_bound: Option<&'static str>,
        history: AsmHistory,
        nodes: Vec<(u32, u32)>,
        pairs: Vec<DesignBodyBinding>,
        held: Vec<&'static str>,
        gap: bool,
    }

    struct Outcome {
        at: Anchor,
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
            let mut document = tail_document(&consumer, &creator, &self.nodes);
            document.records.design_body_bindings = self.pairs;
            let operation = document.stated().operation;
            let creator_id = crate::record_ids::neutral_feature_id(&creator);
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
            features.push(scope_feature(&consumer, operation));
            let (mut ir, scope_def) =
                base_ir(features, Some((&creator_id, held_topology(&self.held))));
            let mut records = document.records;
            records.histories.push(self.history);
            let mut scope_histories = HashMap::new();
            if self.consumer_state.is_some() {
                scope_histories.insert(consumer.id.clone(), HISTORY.to_owned());
            }
            if let Some(bound) = self.creator_bound {
                scope_histories.insert(creator.id.clone(), bound.to_owned());
            }
            let (marks, losses) = resolve_removal(
                &mut ir,
                &records,
                &scope_def,
                &document.body_tails,
                &scope_histories,
                &BTreeMap::new(),
            );
            let bodies = delete_bodies(ir.design.features.last().unwrap());
            Outcome {
                at: bodies.at.clone(),
                pick_errors: unstored::pick_errors(&ir),
                resolved: picks(bodies)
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

    impl Outcome {
        #[track_caller]
        fn assert_resolved_mark(&self, exactness: Exactness) {
            assert!(
                self.marks
                    .iter()
                    .any(|mark| mark.field.ends_with(".resolved") && mark.exactness == exactness),
                "{:?}",
                self.marks
                    .iter()
                    .map(|mark| &mark.field)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[track_caller]
    fn unbound(case: Case) -> Outcome {
        let nodes = case.nodes.len();
        let outcome = case.run();
        assert_eq!(outcome.resolved, vec![None; nodes]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailUnbound]);
        outcome
    }

    #[test]
    fn the_one_body_that_the_creating_transition_inserts_binds_with_a_loss() {
        let outcome = Case::new(history(&[5], &[5, 6])).run();
        assert_eq!(outcome.resolved, [Some(body_ref(6))]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailSlotAssumed]);
        outcome.assert_resolved_mark(Exactness::Inferred);
    }

    #[test]
    fn the_solved_body_of_the_pair_picks_among_several_inserted_bodies() {
        for (solved, slot) in [("f3d:brep:entity#5", 5), ("f3d:brep:entity#6", 6)] {
            let mut case = Case::new(history(&[], &[5, 6]));
            case.pairs = vec![pair(0, 7, Some(solved), false)];
            let outcome = case.run();
            assert_eq!(outcome.resolved, [Some(body_ref(slot))]);
            assert!(outcome.losses.is_empty());
            outcome.assert_resolved_mark(Exactness::Derived);
        }
    }

    #[test]
    fn several_inserted_bodies_without_a_solved_pair_stay_native_with_a_loss() {
        for pairs in [Vec::new(), vec![pair(0, 7, None, true)]] {
            let mut case = Case::new(history(&[], &[5, 6]));
            case.pairs = pairs;
            unbound(case);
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
                crate::record_ids::neutral_feature_id(&scope_at(DesignFeatureKind::Split, CREATOR))
            )))
        );
        assert_eq!(outcome.resolved, [Some(body_ref(6))]);
        assert_eq!(outcome.losses, [F3dLossCode::FeatureBodyTailSlotAssumed]);
        assert!(outcome.pick_errors.is_empty(), "{:?}", outcome.pick_errors);
    }

    #[test]
    fn a_solved_body_of_an_unstored_entering_state_pins_the_state_after_its_creator() {
        let creator =
            crate::record_ids::neutral_feature_id(&scope_at(DesignFeatureKind::Split, CREATOR));
        let mut case = Case::new(history(&[], &[5, 6]));
        case.pairs = vec![pair(0, 7, Some("f3d:brep:entity#6"), false)];
        case.gap = true;
        let outcome = case.run();
        assert_eq!(
            outcome.at,
            Anchor::Pinned(Position::After(Member::Feature(creator)))
        );
        assert_eq!(outcome.resolved, [Some(body_ref(6))]);
        assert!(outcome.pick_errors.is_empty(), "{:?}", outcome.pick_errors);
    }

    #[test]
    fn an_assumed_body_of_an_unstored_entering_state_stays_native() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.gap = true;
        let outcome = case.run();
        assert_eq!(outcome.at, Anchor::Input);
        assert_eq!(outcome.resolved, [None]);
    }

    #[test]
    fn a_solved_pair_that_disagrees_with_the_one_inserted_body_binds_nothing() {
        let mut case = Case::new(history(&[4], &[4, 6]));
        case.pairs = vec![pair(0, 7, Some("f3d:brep:entity#5"), false)];
        unbound(case);
    }

    #[test]
    fn a_solved_pair_naming_a_kept_body_of_a_split_binds_that_body() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.pairs = vec![pair(0, 7, Some("f3d:brep:entity#5"), false)];
        let outcome = case.run();
        assert_eq!(outcome.resolved, [Some(body_ref(5))]);
        assert!(outcome.losses.is_empty(), "{:?}", outcome.losses);
        outcome.assert_resolved_mark(Exactness::Derived);
    }

    #[test]
    fn a_slot_that_the_entering_state_does_not_hold_stays_native() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.held = vec!["f3d:brep:entity#5"];
        unbound(case);
    }

    #[test]
    fn a_creating_scope_bound_to_another_history_binds_nothing() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.creator_bound = Some("f3d:asset/Breps.BlobParts/BREP.b.smbh:asm-history#1");
        unbound(case);
    }

    #[test]
    fn two_nodes_that_name_one_slot_bind_nothing() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.nodes = vec![(31, 7), (32, 8)];
        let outcome = unbound(case);
        assert!(outcome
            .messages
            .iter()
            .any(|message| message.contains("2 body browser nodes")));
    }

    #[test]
    fn a_stateless_scope_binds_only_a_history_only_pair() {
        for pairs in [Vec::new(), vec![pair(0, 7, None, false)]] {
            let mut case = Case::new(history(&[5], &[5, 6]));
            case.consumer_state = None;
            case.pairs = pairs;
            unbound(case);
        }
    }

    #[test]
    fn a_history_only_pair_whose_creator_binds_no_history_stays_native() {
        let mut case = Case::new(history(&[5], &[5, 6]));
        case.consumer_state = None;
        case.creator_bound = None;
        case.pairs = vec![pair(0, 7, None, true)];
        unbound(case);
    }

    #[test]
    fn a_solved_pair_of_a_stateless_scope_binds_the_body_its_creator_generates() {
        let mut case = Case::new(history(&[], &[5, 6]));
        case.consumer_state = None;
        case.pairs = vec![pair(0, 7, Some("f3d:brep:entity#6"), false)];
        let outcome = case.run();
        assert_eq!(outcome.resolved, [Some(body_ref(6))]);
        assert!(outcome.losses.is_empty(), "{:?}", outcome.losses);
        assert!(outcome.pick_errors.is_empty(), "{:?}", outcome.pick_errors);
        outcome.assert_resolved_mark(Exactness::Derived);
    }

    #[test]
    fn a_combine_operand_with_body_node_binds_in_ambiguous_multi_history_document() {
        combine_binding(0);
    }

    #[test]
    fn a_new_component_combine_reads_the_source_creator_history() {
        combine_binding(1);
    }

    #[test]
    fn a_suppressed_combine_reads_its_solved_selector_body() {
        combine_binding(2);
    }

    #[test]
    fn a_rolled_combine_reads_the_edited_creator_state() {
        combine_binding(3);
    }

    fn combine_binding(case: u8) {
        use cadmpeg_f3d_native::records::feature::combine::{
            BooleanKind, DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
            DesignCombineOperation, DesignCombineTools,
        };
        use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;

        let history_b = "f3d:asset/Breps.BlobParts/BREP.b.smbh:asm-history#2";
        let first_history = history(&[], &[5, 6]);
        let second_created: &[i64] = if matches!(case, 5 | 6) { &[6] } else { &[5, 6] };
        let mut second_history = history(&[], second_created);
        second_history.id = history_b.to_owned();
        let histories = [first_history, second_history];
        let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
        let mut consumer = with_states(scope_at(DesignFeatureKind::Combine, SCOPE), 2, 1);
        let DesignScopePayloadMut::Combine(combine_slot) = consumer.payload_mut() else {
            panic!("Combine payload");
        };
        combine_slot.operation = Some(DesignCombineOperation {
            form: DesignCombineForm::OperandLists,
            target_record_index: 120,
            target_body_node: None,
            operation: BooleanKind::Join,
            operation_offset: 8,
            keep_tools: false,
            keep_tools_offset: 12,
            destination: DesignCombineDestination::TargetComponent,
            tools: DesignCombineTools {
                first: DesignCombineBodySelection {
                    record_index: 121,
                    external_identity: None,
                    legacy_external_identity: None,
                    body_node: Some(DesignCombineBodyNode {
                        record_index: 30,
                        body_entity_suffix: 7,
                        creating_scope_record_index: CREATOR,
                    }),
                },
                additional: Vec::new(),
            },
            created_body_nodes: Vec::new(),
            consumed_body_nodes: Vec::new(),
        });
        if matches!(case, 1 | 5 | 6) {
            let DesignScopePayloadMut::Combine(slot) = consumer.payload_mut() else {
                panic!("Combine payload");
            };
            slot.operation.as_mut().unwrap().destination = DesignCombineDestination::NewComponent {
                browser_node_record_index: Some(130),
            };
        }
        if case == 2 {
            consumer
                .try_edit(|draft| {
                    draft.history_state_id = None;
                    draft.previous_history_state_id = None;
                })
                .unwrap();
        }
        if case >= 3 {
            consumer = with_states(consumer, 7, 1);
            consumer.tail_flags = Some(
                cadmpeg_f3d_native::records::feature::scope::DesignScopeTailFlags {
                    suppression: [case == 4, false],
                    unevaluated: false,
                    wide_state: None,
                    state_offset: 0,
                    no_result: true,
                    rolled_back: true,
                    no_result_offset: 0,
                    envelope_offset: None,
                },
            );
        }
        let mut document = Document::new([consumer.clone(), creator.clone()]);
        let body = (case != 6).then_some("f3d:brep/b.smbh/brep:entity#6");
        let mut binding_b = pair(0, 7, body, false);
        let mut wire_b = DesignBodyBindingWire::from(binding_b.clone());
        wire_b.blob_name = "BREP.b.smbh".into();
        binding_b = DesignBodyBinding::try_from(wire_b).unwrap();
        document.records.design_body_bindings = if case == 5 {
            Vec::new()
        } else {
            vec![binding_b]
        };
        let operation = document.stated().operation;
        let creator_id = crate::record_ids::neutral_feature_id(&creator);
        let mut held = Topology::default();
        for id in [
            "f3d:brep/a.smbh/brep:entity#6",
            "f3d:brep/b.smbh/brep:entity#6",
        ] {
            let mut b = cadmpeg_ir::examples::unit_cube()
                .unwrap()
                .geometry
                .bodies
                .remove(0);
            b.id = BodyId::mint(id).unwrap();
            held.bodies.push(b);
        }
        let features = vec![
            feature(
                creator_id.as_str(),
                Some(&creator.id),
                FeatureOperation::unresolved(OperationFamily::Extrude),
            ),
            feature(
                crate::record_ids::neutral_feature_id(&consumer).as_str(),
                Some(&consumer.id),
                operation,
            ),
        ];
        let (mut ir, scope_def) = base_ir(features, Some((&creator_id, held)));
        let mut records = document.records;
        records.histories.extend(histories);
        let mut scope_histories = HashMap::new();
        scope_histories.insert(creator.id.clone(), history_b.to_owned());
        if matches!(case, 1 | 5 | 6) {
            scope_histories.insert(consumer.id.clone(), history_b.to_owned());
        }
        let mut marks = Vec::new();
        let mut losses = Vec::new();
        resolve(
            &mut ir,
            &records,
            &scope_def,
            &Inputs {
                scope_histories: &scope_histories,
                body_tails: &[],
                bound_move_faces: &BTreeSet::new(),
            },
            &mut marks,
            &mut losses,
        )
        .unwrap();
        let FeatureOperation::Combine(combine) =
            &ir.design.features.last().unwrap().definition.operation
        else {
            panic!("expected Combine");
        };
        assert_eq!(
            picks(&combine.tools)[0].resolved,
            Some(vec![EntityRef::Body(
                BodyId::mint("f3d:brep/b.smbh/brep:entity#6").unwrap()
            )])
        );
        if case == 1 || case >= 3 {
            assert!(losses
                .iter()
                .any(|loss| loss.code == F3dLossCode::FeatureBodyTailSlotAssumed.kind()));
        } else {
            assert!(losses.is_empty(), "{losses:?}");
        }
        assert!(unstored::pick_errors(&ir).is_empty());
    }
}

mod loft_sections;
mod marked_fields;
mod remove_body_tail;
mod reverse_normal;
mod state_chains;
mod stored_body_identity;
mod unfold;
mod unstored;

mod extrude_extents {
    use super::*;
    use crate::design_v11::body::propagated;
    use crate::test_support::history::recipe_operand_reference;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::ExtrudeOrigin;
    use cadmpeg_ir::design::selection::{Picked, Propagation};
    use cadmpeg_ir::report::loss::LossNote;
    use cadmpeg_test_support::losses::charged_kind;

    fn faces(records: &[u32]) -> serde_json::Value {
        let picks: Vec<_> = records
            .iter()
            .map(|&record| {
                let mut pick = native(record);
                pick["witness"] = cadmpeg_core::json!({"curves": [], "surface": {
                    "kind": "plane",
                    "origin": {"x": 0.0, "y": 0.0, "z": 5.0},
                    "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                    "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}
                }});
                pick
            })
            .collect();
        cadmpeg_core::json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}})
    }

    fn extrude(stored: bool, second: &[i64]) -> (Vec<Picked>, Vec<LossNote>) {
        extrude_to(stored, second, false)
    }

    /// The end takes the faces that adjoin its picks where `adjoining`.
    fn extrude_to(stored: bool, second: &[i64], adjoining: bool) -> (Vec<Picked>, Vec<LossNote>) {
        extrude_with(stored, second, adjoining, |_| {})
    }

    fn extrude_with(
        stored: bool,
        second: &[i64],
        adjoining: bool,
        edit: impl FnOnce(&mut Records),
    ) -> (Vec<Picked>, Vec<LossNote>) {
        let base = feature(
            "f3d:model:feature#extrude-1",
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        );
        let scope = scope_at(DesignFeatureKind::Extrude, SCOPE);
        let mut operation: FeatureOperation = json::from_value(cadmpeg_core::json!({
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
        if adjoining {
            let FeatureOperation::Extrude(extrude) = &mut operation else {
                panic!("expected an extrude")
            };
            let Some(Span::Between { end, .. }) = &mut extrude.span else {
                panic!("expected a span")
            };
            let Limit::ToGeometry { target, .. } = &mut **end else {
                panic!("expected a target")
            };
            let connected = Propagation::Connected {
                continuity: None,
                angle: None,
                gap: None,
            };
            *target = propagated(target.clone(), connected);
        }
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
        let mut absent = face_operand(103, 2, vec![99]);
        absent.recipe_references = vec![
            recipe_operand_reference(0, "12", 301, &[99]),
            recipe_operand_reference(0, "12", 310, second),
        ];
        records
            .design_face_operands
            .extend([face_operand(101, 0, vec![7]), multiple, absent]);
        records
            .design_body_recipe_operands
            .push(body_recipe(104, 3, Some(1)));
        edit(&mut records);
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
            let members = match &selection.picks {
                Picks::Named(members) => members,
                Picks::Rule { terms, .. } => &terms[0].seeds,
                Picks::Unread => panic!("expected picks"),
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
        charged_kind(
            losses,
            &F3dLossCode::FeatureExtrudeLimitFaceUnresolved.kind(),
        )
    }

    #[test]
    fn start_and_end_picks_bind_the_one_matching_entity_of_the_input_state() {
        let (picks, losses) = extrude(true, &[99]);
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
        assert!(picks.iter().all(|pick| pick.witness.is_some()));
        assert_eq!(
            unresolved(&losses),
            [
                "feature f3d:model:feature#extrude-2: its span end pick 102 keeps its native identity: its bounded-face recipe binds 2 faces of the state before the feature, slots [8, 9].",
                "feature f3d:model:feature#extrude-2: its span end pick 103 keeps its native identity: face slot 99 matches 0 faces of the input state.",
            ]
        );
    }

    #[test]
    fn a_limit_of_a_body_of_several_faces_resolves_to_the_body() {
        let body = EntityRef::Body(BodyId::mint("f3d:brep:entity#1").unwrap());
        let face = EntityRef::Face(FaceId::mint("f3d:brep:entity#7").unwrap());
        // The recipe has one candidate face. It is the target only where the
        // group does not select the faces of the body.
        for (several, expected) in [(true, body), (false, face)] {
            let (picks, _) = extrude_with(true, &[], false, |records| {
                records.design_body_recipe_operands[0].resolved_face_slot = Some(7);
                let mut target = group(0, 200, &[104], DesignOperandRole::ROLE_0X5);
                target.selected = several.then(|| DesignGroupSelection {
                    entity: DesignGroupEntity::Face,
                    state_id: 1,
                    member_slots: Vec::new(),
                    slots: vec![7, 8],
                    inferred: false,
                    member_evidence: Vec::new(),
                });
                records.design_construction_operand_groups.push(target);
            });
            assert_eq!(picks[1].resolved, Some(vec![expected]));
        }
    }

    #[test]
    fn a_limit_face_outside_the_input_state_without_every_name_states_no_witness() {
        for (second, adjoining) in [
            (Vec::new(), false),
            (vec![98], false),
            (Vec::new(), true),
            (vec![98], true),
        ] {
            let (picks, losses) = extrude_to(true, &second, adjoining);
            let witnessed: Vec<_> = picks.iter().map(|pick| pick.witness.is_some()).collect();
            assert_eq!(witnessed, [true, true, true, false]);
            assert_eq!(
                unresolved(&losses)[1..],
                [
                    "feature f3d:model:feature#extrude-2: its span end pick 103 keeps its native identity: face slot 99 matches 0 faces of the input state.",
                    "feature f3d:model:feature#extrude-2: its span end pick 103 states no witness geometry: its face is outside the input state and lacks a name of its recipe.",
                ]
            );
        }
    }

    #[test]
    fn picks_without_a_stored_input_state_keep_their_native_identity() {
        let (picks, losses) = extrude(false, &[]);
        assert!(picks.iter().all(|pick| pick.resolved.is_none()));
        assert!(picks.iter().all(|pick| pick.witness.is_some()));
        let messages = unresolved(&losses);
        assert_eq!(messages.len(), 4);
        assert!(messages
            .iter()
            .all(|message| message
                .ends_with("the decoded design holds no input state for the feature.")));
    }

    #[test]
    fn shared_base_topo_index_matches_fresh_per_scope() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let face_id = ir.geometry.faces[0].id.clone();
        let body_id = ir.geometry.bodies[0].id.clone();

        let mut scope_defs = Vec::new();
        let mut records = Records::default();
        for idx in 0..2_u32 {
            let scope_idx = 200 + idx * 20;
            let scope = scope_at(DesignFeatureKind::Extrude, scope_idx);
            let scope_def =
                ProductDefinitionId::mint(format!("f3d:doc:product-def#{idx}")).unwrap();
            let base_id = FeatureId::mint(format!("f3d:model:feature#base-{idx}")).unwrap();
            let ext_id = FeatureId::mint(format!("f3d:model:feature#ext-{idx}")).unwrap();
            let cont_id = ContainerId::mint(format!("f3d:model:timeline#t-{idx}")).unwrap();
            let base_feat = feature(
                base_id.as_str(),
                None,
                FeatureOperation::unresolved(OperationFamily::Extrude),
            );
            let op: FeatureOperation = json::from_value(cadmpeg_core::json!({
                "kind": "extrude",
                "value": {
                    "profile": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
                    "direction": {"kind": "profile_normal"},
                    "origin": {"kind": "faces", "value": {"faces": faces(&[scope_idx + 1])}},
                    "span": {
                        "kind": "between",
                        "start": {"kind": "to_geometry", "value": {"target": faces(&[scope_idx + 4])}},
                        "end": {"kind": "to_geometry", "value": {"target": faces(&[scope_idx + 2])}}
                    },
                    "output": {"body": {"kind": "solid"}},
                    "native_options": {},
                    "source_settings": {}
                }
            }))
            .unwrap();
            let ext_feat = feature(ext_id.as_str(), Some(&scope.id), op);
            ir.design.features.push(base_feat);
            ir.design.features.push(ext_feat);
            let container: Container = json::from_value(cadmpeg_core::json!({
                "kind": "ordered",
                "value": {
                    "id": cont_id.as_str(),
                    "kind": "timeline",
                    "members": [
                        Member::Feature(base_id.clone()),
                        Member::Feature(ext_id.clone()),
                    ],
                    "folders": [],
                    "rollback": {"kind": "end"}
                }
            }))
            .unwrap();
            ir.design.containers.push(container);
            let current_state: cadmpeg_ir::design::evaluation::CurrentState =
                json::from_value(cadmpeg_core::json!({
                    "at": Position::After(Member::Feature(base_id.clone())),
                    "bodies": [body_id.clone()],
                    "poses": [],
                    "status": "current"
                }))
                .unwrap();
            ir.design.scopes.push(DesignScope {
                definition: scope_def.clone(),
                roots: vec![cont_id],
                active_configuration: None,
                active_arrangements: BTreeSet::new(),
                occurrences: BTreeMap::new(),
                current: vec![current_state],
                unproduced: BTreeSet::new(),
                unstated: None,
            });
            let mut eval_topo = Topology::default();
            let mut face = bare_face("f3d:brep:entity#7");
            face.surface = ir.geometry.surfaces[0].id.clone();
            face.loops = cadmpeg_ir::topology::FaceLoops::Unspecified {
                loops: vec![ir.geometry.loops[0].id.clone()],
            };
            eval_topo.faces.push(face);
            let mut edge = ir.geometry.edges[0].clone();
            edge.id = EdgeId::mint("f3d:brep:entity#17").unwrap();
            eval_topo.edges.push(edge);
            ir.design.evaluations.push(Evaluation {
                content: Some(StateContent {
                    base: StateBase::Empty,
                    delta: StateDelta {
                        records: eval_topo,
                        ..StateDelta::default()
                    },
                }),
                ..Evaluation::new(
                    EvaluationId::mint(format!("f3d:eval:evaluation#{idx}")).unwrap(),
                    scope_def.clone(),
                    Evaluated::State(Position::After(Member::Feature(base_id))),
                    EvaluationStatus::Current,
                )
            });
            records.design_parameter_scopes.push(scope);
            let f_slot = face_id
                .as_str()
                .rsplit_once('#')
                .and_then(|(_, s)| s.parse::<i64>().ok())
                .unwrap_or(7);
            records
                .design_face_operands
                .push(face_operand(scope_idx + 1, 0, vec![7, f_slot]));
            let mut f2 = face_operand(scope_idx + 2, 1, Vec::new());
            f2.scope_record_index = scope_idx;
            records.design_face_operands.push(f2);
            let mut b1 = body_recipe(scope_idx + 4, 3, Some(1));
            b1.scope_record_index = scope_idx;
            records.design_body_recipe_operands.push(b1);
            scope_defs.push(scope_def);
        }

        let inputs = Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        };

        let mut fresh_ir = ir.clone();
        let mut fresh_marks = Vec::new();
        let mut fresh_losses = Vec::new();
        for scope_def in &scope_defs {
            resolve(
                &mut fresh_ir,
                &records,
                scope_def,
                &inputs,
                &mut fresh_marks,
                &mut fresh_losses,
            )
            .unwrap();
        }

        let mut shared_ir = ir;
        let mut shared_marks = Vec::new();
        let mut shared_losses = Vec::new();
        let head_consumed = BTreeMap::new();
        let head_working = BTreeSet::new();
        let placed_sources = BTreeSet::new();
        let requests: Vec<_> = scope_defs
            .iter()
            .map(|scope_definition| super::super::ScopePickRequest {
                scope_definition,
                inputs,
                head_consumed: &head_consumed,
                head_working: &head_working,
                placed_sources: &placed_sources,
            })
            .collect();
        for picks in super::super::resolve_scopes(
            &mut shared_ir,
            &records,
            &requests,
            &cadmpeg_core::decode::ResourceLimits::default(),
        )
        .unwrap()
        {
            picks.settle(&mut shared_marks, &mut shared_losses);
        }

        assert_eq!(fresh_ir.design, shared_ir.design);
        assert_eq!(fresh_marks, shared_marks);
        assert_eq!(fresh_losses, shared_losses);
    }

    #[test]
    fn scope_states_build_demand_driven_moves_single_use_intermediates_and_skips_empty() {
        use super::super::{PosKey, ScopeMeta, ScopeStates};

        let scope_def = ProductDefinitionId::mint("f3d:doc:product-def#root").unwrap();
        let empty_scope_def = ProductDefinitionId::mint("f3d:doc:product-def#empty").unwrap();
        let container_id = ContainerId::mint("f3d:model:timeline#t-root").unwrap();
        let f0 = FeatureId::mint("f3d:model:feature#f0").unwrap();
        let f1 = FeatureId::mint("f3d:model:feature#f1").unwrap();
        let mut ir = CadIr::empty();
        let container: Container = json::from_value(cadmpeg_core::json!({
            "kind": "ordered",
            "value": {
                "id": container_id.as_str(),
                "kind": "timeline",
                "members": [
                    Member::Feature(f0.clone()),
                    Member::Feature(f1.clone()),
                ],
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
        ir.design.scopes.push(DesignScope {
            definition: empty_scope_def.clone(),
            roots: Vec::new(),
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        });

        let eval_0_id = EvaluationId::mint("f3d:eval:evaluation#0").unwrap();
        let eval_1_id = EvaluationId::mint("f3d:eval:evaluation#1").unwrap();
        let eval_2_id = EvaluationId::mint("f3d:eval:evaluation#2").unwrap();
        let eval_orphan_id = EvaluationId::mint("f3d:eval:evaluation#99").unwrap();
        let face_0 = FaceId::mint("f3d:brep:entity#10").unwrap();
        let face_1 = FaceId::mint("f3d:brep:entity#11").unwrap();
        let face_2 = FaceId::mint("f3d:brep:entity#12").unwrap();
        let face_orphan = FaceId::mint("f3d:brep:entity#99").unwrap();

        let make_eval =
            |id: EvaluationId, of: Evaluated, base: StateBase, face: FaceId| Evaluation {
                content: Some(StateContent {
                    base,
                    delta: StateDelta {
                        records: Topology {
                            faces: vec![bare_face(face.as_str())],
                            ..Topology::default()
                        },
                        ..StateDelta::default()
                    },
                }),
                ..Evaluation::new(id, scope_def.clone(), of, EvaluationStatus::Current)
            };

        let target_pos = Position::After(Member::Feature(f1.clone()));
        ir.design.evaluations = vec![
            make_eval(
                eval_0_id.clone(),
                Evaluated::Tool(f0.clone()),
                StateBase::Empty,
                face_0.clone(),
            ),
            make_eval(
                eval_1_id.clone(),
                Evaluated::Tool(f1.clone()),
                StateBase::Evaluation(eval_0_id),
                face_1.clone(),
            ),
            make_eval(
                eval_2_id,
                Evaluated::State(target_pos.clone()),
                StateBase::Evaluation(eval_1_id),
                face_2.clone(),
            ),
            make_eval(
                eval_orphan_id,
                Evaluated::Tool(f0),
                StateBase::Empty,
                face_orphan.clone(),
            ),
        ];

        let base = super::super::BaseGeometry::new(&ir.geometry);
        let meta_empty = ScopeMeta::collect(&ir, &empty_scope_def).unwrap();
        assert!(ScopeStates::build(
            &base,
            &ir.design.scopes,
            &ir.design.evaluations,
            &empty_scope_def,
            meta_empty,
            &cadmpeg_core::decode::ResourceLimits::default(),
        )
        .is_none());

        let meta = ScopeMeta::collect(&ir, &scope_def).unwrap();
        let states = ScopeStates::build(
            &base,
            &ir.design.scopes,
            &ir.design.evaluations,
            &scope_def,
            meta,
            &cadmpeg_core::decode::ResourceLimits::default(),
        )
        .unwrap();
        assert_eq!(states.evaluations.len(), 1);
        let key = (PosKey::of(&target_pos), None);
        let live_list = states.evaluations.get(&key).unwrap();
        assert_eq!(live_list.len(), 1);
        let live_faces: BTreeSet<&str> = live_list[0]
            .faces
            .iter()
            .map(|id| states.pool.faces[id].as_str())
            .collect();
        assert_eq!(
            live_faces,
            BTreeSet::from([face_0.as_str(), face_1.as_str(), face_2.as_str()])
        );
        assert!(!live_faces.contains(face_orphan.as_str()));
    }
}

mod fillet_evidence;
mod shell_removed_face_picks;

#[test]
fn sweep_path_keeps_its_native_seed_when_the_input_edge_resolves() {
    let prior = feature(
        "f3d:model:feature#prior",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Sweep, SCOPE);
    let sweep = feature(
        "f3d:model:feature#sweep",
        Some(&scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "sweep",
            "value": {
                "section": {"kind": "generated", "shape": {"kind": "circle", "value": {}}},
                "path": {
                    "at": {"kind": "input"},
                    "picks": {"kind": "named", "value": [{
                        "target": {"kind": "native", "value": {}},
                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [201]}}
                    }]}
                },
                "controls": {}, "guides": [], "limits": {},
                "output": {}, "native_options": {}, "source_settings": {}
            }
        }))
        .unwrap(),
    );
    let edge = bare_edge("f3d:brep:entity#20");
    let mut topology = Topology::default();
    topology.edges.push(edge);
    let prior_id = prior.id.clone();
    let (mut ir, definition) = base_ir(vec![prior, sweep], Some((&prior_id, topology)));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let mut path = group(0, 200, &[201], DesignOperandRole::ROLE_0X5);
    path.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 1,
        slots: vec![20],
        member_slots: vec![Some(20)],
        inferred: false,
        member_evidence: Vec::new(),
    });
    records.design_construction_operand_groups.push(path);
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
        &mut Vec::new(),
    )
    .unwrap();
    let FeatureOperation::Sweep(sweep) = &ir.design.features[1].definition.operation else {
        panic!("expected sweep");
    };
    let Picks::Named(picks) = &sweep.path.picks else {
        panic!("expected named path");
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one path seed");
    };
    assert!(matches!(
        pick.target,
        cadmpeg_ir::design::selection::PickTarget::Native { .. }
    ));
    assert!(pick.native.is_some());
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Edge(
            EdgeId::mint("f3d:brep:entity#20").unwrap()
        )])
    );
}

mod body_tail_resolution;
mod component_tool_node;
mod consumed_face_slots;
mod convert;
mod copied_bodies;
mod datum_elements;
mod datum_face_blob;
mod datum_faces;
mod other_component_limit;
mod paged_bits;
mod pattern_edge_source;
mod point_limits;
mod sketch_derivation_candidates;
mod surface_extend_tail;
mod sweep_path;
mod tangent_chain_set;
mod tool_entities;
