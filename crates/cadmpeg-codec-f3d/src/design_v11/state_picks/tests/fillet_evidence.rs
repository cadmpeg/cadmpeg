// SPDX-License-Identifier: Apache-2.0

use super::*;

fn make_fillet_candidate_ir(
    seed_records: &[u32],
    chain: Option<bool>,
    selected: DesignGroupSelection,
    topology: Topology,
    extra_eval: Option<(&FeatureId, Topology)>,
    operand: Option<crate::records::topology::edge_identity::DesignEdgeOperand>,
) -> CadIr {
    let extrude_id = FeatureId::mint("f3d:model:feature#extrude-1").unwrap();
    let extrude = feature(
        extrude_id.as_str(),
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let other_id = FeatureId::mint("f3d:model:feature#extrude-2").unwrap();
    let other = feature(
        other_id.as_str(),
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let mut fillet_scope = scope_at(DesignFeatureKind::Fillet, SCOPE);
    fillet_scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let picks_json: Vec<_> = seed_records
        .iter()
        .map(|rec| {
            cadmpeg_core::json!({
                "target": {"kind": "native", "value": {}},
                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [rec]}}
            })
        })
        .collect();
    let edges_selection = if chain == Some(true)
        && !selected.slots.is_empty()
        && selected.slots.len() > selected.member_slots.len()
    {
        let together: Vec<_> = selected
                .slots
                .iter()
                .enumerate()
                .map(|(i, _)| {
                    cadmpeg_core::json!({
                        "target": {"kind": "native", "value": {}},
                        "witness": {"point": {"x": f64::from(u32::try_from(i).unwrap()), "y": 0.0, "z": 0.0}, "curves": []}
                    })
                })
                .collect();
        cadmpeg_core::json!({
            "at": {"kind": "input"},
            "picks": {
                "kind": "rule",
                "value": {
                    "terms": [{
                        "rule": {"kind": "explicit"},
                        "seeds": picks_json,
                        "propagation": {"kind": "connected", "value": {"continuity": {"kind": "g1"}}}
                    }],
                    "excluded": [],
                    "resolved": together
                }
            }
        })
    } else {
        cadmpeg_core::json!({
            "at": {"kind": "input"},
            "picks": {"kind": "named", "value": picks_json}
        })
    };
    let fillet = feature(
        "f3d:model:feature#fillet-1",
        Some(&fillet_scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "fillet",
            "value": {
                "sets": [{
                    "kind": "edges",
                    "edges": edges_selection,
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
    let (mut ir, scope_def) = base_ir(
        if extra_eval.is_some() {
            vec![other, extrude, fillet]
        } else {
            vec![extrude, fillet]
        },
        Some((&extrude_id, topology)),
    );
    if let Some((eval_feat, extra_topo)) = extra_eval {
        ir.design.evaluations.push(Evaluation {
            id: EvaluationId::mint("f3d:design:evaluation#other").unwrap(),
            scope: scope_def.clone(),
            configuration: None,
            of: Evaluated::State(Position::After(Member::Feature(eval_feat.clone()))),
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: StateBase::Empty {},
                delta: StateDelta {
                    records: extra_topo,
                    ..StateDelta::default()
                },
            }),
            native_ref: None,
        });
    }
    let mut grp = group(0, 200, seed_records, DesignOperandRole::BODIES_B);
    grp.selected = Some(selected);
    let mut records = Records::default();
    records.design_edge_operands.extend(operand);
    records.design_parameter_scopes.push(fillet_scope);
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
    for feat in &mut ir.design.features {
        feat.native_ref = None;
    }
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let written = json::to_string(&ir).unwrap();
    let round_tripped: CadIr = cadmpeg_core::serde_erase::from_json_str(&written).unwrap();
    let report = validate_neutral(&round_tripped).unwrap();
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "expected clean IR, got: {errors:#?}");
    round_tripped
}

#[test]
fn resolves_fillet_alias_propagation_and_structured_unresolved_evidence_with_round_trip() {
    use crate::records::topology::construction::{
        DesignMemberEvidence, DesignUnresolvedMember, DesignUnresolvedMemberReason,
    };
    use cadmpeg_ir::design::selection::{
        Continuity, PickResolution, Propagation, SelectionRule, UnresolvedPick,
        UnresolvedPickReason,
    };

    let cube_with_edges = |renames: &[(usize, &str)]| {
        let mut topo = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
        for &(index, new_id) in renames {
            let new_edge = EdgeId::mint(new_id).unwrap();
            let old_edge = topo.edges[index].id.clone();
            topo.edges[index].id = new_edge.clone();
            for coedge in &mut topo.coedges {
                if coedge.edge == old_edge {
                    coedge.edge = new_edge.clone();
                }
            }
        }
        topo
    };

    let make_fillet_ir = |seed_records: &[u32], chain, selected, topology, extra_eval| {
        make_fillet_candidate_ir(seed_records, chain, selected, topology, extra_eval, None)
    };

    // 1. Alias case: two operands selecting edge 20 -> single unique edge with PickResolution::Alias on member 1.
    let alias_topo = cube_with_edges(&[(0, "f3d:brep:entity#20")]);
    let alias_ir = make_fillet_ir(
        &[201, 202],
        None,
        DesignGroupSelection {
            entity: DesignGroupEntity::Edge,
            state_id: 1,
            member_slots: vec![Some(20), Some(20)],
            slots: vec![20],
            inferred: false,
            member_evidence: vec![None, Some(DesignMemberEvidence::Alias)],
        },
        alias_topo,
        None,
    );
    let FeatureOperation::Fillet(f) = &alias_ir.design.features[1].definition.operation else {
        panic!("fillet");
    };
    let FilletSet::Edges { edges, .. } = &f.sets[0] else {
        panic!("edges");
    };
    let Picks::Named(alias_picks) = &edges.picks else {
        panic!("named");
    };
    let e20 = EntityRef::Edge(EdgeId::mint("f3d:brep:entity#20").unwrap());
    assert_eq!(
        alias_picks.as_slice()[0].resolved.as_deref(),
        Some(&[e20.clone()][..])
    );
    assert_eq!(alias_picks.as_slice()[0].resolution, None);
    assert_eq!(
        alias_picks.as_slice()[1].resolved.as_deref(),
        Some(&[e20.clone()][..])
    );
    assert_eq!(
        alias_picks.as_slice()[1].resolution,
        Some(PickResolution::Alias)
    );

    // 2. Propagation case: explicit seed [20] -> tangent continuation [20, 21].
    let chain_topo = cube_with_edges(&[(0, "f3d:brep:entity#20"), (1, "f3d:brep:entity#21")]);
    let chain_ir = make_fillet_ir(
        &[201],
        Some(true),
        DesignGroupSelection {
            entity: DesignGroupEntity::Edge,
            state_id: 1,
            member_slots: vec![Some(20)],
            slots: vec![20, 21],
            inferred: false,
            member_evidence: Vec::new(),
        },
        chain_topo,
        None,
    );
    let FeatureOperation::Fillet(f) = &chain_ir.design.features[1].definition.operation else {
        panic!("fillet");
    };
    let FilletSet::Edges { edges, .. } = &f.sets[0] else {
        panic!("edges");
    };
    let Picks::Rule {
        terms,
        resolved: Some(resolved),
        ..
    } = &edges.picks
    else {
        panic!("rule");
    };
    assert_eq!(terms[0].rule, SelectionRule::Explicit);
    assert_eq!(
        terms[0].propagation,
        Some(Propagation::Connected {
            continuity: Some(Continuity::G1),
            angle: None,
            gap: None,
        })
    );
    let e21 = EntityRef::Edge(EdgeId::mint("f3d:brep:entity#21").unwrap());
    assert_eq!(
        terms[0].seeds.as_slice()[0].resolved.as_deref(),
        Some(&[e20.clone()][..])
    );
    assert_eq!(
        resolved.as_slice()[0].resolved.as_deref(),
        Some(&[e20.clone()][..])
    );
    assert_eq!(
        resolved.as_slice()[1].resolved.as_deref(),
        Some(&[e21.clone()][..])
    );

    // 3. Structured unresolved cases: Missing (NotFound), ConflictingIdentities, MultipleCandidates (group & B-rep), DifferentEvaluation (group & B-rep).
    let mixed_topo = cube_with_edges(&[
        (0, "f3d:brep:entity#20"),
        (1, "f3d:brep:entity#21"),
        (2, "f3d:brep:entity#22"),
        (3, "f3d:brep/a.smbh/brep:entity#30"),
        (4, "f3d:brep/b.smbh/brep:entity#30"),
    ]);
    let other_topo = cube_with_edges(&[(0, "f3d:brep:entity#40")]);
    let other_feat = FeatureId::mint("f3d:model:feature#extrude-2").unwrap();
    let mixed_ir = make_fillet_ir(
        &[201, 202, 203, 204, 205, 206],
        None,
        DesignGroupSelection {
            entity: DesignGroupEntity::Edge,
            state_id: 1,
            member_slots: vec![None, None, None, None, Some(30), Some(40)],
            slots: Vec::new(),
            inferred: false,
            member_evidence: vec![
                Some(DesignMemberEvidence::Unresolved(DesignUnresolvedMember {
                    reason: DesignUnresolvedMemberReason::NotFound,
                    candidate_slots: Vec::new(),
                })),
                Some(DesignMemberEvidence::Unresolved(DesignUnresolvedMember {
                    reason: DesignUnresolvedMemberReason::ConflictingIdentities,
                    candidate_slots: vec![20, 21],
                })),
                Some(DesignMemberEvidence::Unresolved(DesignUnresolvedMember {
                    reason: DesignUnresolvedMemberReason::MultipleCandidates,
                    candidate_slots: vec![21, 22],
                })),
                Some(DesignMemberEvidence::Unresolved(DesignUnresolvedMember {
                    reason: DesignUnresolvedMemberReason::DifferentEvaluation,
                    candidate_slots: Vec::new(),
                })),
                None,
                None,
            ],
        },
        mixed_topo,
        Some((&other_feat, other_topo)),
    );
    let FeatureOperation::Fillet(f) = &mixed_ir.design.features[2].definition.operation else {
        panic!("fillet");
    };
    let FilletSet::Edges { edges, .. } = &f.sets[0] else {
        panic!("edges");
    };
    let Picks::Named(mixed_picks) = &edges.picks else {
        panic!("named");
    };
    let e22 = EntityRef::Edge(EdgeId::mint("f3d:brep:entity#22").unwrap());
    let e30a = EntityRef::Edge(EdgeId::mint("f3d:brep/a.smbh/brep:entity#30").unwrap());
    let e30b = EntityRef::Edge(EdgeId::mint("f3d:brep/b.smbh/brep:entity#30").unwrap());
    assert_eq!(
        mixed_picks.as_slice()[0].resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::NotFound,
            candidates: None,
        }))
    );
    assert_eq!(
        mixed_picks.as_slice()[1].resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::ConflictingIdentities,
            candidates: Some(vec![e20, e21.clone()]),
        }))
    );
    assert_eq!(
        mixed_picks.as_slice()[2].resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::MultipleCandidates,
            candidates: Some(vec![e21, e22]),
        }))
    );
    assert_eq!(
        mixed_picks.as_slice()[3].resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::DifferentEvaluation,
            candidates: None,
        }))
    );
    assert_eq!(
        mixed_picks.as_slice()[4].resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::MultipleCandidates,
            candidates: Some(vec![e30a, e30b]),
        }))
    );
    assert_eq!(
        mixed_picks.as_slice()[5].resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::DifferentEvaluation,
            candidates: None,
        }))
    );
    assert!(mixed_picks
        .as_slice()
        .iter()
        .all(|pick| pick.resolved.is_none()));
}

#[test]
fn operand_slots_uses_resolved_edge_operand_unless_conflicting_identity() {
    use crate::records::topology::edge_identity::DesignEdgeOperand;
    use crate::records::topology::edge_recipe::{
        DesignEdgeRecipeStructure, DesignTopologyRecipeSide,
    };

    let make_edge = |record: u32| -> DesignEdgeOperand {
        let mut operand: DesignEdgeOperand = json::from_value(cadmpeg_core::json!({
            "id": format!("{STREAM}:design-edge-operand#{}", record * 10),
            "scope_record_index": SCOPE,
            "scope_reference_ordinal": 0,
            "record_index": record,
            "byte_offset": 0,
            "class_tag": "272",
            "paired_byte_offset": 16,
            "paired_class_tag": "259",
            "recipe_record_index": record + 3,
            "recipe_record_byte_offset": 32,
            "recipe_id": "f3d:test:recipe",
            "recipe_prefix_offset": 43,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_program_offset": 0,
            "recipe_program": [],
            "changed_boundary_edge_slots": [],
            "deleted_boundary_edge_slots": [],
            "next_record_index": record + 4,
            "next_byte_offset": 160,
            "transition_deleted_edge_slots": [42],
            "recipe_reference_contexts": [
                {
                    "reference_ordinal": 0,
                    "result_faces": [],
                    "result_shared_edge_slots": [],
                    "preceding_faces": ["f3d:brep:entity#10"],
                    "shared_edge_slots": [],
                    "changed_shared_edge_slots": [],
                    "changed_reference_edge_slots": [42, 99]
                },
                {
                    "reference_ordinal": 1,
                    "result_faces": [],
                    "result_shared_edge_slots": [],
                    "preceding_faces": ["f3d:brep:entity#11"],
                    "shared_edge_slots": [],
                    "changed_shared_edge_slots": [],
                    "changed_reference_edge_slots": [42, 100]
                }
            ]
        }))
        .unwrap();
        operand.recipe_structure = Some(DesignEdgeRecipeStructure {
            root: 2,
            sides: vec![
                DesignTopologyRecipeSide {
                    header_value: 1,
                    scalars: vec![0, 2],
                    payload_prefix: vec![0],
                    entries: Vec::new(),
                },
                DesignTopologyRecipeSide {
                    header_value: 1,
                    scalars: vec![0, 2],
                    payload_prefix: vec![0],
                    entries: Vec::new(),
                },
            ],
        });
        operand
    };

    let mut records = Records::default();
    records.design_edge_operands.push(make_edge(501));
    records.design_edge_operands.push(make_edge(502));
    let mut conflict = group(0, 500, &[502], DesignOperandRole::ROLE_0X5);
    conflict.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 1,
        slots: Vec::new(),
        member_slots: vec![None],
        inferred: false,
        member_evidence: vec![Some(
            crate::records::topology::construction::DesignMemberEvidence::Unresolved(
                crate::records::topology::construction::DesignUnresolvedMember {
                    reason: crate::records::topology::construction::DesignUnresolvedMemberReason::ConflictingIdentities,
                    candidate_slots: vec![42, 43],
                },
            ),
        )],
    });
    records.design_construction_operand_groups.push(conflict);
    let slots = super::super::OperandSlots::new(&records, &HashMap::new(), &mut Vec::new());
    let resolved = slots.resolve((STREAM, SCOPE, 501), super::super::ExpectedKind::Edge);
    assert!(matches!(
        resolved,
        Some((super::super::EntityKind::Edge, ref s, false)) if s == &[42]
    ));
    assert!(slots
        .resolve((STREAM, SCOPE, 502), super::super::ExpectedKind::Edge)
        .is_none());
}

/// The operand with the record index 501, whose edge 10 only the
/// side-neighbour reading selects.
pub(super) fn side_neighbor_operand() -> crate::records::topology::edge_identity::DesignEdgeOperand
{
    use crate::records::topology::edge_identity::DesignEdgeOperand;
    use crate::records::topology::edge_recipe::{
        DesignEdgeRecipeStructure, DesignTopologyRecipeSide,
    };

    let make_edge = |record: u32| -> DesignEdgeOperand {
        let mut operand: DesignEdgeOperand = json::from_value(cadmpeg_core::json!({
            "id": format!("{STREAM}:design-edge-operand#{}", record * 10),
            "scope_record_index": SCOPE,
            "scope_reference_ordinal": 0,
            "record_index": record,
            "byte_offset": 0,
            "class_tag": "272",
            "paired_byte_offset": 16,
            "paired_class_tag": "259",
            "recipe_record_index": record + 3,
            "recipe_record_byte_offset": 32,
            "recipe_id": "f3d:test:recipe",
            "recipe_prefix_offset": 43,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_program_offset": 0,
            "recipe_program": [],
            "changed_boundary_edge_slots": [],
            "deleted_boundary_edge_slots": [],
            "next_record_index": record + 4,
            "next_byte_offset": 160,
            "transition_deleted_edge_slots": [42],
            "recipe_reference_contexts": [
                {
                    "reference_ordinal": 0,
                    "result_faces": [],
                    "result_shared_edge_slots": [],
                    "preceding_faces": ["f3d:brep:entity#10"],
                    "shared_edge_slots": [],
                    "changed_shared_edge_slots": [],
                    "changed_reference_edge_slots": [42, 99]
                },
                {
                    "reference_ordinal": 1,
                    "result_faces": [],
                    "result_shared_edge_slots": [],
                    "preceding_faces": ["f3d:brep:entity#11"],
                    "shared_edge_slots": [],
                    "changed_shared_edge_slots": [],
                    "changed_reference_edge_slots": [42, 100]
                }
            ]
        }))
        .unwrap();
        operand.recipe_structure = Some(DesignEdgeRecipeStructure {
            root: 2,
            sides: vec![
                DesignTopologyRecipeSide {
                    header_value: 1,
                    scalars: vec![0, 2],
                    payload_prefix: vec![0],
                    entries: Vec::new(),
                },
                DesignTopologyRecipeSide {
                    header_value: 1,
                    scalars: vec![0, 2],
                    payload_prefix: vec![0],
                    entries: Vec::new(),
                },
            ],
        });
        operand
    };

    let mut operand = make_edge(501);
    operand.transition_deleted_edge_slots = vec![10, 11, 20];
    operand.recipe_reference_contexts = [&[10, 11, 20][..], &[10, 11][..], &[20][..]]
        .iter()
        .enumerate()
        .map(|(ordinal, edges)| {
            json::from_value(cadmpeg_core::json!({
                "reference_ordinal": ordinal,
                "result_faces": [], "result_shared_edge_slots": [],
                "preceding_faces": [format!("f3d:brep:entity#{}", 100 + ordinal)],
                "shared_edge_slots": edges, "changed_shared_edge_slots": edges,
                "changed_reference_edge_slots": edges
            }))
            .unwrap()
        })
        .collect();
    let mut structure = cadmpeg_core::json!({
        "root": 2,
        "sides": [
            {"field_count": 3, "header_value": 1, "scalars": [2, 0], "payload_prefix": [0], "payload_entry_count": 0, "entries": []},
            {"field_count": 3, "header_value": 1, "scalars": [0, 3], "payload_prefix": [0], "payload_entry_count": 0, "entries": []}
        ]
    });
    structure["sides"][0]["payload_entry_count"] = cadmpeg_core::json!(1);
    structure["sides"][0]["entries"] = cadmpeg_core::json!([{
        "selector": 1, "boundary_edge_count": 4,
        "topology_triplets": [
            {"outer": 1, "middle": 0, "vertex_ordinal": 0},
            {"outer": 1, "middle": 0, "vertex_ordinal": 0}
        ]
    }]);
    operand.recipe_structure = Some(json::from_value(structure).unwrap());
    operand.changed_boundary_edge_contexts = json::from_value(cadmpeg_core::json!([
        {"edge_slot": 10, "incident_loops": [{
            "face_slot": 100, "loop_slot": 200, "coedge_slot": 300,
            "coedge_ordinal": 0, "boundary_edge_count": 4,
            "next_edge_slot": 20, "previous_edge_slot": 30
        }]},
        {"edge_slot": 11, "incident_loops": [{
            "face_slot": 100, "loop_slot": 200, "coedge_slot": 301,
            "coedge_ordinal": 2, "boundary_edge_count": 4,
            "next_edge_slot": 40, "previous_edge_slot": 30
        }]}
    ]))
    .unwrap();
    operand
}

#[test]
fn operand_slots_marks_side_neighbor_inferred_and_charges_once() {
    let mut records = Records::default();
    records.design_edge_operands.push(side_neighbor_operand());
    let mut losses = Vec::new();
    for _ in 0..2 {
        let slots = super::super::OperandSlots::new(&records, &HashMap::new(), &mut losses);
        assert!(
            matches!(slots.resolve((STREAM, SCOPE, 501), super::super::ExpectedKind::Edge),
            Some((super::super::EntityKind::Edge, s, true)) if s == [10])
        );
    }
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0], crate::loss::F3dLossCode::HistoricalEdgeSelectionSideNeighborAssumed.note(
        format!("Operand {} selects the primary-side edge adjacent to the sole secondary-side shared edge on their common support face.", records.design_edge_operands[0].id)));
}

fn changed_reference_pick(
    changed: &[i64],
    deleted: &[i64],
    resolved: Option<i64>,
) -> cadmpeg_ir::design::selection::Picked {
    changed_reference_pick_by_reference(&[changed, changed], deleted, resolved)
}

fn changed_reference_pick_by_reference(
    changed: &[&[i64]],
    deleted: &[i64],
    resolved: Option<i64>,
) -> cadmpeg_ir::design::selection::Picked {
    let scalars = (2..=i64::try_from(changed.len()).unwrap()).collect::<Vec<_>>();
    let mut operand: crate::records::topology::edge_identity::DesignEdgeOperand = json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:edge-operand#201"),
        "scope_record_index": SCOPE, "scope_reference_ordinal": 0,
        "record_index": 201, "byte_offset": 0, "class_tag": "297",
        "paired_byte_offset": 16, "paired_class_tag": "259",
        "recipe_record_index": 204, "recipe_record_byte_offset": 32,
        "recipe_id": format!("{STREAM}:recipe#204"),
        "recipe_prefix_offset": 43, "recipe_prefix_bytes": "",
        "recipe_references": [], "recipe_program_offset": 0, "recipe_program": [],
        "recipe_structure": {"root": 2, "sides": [
            {"field_count": changed.len(), "header_value": 1, "scalars": scalars, "payload_prefix": [], "payload_entry_count": 0, "entries": []},
            {"field_count": 1, "header_value": 0, "scalars": [], "payload_prefix": [], "payload_entry_count": 0, "entries": []}
        ]},
        "recipe_reference_contexts": changed.iter().enumerate().map(|(ordinal, slots)| cadmpeg_core::json!({
            "reference_ordinal": ordinal, "result_faces": [], "preceding_faces": [],
            "result_shared_edge_slots": [], "shared_edge_slots": [],
            "changed_shared_edge_slots": [], "changed_reference_edge_slots": slots
        })).collect::<Vec<_>>(),
        "transition_deleted_edge_slots": deleted,
        "next_record_index": 205, "next_byte_offset": 160
    }))
    .unwrap();
    operand.resolved_edge_slot = resolved;
    let mut topology = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    for (index, slot) in [20, 21].iter().enumerate() {
        let old = topology.edges[index].id.clone();
        let new = EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
        topology.edges[index].id = new.clone();
        for coedge in &mut topology.coedges {
            if coedge.edge == old {
                coedge.edge = new.clone();
            }
        }
    }
    let ir = make_fillet_candidate_ir(
        &[201],
        None,
        DesignGroupSelection {
            entity: DesignGroupEntity::Edge,
            state_id: 1,
            member_slots: vec![resolved],
            slots: resolved.into_iter().collect(),
            inferred: false,
            member_evidence: vec![resolved.is_none().then_some(
                crate::records::topology::construction::DesignMemberEvidence::Unresolved(
                    crate::records::topology::construction::DesignUnresolvedMember {
                        reason: crate::records::topology::construction::DesignUnresolvedMemberReason::NotFound,
                        candidate_slots: Vec::new(),
                    }
                )
            )],
        },
        topology,
        None,
        Some(operand),
    );
    let FeatureOperation::Fillet(fillet) = &ir.design.features[1].definition.operation else {
        panic!("fillet")
    };
    let FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
        panic!("edges")
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("named")
    };
    picks.as_slice()[0].clone()
}

#[test]
fn changed_reference_pick_reports_two_input_edges() {
    use cadmpeg_ir::design::selection::{PickResolution, UnresolvedPick, UnresolvedPickReason};
    let pick = changed_reference_pick(&[21, 99, 20, 21, 22], &[20, 21, 99], None);
    assert!(pick.resolved.is_none());
    assert_eq!(
        pick.resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::MultipleCandidates,
            candidates: Some(
                [20, 21]
                    .map(|slot| EntityRef::Edge(
                        EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap()
                    ))
                    .to_vec()
            ),
        }))
    );
}

#[test]
fn changed_reference_pick_reports_edges_shared_by_any_two_of_three_references() {
    use cadmpeg_ir::design::selection::{PickResolution, UnresolvedPick, UnresolvedPickReason};
    let pick = changed_reference_pick_by_reference(&[&[20, 21], &[20], &[21]], &[20, 21], None);
    assert!(pick.resolved.is_none());
    assert_eq!(
        pick.resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::MultipleCandidates,
            candidates: Some(
                [20, 21]
                    .map(|slot| EntityRef::Edge(
                        EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap()
                    ))
                    .to_vec()
            ),
        }))
    );
}

#[test]
fn changed_reference_pick_without_candidates_stays_not_found() {
    use cadmpeg_ir::design::selection::{PickResolution, UnresolvedPick, UnresolvedPickReason};
    let pick = changed_reference_pick(&[], &[20, 21], None);
    assert!(pick.resolved.is_none());
    assert_eq!(
        pick.resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::NotFound,
            candidates: None,
        }))
    );
}

#[test]
fn changed_reference_pick_keeps_resolved_edge() {
    let pick = changed_reference_pick(&[20, 21], &[20, 21], Some(20));
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Edge(
            EdgeId::mint("f3d:brep:entity#20").unwrap()
        )])
    );
    assert!(pick.resolution.is_none());
}
