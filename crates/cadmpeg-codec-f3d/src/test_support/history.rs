// SPDX-License-Identifier: Apache-2.0
//! Bound construction-history fixtures.

use crate::history_records::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalCoedge,
    AsmHistoricalCurveAxis, AsmHistoricalEdge, AsmHistoricalEntityDelta,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPoint, AsmHistoricalRelation,
    AsmHistoricalRowsDelta, AsmHistoricalTopology, AsmHistoricalTopologyDelta,
    AsmHistoricalTransition, AsmHistory, AsmPreamble, AsmStateSnapshot,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::BTreeMap;

/// State `state_id` of the history `parent`, with no record and no transition.
pub(crate) fn delta_state(
    id: String,
    parent: &str,
    state_id: i64,
    node_index: i64,
    next_ref: Option<i64>,
) -> AsmDeltaState {
    AsmDeltaState {
        id,
        parent: parent.into(),
        byte_offset: 0,
        state_id,
        version_flag: 1,
        state_flag: 0,
        previous_ref: None,
        next_ref,
        node_index,
        partner_ref: None,
        owner_ref: 0,
        bulletin_boards: Vec::new(),
        records: Vec::new(),
        transition: None,
    }
}

/// A sample of `edge` at `interior` with no sample box and no carrier.
pub(crate) fn edge_sample(
    edge: i64,
    interior: cadmpeg_ir::math::Point3,
    tangent: Option<cadmpeg_ir::math::Vector3>,
) -> crate::history_records::AsmHistoricalEdgeSample {
    crate::history_records::AsmHistoricalEdgeSample {
        edge,
        interior,
        tangent,
        bounds: None,
        carrier: None,
    }
}

pub(crate) type State = (
    AsmDeltaState,
    Option<AsmHistoricalTopology>,
    Vec<AsmEntityVersion>,
);

/// A state `state_id` with an empty topology whose header links to
/// `previous_state_id`.
pub(crate) fn linked_state(state_id: i64, previous_state_id: Option<i64>) -> State {
    (
        delta_state(
            format!("history:state#{state_id}"),
            "history",
            state_id,
            state_id,
            previous_state_id,
        ),
        Some(AsmHistoricalTopology::default()),
        Vec::new(),
    )
}

/// Compute transitions from fixture topologies and full record-version maps.
pub(crate) fn history(
    id: String,
    byte_offset: u64,
    preamble: Option<AsmPreamble>,
    budget_exceeded: bool,
    mut states: Vec<State>,
) -> AsmHistory {
    // A fixture without link metadata names its states from newest to oldest.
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

/// Recompute a fixture chain after changing one state's decode inputs.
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

/// Top 10, front 20, back 30 and bottom 40 of a box with vertices 1 to 8,
/// face 50 with no loop, and face 60 apart from the box on vertices 9 to 12.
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
        faces: vec![10, 20, 30, 40, 50, 60],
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

/// A face reference of recipe operand `operand` that names `faces` under
/// `token`.
pub(crate) fn recipe_operand_reference(
    operand: u64,
    token: &str,
    design_reference: i64,
    faces: &[i64],
) -> crate::records::dimensions::DesignRecipeReference {
    crate::records::dimensions::DesignRecipeReference {
        selector: 1,
        selector_offset: 0,
        token: token.into(),
        token_integer: 0,
        token_offset: 10,
        design_reference,
        design_reference_offset: 0,
        candidate_faces: faces
            .iter()
            .map(|face| cadmpeg_ir::ids::FaceId::mint(format!("f3d:brep:entity#{face}")).unwrap())
            .collect(),
        candidate_edges: Vec::new(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: Some(100 * operand),
    }
}

/// A bounded-face member 110 of group 100 in scope 42 with the given recipe
/// references and an empty counted program.
pub(crate) fn bounded_face_operand(
    references: Vec<crate::records::dimensions::DesignRecipeReference>,
) -> crate::records::topology::face::DesignFaceOperand {
    let mut operand: crate::records::topology::face::DesignFaceOperand =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:design-face-operand#110",
            "scope_record_index": 42,
            "scope_reference_ordinal": 1,
            "group_record_index": 100,
            "group_member_ordinal": 0,
            "record_index": 110,
            "byte_offset": 0,
            "class_tag": "310",
            "paired_byte_offset": 16,
            "paired_class_tag": "259",
            "recipe_record_index": 113,
            "recipe_record_byte_offset": 32,
            "recipe_id": "f3d:Design/BulkStream.dat:construction-recipe#113",
            "recipe_prefix_offset": 43,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_kind": "bounded_face",
            "recipe_program_offset": 0,
            "recipe_program": [0],
            "recipe_node_offsets": [],
            "recipe_nodes": [],
            "next_record_index": 114,
            "next_byte_offset": 160
        }))
        .unwrap();
    operand.recipe_references = references;
    operand
}

/// The ASM histories of `ir` with the bulletin boards and history records
/// that their BREP streams in the F3D archive `f3d` hold.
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

/// A planar face parallel to the XY sketch: its slot, its height, and its
/// loops as corner rings.
pub(crate) type PlaneFace = (i64, f64, Vec<Vec<(f64, f64)>>);

/// Faces whose edges all have straight carriers.
pub(crate) fn plane_faces(faces: &[PlaneFace]) -> AsmHistoricalTopology {
    plane_faces_from(faces, 10_000)
}

/// [`plane_faces`] with the slots of the other entities after `next`.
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
            .push(crate::history_records::AsmHistoricalPlane {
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

/// A history of two states: `before`, then `after`.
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
                state_id,
                None,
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

/// A parameter scope of `kind` that states the history states `current` and
/// `previous`.
pub(crate) fn history_scope(
    id: &str,
    kind: DesignFeatureKind,
    record_index: u32,
    current: Option<i64>,
    previous: Option<i64>,
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(id, kind, record_index);
    scope
        .try_edit(|draft| {
            draft.history_state_id = current;
            draft.previous_history_state_id = previous;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// A topology whose faces each have one loop over the listed edges.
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

/// The transition from state 1 that inserts the faces `inserted` and deletes
/// the edges `deleted_edges`.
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

/// A history `parent` whose state `index` has the topology `topologies[index]`
/// and follows the state before it. State ids are `{id_prefix}:state#{index}`.
pub(crate) fn history_of_topologies(
    id_prefix: &str,
    parent: &str,
    topologies: impl IntoIterator<Item = AsmHistoricalTopology>,
) -> AsmHistory {
    let states = (0..)
        .zip(topologies)
        .map(|(index, topology)| {
            (
                delta_state(
                    format!("{id_prefix}:state#{index}"),
                    parent,
                    index,
                    index,
                    (index > 0).then(|| index - 1),
                ),
                Some(topology),
                Vec::new(),
            )
        })
        .collect();
    history(parent.into(), 0, None, false, states)
}

/// A scope of `kind` between the history states `previous` and `current` whose
/// reference members are `members`.
pub(crate) fn referencing_history_scope(
    id: &str,
    kind: DesignFeatureKind,
    record_index: u32,
    current: i64,
    previous: i64,
    members: Vec<u32>,
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(id, kind, record_index);
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(current);
            draft.previous_history_state_id = Some(previous);
            let offsets = (0..members.len())
                .map(|ordinal| 14 + 11 * cadmpeg_core::decode::u64_from_index(ordinal))
                .collect();
            draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                members,
                offsets,
                "reference_members",
            )
            .unwrap();
            draft.reference_count_offset = *draft.reference_members.offsets().next().unwrap() - 5;
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}
