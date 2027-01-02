// SPDX-License-Identifier: Apache-2.0
//! Face and edge changes, face boundary contexts, and edge recipe reference contexts.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::body_closures::stable_ref;
use super::topology_cache::TopologyQueryCache;
use super::topology_rows::surface_of_face;
use crate::design::face_resolve::effective_faces;
use cadmpeg_f3d_native::history_records::face_points::LazyFaceBoundaries;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalEntityDelta, AsmHistoricalTopology, AsmHistoricalTopologyDelta,
    AsmHistory,
};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub(super) fn fold_family_deltas<R: Default>(
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
    reverse: bool,
    select: impl Fn(&AsmHistoricalTopologyDelta) -> &AsmHistoricalEntityDelta,
    mut fold: impl FnMut(&mut R, &AsmHistoricalEntityDelta),
) -> Option<R> {
    let mut acc = R::default();
    let interval = history.interval(state, previous_state_id)?;
    if reverse {
        for transition in interval.transitions().rev() {
            fold(&mut acc, select(&transition.topology));
        }
    } else {
        for transition in interval.transitions() {
            fold(&mut acc, select(&transition.topology));
        }
    }
    Some(acc)
}

#[derive(Default)]
pub(super) struct FaceDeltaSummary {
    pub(super) updated: BTreeSet<i64>,
    pub(super) deleted: BTreeSet<i64>,
    pub(super) inserted: BTreeSet<i64>,
}

#[cfg(test)]
impl FaceDeltaSummary {
    pub(super) fn updated(updated: &BTreeSet<i64>) -> Self {
        Self {
            updated: updated.clone(),
            ..Self::default()
        }
    }
}

pub(super) fn face_delta_across_state_chain(
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
) -> Option<FaceDeltaSummary> {
    fold_family_deltas(
        history,
        state,
        previous_state_id,
        false,
        |delta| &delta.faces,
        |summary: &mut FaceDeltaSummary, faces| {
            summary.updated.extend(faces.updated.iter().copied());
            summary.deleted.extend(faces.deleted.iter().copied());
            summary.inserted.extend(faces.inserted.iter().copied());
        },
    )
}

pub(super) fn face_changes_across_state_chain(
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
) -> Option<FastSet<i64>> {
    fold_family_deltas(
        history,
        state,
        previous_state_id,
        false,
        |delta| &delta.faces,
        |changed: &mut FastSet<i64>, faces| {
            changed.extend(faces.deleted.iter().chain(&faces.updated).copied());
        },
    )
}

pub(super) fn leaves_face_unchanged<'a>(
    (history, state, previous_state_id): (&AsmHistory, &AsmDeltaState, i64),
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
    face: i64,
) -> bool {
    let changed = face_changes_across_state_chain(history, state, previous_state_id);
    if changed.is_none_or(|changed| changed.is_empty() || changed.contains(&face)) {
        return false;
    }
    let (surfaces, complete) = if let Some(shared) = topology_queries.shared_state_arc() {
        let surfaces = shared
            .face_surfaces(topology)
            .each(face)
            .map(|binding| binding.carrier)
            .collect::<FastSet<_>>();
        let mut edges = FastSet::default();
        let complete = shared.visit_complete_edges(topology, face, |edge| {
            edges.insert(edge);
            Some(())
        });
        if complete.is_none() {
            return false;
        }
        (surfaces, edges)
    } else {
        let surfaces = topology
            .face_surfaces
            .iter()
            .filter(|binding| binding.entity == face)
            .map(|binding| binding.carrier)
            .collect::<FastSet<_>>();
        let mut edges = FastSet::default();
        let complete = topology_queries
            .boundaries
            .get(
                topology,
                cadmpeg_f3d_native::history_records::face_points::FaceBoundaries::new,
            )
            .visit_complete_edges(face, |edge| {
                edges.insert(edge);
                Some(())
            });
        if complete.is_none() {
            return false;
        }
        (surfaces, edges)
    };
    let edges = complete;
    history
        .interval(state, previous_state_id)
        .is_some_and(|interval| {
            interval.transitions().all(|transition| {
                [
                    (&transition.topology.surfaces, &surfaces),
                    (&transition.topology.edges, &edges),
                ]
                .into_iter()
                .all(|(delta, held)| {
                    delta
                        .deleted
                        .iter()
                        .chain(&delta.updated)
                        .all(|slot| !held.contains(slot))
                })
            })
        })
}

pub(super) fn face_deletions_across_state_chain(
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
) -> Option<FastSet<i64>> {
    fold_family_deltas(
        history,
        state,
        previous_state_id,
        true,
        |delta| &delta.faces,
        |deleted: &mut FastSet<i64>, faces| {
            deleted.extend(faces.deleted.iter().copied());
            for face in &faces.inserted {
                deleted.remove(face);
            }
        },
    )
}

#[derive(Default)]
pub(super) struct FaceTurnover {
    pub(super) deleted: BTreeSet<i64>,
    pub(super) inserted: BTreeSet<i64>,
}

pub(super) fn face_turnover_across_state_chain(
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
) -> Option<FaceTurnover> {
    fold_family_deltas(
        history,
        state,
        previous_state_id,
        false,
        |delta| &delta.faces,
        |turnover: &mut FaceTurnover, faces| {
            turnover.deleted.extend(faces.deleted.iter().copied());
            turnover.inserted.extend(faces.inserted.iter().copied());
        },
    )
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct EdgeChanges {
    pub(super) deleted: FastSet<i64>,
    pub(super) updated: FastSet<i64>,
}

pub(super) fn edge_changes_across_state_chain(
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
) -> Option<EdgeChanges> {
    fold_family_deltas(
        history,
        state,
        previous_state_id,
        false,
        |delta| &delta.edges,
        |changes: &mut EdgeChanges, edges| {
            changes.deleted.extend(edges.deleted.iter().copied());
            changes.updated.extend(edges.updated.iter().copied());
        },
    )
}

pub(super) fn face_operand_support_candidates<'a>(
    candidates: &'a [cadmpeg_ir::ids::FaceId],
    first_reference: Option<&cadmpeg_f3d_native::records::dimensions::DesignRecipeReference>,
    recipe_reference: Option<i32>,
) -> std::borrow::Cow<'a, [cadmpeg_ir::ids::FaceId]> {
    let mut candidates = std::borrow::Cow::Borrowed(candidates);
    for face in first_reference
        .filter(|reference| Some(reference.design_reference) == recipe_reference.map(i64::from))
        .into_iter()
        .flat_map(effective_faces)
    {
        if !candidates.contains(face) {
            candidates.to_mut().push(face.clone());
        }
    }
    candidates
}

pub(super) fn fill_complete_face_edges(
    edges: &mut Vec<i64>,
    visit: impl FnOnce(&mut dyn FnMut(i64) -> Option<()>) -> Option<()>,
) -> Option<()> {
    edges.clear();
    visit(&mut |edge| {
        edges.push(edge);
        Some(())
    })?;
    edges.sort_unstable();
    edges.dedup();
    Some(())
}

pub(super) fn complete_face_boundary_edges<'a>(
    faces: &[cadmpeg_ir::ids::FaceId],
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Option<Vec<i64>> {
    let boundaries = topology_queries.boundaries.get(
        topology,
        cadmpeg_f3d_native::history_records::face_points::FaceBoundaries::new,
    );
    let mut edges = Vec::new();
    let mut face_edges = Vec::new();
    for face in faces.iter().filter_map(|face| stable_ref(face.as_str())) {
        fill_complete_face_edges(&mut face_edges, |push| {
            boundaries.visit_complete_edges(face, push)
        })?;
        edges.extend_from_slice(&face_edges);
    }
    edges.sort_unstable_by(Ord::cmp);
    edges.dedup();
    Some(edges)
}

pub(super) fn face_boundary_edges<'a>(
    faces: &[cadmpeg_ir::ids::FaceId],
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Vec<i64> {
    let boundaries = topology_queries.boundaries.get(
        topology,
        cadmpeg_f3d_native::history_records::face_points::FaceBoundaries::new,
    );
    let mut edges = Vec::new();
    for face in faces.iter().filter_map(|face| stable_ref(face.as_str())) {
        edges.extend(boundaries.stated_edges(face));
    }
    edges.sort_unstable_by(Ord::cmp);
    edges.dedup();
    edges
}

pub(super) fn collect_reference_edge_sets<'a>(
    reference_faces: &[Vec<cadmpeg_ir::ids::FaceId>],
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Vec<Vec<i64>> {
    let mut sets = Vec::new();
    for faces in reference_faces {
        let faces = super::selection::faces_in_topology(faces, topology);
        let edges = face_boundary_edges(&faces, topology, topology_queries);

        sets.push(edges);
    }
    sets
}

pub(super) fn face_boundary_contexts_for_slots<'a>(
    face_slots: &[i64],
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Vec<
    cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalFaceBoundaryContext,
> {
    let index = topology_queries
        .loops
        .get(topology, LazyFaceBoundaries::new);
    let edge_endpoints = topology_queries
        .endpoints
        .get(topology, super::topology_cache::endpoint_index);
    let mut contexts = Vec::new();
    'faces: for face_slot in face_slots {
        let Some(face_loops) = index.face_loops.sole(*face_slot) else {
            continue;
        };
        let mut loops = Vec::new();
        for loop_slot in &face_loops.member_refs {
            let Some(loop_coedges) = index.loop_coedges.sole(*loop_slot) else {
                continue 'faces;
            };
            let mut coedges = Vec::new();
            for coedge_slot in &loop_coedges.member_refs {
                let Some(coedge) = index.coedges.sole(*coedge_slot) else {
                    continue 'faces;
                };

                coedges.push(
                    cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalLoopCoedge {
                        coedge_slot: *coedge_slot,
                        edge_slot: coedge.edge,
                    },
                );
            }
            let boundary = historical_loop_boundary(coedges, index, edge_endpoints);

            loops.push(
                cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalFaceLoopContext {
                    loop_slot: *loop_slot,
                    boundary,
                },
            );
        }

        contexts.push(
            cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalFaceBoundaryContext {
                face_slot: *face_slot,
                loops,
            },
        );
    }
    contexts
}

pub(super) fn historical_loop_boundary(
    coedges: Vec<
        cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalLoopCoedge,
    >,
    index: &LazyFaceBoundaries,
    edge_endpoints: &super::topology_cache::EdgeEndpoints,
) -> cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalLoopBoundary {
    use cadmpeg_f3d_native::records::topology::historical_context::{
        DesignHistoricalLoopBoundary, DesignHistoricalLoopPoint, DesignHistoricalLoopPosition,
        DesignHistoricalLoopVertex,
    };
    let mut vertices = Vec::new();
    for (ordinal, coedge) in coedges.iter().enumerate() {
        let Some(previous) = ordinal
            .checked_sub(1)
            .and_then(|idx| coedges.get(idx))
            .or_else(|| coedges.last())
        else {
            return DesignHistoricalLoopBoundary::Coedges(coedges);
        };
        let previous = previous.edge_slot;

        let endpoints = |slot| edge_endpoints.get(&slot).copied().flatten();
        let (Some(previous), Some(current)) = (endpoints(previous), endpoints(coedge.edge_slot))
        else {
            return DesignHistoricalLoopBoundary::Coedges(coedges);
        };
        let mut shared = previous
            .into_iter()
            .filter(|vertex| current.contains(vertex));
        let Some(vertex_slot) = shared.next() else {
            return DesignHistoricalLoopBoundary::Coedges(coedges);
        };
        if shared.any(|vertex| vertex != vertex_slot) {
            return DesignHistoricalLoopBoundary::Coedges(coedges);
        }

        vertices.push(DesignHistoricalLoopVertex {
            coedge: coedge.clone(),
            vertex_slot,
        });
    }
    if vertices.is_empty() {
        return DesignHistoricalLoopBoundary::Coedges(coedges);
    }
    let mut points = Vec::new();
    for vertex in &vertices {
        let Some(binding) = index.vertices.points.sole(vertex.vertex_slot) else {
            return DesignHistoricalLoopBoundary::Vertices(vertices);
        };

        points.push(DesignHistoricalLoopPoint {
            vertex: vertex.clone(),
            point_slot: binding.carrier,
        });
    }
    let mut positions = Vec::new();
    for point in &points {
        let Some(row) = index.vertices.positions.sole(point.point_slot) else {
            return DesignHistoricalLoopBoundary::Points(points);
        };

        positions.push(DesignHistoricalLoopPosition {
            point: point.clone(),
            position: row.position,
        });
    }
    DesignHistoricalLoopBoundary::Positions(positions)
}

pub(super) fn preceding_support_face_slots_with(
    result_faces: &[cadmpeg_ir::ids::FaceId],
    result_topology: &AsmHistoricalTopology,
    preceding_topology: &AsmHistoricalTopology,
    preceding_state: Option<&super::state_index::StateIndex>,
) -> Vec<i64> {
    let mut support_faces = Vec::new();
    if let Some(state) = preceding_state {
        let surface_faces = state.surface_faces(preceding_topology);
        for result_face in result_faces {
            let Some(result_face) = stable_ref(result_face.as_str()) else {
                continue;
            };
            let Some(carrier) = surface_of_face(result_topology, result_face) else {
                continue;
            };
            if let [preceding_face] = surface_faces.faces_on(carrier) {
                if !support_faces.contains(preceding_face) {
                    support_faces.push(*preceding_face);
                }
            }
        }
        return support_faces;
    }
    preceding_support_face_slots(result_faces, result_topology, preceding_topology)
}

pub(super) fn preceding_support_face_slots(
    result_faces: &[cadmpeg_ir::ids::FaceId],
    result_topology: &AsmHistoricalTopology,
    preceding_topology: &AsmHistoricalTopology,
) -> Vec<i64> {
    let mut preceding_faces = FastSet::default();
    for face in &preceding_topology.faces {
        preceding_faces.insert(*face);
    }
    let mut support_faces = Vec::new();
    for result_face in result_faces {
        let Some(result_face) = stable_ref(result_face.as_str()) else {
            continue;
        };
        let Some(carrier) = surface_of_face(result_topology, result_face) else {
            continue;
        };
        let mut preceding_bindings = preceding_topology.face_surfaces.iter().filter(|binding| {
            binding.carrier == carrier && preceding_faces.contains(&binding.entity)
        });
        let Some(preceding_face) = preceding_bindings.next().map(|binding| binding.entity) else {
            continue;
        };
        if preceding_bindings.next().is_none() && !support_faces.contains(&preceding_face) {
            support_faces.push(preceding_face);
        }
    }
    support_faces
}

#[derive(Clone, Copy)]
pub(super) struct EdgeBoundaryContext<'a, 'b> {
    pub(super) state: &'a AsmDeltaState,
    pub(super) topology: &'a AsmHistoricalTopology,
    pub(super) boundary_edges: &'b [i64],
}

#[derive(Default)]
pub(crate) struct FaceBoundaryArena {
    pub(super) records: BTreeMap<
        String,
        cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary,
    >,
    pub(super) incomplete: FastSet<String>,
}

impl FaceBoundaryArena {
    pub(super) fn intern<'a>(
        &mut self,
        state: &AsmDeltaState,
        topology: &'a AsmHistoricalTopology,
        face_slots: &[i64],
        topology_queries: &mut TopologyQueryCache<'a>,
    ) -> Vec<String> {
        let mut ids = Vec::new();
        for face_slot in face_slots {
            let Some(id) = cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary::identity(
                &state.id,
                state.byte_offset,
                *face_slot,
            ) else {
                continue;
            };
            if self.incomplete.contains(&id) {
                continue;
            }
            if !self.records.contains_key(&id) {
                let Some(boundary) = face_boundary_contexts_for_slots(
                    std::slice::from_ref(face_slot),
                    topology,
                    topology_queries,
                )
                .pop() else {
                    self.incomplete.insert(id);
                    continue;
                };
                self.records.insert(
                    id.clone(),
                    cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary {
                        id: id.clone(),
                        parent: state.id.clone(),
                        face_slot: boundary.face_slot,
                        loops: boundary.loops,
                    },
                );
            }
            ids.push(id);
        }
        ids
    }

    pub(super) fn absorb(&mut self, other: Self) -> Vec<String> {
        self.incomplete.extend(other.incomplete);
        let mut added = Vec::new();
        for (id, boundary) in other.records {
            if let std::collections::btree_map::Entry::Vacant(entry) = self.records.entry(id) {
                added.push(entry.key().clone());
                entry.insert(boundary);
            }
        }
        added
    }

    pub(super) fn remove(&mut self, ids: &[String]) {
        for id in ids {
            self.records.remove(id);
        }
    }

    pub(crate) fn into_records(
        self,
    ) -> Vec<cadmpeg_f3d_native::records::topology::historical_context::AsmFaceBoundary> {
        self.records.into_values().collect()
    }
}

#[cfg(test)]
pub(super) fn edge_recipe_reference_context<'a>(
    reference_ordinal: u32,
    lane: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
    result: EdgeBoundaryContext<'a, '_>,
    preceding: EdgeBoundaryContext<'a, '_>,
    changed_edges: &HashSet<i64>,
    topology_queries: &mut TopologyQueryCache<'a>,
    face_boundaries: &mut FaceBoundaryArena,
) -> cadmpeg_f3d_native::records::topology::historical_context::DesignEdgeRecipeReferenceContext {
    edge_recipe_reference_context_by(
        reference_ordinal,
        (lane, super::recipe_index::NameReferences::Union),
        result,
        preceding,
        changed_edges,
        topology_queries,
        face_boundaries,
    )
}

pub(super) fn edge_recipe_reference_context_by<'a, S: std::hash::BuildHasher>(
    reference_ordinal: u32,
    (lane, names): (
        &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
        super::recipe_index::NameReferences,
    ),
    result: EdgeBoundaryContext<'a, '_>,
    preceding: EdgeBoundaryContext<'a, '_>,
    changed_edges: &HashSet<i64, S>,
    topology_queries: &mut TopologyQueryCache<'a>,
    face_boundaries: &mut FaceBoundaryArena,
) -> cadmpeg_f3d_native::records::topology::historical_context::DesignEdgeRecipeReferenceContext {
    let candidate_faces = super::recipe_index::reference_lane_faces_by(lane, names);
    let candidate_faces = candidate_faces.faces.as_slice();
    let face_slots = |faces: &[cadmpeg_ir::ids::FaceId]| {
        faces
            .iter()
            .filter_map(|face| stable_ref(face.as_str()))
            .collect::<Vec<_>>()
    };
    let result_faces = super::selection::faces_in_topology(candidate_faces, result.topology);
    let result_face_boundary_ids = face_boundaries.intern(
        result.state,
        result.topology,
        &face_slots(&result_faces),
        topology_queries,
    );
    let result_edges = face_boundary_edges(&result_faces, result.topology, topology_queries);
    let result_shared_edge_slots = result
        .boundary_edges
        .iter()
        .copied()
        .filter(|edge| result_edges.contains(edge))
        .collect::<Vec<_>>();
    let preceding_faces = super::selection::faces_in_topology(candidate_faces, preceding.topology);
    let preceding_face_boundary_ids = face_boundaries.intern(
        preceding.state,
        preceding.topology,
        &face_slots(&preceding_faces),
        topology_queries,
    );
    let preceding_support_face_slots = preceding_support_face_slots_with(
        &result_faces,
        result.topology,
        preceding.topology,
        topology_queries.shared_state(),
    );
    let preceding_support_face_boundary_ids = face_boundaries.intern(
        preceding.state,
        preceding.topology,
        &preceding_support_face_slots,
        topology_queries,
    );
    let preceding_edges =
        face_boundary_edges(&preceding_faces, preceding.topology, topology_queries);
    let shared_edge_slots = preceding
        .boundary_edges
        .iter()
        .copied()
        .filter(|edge| preceding_edges.contains(edge))
        .collect::<Vec<_>>();
    let changed_shared_edge_slots = shared_edge_slots
        .iter()
        .copied()
        .filter(|edge| changed_edges.contains(edge))
        .collect::<Vec<_>>();
    let mut support_edges = FastSet::default();
    for edge in preceding_support_face_boundary_ids
        .iter()
        .filter_map(|id| face_boundaries.records.get(id))
        .flat_map(|face| &face.loops)
        .flat_map(|face_loop| face_loop.boundary.coedges().map(|row| row.edge_slot))
    {
        support_edges.insert(edge);
    }
    let mut changed_reference_edge_slots = preceding_edges
        .iter()
        .copied()
        .chain(support_edges.iter().copied())
        .filter(|edge| changed_edges.contains(edge))
        .collect::<Vec<_>>();
    changed_reference_edge_slots.sort_unstable_by(Ord::cmp);
    changed_reference_edge_slots.dedup();
    cadmpeg_f3d_native::records::topology::historical_context::DesignEdgeRecipeReferenceContext {
        reference_ordinal,
        result_faces,
        result_face_boundary_ids,
        result_shared_edge_slots,
        preceding_faces,
        preceding_face_boundary_ids,
        preceding_support_face_slots,
        preceding_support_face_boundary_ids,
        shared_edge_slots,
        changed_shared_edge_slots,
        changed_reference_edge_slots,
    }
}

#[cfg(test)]
mod tests {
    use super::leaves_face_unchanged;
    use crate::history::topology_cache::TopologyQueryCache;
    use crate::test_support::history::{delta_state, history};
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
        AsmHistoricalTopologyDelta, AsmHistoricalTransition,
    };

    #[test]
    fn leaves_face_unchanged_is_false_when_a_coedge_row_is_missing() {
        let topology = AsmHistoricalTopology {
            faces: vec![1].into(),
            face_loops: vec![AsmHistoricalRelation {
                owner_ref: 1,
                member_refs: vec![10],
            }]
            .into(),
            loop_coedges: vec![AsmHistoricalRelation {
                owner_ref: 10,
                member_refs: vec![100, 101],
            }]
            .into(),
            coedge_topology: vec![AsmHistoricalCoedge {
                coedge: 100,
                owner_loop: 10,
                edge: 200,
                next: 101,
                previous: 101,
                radial_next: 100,
            }]
            .into(),
            ..Default::default()
        };
        let mut current = delta_state("h:state#2".into(), "h", 2);
        current.node_index = 0;
        let mut delta = AsmHistoricalTopologyDelta::default();
        delta.faces.updated.push(9);
        delta.edges.updated.push(201);
        current.transition = Some(AsmHistoricalTransition {
            geometry_unchanged: false,
            previous_state_id: Some(1),
            records: cadmpeg_f3d_native::history_records::AsmHistoricalEntityDelta::default(),
            topology: delta,
            record_revisions: Vec::new(),
            rows: cadmpeg_f3d_native::history_records::AsmHistoricalRowsDelta::default(),
        });
        let mut previous = delta_state("h:state#1".into(), "h", 1);
        previous.node_index = 1;
        let asm = history(
            "h".into(),
            0,
            None,
            false,
            vec![
                (current.clone(), None, Vec::new()),
                (previous, Some(topology.clone()), Vec::new()),
            ],
        );
        let mut cache = TopologyQueryCache::default();
        assert!(!leaves_face_unchanged(
            (&asm, &current, 1),
            &topology,
            &mut cache,
            1
        ));
    }
}
