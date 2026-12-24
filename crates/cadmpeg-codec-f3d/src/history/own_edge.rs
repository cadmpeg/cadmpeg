// SPDX-License-Identifier: Apache-2.0
//! The edge that an edge recipe names by a reference of its own.

use super::body_closures::stable_ref;
use super::edge_operand_history::EdgeReading;
use super::face_resolution::effective_faces;
use super::selection::EdgeContextIndex;
use crate::history_records::AsmHistoricalTopology;
use crate::records::dimensions::{reference_lanes, DesignRecipeReference};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::records::topology::edge_recipe::DesignEdgeRecipeStructure;
use std::collections::BTreeSet;

/// The edge that the recipe of `operand` proves by its reference to the edge
/// itself.
pub(super) fn own_edge(
    operand: &DesignEdgeOperand,
    topology: &AsmHistoricalTopology,
    edge_contexts: &EdgeContextIndex<'_>,
) -> Option<i64> {
    let edges = own_edges(operand, topology, edge_contexts);
    match named_edge(
        &edges,
        &operand.recipe_references,
        operand.recipe_structure.as_ref(),
        topology,
    )? {
        (edge, EdgeReading::Plain) => Some(edge),
        _ => None,
    }
}

/// The edges of `topology` that carry a name of the prefix reference to the
/// edge itself and whose faces are those that the recipe counts.
///
/// A counted prelude stores the ordinal of that reference, a tag, the number
/// of the faces at the edge, and the ordinal and a tag for each face. A free
/// edge of a sheet has one face.
pub(super) fn own_edges(
    operand: &DesignEdgeOperand,
    topology: &AsmHistoricalTopology,
    edge_contexts: &EdgeContextIndex<'_>,
) -> BTreeSet<i64> {
    bounded_own_edges(operand, topology, edge_contexts).unwrap_or_default()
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

/// The references of the first operand of a recipe prefix. Only a counted
/// prefix stores where an operand starts; elsewhere the references of the
/// first name are the operand.
pub(super) fn first_operand(references: &[DesignRecipeReference]) -> &[DesignRecipeReference] {
    let counted = reference_lanes(references)
        .first()
        .copied()
        .map_or(0, <[_]>::len);
    let named = references.chunk_by(same_name).next().map_or(0, <[_]>::len);
    &references[..counted.max(named)]
}

/// Whether two neighboring references are of one stored name.
fn same_name(left: &DesignRecipeReference, right: &DesignRecipeReference) -> bool {
    left.operand_offset == right.operand_offset
        && left.token_offset == right.token_offset
        && left.token == right.token
}

/// The edge of `edges` that the recipe selects, each of which carries a name
/// of the reference to the edge itself.
///
/// The edges whose persistent tag holds every Design reference of the name,
/// and the edges between the ones that the clauses name at the two ends, prove
/// an edge that alone satisfies both. A recipe whose clauses name such ends
/// proves no edge that does not lie between them. Without such an edge, the tag that holds
/// exactly the list of the name, then the clauses, then the first Design
/// reference select, and the reading is assumed.
pub(super) fn named_edge(
    edges: &BTreeSet<i64>,
    references: &[DesignRecipeReference],
    structure: Option<&DesignEdgeRecipeStructure>,
    topology: &AsmHistoricalTopology,
) -> Option<(i64, EdgeReading)> {
    if edges.len() < 2 {
        return Some((sole(edges)?, EdgeReading::Plain));
    }
    let own = first_operand(references);
    let mut complete = BTreeSet::new();
    let mut exact = BTreeSet::new();
    for tag in topology.persistent_subentity_tags.iter().filter(|tag| {
        tag.entity_kind == AsmHistoricalEntityKind::Edge && edges.contains(&tag.entity_ref)
    }) {
        for name in own.chunk_by(same_name).filter(|name| {
            name[0].token == tag.token
                && name[0].token_integer == tag.token_integer
                && name[0].discriminator == tag.discriminator
        }) {
            let mut listed = name.iter().map(|reference| &reference.design_reference);
            if listed.clone().eq(&tag.design_references) {
                exact.insert(tag.entity_ref);
            }
            if listed.all(|reference| tag.design_references.contains(reference)) {
                complete.insert(tag.entity_ref);
            }
        }
    }
    let ends = structure.and_then(|structure| end_edges(structure, &reference_lanes(references)));
    let between = ends.map(|ends| {
        edges
            .iter()
            .copied()
            .filter(|&edge| lies_between(edge, &ends, topology))
            .collect::<BTreeSet<_>>()
    });
    let proven = edges
        .iter()
        .copied()
        .filter(|edge| {
            (complete.is_empty() || complete.contains(edge))
                && between
                    .as_ref()
                    .is_none_or(|between| between.contains(edge))
        })
        .collect::<BTreeSet<_>>();
    if let Some(edge) = sole(&proven) {
        return Some((edge, EdgeReading::Plain));
    }
    let likely = narrowed(
        narrowed(edges.clone(), &exact),
        &between.unwrap_or_default(),
    );
    sole(&likely)
        .or_else(|| {
            naming(own)
                .map(|reference| {
                    edge_slots(reference)
                        .filter(|edge| likely.contains(edge))
                        .collect::<BTreeSet<_>>()
                })
                .find(|named| !named.is_empty())
                .and_then(|named| sole(&named))
        })
        .map(|edge| (edge, EdgeReading::FirstNamed))
}

/// The members of `edges` that `evidence` holds, or all where it holds none.
fn narrowed(edges: BTreeSet<i64>, evidence: &BTreeSet<i64>) -> BTreeSet<i64> {
    if edges.is_disjoint(evidence) {
        edges
    } else {
        edges.intersection(evidence).copied().collect()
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
