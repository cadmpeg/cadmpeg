// SPDX-License-Identifier: Apache-2.0
//! Loft section and terminal point state-pick resolution tests.

use cadmpeg_ir::design::ops::swept::{Loft, SectionForm};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::geometry::{InlineCurve, InlineSurface};
use cadmpeg_ir::ids::{EdgeId, FaceId, LoopId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::FaceLoops;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::*;
use crate::records::feature::work_geometry::{
    DesignEdgeTreatmentVertexOperand, DesignVertexRecipe, DesignVertexRecipeDraft,
    DesignVertexResolution,
};
use crate::records::topology::edge_identity::{
    DesignEdgeIdentityLayout, DesignEdgeIdentityOperand, DesignEdgeIdentityOperandDraft,
};

pub(super) fn cube_topology_with_slots() -> Topology {
    let mut topo = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    for (idx, body) in topo.bodies.iter_mut().enumerate() {
        let id = format!("f3d:brep:entity#{}", idx + 1);
        let old = body.id.clone();
        body.id = BodyId::mint(&id).unwrap();
        for region in &mut topo.regions {
            if region.body == old {
                region.body = body.id.clone();
            }
        }
    }
    for (idx, face) in topo.faces.iter_mut().enumerate() {
        let old = face.id.clone();
        face.id = FaceId::mint(format!("f3d:brep:entity#{}", 10 + idx)).unwrap();
        for loop_rec in &mut topo.loops {
            if loop_rec.face == old {
                loop_rec.face = face.id.clone();
            }
        }
    }
    for edge in &mut topo.edges {
        let old = edge.id.clone();
        let idx: usize = old.as_str().rsplit('#').next().unwrap().parse().unwrap();
        edge.id = EdgeId::mint(format!("f3d:brep:entity#{}", 20 + idx)).unwrap();
        for coedge in &mut topo.coedges {
            if coedge.edge == old {
                coedge.edge = edge.id.clone();
            }
        }
    }
    for vertex in &mut topo.vertices {
        let old = vertex.id.clone();
        let idx: usize = old.as_str().rsplit('#').next().unwrap().parse().unwrap();
        vertex.id = VertexId::mint(format!("f3d:brep:entity#{}", 40 + idx)).unwrap();
        for edge in &mut topo.edges {
            if let Some(ends) = &mut edge.ends {
                if ends.start == old {
                    ends.start = vertex.id.clone();
                }
                if ends.end == old {
                    ends.end = vertex.id.clone();
                }
            }
        }
    }
    topo
}

pub(super) fn edge_identity_operand(record: u32, slot: i64) -> DesignEdgeIdentityOperand {
    DesignEdgeIdentityOperand::try_new(DesignEdgeIdentityOperandDraft {
        id: format!("{STREAM}:edge-identity#{record}"),
        scope_record_index: SCOPE,
        group_record_index: 100,
        group_member_ordinal: 0,
        record_index: record,
        byte_offset: 0,
        class_tag: "369".to_owned().try_into().unwrap(),
        layout: DesignEdgeIdentityLayout::Full,
        local_id: 1,
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 42,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 118,
        historical: None,
        treatment_radius_candidates: Vec::new(),
        transition_edge_candidates: Vec::new(),
        resolved_edge_slots: vec![slot],
        resolved_edge_slot: Some(slot),
        resolution_identity_id: None,
    })
    .unwrap()
}

fn vertex_operand(record: u32, slot: Option<i64>) -> DesignEdgeTreatmentVertexOperand {
    DesignEdgeTreatmentVertexOperand {
        id: format!("{STREAM}:vertex-operand#{record}"),
        scope_record_index: SCOPE,
        scope_reference_ordinal: 0,
        group_record_index: 120,
        group_member_ordinal: 0,
        recipe: DesignVertexRecipe::try_new(DesignVertexRecipeDraft {
            record_index: record,
            byte_offset: 0,
            class_tag: "312".to_owned().try_into().unwrap(),
            paired_byte_offset: 10,
            paired_class_tag: "313".to_owned().try_into().unwrap(),
            recipe_record_index: record + 3,
            recipe_record_byte_offset: 20,
            recipe_id: format!("{STREAM}:recipe#{record}"),
            recipe_prefix_offset: 31,
            recipe_prefix_bytes: Vec::new(),
            recipe_references: Vec::new(),
            recipe_program_offset: 40,
            recipe_program: vec![0, -1],
            resolution: slot.and_then(|s| DesignVertexResolution::new(1, s)),
            next_record_index: record + 5,
            next_byte_offset: 60,
        })
        .unwrap(),
    }
}

fn loft_feature(
    scope_id: &str,
    start: Option<u32>,
    sections: &[serde_json::Value],
    end: Option<u32>,
) -> Feature {
    let point_json = |record: u32| {
        cadmpeg_core::json!({
            "point": {
                "inputs": [{
                    "role": {"subject": "whole", "relation": {"kind": "coincident"}},
                    "reference": {"kind": "picks", "value": {
                        "at": {"kind": "input"},
                        "picks": {"kind": "named", "value": [native(record)]}
                    }}
                }],
                "after": [],
                "resolved_in": {}
            }
        })
    };
    let mut value = cadmpeg_core::json!({
        "sections": sections,
        "cross": [],
        "guides": [],
        "shape": {},
        "output": {"body": {"kind": "solid"}},
        "native_options": {},
        "source_settings": {}
    });
    if let Some(start_rec) = start {
        value["start"] = point_json(start_rec);
    }
    if let Some(end_rec) = end {
        value["end"] = point_json(end_rec);
    }
    let op = json::from_value(cadmpeg_core::json!({
        "kind": "loft",
        "value": value
    }))
    .unwrap();
    feature("f3d:model:feature#loft-1", Some(scope_id), op)
}

fn profile_section(at: &str, picks: &[serde_json::Value]) -> serde_json::Value {
    cadmpeg_core::json!({
        "form": {
            "kind": "profile",
            "at": {"kind": at},
            "picks": {"kind": "named", "value": picks}
        }
    })
}

fn run_loft_resolve(
    mut ir: CadIr,
    scope_def: &ProductDefinitionId,
    records: &Records,
) -> (Loft, Vec<cadmpeg_ir::report::loss::LossNote>, Vec<Mark>) {
    let mut marks = Vec::new();
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        records,
        scope_def,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::Loft(loft) = ir
        .design
        .features
        .into_iter()
        .find(|f| f.id.as_str() == "f3d:model:feature#loft-1")
        .expect("loft feature")
        .definition
        .operation
    else {
        panic!("expected loft")
    };
    (*loft, losses, marks)
}

#[test]
fn square_face_to_smaller_square_resolves_face_and_preserves_section_order() {
    let base = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Loft, SCOPE);
    let sketch_section = cadmpeg_core::json!({
        "form": {
            "kind": "profile",
            "at": {"kind": "input"},
            "picks": {"kind": "named", "value": [{
                "target": {"kind": "sketch", "value": "f3d:model:sketch#small"},
                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [102]}}
            }]}
        }
    });
    let loft = loft_feature(
        &scope.id,
        None,
        &[profile_section("input", &[native(101)]), sketch_section],
        None,
    );
    let base_id = base.id.clone();
    let (ir, scope_def) = base_ir(
        vec![base, loft],
        Some((&base_id, cube_topology_with_slots())),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    // Face index 1 in cube_topology_with_slots() is the top face (slot 11, z = 10).
    records
        .design_face_operands
        .push(face_operand(101, 0, vec![11]));

    let (loft, losses, marks) = run_loft_resolve(ir, &scope_def, &records);
    assert!(losses.is_empty(), "unexpected losses: {losses:#?}");
    assert_eq!(loft.sections.len(), 2);

    let SectionForm::Profile(first) = &loft.sections[0].form else {
        panic!("expected profile")
    };
    let Picks::Named(first_picks) = &first.picks else {
        panic!("expected named")
    };
    assert_eq!(
        first_picks.as_slice()[0].resolved,
        Some(vec![EntityRef::Face(
            FaceId::mint("f3d:brep:entity#11").unwrap()
        )])
    );
    let witness = first_picks.as_slice()[0].witness.as_ref().unwrap();
    assert!(matches!(witness.surface, Some(InlineSurface::Plane(_))));
    assert_eq!(witness.curves.len(), 4);

    let SectionForm::Profile(second) = &loft.sections[1].form else {
        panic!("expected profile")
    };
    let Picks::Named(second_picks) = &second.picks else {
        panic!("expected named")
    };
    assert_eq!(
        second_picks.as_slice()[0].target,
        PickTarget::Sketch("f3d:model:sketch#small".try_into().unwrap())
    );
    assert_eq!(marks.len(), 1);
    assert_eq!(
        marks[0].field,
        "value.sections.0.form.picks.value.0.resolved"
    );
}

#[test]
fn selected_closed_edge_loop_on_body_orders_and_orients_edges() {
    let base = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Loft, SCOPE);
    // Top face loop edges in cube_topology_with_slots() are slots 24, 25, 26, 27
    // forming vertices 44->45, 45->46, 46->47, 47->44. Give them out of order.
    let loft = loft_feature(
        &scope.id,
        None,
        &[
            profile_section(
                "input",
                &[native(103), native(101), native(104), native(102)],
            ),
            profile_section("input", &[native(110)]),
        ],
        None,
    );
    let base_id = base.id.clone();
    let (ir, scope_def) = base_ir(
        vec![base, loft],
        Some((&base_id, cube_topology_with_slots())),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_edge_identity_operands.extend([
        edge_identity_operand(101, 24),
        edge_identity_operand(102, 25),
        edge_identity_operand(103, 26),
        edge_identity_operand(104, 27),
    ]);
    records
        .design_face_operands
        .push(face_operand(110, 1, vec![10]));

    let (loft, losses, _) = run_loft_resolve(ir, &scope_def, &records);
    assert!(losses.is_empty(), "unexpected losses: {losses:#?}");
    let SectionForm::Profile(selection) = &loft.sections[0].form else {
        panic!("expected profile")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named")
    };
    let ordered = picks.as_slice();
    assert_eq!(ordered.len(), 4);
    // Verify consecutive endpoints chain head-to-tail into a closed loop.
    for pair in ordered.windows(2) {
        let end = pair[0].witness.as_ref().unwrap().endpoints.unwrap()[1];
        let start = pair[1].witness.as_ref().unwrap().endpoints.unwrap()[0];
        assert_eq!(end, start, "loop disconnected between {pair:?}");
    }
    let last_end = ordered[3].witness.as_ref().unwrap().endpoints.unwrap()[1];
    let first_start = ordered[0].witness.as_ref().unwrap().endpoints.unwrap()[0];
    assert_eq!(last_end, first_start, "loop did not close");
    for pick in ordered {
        let w = pick.witness.as_ref().unwrap();
        assert!(w.direction.is_some());
        assert!(matches!(w.curves.as_slice(), [InlineCurve::Line(_)]));
    }
}

#[test]
fn terminal_body_vertex_resolves_to_vertex_and_world_position() {
    let base = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Loft, SCOPE);
    // Vertex index 6 (slot 46) in unit_cube is corner (10, 10, 10).
    let loft = loft_feature(
        &scope.id,
        None,
        &[profile_section("input", &[native(101)])],
        Some(121),
    );
    let base_id = base.id.clone();
    let (ir, scope_def) = base_ir(
        vec![base, loft],
        Some((&base_id, cube_topology_with_slots())),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records
        .design_face_operands
        .push(face_operand(101, 0, vec![10]));
    records
        .design_edge_treatment_vertex_operands
        .push(vertex_operand(121, Some(46)));

    let (loft, losses, marks) = run_loft_resolve(ir, &scope_def, &records);
    assert!(losses.is_empty(), "unexpected losses: {losses:#?}");
    let end = loft.end.expect("end point section");
    let expected = FinitePoint3::new(Point3::new(10.0, 10.0, 10.0)).unwrap();
    assert_eq!(end.point.resolved, Some(expected));
    let cadmpeg_ir::design::construction::InputReference::Picks(picks) =
        end.point.inputs[0].reference.as_ref().unwrap()
    else {
        panic!("expected picks")
    };
    let Picks::Named(members) = &picks.picks else {
        panic!("expected named")
    };
    assert_eq!(
        members.as_slice()[0].resolved,
        Some(vec![EntityRef::Vertex(
            VertexId::mint("f3d:brep:entity#46").unwrap()
        )])
    );
    assert_eq!(
        members.as_slice()[0].witness.as_ref().unwrap().point,
        Some(expected)
    );
    assert!(marks
        .iter()
        .any(|mark| mark.field == "value.end.point.resolved"));
}

#[test]
fn face_with_hole_stays_native_with_ambiguity_loss() {
    let base = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Loft, SCOPE);
    let loft = loft_feature(
        &scope.id,
        None,
        &[
            profile_section("input", &[native(101)]),
            profile_section("input", &[native(102)]),
        ],
        None,
    );
    let mut topo = cube_topology_with_slots();
    // Give face 11 (index 1) a second loop to model a face with an inner hole.
    let inner_loop = LoopId::mint("synthetic:cube:loop#hole").unwrap();
    topo.faces[1].loops = FaceLoops::Classified {
        outer: match &topo.faces[1].loops {
            FaceLoops::Classified { outer, .. } => outer.clone(),
            FaceLoops::Unspecified { loops } => loops[0].clone(),
            _ => panic!("unexpected branch"),
        },
        inner: vec![inner_loop],
    };
    let base_id = base.id.clone();
    let (ir, scope_def) = base_ir(vec![base, loft], Some((&base_id, topo)));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_face_operands.extend([
        face_operand(101, 0, vec![11]),
        face_operand(102, 1, vec![10]),
    ]);

    let (loft, losses, _) = run_loft_resolve(ir, &scope_def, &records);
    let SectionForm::Profile(first) = &loft.sections[0].form else {
        panic!("expected profile")
    };
    let Picks::Named(first_picks) = &first.picks else {
        panic!("expected named")
    };
    assert!(first_picks.as_slice()[0].resolved.is_none());
    let SectionForm::Profile(second) = &loft.sections[1].form else {
        panic!("expected profile")
    };
    let Picks::Named(second_picks) = &second.picks else {
        panic!("expected named")
    };
    assert!(second_picks.as_slice()[0].resolved.is_some());
    assert!(losses.iter().any(
        |loss| loss.code == F3dLossCode::FeatureLoftSectionAmbiguous.kind()
            && loss.message.contains("2 boundary loops")
    ));
}

#[test]
fn unresolved_later_state_and_ambiguous_selections_stay_native_with_named_reasons() {
    let f1 = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Loft, SCOPE);
    let loft = loft_feature(
        &scope.id,
        Some(130),
        &[
            profile_section("input", &[native(101)]),
            profile_section("input", &[native(102)]),
            profile_section("current", &[native(103)]),
            // Disconnected edges 20 and 22 (opposite sides of bottom face).
            profile_section("input", &[native(104), native(105)]),
        ],
        None,
    );
    let f3 = feature(
        "f3d:model:feature#extrude-2",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let f1_id = f1.id.clone();
    let f3_id = f3.id.clone();
    let (mut ir, scope_def) = base_ir(
        vec![f1, loft, f3],
        Some((&f1_id, cube_topology_with_slots())),
    );
    let mut later_topo = Topology::default();
    later_topo.faces.push(bare_face("f3d:brep:entity#99"));
    ir.design.evaluations.push(Evaluation {
        id: EvaluationId::mint("f3d:eval:evaluation#after-3").unwrap(),
        scope: scope_def.clone(),
        of: Evaluated::State(Position::After(Member::Feature(f3_id))),
        configuration: None,
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Evaluation(EvaluationId::mint("f3d:eval:evaluation#after-1").unwrap()),
            delta: StateDelta {
                records: later_topo,
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    });

    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_face_operands.extend([
        // 101 resolves only in later state (slot 99)
        face_operand(101, 0, vec![99]),
        // 102 resolves nowhere (slot 999)
        face_operand(102, 1, vec![999]),
        // 103 anchors at non-input state `current`
        face_operand(103, 2, vec![10]),
    ]);
    records.design_edge_identity_operands.extend([
        edge_identity_operand(104, 20),
        edge_identity_operand(105, 22),
    ]);
    records
        .design_edge_treatment_vertex_operands
        .push(vertex_operand(130, None));

    let (loft, losses, _) = run_loft_resolve(ir, &scope_def, &records);
    for section in &loft.sections {
        let SectionForm::Profile(selection) = &section.form else {
            panic!("expected profile")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("expected named")
        };
        assert!(picks.as_slice().iter().all(|pick| pick.resolved.is_none()));
    }
    assert!(loft.start.unwrap().point.resolved.is_none());

    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureLoftPointUnresolved.kind()));
    assert!(losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureLoftSectionUnresolved.kind()
            && loss.message.contains("later model state")
    }));
    assert!(losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureLoftSectionUnresolved.kind()
            && loss.message.contains("face slot 999 matches 0 faces")
    }));
    assert!(losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureLoftSectionUnresolved.kind()
            && loss.message.contains("non-input state")
    }));
    assert!(losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureLoftSectionAmbiguous.kind()
            && loss.message.contains("disconnected")
    }));
}

#[test]
fn a_section_without_a_stored_input_state_names_the_reason() {
    let extrude = |name: &str| {
        feature(
            &format!("f3d:model:feature#{name}"),
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        )
    };
    let scope = scope_at(DesignFeatureKind::Loft, SCOPE);
    let loft = loft_feature(
        &scope.id,
        None,
        &[
            profile_section("input", &[native(101)]),
            profile_section("input", &[native(102)]),
        ],
        None,
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records
        .design_face_operands
        .extend([face_operand(101, 0, vec![10]), face_operand(102, 1, vec![])]);
    let later = extrude("extrude-2");
    for stored in [Some((&later.id, cube_topology_with_slots())), None] {
        let of_later_item = stored.is_some();
        let (ir, scope_def) = base_ir(
            vec![extrude("extrude-1"), loft.clone(), later.clone()],
            stored,
        );
        let (loft, losses, _) = run_loft_resolve(ir, &scope_def, &records);
        for section in &loft.sections {
            let SectionForm::Profile(selection) = &section.form else {
                panic!("expected profile")
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("expected named")
            };
            assert!(picks.as_slice().iter().all(|pick| pick.resolved.is_none()));
        }
        for at in ["sections.0", "sections.1"] {
            let named = losses.iter().filter(|loss| {
                loss.code == F3dLossCode::FeatureLoftSectionUnresolved.kind()
                    && loss.message.contains(at)
                    && loss.message.contains("does not store the input state")
            });
            assert_eq!(named.count(), 1, "{at}, {of_later_item}: {losses:#?}");
        }
    }
}

#[test]
fn renaming_native_loft_selections_produces_identical_neutral_operands() {
    let run_with_records = |face_rec: u32, edge_recs: [u32; 4], vertex_rec: u32| {
        let base = feature(
            "f3d:model:feature#extrude-1",
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        );
        let scope = scope_at(DesignFeatureKind::Loft, SCOPE);
        let loft = loft_feature(
            &scope.id,
            None,
            &[
                profile_section("input", &[native(face_rec)]),
                profile_section(
                    "input",
                    &[
                        native(edge_recs[2]),
                        native(edge_recs[0]),
                        native(edge_recs[3]),
                        native(edge_recs[1]),
                    ],
                ),
            ],
            Some(vertex_rec),
        );
        let base_id = base.id.clone();
        let (ir, scope_def) = base_ir(
            vec![base, loft],
            Some((&base_id, cube_topology_with_slots())),
        );
        let mut records = Records::default();
        records.design_parameter_scopes.push(scope);
        records
            .design_face_operands
            .push(face_operand(face_rec, 0, vec![10]));
        records.design_edge_identity_operands.extend([
            edge_identity_operand(edge_recs[0], 24),
            edge_identity_operand(edge_recs[1], 25),
            edge_identity_operand(edge_recs[2], 26),
            edge_identity_operand(edge_recs[3], 27),
        ]);
        records
            .design_edge_treatment_vertex_operands
            .push(vertex_operand(vertex_rec, Some(44)));
        let (mut loft, losses, _) = run_loft_resolve(ir, &scope_def, &records);
        assert!(losses.is_empty(), "{losses:#?}");
        for section in &mut loft.sections {
            let SectionForm::Profile(selection) = &mut section.form else {
                continue;
            };
            if let Picks::Named(members) = &mut selection.picks {
                let mut picks = members.as_slice().to_vec();
                for pick in &mut picks {
                    pick.native = None;
                }
                *members = cadmpeg_ir::design::selection::Members::new(picks).unwrap();
            }
        }
        if let Some(end) = &mut loft.end {
            for input in &mut end.point.inputs {
                if let Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)) =
                    &mut input.reference
                {
                    if let Picks::Named(members) = &mut selection.picks {
                        let mut picks = members.as_slice().to_vec();
                        for pick in &mut picks {
                            pick.native = None;
                        }
                        *members = cadmpeg_ir::design::selection::Members::new(picks).unwrap();
                    }
                }
            }
        }
        loft
    };

    let first = run_with_records(101, [111, 112, 113, 114], 121);
    let renamed = run_with_records(501, [511, 512, 513, 514], 521);
    assert_eq!(first, renamed);
    // Sanity check unit vector witness orientation exists on edges.
    let SectionForm::Profile(edges) = &first.sections[1].form else {
        panic!("expected profile")
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("expected named")
    };
    assert_ne!(
        picks.as_slice()[0].witness.as_ref().unwrap().direction,
        Some(UnitVector3::Z_AXIS)
    );
}

/// The edges at each vertex.
fn adjacency_of(ends: &[[VertexId; 2]]) -> HashMap<&VertexId, Vec<usize>> {
    let mut adjacency = HashMap::<_, Vec<usize>>::new();
    for (index, edge) in ends.iter().enumerate() {
        for vertex in edge {
            adjacency.entry(vertex).or_default().push(index);
        }
    }
    adjacency
}

#[test]
fn the_first_branching_vertex_in_pick_order_is_named() {
    let vertex = |name: &str| VertexId::mint(format!("test:model:vertex#{name}")).unwrap();
    let edge = |start: &str, end: &str| [vertex(start), vertex(end)];
    let ends = [
        edge("a", "b"),
        edge("b", "c"),
        edge("b", "d"),
        edge("d", "e"),
        edge("d", "f"),
        edge("d", "g"),
    ];
    assert_eq!(
        super::super::first_branch(&ends, &adjacency_of(&ends)),
        Some((&vertex("b"), 3))
    );
    assert_eq!(
        super::super::first_branch(&ends[..2], &adjacency_of(&ends[..2])),
        None
    );
}
