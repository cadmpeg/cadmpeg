// SPDX-License-Identifier: Apache-2.0
//! The edge that an edge recipe names by a reference of its own.

use super::body_closures::stable_ref;
use super::edge_operand_history::EdgeReading;
use super::selection::EdgeContextIndex;
use crate::design::face_resolve::effective_faces;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::dimensions::{reference_lanes, DesignRecipeReference};
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure;
use std::collections::BTreeSet;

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

pub(super) fn first_operand(references: &[DesignRecipeReference]) -> &[DesignRecipeReference] {
    let counted = reference_lanes(references)
        .first()
        .copied()
        .map_or(0, <[_]>::len);
    let named = references.chunk_by(same_name).next().map_or(0, <[_]>::len);
    &references[..counted.max(named)]
}

fn same_name(left: &DesignRecipeReference, right: &DesignRecipeReference) -> bool {
    left.operand_offset == right.operand_offset
        && left.token_offset == right.token_offset
        && left.token == right.token
}

pub(super) fn named_edge(
    edges: &BTreeSet<i64>,
    references: &[DesignRecipeReference],
    structure: Option<&DesignEdgeRecipeStructure>,
    topology: &AsmHistoricalTopology,
) -> Option<(i64, EdgeReading)> {
    if edges.len() < 2 {
        return Some((exactly_one(edges.iter().copied())?, EdgeReading::Plain));
    }
    let own = first_operand(references);
    let mut complete = BTreeSet::new();
    let mut exact = BTreeSet::new();
    for tag in topology.persistent_subentity_tags.iter().filter(|tag| {
        tag.entity_kind == AsmHistoricalEntityKind::Edge && edges.contains(&tag.entity_ref)
    }) {
        for name in own.chunk_by(same_name).filter(|name| {
            tag.token == name[0].token
                && name[0].token_integer == tag.token_integer
                && name[0].discriminator == tag.discriminator
        }) {
            let mut listed = name.iter().map(|reference| &reference.design_reference);
            if listed.clone().eq(tag.design_references.iter()) {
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
    if let Some(edge) = exactly_one(proven.iter().copied()) {
        return Some((edge, EdgeReading::Plain));
    }
    let likely = narrowed(
        narrowed(edges.clone(), &exact),
        &between.unwrap_or_default(),
    );
    exactly_one(likely.iter().copied())
        .or_else(|| {
            naming(own)
                .map(|reference| {
                    edge_slots(reference)
                        .filter(|edge| likely.contains(edge))
                        .collect::<BTreeSet<_>>()
                })
                .find(|named| !named.is_empty())
                .and_then(|named| exactly_one(named.into_iter()))
        })
        .map(|edge| (edge, EdgeReading::FirstNamed))
}

fn narrowed(edges: BTreeSet<i64>, evidence: &BTreeSet<i64>) -> BTreeSet<i64> {
    if edges.is_disjoint(evidence) {
        edges
    } else {
        edges.intersection(evidence).copied().collect()
    }
}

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
        let ((0, ordinal) | (ordinal, 0)) = (first, second) else {
            return None;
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
