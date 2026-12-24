// SPDX-License-Identifier: Apache-2.0
//! The edge that an edge recipe names by a reference of its own.

use super::body_closures::stable_ref;
use super::face_resolution::effective_faces;
use super::selection::EdgeContextIndex;
use crate::history_records::AsmHistoricalTopology;
use crate::records::dimensions::{reference_lanes, DesignRecipeReference};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::records::topology::edge_recipe::DesignEdgeRecipeStructure;
use std::collections::BTreeSet;

/// The one edge that [`own_edges`] leaves.
pub(super) fn own_edge(
    operand: &DesignEdgeOperand,
    topology: &AsmHistoricalTopology,
    edge_contexts: &EdgeContextIndex<'_>,
) -> Option<i64> {
    sole(&own_edges(operand, topology, edge_contexts))
}

/// The edges of `topology` that carry a name of the prefix reference to the
/// edge itself, whose faces are those that the recipe counts, and that
/// [`best_named`] keeps.
///
/// A counted prelude stores the ordinal of that reference, a tag, the number
/// of the faces at the edge, and the ordinal and a tag for each face. A free
/// edge of a sheet has one face.
pub(super) fn own_edges(
    operand: &DesignEdgeOperand,
    topology: &AsmHistoricalTopology,
    edge_contexts: &EdgeContextIndex<'_>,
) -> BTreeSet<i64> {
    let bounded = bounded_own_edges(operand, topology, edge_contexts).unwrap_or_default();
    best_named(
        bounded,
        &operand.recipe_references,
        operand.recipe_structure.as_ref(),
        topology,
    )
}

fn bounded_own_edges(
    operand: &DesignEdgeOperand,
    topology: &AsmHistoricalTopology,
    edge_contexts: &EdgeContextIndex<'_>,
) -> Option<BTreeSet<i64>> {
    operand.recipe_structure.as_ref()?;
    let [own, _, count, faces @ ..] = operand.recipe_program.as_slice() else {
        return None;
    };
    let lanes = reference_lanes(&operand.recipe_references);
    let names = |ordinal: i32| {
        let lane = lanes.get(usize::try_from(ordinal).ok()?).copied()?;
        Some(naming(lane))
    };
    let named_faces = |ordinal: i32| {
        let faces = names(ordinal)?
            .flat_map(effective_faces)
            .filter_map(|face| stable_ref(face.as_str()))
            .collect::<BTreeSet<_>>();
        Some(faces)
    };
    let sides = match (count, faces) {
        (1, [first, _, ..]) => vec![named_faces(*first)?],
        (2, [first, _, second, _, ..]) => vec![named_faces(*first)?, named_faces(*second)?],
        _ => return None,
    };
    let bounds = |edge: i64| {
        let incident = edge_contexts
            .context(edge)
            .incident_loops
            .iter()
            .map(|incident| incident.face_slot)
            .collect::<BTreeSet<_>>();
        let incident = incident.into_iter().collect::<Vec<_>>();
        match (incident.as_slice(), sides.as_slice()) {
            ([face], [side]) => side.contains(face),
            ([left, right], [first, second]) => {
                first.contains(left) && second.contains(right)
                    || first.contains(right) && second.contains(left)
            }
            _ => false,
        }
    };
    let mut edges = names(*own)?
        .flat_map(edge_slots)
        .filter(|edge| topology.edges.contains(edge))
        .collect::<BTreeSet<_>>();
    edges.retain(|edge| bounds(*edge));
    Some(edges)
}

/// The references of `lane` that name an entity. A negative Design reference
/// marks what a feature changed and names nothing.
fn naming(lane: &[DesignRecipeReference]) -> impl Iterator<Item = &DesignRecipeReference> {
    lane.iter()
        .filter(|reference| reference.design_reference >= 0)
}

fn edge_slots(reference: &DesignRecipeReference) -> impl Iterator<Item = i64> + '_ {
    reference
        .candidate_edges
        .iter()
        .filter_map(|edge| stable_ref(edge.as_str()))
}

/// The one member of `edges`.
pub(super) fn sole(edges: &BTreeSet<i64>) -> Option<i64> {
    let mut edges = edges.iter().copied();
    let edge = edges.next()?;
    edges.next().is_none().then_some(edge)
}

/// The one edge of `edges` that the first Design reference to name any of
/// them names. `references` starts with the reference to the edge itself.
pub(super) fn first_named(
    edges: &BTreeSet<i64>,
    references: &[DesignRecipeReference],
) -> Option<i64> {
    let lane = *reference_lanes(references).first()?;
    let named = naming(lane)
        .map(|reference| {
            edge_slots(reference)
                .filter(|edge| edges.contains(edge))
                .collect::<BTreeSet<_>>()
        })
        .find(|named| !named.is_empty())?;
    sole(&named)
}

/// Of several `edges` that carry a name of the reference to the edge itself,
/// those that a persistent tag gives the complete Design reference list of
/// the name, and of these the ones between the edges that the clauses name at
/// the two ends. Evidence that no edge satisfies selects nothing.
pub(super) fn best_named(
    mut edges: BTreeSet<i64>,
    references: &[DesignRecipeReference],
    structure: Option<&DesignEdgeRecipeStructure>,
    topology: &AsmHistoricalTopology,
) -> BTreeSet<i64> {
    if edges.len() < 2 {
        return edges;
    }
    let lanes = reference_lanes(references);
    if let Some(own) = lanes.first() {
        let complete = topology
            .persistent_subentity_tags
            .iter()
            .filter(|tag| {
                tag.entity_kind == AsmHistoricalEntityKind::Edge
                    && edges.contains(&tag.entity_ref)
                    && own
                        .chunk_by(|left, right| left.token_offset == right.token_offset)
                        .any(|name| {
                            name[0].token == tag.token
                                && name[0].token_integer == tag.token_integer
                                && name
                                    .iter()
                                    .map(|reference| &reference.design_reference)
                                    .eq(&tag.design_references)
                        })
            })
            .map(|tag| tag.entity_ref)
            .collect::<BTreeSet<_>>();
        if !complete.is_empty() {
            edges = complete;
        }
    }
    let Some(ends) = structure.and_then(|structure| end_edges(structure, &lanes)) else {
        return edges;
    };
    let between = edges
        .iter()
        .copied()
        .filter(|&edge| lies_between(edge, &ends, topology))
        .collect::<BTreeSet<_>>();
    if between.is_empty() {
        edges
    } else {
        between
    }
}

/// The edges that each clause of a two-clause recipe names at its end of the
/// edge. Such a clause counts two edges at the vertex, `[2, a]` and `[b]`, and
/// one of the two ordinals is that of the reference to the edge itself.
fn end_edges(
    structure: &DesignEdgeRecipeStructure,
    lanes: &[&[DesignRecipeReference]],
) -> Option<[BTreeSet<i64>; 2]> {
    let [first, second] = structure.sides.as_slice() else {
        return None;
    };
    let named = |prefix: &[i32]| {
        let [2, first, -1, 0, 0, -1, second, -1, 0, 0, -1] = *prefix else {
            return None;
        };
        let ordinal = match (first, second) {
            (0, other) | (other, 0) => other,
            _ => return None,
        };
        let lane = *lanes.get(usize::try_from(ordinal).ok()?)?;
        if naming(lane).any(|reference| !effective_faces(reference).is_empty()) {
            return None;
        }
        let edges = naming(lane).flat_map(edge_slots).collect::<BTreeSet<_>>();
        (!edges.is_empty()).then_some(edges)
    };
    Some([
        named(&first.payload_prefix)?,
        named(&second.payload_prefix)?,
    ])
}

/// Whether an edge of each set of `ends` meets its own end of `edge`.
fn lies_between(edge: i64, ends: &[BTreeSet<i64>; 2], topology: &AsmHistoricalTopology) -> bool {
    let Some(row) = topology.edge_vertices.iter().find(|row| row.edge == edge) else {
        return false;
    };
    let meets = |named: &BTreeSet<i64>, vertex: i64| {
        topology.edge_vertices.iter().any(|other| {
            other.edge != edge
                && named.contains(&other.edge)
                && [other.start_vertex, other.end_vertex].contains(&vertex)
        })
    };
    let [first, second] = ends;
    let [start, end] = [row.start_vertex, row.end_vertex];
    meets(first, start) && meets(second, end) || meets(first, end) && meets(second, start)
}
