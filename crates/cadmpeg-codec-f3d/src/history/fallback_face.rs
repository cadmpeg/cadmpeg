// SPDX-License-Identifier: Apache-2.0
//! Check the faces that a candidate fallback selects for a bounded-face
//! recipe against the faces that the recipe's prefix operands name.
//!
//! The nodes of a bounded-face recipe name, by prefix-operand ordinal, faces
//! around the boundary of the recipe's face. For a recipe whose nodes have no
//! unique binding, the check takes the operands that its parsed nodes name,
//! or every prefix operand when no node parses, as naming such faces: a
//! fallback selection that shares no boundary vertex with the faces of one
//! such operand is withdrawn.

use std::collections::BTreeSet;

use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};

use cadmpeg_ir::report::loss::LossNote;

use super::body_closures::stable_ref;
use super::topology_cache::{endpoint_index, TopologyQueryCache, VertexBoundaryIndex};
use super::vertex_recipes::boundary_vertices_for_faces;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyRecipeSide;
use cadmpeg_f3d_native::records::topology::face::{
    prefix_operand_count, prefix_operand_ordinals, DesignFaceOperand,
};

#[derive(Debug, PartialEq)]
pub(super) enum LaneFit {
    Touches,
    Apart(usize),
    Unreadable,
}

pub(super) struct OperandLanes {
    lanes: Vec<(Vec<i64>, Option<FastSet<i64>>)>,
}

impl OperandLanes {
    pub(super) fn of<'a>(
        operand: &DesignFaceOperand,
        topology: &'a AsmHistoricalTopology,
        topology_queries: &mut TopologyQueryCache<'a>,
    ) -> Option<Self> {
        let ordinals = prefix_operand_ordinals(&operand.recipe_references)?;
        let named = node_ordinals(operand, prefix_operand_count(&ordinals));
        let index = topology_queries
            .vertices
            .get(topology, VertexBoundaryIndex::new);
        let edge_endpoints = topology_queries.endpoints.get(topology, endpoint_index);
        let mut faces: Vec<(Vec<i64>, bool)> = Vec::new();
        for (reference, &ordinal) in operand.recipe_references.iter().zip(&ordinals) {
            if ordinal == faces.len() {
                faces.push((Vec::new(), true));
            }
            let (lane, complete) = faces.get_mut(ordinal)?;
            if reference.design_reference < 0 {
                *complete &= reference.candidate_faces.is_empty();
                continue;
            }
            let named: Vec<Option<i64>> = reference
                .candidate_faces
                .iter()
                .map(|face| stable_ref(face.as_str()).filter(|face| index.faces.contains(face)))
                .collect();
            *complete &= !named.is_empty() && named.iter().all(Option::is_some);
            lane.extend(named.into_iter().flatten());
        }
        let lanes = faces
            .into_iter()
            .zip(0..)
            .map(|((mut lane, complete), ordinal)| {
                let complete =
                    complete && named.as_ref().is_none_or(|named| named.contains(&ordinal));
                lane.sort_unstable();
                lane.dedup();
                let vertices = complete
                    .then(|| {
                        lane.iter()
                            .map(|face| {
                                boundary_vertices_for_faces(
                                    std::iter::once(*face),
                                    index,
                                    edge_endpoints,
                                )
                            })
                            .collect::<Option<Vec<_>>>()
                    })
                    .flatten()
                    .map(|sets| sets.into_iter().flatten().collect());
                (lane, vertices)
            })
            .collect();
        Some(Self { lanes })
    }

    pub(super) fn fit<'a>(
        &self,
        faces: &[i64],
        topology: &'a AsmHistoricalTopology,
        topology_queries: &mut TopologyQueryCache<'a>,
    ) -> LaneFit {
        let index = topology_queries
            .vertices
            .get(topology, VertexBoundaryIndex::new);
        let edge_endpoints = topology_queries.endpoints.get(topology, endpoint_index);
        let Some(vertices) =
            boundary_vertices_for_faces(faces.iter().copied(), index, edge_endpoints)
        else {
            return LaneFit::Unreadable;
        };
        self.lanes
            .iter()
            .position(|(lane, lane_vertices)| {
                !lane.is_empty()
                    && lane_vertices
                        .as_ref()
                        .is_some_and(|lane_vertices| lane_vertices.is_disjoint(&vertices))
            })
            .map_or(LaneFit::Touches, LaneFit::Apart)
    }

    fn names(&self, lane: usize) -> &[i64] {
        self.lanes.get(lane).map_or(&[], |(faces, _)| faces)
    }
}

fn node_ordinals(operand: &DesignFaceOperand, operand_count: usize) -> Option<FastSet<usize>> {
    let parsed: Vec<_> = operand
        .recipe_nodes
        .iter()
        .filter_map(|node| node.recipe_structure.as_ref())
        .collect();
    if parsed.is_empty() {
        return None;
    }
    let nodes: Vec<_> = parsed
        .into_iter()
        .filter(|node| node.has_boundary_edge_ordinals_below(operand_count))
        .collect();
    Some(
        nodes
            .iter()
            .flat_map(|node| {
                [node.root, node.prelude[0]]
                    .into_iter()
                    .chain(node.sides.iter().flat_map(DesignTopologyRecipeSide::values))
            })
            .filter_map(|ordinal| usize::try_from(ordinal).ok())
            .collect(),
    )
}

#[derive(Default)]
pub(super) struct Withdrawals {
    pub(super) losses: Vec<LossNote>,
    pub(super) faces: FastMap<String, Vec<i64>>,
    pub(super) own_names: Vec<super::face_operand_history::OwnNameFace>,
    pub(super) kept_readings: FastSet<String>,
    pub(super) deleted_candidates: FastMap<String, BTreeSet<i64>>,
    pub(super) unnamed_faces: super::face_operand_history::UnnamedFaces,
}

impl Withdrawals {
    pub(super) fn withdrew(&self, operand: &DesignFaceOperand) -> bool {
        self.faces.contains_key(&operand.id)
    }

    pub(super) fn admits<'a>(
        &self,
        operand: &DesignFaceOperand,
        faces: &[i64],
        topology: &'a AsmHistoricalTopology,
        topology_queries: &mut TopologyQueryCache<'a>,
    ) -> bool {
        let Some(dropped) = self.faces.get(&operand.id) else {
            return true;
        };
        !dropped.iter().any(|face| faces.contains(face))
            && OperandLanes::of(operand, topology, topology_queries).is_some_and(|lanes| {
                lanes.fit(faces, topology, topology_queries) == LaneFit::Touches
            })
    }

    pub(super) fn refuse(&mut self, (kind, owner): (&str, &str), candidate: &str, rule: &str) {
        self.losses
            .push(F3dLossCode::FeatureFaceOperandFallbackContradicted.note(format!(
                "{kind} {owner} refuses {candidate} from the {rule}: a face is withdrawn, or a withdrawn operand's face shares no boundary vertex with the faces of one of its recipe operands."
            )).about(owner));
    }

    pub(super) fn admits_pairs<'a>(
        &self,
        pairs: &[(&DesignFaceOperand, i64)],
        topology: &'a AsmHistoricalTopology,
        topology_queries: &mut TopologyQueryCache<'a>,
    ) -> bool {
        let faces: Vec<i64> = pairs.iter().map(|(_, face)| *face).collect();
        pairs.iter().all(|(operand, _)| {
            self.faces
                .get(&operand.id)
                .is_none_or(|dropped| !dropped.iter().any(|face| faces.contains(face)))
        }) && pairs
            .iter()
            .all(|(operand, face)| self.admits(operand, &[*face], topology, topology_queries))
    }
}

pub(super) fn check_fallback_faces<'a>(
    operand: &mut DesignFaceOperand,
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
    withdrawals: &mut Withdrawals,
) {
    if operand.resolved_face_slots.is_empty() {
        return;
    }
    let Some(lanes) = OperandLanes::of(operand, topology, topology_queries) else {
        return;
    };
    let LaneFit::Apart(lane) = lanes.fit(&operand.resolved_face_slots, topology, topology_queries)
    else {
        return;
    };
    let fallback = withdraw(operand, withdrawals);
    withdrawals.losses.push(F3dLossCode::FeatureFaceOperandFallbackContradicted.note(format!(
        "Extrude face operand {} withdraws the faces {fallback:?} that its history fallback selects: they share no boundary vertex with the faces {:?} that its recipe operand {lane} names, taken as faces around the selected face's boundary.",
        operand.id,
        lanes.names(lane),
    )).about(&operand.id));
}

/// Withdraw the one fallback face of a bounded-face operand that no name of its
/// recipe gives, where the first prefix operand names other faces.
pub(super) fn withdraw_unnamed_face(
    operand: &mut DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    withdrawals: &mut Withdrawals,
) {
    let [face] = operand.resolved_face_slots[..] else {
        return;
    };
    if !super::face_recipe::own_name::names_other_faces(operand, topology, face) {
        return;
    }
    withdraw(operand, withdrawals);
    withdrawals.losses.push(F3dLossCode::FeatureFaceOperandFallbackContradicted.note(format!(
        "Face operand {} withdraws face {face} that its history fallback selects: the first prefix operand of its recipe names other faces, and no prefix operand names face {face}.",
        operand.id,
    )).about(&operand.id));
}

/// Withdraw the fallback faces of a `Fillet` or `Chamfer` member that the first
/// prefix operand of its recipe does not name, where that operand names one of
/// the faces `changed` by the operation.
pub(super) fn withdraw_neighbor_faces(
    operand: &mut DesignFaceOperand,
    changed: &FastSet<i64>,
    withdrawals: &mut Withdrawals,
) {
    let names = |faces: &dyn Fn(i64) -> bool| {
        super::face_recipe::own_name::own_operand_names(operand, faces)
    };
    let slots = &operand.resolved_face_slots;
    if slots.is_empty()
        || names(&|face| slots.contains(&face))
        || !names(&|face| changed.contains(&face))
    {
        return;
    }
    let faces = withdraw(operand, withdrawals);
    withdrawals.losses.push(F3dLossCode::FeatureFaceOperandFallbackContradicted.note(format!(
        "Face operand {} withdraws the faces {faces:?} that its history fallback selects: the first prefix operand of its recipe names none of them and names other faces that the operation changes.",
        operand.id,
    )).about(&operand.id));
}

/// Withdraw the fallback faces of a bounded-face operand whose first prefix
/// operand names other faces, for the face `named` that these names give.
pub(super) fn replace_contradicted_faces(
    operand: &mut DesignFaceOperand,
    named: Option<i64>,
    withdrawals: &mut Withdrawals,
) {
    let faces = withdraw(operand, withdrawals);
    if let Some(face) = named {
        super::face_operand_history::select_own_face(operand, face, withdrawals);
        return;
    }
    withdrawals.losses.push(F3dLossCode::FeatureFaceOperandFallbackContradicted.note(format!(
        "Face operand {} withdraws the faces {faces:?} that its history fallback selects: the first prefix operand of its recipe names other faces, and its names give no single face.",
        operand.id,
    )).about(&operand.id));
}

/// Take the selected faces from `operand` and from its candidate lanes.
fn withdraw(operand: &mut DesignFaceOperand, withdrawals: &mut Withdrawals) -> Vec<i64> {
    let faces = std::mem::take(&mut operand.resolved_face_slots);
    for lane in [
        &mut operand.preceding_candidate_faces,
        &mut operand.changed_candidate_faces,
    ] {
        lane.retain(|face| stable_ref(face.as_str()).is_none_or(|slot| !faces.contains(&slot)));
    }
    withdrawals.faces.insert(operand.id.clone(), faces.clone());
    faces
}

#[cfg(test)]
mod tests;
