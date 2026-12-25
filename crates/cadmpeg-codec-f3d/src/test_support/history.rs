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

/// The wire form of a construction operand group of `members`, their offsets
/// eleven bytes apart.
pub(crate) fn operand_group_wire(
    id: &str,
    scope_record_index: u32,
    members: &[u32],
) -> serde_json::Value {
    let member_offsets: Vec<u64> = (0..u64::try_from(members.len()).unwrap())
        .map(|ordinal| ordinal * 11)
        .collect();
    cadmpeg_core::json!({
        "id": id,
        "byte_offset": 0,
        "class_tag": "261",
        "record_index": 43,
        "scope_record_index": scope_record_index,
        "scope_reference_ordinal": 0,
        "members": members,
        "member_offsets": member_offsets,
        "role": 68_719_476_736_u64,
        "role_offset": 0,
        "paired_byte_offset": 200,
        "paired_class_tag": "266",
        "frame": {
            "member_count_offset": 0,
            "opaque_index": 1,
            "opaque_index_offset": 18,
            "opaque_scalar": 0.0,
            "opaque_scalar_offset": 22,
            "trailing_flags": [],
            "trailing_record_indices": [],
            "trailing_record_offsets": [],
            "variant": false
        }
    })
}

/// A sample of `edge` at `interior` with no sample box and no carrier.
pub(crate) fn edge_sample(
    edge: i64,
    interior: cadmpeg_ir::math::Point3,
    tangent: Option<cadmpeg_ir::math::Vector3>,
) -> crate::history_records::AsmHistoricalEdgeSample {
    crate::history_records::AsmHistoricalEdgeSample::compact(edge, interior, tangent)
}

pub(crate) type State = (
    AsmDeltaState,
    Option<AsmHistoricalTopology>,
    Vec<AsmEntityVersion>,
);

/// Version-1 state `state_id` at node `state_id`, with no links, records or
/// transition.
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

/// A state `state_id` with an empty topology whose header links to
/// `previous_state_id`.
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

/// A version-neutral recipe reference that names `faces` under `token`, with
/// zero source offsets.
pub(crate) fn unlocated_recipe_reference(
    selector: i64,
    token: &str,
    design_reference: i64,
    faces: &[i64],
) -> crate::records::dimensions::DesignRecipeReference {
    crate::records::dimensions::DesignRecipeReference {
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
            .map(|face| crate::ids::brep_face_id(*face))
            .collect(),
        candidate_edges: Vec::new(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    }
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
        token_offset: 10,
        operand_offset: Some(100 * operand),
        ..unlocated_recipe_reference(1, token, design_reference, faces)
    }
}

/// A bounded-face member `record_index` of group `group_record_index` in scope
/// 42 with no recipe references and an empty counted program.
pub(crate) fn bounded_face_member(
    group_record_index: u32,
    record_index: u32,
    ordinal: u32,
) -> crate::records::topology::face::DesignFaceOperand {
    json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:Design/BulkStream.dat:design-face-operand#{record_index}"),
        "scope_record_index": 42,
        "scope_reference_ordinal": ordinal + 1,
        "group_record_index": group_record_index,
        "group_member_ordinal": ordinal,
        "record_index": record_index,
        "byte_offset": 0,
        "class_tag": "310",
        "paired_byte_offset": 16,
        "paired_class_tag": "259",
        "recipe_record_index": record_index + 3,
        "recipe_record_byte_offset": 32,
        "recipe_id": format!(
            "f3d:Design/BulkStream.dat:construction-recipe#{}",
            record_index + 3
        ),
        "recipe_prefix_offset": 43,
        "recipe_prefix_bytes": "",
        "recipe_references": [],
        "recipe_kind": "bounded_face",
        "recipe_program_offset": 0,
        "recipe_program": [0],
        "recipe_node_offsets": [],
        "recipe_nodes": [],
        "next_record_index": record_index + 4,
        "next_byte_offset": 160
    }))
    .unwrap()
}

/// A bounded-face member 110 of group 100 in scope 42 with the given recipe
/// references and an empty counted program.
pub(crate) fn bounded_face_operand(
    references: Vec<crate::records::dimensions::DesignRecipeReference>,
) -> crate::records::topology::face::DesignFaceOperand {
    let mut operand = bounded_face_member(100, 110, 0);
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

/// Face operand 21 of group 20 in scope 10, at `scope_reference_ordinal`, with
/// no recipe references.
pub(crate) fn face_operand_21(
    scope_reference_ordinal: u32,
    recipe_program: &[i64],
) -> crate::records::topology::face::DesignFaceOperand {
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

/// [`face_operand_21`] with four face references and three recipe nodes that
/// fan over the faces of a tetrahedron.
pub(crate) fn four_face_bounded_operand() -> crate::records::topology::face::DesignFaceOperand {
    let mut operand = face_operand_21(1, &[0, -1, 3]);
    for ordinal in 0..4 {
        let number = i64::try_from(ordinal).unwrap();
        operand
            .recipe_references
            .push(crate::records::dimensions::DesignRecipeReference {
                selector_offset: ordinal,
                token_offset: ordinal,
                design_reference_offset: ordinal,
                ..unlocated_recipe_reference(1, &format!("face{ordinal}"), number, &[100 + number])
            });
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
        operand
            .recipe_nodes
            .push(crate::records::topology::face::DesignFaceRecipeNode {
                byte_offset: 0,
                end_byte_offset: 12,
                program,
                recipe_structure: Some(structure),
            });
    }
    operand
}

/// [`four_face_bounded_operand`] with a standard recipe prefix.
pub(crate) fn standard_prefix_operand() -> crate::records::topology::face::DesignFaceOperand {
    let mut operand = four_face_bounded_operand();
    let mut prefix = vec![0; 10];
    for value in [1u32, 3, 4] {
        prefix.extend_from_slice(&value.to_le_bytes());
    }
    operand.recipe_prefix_bytes = prefix.into();
    operand
}

/// [`standard_prefix_operand`] where the third prefix operand names a face
/// that the topology does not hold: the nodes bind two of the three edges of
/// face 100.
pub(crate) fn changed_boundary_operand() -> crate::records::topology::face::DesignFaceOperand {
    let mut operand = standard_prefix_operand();
    operand.recipe_references[2].token = "gone".into();
    operand.recipe_references[2].candidate_faces.clear();
    operand
}

/// The tag group with which `face` carries the name `token` of `references`.
pub(crate) fn face_name_tag(
    face: i64,
    token: &str,
    references: &[i64],
) -> crate::history_records::AsmHistoricalPersistentSubentityTag {
    crate::history_records::AsmHistoricalPersistentSubentityTag {
        entity_kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind::Face,
        entity_ref: face,
        selector: 1,
        token: token.into(),
        token_integer: 0,
        discriminator: 0,
        design_references: references.to_vec().into(),
        ordinal: 0,
    }
}

/// A cylinder of the faces `cap`, `wall` and `opposite`, where edge 10 bounds
/// `cap` and edge 20 bounds `opposite`.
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

/// An edge operand of the scope with record index 10 without a recipe program.
pub(crate) fn edge_operand(
    stream: &str,
    record_index: u32,
) -> crate::records::topology::edge_identity::DesignEdgeOperand {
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
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}

/// Faces 100, 101 and so on over the vertices 1 to 4. Face `n` has loop
/// `n + 100`, whose three coedges count up from `n * 10` in the order of its
/// edges. No coedge has a radial neighbour.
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

/// The closed tetrahedron of faces 100 to 103 and edges 10 to 15.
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

/// The closed tetrahedron of [`tetrahedron_topology`] beside a second one of
/// faces 104 to 107 and edges 20 to 25.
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

/// Three faces that meet at vertex 40 only, at model point (40, 30, 0) mm.
pub(crate) fn three_faces_at_one_vertex() -> AsmHistoricalTopology {
    use crate::history_records::{AsmHistoricalCarrierBinding, AsmHistoricalPoint};
    use cadmpeg_ir::math::Point3;

    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let coedge = |coedge, owner_loop, edge| AsmHistoricalCoedge {
        coedge,
        owner_loop,
        edge,
        next: coedge,
        previous: coedge,
        radial_next: coedge,
    };
    let edge = |edge, start_vertex, end_vertex| AsmHistoricalEdge {
        edge,
        start_vertex,
        end_vertex,
    };
    AsmHistoricalTopology {
        faces: vec![10, 11, 12].into(),
        loops: vec![110, 111, 112].into(),
        coedges: (1000..1009).collect(),
        edges: (2000..2009).collect(),
        vertices: vec![40, 41, 42, 43, 44, 45, 46].into(),
        points: vec![50].into(),
        face_loops: vec![
            relation(10, vec![110]),
            relation(11, vec![111]),
            relation(12, vec![112]),
        ]
        .into(),
        loop_coedges: vec![
            relation(110, vec![1000, 1001, 1002]),
            relation(111, vec![1003, 1004, 1005]),
            relation(112, vec![1006, 1007, 1008]),
        ]
        .into(),
        coedge_topology: vec![
            coedge(1000, 110, 2000),
            coedge(1001, 110, 2001),
            coedge(1002, 110, 2002),
            coedge(1003, 111, 2003),
            coedge(1004, 111, 2004),
            coedge(1005, 111, 2005),
            coedge(1006, 112, 2006),
            coedge(1007, 112, 2007),
            coedge(1008, 112, 2008),
        ]
        .into(),
        edge_vertices: vec![
            edge(2000, 40, 41),
            edge(2001, 41, 42),
            edge(2002, 42, 40),
            edge(2003, 40, 43),
            edge(2004, 43, 44),
            edge(2005, 44, 40),
            edge(2006, 40, 45),
            edge(2007, 45, 46),
            edge(2008, 46, 40),
        ]
        .into(),
        vertex_points: vec![AsmHistoricalCarrierBinding {
            entity: 40,
            carrier: 50,
        }]
        .into(),
        point_positions: vec![AsmHistoricalPoint {
            point: 50,
            position: Point3::new(40.0, 30.0, 0.0),
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    }
}

/// Let `feature` leave the history state `state_id`.
pub(crate) fn set_history_state(feature: &mut DesignParameterScope, state_id: i64) {
    feature
        .try_edit(|draft| draft.history_state_id = Some(state_id))
        .unwrap();
}

/// The history `id`, whose state `state_id` holds
/// [`three_faces_at_one_vertex`]. The faces 10, 11 and 12 carry `names` under
/// the Design reference `reference`.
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

/// An authored timeline of the scopes at `records`, in that order.
pub(crate) fn authored_timeline(
    stream: &str,
    records: &[u64],
) -> crate::records::entity_header::DesignFeatureTimeline {
    crate::records::entity_header::DesignFeatureTimeline::try_new(
        crate::ids::native_design_feature_timeline_id_in_stream(stream, 0),
        crate::records::entity_header::DesignTimelineFrame::test_items(
            0,
            records
                .iter()
                .map(|&value| crate::records::identity::Located { value, offset: 0 })
                .collect(),
        ),
        crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
        std::num::NonZeroU64::new(1).unwrap(),
        0,
        std::num::NonZeroU64::new(1).unwrap(),
    )
    .unwrap()
}

/// A topology that holds `bodies`, each with no region.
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
