// SPDX-License-Identifier: Apache-2.0
//! Bound construction-history fixtures.

use crate::design::scope_histories::{HistoryDraft, ScopeHistories};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalCoedge,
    AsmHistoricalCurveAxis, AsmHistoricalEdge, AsmHistoricalEntityDelta,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPoint, AsmHistoricalRelation,
    AsmHistoricalRowsDelta, AsmHistoricalTopology, AsmHistoricalTopologyDelta,
    AsmHistoricalTransition, AsmHistory, AsmPreamble, AsmStateSnapshot,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupFrame,
    DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileOperandDraft,
};
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::BTreeMap;

pub(crate) fn sketch_profile_operand(record_index: u32) -> DesignSketchProfileOperand {
    DesignSketchProfileOperand::try_new(DesignSketchProfileOperandDraft {
        scope_reference_ordinal: 1,
        record_index,
        byte_offset: 2000,
        class_tag: "308".to_owned().try_into().unwrap(),
        asset_id: "00000000-0000-0000-0000-000000000001"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 2040,
        entity_id: "0_1".to_owned().try_into().unwrap(),
        entity_reference_offset: 2120,
        compact_tail_flags: None,
        region_selection: None,
        text_record_index: None,
        selection_unread: false,
        sketch_absent: false,
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: 2200,
    })
    .unwrap()
}

/// The stored form of `operand_group_draft` for a group at record 43 that
/// holds role `0x10`, with its members eleven bytes apart.
pub(crate) fn operand_group_wire(
    id: &str,
    scope_record_index: u32,
    members: &[u32],
) -> serde_json::Value {
    let members = crate::design::test_support::located_members(members, 0);
    let mut draft = crate::design::test_support::operand_group_draft(
        id.to_owned(),
        scope_record_index,
        43,
        members,
        DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X10),
    );
    draft.class_tag = "261".to_owned().try_into().unwrap();
    draft.paired_class_tag = "266".to_owned().try_into().unwrap();
    draft.paired_byte_offset = 200;
    json::to_value(DesignConstructionOperandGroup::try_from(draft).unwrap()).unwrap()
}

/// The stored form of `operand_group_frame`.
pub(crate) fn operand_group_frame_wire(
    member_count_offset: u64,
    opaque_index_offset: u64,
) -> serde_json::Value {
    json::to_value(
        DesignConstructionOperandGroupFrame::try_from(crate::test_support::operand_group_frame(
            member_count_offset,
            opaque_index_offset,
        ))
        .unwrap(),
    )
    .unwrap()
}

/// The stored form of a counted frame whose identity record is record 9.
pub(crate) fn counted_operand_group_frame_wire() -> serde_json::Value {
    cadmpeg_core::json!({
        "layout": "counted", "member_count_offset": 0,
        "identity_record_index": 9, "identity_record_offset": 0,
        "opaque_index": 1, "opaque_index_offset": 18,
        "opaque_scalar": 1.0, "opaque_scalar_offset": 22, "variant": false,
    })
}

/// `operand_group_wire` with the fields of `stated` in place of its own.
pub(crate) fn operand_group_with(
    id: &str,
    scope_record_index: u32,
    members: &[u32],
    stated: &serde_json::Value,
) -> serde_json::Value {
    let mut group = operand_group_wire(id, scope_record_index, members);
    if let (Some(group), Some(stated)) = (group.as_object_mut(), stated.as_object()) {
        group.extend(stated.clone());
    }
    group
}

pub(crate) fn edge_sample(
    edge: i64,
    interior: cadmpeg_ir::math::Point3,
    tangent: Option<cadmpeg_ir::math::Vector3>,
) -> cadmpeg_f3d_native::history_records::AsmHistoricalEdgeSample {
    cadmpeg_f3d_native::history_records::AsmHistoricalEdgeSample::compact(edge, interior, tangent)
}

pub(crate) type State = (
    AsmDeltaState,
    Option<AsmHistoricalTopology>,
    Vec<AsmEntityVersion>,
);

pub(crate) fn delta_state(id: String, parent: &str, state_id: i64) -> AsmDeltaState {
    AsmDeltaState {
        id,
        parent: parent.into(),
        byte_offset: 0,
        state_id,
        version_flag: 1,
        state_flag: 0,
        previous_ref: None,
        next_ref: None,
        node_index: state_id,
        partner_ref: None,
        owner_ref: 0,
        bulletin_boards: Vec::new(),
        records: Vec::new(),
        transition: None,
    }
}

pub(crate) fn linked_state(state_id: i64, previous_state_id: Option<i64>) -> State {
    (
        AsmDeltaState {
            next_ref: previous_state_id,
            ..delta_state(format!("history:state#{state_id}"), "history", state_id)
        },
        Some(AsmHistoricalTopology::default()),
        Vec::new(),
    )
}

pub(crate) fn history(
    id: String,
    byte_offset: u64,
    preamble: Option<AsmPreamble>,
    budget_exceeded: bool,
    mut states: Vec<State>,
) -> AsmHistory {
    if states.len() > 1 && states.iter().all(|s| s.0.next_ref.is_none()) {
        for index in 0..states.len() - 1 {
            states[index].0.next_ref = Some(states[index + 1].0.node_index);
        }
    }
    for index in 0..states.len() {
        if let Some(next) = states[index].0.next_ref {
            let node = states[index].0.node_index;
            if let Some(older) = states.iter_mut().find(|s| s.0.node_index == next) {
                older.0.previous_ref = Some(node);
            }
        }
    }
    let versions: Vec<BTreeMap<_, _>> = states
        .iter()
        .map(|(_, _, versions)| {
            versions
                .iter()
                .map(|row| (row.entity_ref, row.record_ref))
                .collect()
        })
        .collect();
    let bound = states.iter().all(|s| s.1.is_some());
    let transitions: Vec<_> = states
        .iter()
        .enumerate()
        .map(|(index, (state, _, _))| {
            if !bound {
                return None;
            }
            let snapshot = |index: usize| AsmStateSnapshot {
                state_id: states[index].0.state_id,
                topology: states[index].1.as_ref().unwrap(),
                versions: &versions[index],
            };
            let older = state.next_ref.map(|node| {
                let index = states.iter().position(|s| s.0.node_index == node).unwrap();
                snapshot(index)
            });
            Some(AsmHistoricalTransition::between(older, snapshot(index)).unwrap())
        })
        .collect();
    let states = states
        .into_iter()
        .zip(transitions)
        .map(|((mut state, _, _), transition)| {
            state.transition = transition;
            state
        })
        .collect();
    AsmHistory::new(id, byte_offset, preamble, budget_exceeded, states)
}

pub(crate) fn edit(
    target: &mut AsmHistory,
    ordinal: usize,
    change: impl FnOnce(&mut AsmHistoricalTopology, &mut Vec<AsmEntityVersion>),
) {
    let mut states: Vec<_> = target
        .states()
        .iter()
        .map(|state| {
            (
                state.clone(),
                target.topology(state).as_deref().cloned(),
                target.entity_versions(state),
            )
        })
        .collect();
    let (_, topology, versions) = &mut states[ordinal];
    change(topology.as_mut().unwrap(), versions);
    let scope = target.topology_scope;
    *target = history(
        target.id.clone(),
        target.byte_offset,
        target.preamble,
        target.binding_budget_exceeded,
        states,
    );
    target.topology_scope = scope;
}

pub(crate) fn box_topology() -> AsmHistoricalTopology {
    let faces: [(i64, [i64; 4]); 5] = [
        (10, [1, 2, 3, 4]),
        (20, [1, 2, 6, 5]),
        (30, [3, 4, 8, 7]),
        (40, [5, 6, 7, 8]),
        (60, [9, 10, 11, 12]),
    ];
    let mut topology = AsmHistoricalTopology {
        vertices: (1..=12).collect(),
        faces: vec![10, 20, 30, 40, 50, 60].into(),
        ..AsmHistoricalTopology::default()
    };
    for (face, vertices) in faces {
        let loop_ = face + 1;
        let mut coedges = Vec::new();
        for k in 0..4 {
            let offset = i64::try_from(k).unwrap();
            let (coedge, edge) = (face * 10 + offset, face * 100 + offset);
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge,
                owner_loop: loop_,
                edge,
                next: 0,
                previous: 0,
                radial_next: 0,
            });
            topology.edge_vertices.push(AsmHistoricalEdge {
                edge,
                start_vertex: vertices[k],
                end_vertex: vertices[(k + 1) % 4],
            });
            coedges.push(coedge);
        }
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: vec![loop_],
        });
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_,
            member_refs: coedges,
        });
    }
    topology.coedge_topology.sort_by_key(|row| row.coedge);
    topology.edge_vertices.sort_by_key(|row| row.edge);
    topology
}

pub(crate) fn unlocated_recipe_reference(
    selector: i64,
    token: &str,
    design_reference: i64,
    faces: &[i64],
) -> cadmpeg_f3d_native::records::dimensions::DesignRecipeReference {
    cadmpeg_f3d_native::records::dimensions::DesignRecipeReference {
        selector,
        selector_offset: 0,
        token: token.into(),
        token_integer: 0,
        discriminator: 0,
        token_offset: 0,
        design_reference,
        design_reference_offset: 0,
        candidate_faces: faces
            .iter()
            .map(|face| cadmpeg_f3d_native::ids::brep_face_id(*face))
            .collect(),
        candidate_edges: Vec::new(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    }
}

pub(crate) fn recipe_operand_reference(
    operand: u64,
    token: &str,
    design_reference: i64,
    faces: &[i64],
) -> cadmpeg_f3d_native::records::dimensions::DesignRecipeReference {
    cadmpeg_f3d_native::records::dimensions::DesignRecipeReference {
        token_offset: 10,
        operand_offset: Some(100 * operand),
        ..unlocated_recipe_reference(1, token, design_reference, faces)
    }
}

pub(crate) fn bounded_face_member(
    group_record_index: u32,
    record_index: u32,
    ordinal: u32,
) -> cadmpeg_f3d_native::records::topology::face::DesignFaceOperand {
    crate::design::test_support::bounded_face_operand_with(
        &format!("f3d:Design/BulkStream.dat:design-face-operand#{record_index}"),
        42,
        group_record_index,
        record_index,
        ordinal,
        &format!(
            "f3d:Design/BulkStream.dat:construction-recipe#{}",
            record_index + 3
        ),
        &cadmpeg_core::json!({}),
    )
}

pub(crate) fn bounded_face_operand(
    references: Vec<cadmpeg_f3d_native::records::dimensions::DesignRecipeReference>,
) -> cadmpeg_f3d_native::records::topology::face::DesignFaceOperand {
    let mut operand = bounded_face_member(100, 110, 0);
    operand.recipe_references = references;
    operand
}

pub(crate) fn with_state_children(f3d: &[u8], ir: &cadmpeg_ir::document::CadIr) -> Vec<AsmHistory> {
    let mut histories = crate::test_support::native_fixture::f3d_native(ir).asm_histories;
    crate::test_support::zip_fixture::with_scan(f3d, |scan| {
        crate::test_support::with_decode_context(|ctx| {
            crate::history::restore_state_children(ctx, scan, &mut histories)
                .expect("the archive holds the history streams");
        });
    });
    histories
}

pub(crate) type PlaneFace = (i64, f64, Vec<Vec<(f64, f64)>>);

pub(crate) fn plane_faces(faces: &[PlaneFace]) -> AsmHistoricalTopology {
    plane_faces_from(faces, 10_000)
}

pub(crate) fn plane_faces_from(faces: &[PlaneFace], mut next: i64) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology::default();
    let mut mint = || {
        next += 1;
        next
    };
    for (face, height, loops) in faces {
        let surface = mint();
        topology.faces.push(*face);
        topology.surfaces.push(surface);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: *face,
            carrier: surface,
        });
        topology
            .surface_planes
            .push(cadmpeg_f3d_native::history_records::AsmHistoricalPlane {
                surface,
                origin: Point3::new(0.0, 0.0, *height),
                normal: Vector3::new(0.0, 0.0, 1.0),
            });
        let mut face_loops = Vec::new();
        for ring in loops {
            let loop_ = mint();
            face_loops.push(loop_);
            topology.loops.push(loop_);
            let vertices: Vec<i64> = ring
                .iter()
                .map(|(u, v)| {
                    let (vertex, point) = (mint(), mint());
                    topology.vertices.push(vertex);
                    topology.points.push(point);
                    topology.vertex_points.push(AsmHistoricalCarrierBinding {
                        entity: vertex,
                        carrier: point,
                    });
                    topology.point_positions.push(AsmHistoricalPoint {
                        point,
                        position: Point3::new(*u, *v, *height),
                    });
                    vertex
                })
                .collect();
            let mut coedges = Vec::new();
            for k in 0..ring.len() {
                let (edge, coedge, curve) = (mint(), mint(), mint());
                let (start, end) = (ring[k], ring[(k + 1) % ring.len()]);
                topology.edges.push(edge);
                topology.coedges.push(coedge);
                topology.curves.push(curve);
                coedges.push(coedge);
                topology.coedge_topology.push(AsmHistoricalCoedge {
                    coedge,
                    owner_loop: loop_,
                    edge,
                    next: 0,
                    previous: 0,
                    radial_next: 0,
                });
                topology.edge_vertices.push(AsmHistoricalEdge {
                    edge,
                    start_vertex: vertices[k],
                    end_vertex: vertices[(k + 1) % ring.len()],
                });
                topology
                    .edge_curves
                    .push(AsmHistoricalOptionalCarrierBinding {
                        entity: edge,
                        carrier: Some(curve),
                    });
                topology.curve_axes.push(AsmHistoricalCurveAxis {
                    curve,
                    origin: Point3::new(start.0, start.1, *height),
                    direction: Vector3::new(end.0 - start.0, end.1 - start.1, 0.0),
                });
            }
            topology.loop_coedges.push(AsmHistoricalRelation {
                owner_ref: loop_,
                member_refs: coedges,
            });
        }
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: *face,
            member_refs: face_loops,
        });
    }
    topology
}

pub(crate) fn face_operand_21(
    scope_reference_ordinal: u32,
    recipe_program: &[i64],
) -> cadmpeg_f3d_native::records::topology::face::DesignFaceOperand {
    json::from_value(cadmpeg_core::json!({
        "id": "f3d:test:face-operand#21", "scope_record_index": 10,
        "scope_reference_ordinal": scope_reference_ordinal, "group_record_index": 20,
        "group_member_ordinal": 0, "record_index": 21, "byte_offset": 0,
        "class_tag": "282", "paired_byte_offset": 12, "paired_class_tag": "259",
        "recipe_record_index": 24, "recipe_record_byte_offset": 24,
        "recipe_id": "f3d:test:recipe#22", "recipe_prefix_offset": 35,
        "recipe_prefix_bytes": "", "recipe_references": [],
        "recipe_kind": "bounded_face", "recipe_program_offset": 0,
        "recipe_program": recipe_program, "recipe_node_offsets": [],
        "recipe_nodes": [], "next_record_index": 23, "next_byte_offset": 36
    }))
    .unwrap()
}

pub(crate) fn four_face_bounded_operand(
) -> cadmpeg_f3d_native::records::topology::face::DesignFaceOperand {
    let mut operand = face_operand_21(1, &[0, -1, 3]);
    for ordinal in 0..4 {
        let number = i64::try_from(ordinal).unwrap();
        operand.recipe_references.push(
            cadmpeg_f3d_native::records::dimensions::DesignRecipeReference {
                selector_offset: ordinal,
                token_offset: ordinal,
                design_reference_offset: ordinal,
                ..unlocated_recipe_reference(1, &format!("face{ordinal}"), number, &[100 + number])
            },
        );
    }
    for (other, fans) in [
        (1, [[0, 1, 3], [0, 1, 2]]),
        (2, [[0, 1, 2], [0, 2, 3]]),
        (3, [[0, 2, 3], [0, 1, 3]]),
    ] {
        let mut fields = vec![0, -1, other, -1, 2, -1];
        for fan in fans {
            fields.extend([3, fan[0], -1, fan[1], -1, fan[2], -1, 0, 0, -1]);
        }
        let structure = crate::test_support::with_decode_context(|ctx| {
            crate::design::decode::operands::recipe_structure::face_recipe_structure(ctx, &fields)
                .unwrap()
                .unwrap()
        });
        let mut program = vec![-1, -1, 2];
        program.extend(fields);
        operand.recipe_program.extend(&program);
        operand.recipe_nodes.push(
            cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeNode {
                byte_offset: 0,
                end_byte_offset: 12,
                program,
                recipe_structure: Some(structure),
            },
        );
    }
    operand
}

pub(crate) fn standard_prefix_operand(
) -> cadmpeg_f3d_native::records::topology::face::DesignFaceOperand {
    let mut operand = four_face_bounded_operand();
    let mut prefix = vec![0; 10];
    for value in [1u32, 3, 4] {
        prefix.extend_from_slice(&value.to_le_bytes());
    }
    operand.recipe_prefix_bytes = prefix.into();
    operand
}

pub(crate) fn changed_boundary_operand(
) -> cadmpeg_f3d_native::records::topology::face::DesignFaceOperand {
    let mut operand = standard_prefix_operand();
    operand.recipe_references[2].token = "gone".into();
    operand.recipe_references[2].candidate_faces.clear();
    operand
}

pub(crate) fn entity_name_tag(
    entity_kind: cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind,
    entity_ref: i64,
    token: &str,
    token_integer: u32,
    references: &[i64],
) -> cadmpeg_f3d_native::history_records::AsmHistoricalPersistentSubentityTag {
    cadmpeg_f3d_native::history_records::AsmHistoricalPersistentSubentityTag {
        entity_kind,
        entity_ref,
        selector: 1,
        token: token.into(),
        token_integer,
        discriminator: 0,
        design_references: references.to_vec().into(),
        ordinal: 0,
    }
}

pub(crate) fn face_name_tag(
    face: i64,
    token: &str,
    references: &[i64],
) -> cadmpeg_f3d_native::history_records::AsmHistoricalPersistentSubentityTag {
    entity_name_tag(
        cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind::Face,
        face,
        token,
        0,
        references,
    )
}

pub(crate) fn cylinder_topology(cap: i64, wall: i64, opposite: i64) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology {
        faces: vec![wall, opposite, cap].into(),
        edges: vec![10, 20].into(),
        vertices: vec![1, 2].into(),
        edge_vertices: [(10, 1), (20, 2)]
            .into_iter()
            .map(|(edge, vertex)| AsmHistoricalEdge {
                edge,
                start_vertex: vertex,
                end_vertex: vertex,
            })
            .collect(),
        ..Default::default()
    };
    for (face, loops) in [
        (wall, vec![100, 200]),
        (opposite, vec![300]),
        (cap, vec![400]),
    ] {
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: loops,
        });
    }
    for (loop_, edge, radial_next) in [
        (100, 10, 400),
        (200, 20, 300),
        (300, 20, 200),
        (400, 10, 100),
    ] {
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_,
            member_refs: vec![loop_],
        });
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge: loop_,
            owner_loop: loop_,
            edge,
            next: loop_,
            previous: loop_,
            radial_next,
        });
    }
    topology
}

pub(crate) fn cut_history(
    before: AsmHistoricalTopology,
    after: AsmHistoricalTopology,
) -> AsmHistory {
    let state = |state_id: i64, topology| {
        (
            delta_state(
                format!("synthetic:test:state#{state_id}"),
                "synthetic:test:history",
                state_id,
            ),
            Some(topology),
            Vec::new(),
        )
    };
    history(
        "synthetic:test:history".into(),
        0,
        None,
        false,
        vec![state(2, after), state(1, before)],
    )
}

pub(crate) fn history_scope(
    id: &str,
    kind: DesignFeatureKind,
    record_index: u32,
    current: Option<i64>,
    previous: Option<i64>,
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(id, kind, record_index).unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = current;
            draft.previous_history_state_id = previous;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// The component whose bodies the context GUID `context` selects in `blob`.
pub(crate) fn component_context(
    stream: &str,
    context: &str,
    blob: &str,
) -> cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace {
    cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace {
        id: format!("{stream}:component-naming-space#{blob}"),
        byte_offset: 0,
        component_record_index: 50,
        context_uuid: context.to_owned().try_into().unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: Some(
            cadmpeg_f3d_native::records::recipes::DesignComponentBodyContext {
                definition_record_index: 51,
                uuid: context.to_owned().try_into().unwrap(),
                uuid_offset: 0,
                blob_names: vec![blob.to_owned()],
            },
        ),
    }
}

/// An edge operand of the scope with record index 10 without a recipe program.
pub(crate) fn edge_operand(
    stream: &str,
    record_index: u32,
) -> cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand {
    json::from_value(cadmpeg_core::json!({
        "id": format!("{stream}:design-edge-operand#{record_index}"),
        "scope_record_index": 10, "scope_reference_ordinal": 0,
        "record_index": record_index, "byte_offset": 0, "class_tag": "297",
        "paired_byte_offset": 16, "paired_class_tag": "259",
        "recipe_record_index": record_index + 3, "recipe_record_byte_offset": 32,
        "recipe_id": format!("{stream}:construction-recipe#{}", record_index + 3),
        "recipe_prefix_offset": 43, "recipe_prefix_bytes": "",
        "recipe_references": [], "recipe_program_offset": 0, "recipe_program": [],
        "changed_boundary_edge_slots": [], "deleted_boundary_edge_slots": [],
        "next_record_index": record_index + 4, "next_byte_offset": 160
    }))
    .unwrap()
}

pub(crate) fn single_loop_faces(boundaries: &[(i64, &[i64])]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology::default();
    for &(face, edges) in boundaries {
        let loop_slot = 1_000 + face;
        topology.faces.push(face);
        topology.surfaces.push(100 + face);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: 100 + face,
        });
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: vec![loop_slot],
        });
        let coedges = edges
            .iter()
            .map(|edge| 10_000 * face + edge)
            .collect::<Vec<_>>();
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_slot,
            member_refs: coedges.clone(),
        });
        for (coedge, edge) in coedges.into_iter().zip(edges) {
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge,
                owner_loop: loop_slot,
                edge: *edge,
                next: coedge,
                previous: coedge,
                radial_next: coedge,
            });
        }
    }
    topology
}

pub(crate) fn face_edge_transition(
    inserted: &[i64],
    deleted_edges: &[i64],
) -> AsmHistoricalTransition {
    AsmHistoricalTransition {
        geometry_unchanged: false,
        previous_state_id: Some(1),
        records: AsmHistoricalEntityDelta::default(),
        topology: AsmHistoricalTopologyDelta {
            faces: AsmHistoricalEntityDelta {
                inserted: inserted.to_vec(),
                ..AsmHistoricalEntityDelta::default()
            },
            edges: AsmHistoricalEntityDelta {
                deleted: deleted_edges.to_vec(),
                ..AsmHistoricalEntityDelta::default()
            },
            ..AsmHistoricalTopologyDelta::default()
        },
        record_revisions: Vec::new(),
        rows: AsmHistoricalRowsDelta::default(),
    }
}

pub(crate) fn history_of_topologies(
    id_prefix: &str,
    parent: &str,
    topologies: impl IntoIterator<Item = AsmHistoricalTopology>,
) -> AsmHistory {
    let states = (0..)
        .zip(topologies)
        .map(|(index, topology)| {
            (
                AsmDeltaState {
                    next_ref: (index > 0).then(|| index - 1),
                    ..delta_state(format!("{id_prefix}:state#{index}"), parent, index)
                },
                Some(topology),
                Vec::new(),
            )
        })
        .collect();
    history(parent.into(), 0, None, false, states)
}

pub(crate) fn referencing_history_scope(
    id: &str,
    kind: DesignFeatureKind,
    record_index: u32,
    current: i64,
    previous: i64,
    members: Vec<u32>,
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(id, kind, record_index).unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(current);
            draft.previous_history_state_id = Some(previous);
            let offsets = (0..members.len())
                .map(|ordinal| 14 + 11 * cadmpeg_core::decode::u64_from_index(ordinal))
                .collect();
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::from_columns(
                    members,
                    offsets,
                    "reference_members",
                )
                .unwrap();
            draft.reference_count_offset = *draft.reference_members.offsets().next().unwrap() - 5;
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}

pub(crate) fn triangle_face_topology(
    edge_vertices: &[(i64, i64, i64)],
    faces: &[[i64; 3]],
) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology {
        faces: (100..).take(faces.len()).collect(),
        edges: edge_vertices.iter().map(|&(edge, _, _)| edge).collect(),
        vertices: vec![1, 2, 3, 4].into(),
        edge_vertices: edge_vertices
            .iter()
            .map(|&(edge, start_vertex, end_vertex)| AsmHistoricalEdge {
                edge,
                start_vertex,
                end_vertex,
            })
            .collect(),
        ..Default::default()
    };
    for (ordinal, &edges) in faces.iter().enumerate() {
        let face = 100 + i64::try_from(ordinal).unwrap();
        let loop_ = face + 100;
        let first = face * 10;
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: vec![loop_],
        });
        let coedges: Vec<_> = (first..first + 3).collect();
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_,
            member_refs: coedges.clone(),
        });
        for (position, edge) in edges.into_iter().enumerate() {
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge: coedges[position],
                owner_loop: loop_,
                edge,
                next: coedges[(position + 1) % 3],
                previous: coedges[(position + 2) % 3],
                radial_next: 0,
            });
        }
    }
    topology
}

pub(crate) fn tetrahedron_topology() -> AsmHistoricalTopology {
    triangle_face_topology(
        &[
            (10, 1, 2),
            (11, 2, 3),
            (12, 3, 1),
            (13, 1, 4),
            (14, 4, 2),
            (15, 3, 4),
        ],
        &[[10, 11, 12], [10, 13, 14], [11, 14, 15], [12, 15, 13]],
    )
}

pub(crate) fn two_tetrahedra_topology() -> AsmHistoricalTopology {
    let mut topology = triangle_face_topology(
        &[
            (10, 1, 2),
            (11, 2, 3),
            (12, 3, 1),
            (13, 1, 4),
            (14, 4, 2),
            (15, 3, 4),
            (20, 5, 6),
            (21, 6, 7),
            (22, 7, 5),
            (23, 5, 8),
            (24, 8, 6),
            (25, 7, 8),
        ],
        &[
            [10, 11, 12],
            [10, 13, 14],
            [11, 14, 15],
            [12, 15, 13],
            [20, 21, 22],
            [20, 23, 24],
            [21, 24, 25],
            [22, 25, 23],
        ],
    );
    topology.vertices.extend(5..=8);
    topology
}

pub(crate) type FaceLoopSpec<'a> = (i64, i64, &'a [(i64, i64)]);

pub(crate) fn topology_from_loops(
    face_loops: &[FaceLoopSpec<'_>],
    edge_vertices: &[(i64, i64, i64)],
    vertex_point: (i64, i64, cadmpeg_ir::math::Point3),
) -> AsmHistoricalTopology {
    use cadmpeg_f3d_native::history_records::{AsmHistoricalCarrierBinding, AsmHistoricalPoint};

    let mut coedges = Vec::new();
    let mut coedge_topology = Vec::new();
    let mut loop_coedges = Vec::new();
    for &(_, loop_id, entries) in face_loops {
        let mut loop_members = Vec::new();
        for &(coedge_id, edge_id) in entries {
            coedges.push(coedge_id);
            loop_members.push(coedge_id);
            coedge_topology.push(AsmHistoricalCoedge {
                coedge: coedge_id,
                owner_loop: loop_id,
                edge: edge_id,
                next: coedge_id,
                previous: coedge_id,
                radial_next: coedge_id,
            });
        }
        loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_id,
            member_refs: loop_members,
        });
    }
    let mut vertices = Vec::new();
    for &(_, start, end) in edge_vertices {
        for vertex in [start, end] {
            if !vertices.contains(&vertex) {
                vertices.push(vertex);
            }
        }
    }
    AsmHistoricalTopology {
        faces: face_loops.iter().map(|&(f, ..)| f).collect(),
        loops: face_loops.iter().map(|&(_, l, _)| l).collect(),
        coedges: coedges.into(),
        edges: edge_vertices.iter().map(|&(e, ..)| e).collect(),
        vertices: vertices.into(),
        points: vec![vertex_point.1].into(),
        face_loops: face_loops
            .iter()
            .map(|&(face, loop_id, _)| AsmHistoricalRelation {
                owner_ref: face,
                member_refs: vec![loop_id],
            })
            .collect(),
        loop_coedges: loop_coedges.into(),
        coedge_topology: coedge_topology.into(),
        edge_vertices: edge_vertices
            .iter()
            .map(|&(edge, start_vertex, end_vertex)| AsmHistoricalEdge {
                edge,
                start_vertex,
                end_vertex,
            })
            .collect(),
        vertex_points: vec![AsmHistoricalCarrierBinding {
            entity: vertex_point.0,
            carrier: vertex_point.1,
        }]
        .into(),
        point_positions: vec![AsmHistoricalPoint {
            point: vertex_point.1,
            position: vertex_point.2,
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    }
}

pub(crate) fn three_faces_at_one_vertex() -> AsmHistoricalTopology {
    topology_from_loops(
        &[
            (10, 110, &[(1000, 2000), (1001, 2001), (1002, 2002)]),
            (11, 111, &[(1003, 2003), (1004, 2004), (1005, 2005)]),
            (12, 112, &[(1006, 2006), (1007, 2007), (1008, 2008)]),
        ],
        &[
            (2000, 40, 41),
            (2001, 41, 42),
            (2002, 42, 40),
            (2003, 40, 43),
            (2004, 43, 44),
            (2005, 44, 40),
            (2006, 40, 45),
            (2007, 45, 46),
            (2008, 46, 40),
        ],
        (40, 50, cadmpeg_ir::math::Point3::new(40.0, 30.0, 0.0)),
    )
}

pub(crate) fn set_history_state(feature: &mut DesignParameterScope, state_id: i64) {
    feature
        .try_edit(|draft| draft.history_state_id = Some(state_id))
        .unwrap();
}

pub(crate) fn three_face_history(
    id: &str,
    state_id: i64,
    names: [&str; 3],
    reference: i64,
) -> AsmHistory {
    let mut topology = three_faces_at_one_vertex();
    topology.persistent_subentity_tags = [10, 11, 12]
        .into_iter()
        .zip(names)
        .map(|(face, name)| face_name_tag(face, name, &[reference]))
        .collect();
    let state = AsmDeltaState {
        node_index: 0,
        ..delta_state(format!("{id}:state#{state_id}"), id, state_id)
    };
    history(
        id.into(),
        0,
        None,
        false,
        vec![(state, Some(topology), Vec::new())],
    )
}

pub(crate) fn authored_timeline(
    stream: &str,
    records: &[u64],
) -> cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline {
    crate::design::test_support::timeline_with(stream, 0, 1, 0, 1, records)
}

pub(crate) fn bodies_topology(bodies: &[i64]) -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        bodies: bodies.to_vec().into(),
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

/// A history of the states `prev_id` and `state_id` in that order.
pub(crate) fn state_pair(id: &str, state_id: i64, prev_id: i64) -> AsmHistory {
    history(
        id.into(),
        0,
        None,
        false,
        vec![
            (
                cadmpeg_f3d_native::history_records::AsmDeltaState {
                    id: format!("{id}:state#{prev_id}"),
                    parent: id.into(),
                    byte_offset: 0,
                    state_id: prev_id,
                    version_flag: 1,
                    state_flag: 0,
                    previous_ref: None,
                    next_ref: None,
                    node_index: 0,
                    partner_ref: None,
                    owner_ref: 0,
                    bulletin_boards: Vec::new(),
                    records: Vec::new(),
                    transition: None,
                },
                None,
                Vec::new(),
            ),
            (
                cadmpeg_f3d_native::history_records::AsmDeltaState {
                    id: format!("{id}:state#{state_id}"),
                    parent: id.into(),
                    byte_offset: 100,
                    state_id,
                    version_flag: 1,
                    state_flag: 0,
                    previous_ref: Some(0),
                    next_ref: Some(0),
                    node_index: 1,
                    partner_ref: None,
                    owner_ref: 0,
                    bulletin_boards: Vec::new(),
                    records: Vec::new(),
                    transition: None,
                },
                None,
                Vec::new(),
            ),
        ],
    )
}

/// The test operand and topology of a body copied with all its face names.
pub(crate) fn copied_body() -> (
    cadmpeg_f3d_native::records::topology::face::DesignFaceOperand,
    AsmHistoricalTopology,
) {
    let mut topology = two_tetrahedra_topology();
    let names = (0..4).map(|face| face_name_tag(100 + face, "copied", &[face, 9]));
    let copies = (0..4).map(|face| face_name_tag(104 + face, "copied", &[face]));
    topology.persistent_subentity_tags = names.chain(copies).collect();
    let mut operand = standard_prefix_operand();
    operand.recipe_references = operand
        .recipe_references
        .into_iter()
        .flat_map(|mut reference| {
            reference.token = "copied".into();
            let mut second = reference.clone();
            second.design_reference = 9;
            [reference, second]
        })
        .collect();
    (operand, topology)
}

/// A draft that binds each scope to a history, by id.
pub(crate) fn drafted_histories(
    bindings: impl IntoIterator<Item = (String, String)>,
) -> HistoryDraft {
    let mut draft = HistoryDraft::default();
    for (scope, history) in bindings {
        draft.infer(scope, history);
    }
    draft
}

/// The settled histories of the same bindings.
pub(crate) fn settled_histories(
    bindings: impl IntoIterator<Item = (String, String)>,
) -> ScopeHistories {
    drafted_histories(bindings).settle(&[]).0
}
