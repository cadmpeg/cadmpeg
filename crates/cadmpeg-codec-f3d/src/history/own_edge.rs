// SPDX-License-Identifier: Apache-2.0
//! The edge that an edge recipe names by a reference of its own.

use super::body_closures::stable_ref;
use super::face_resolution::effective_faces;
use super::selection::EdgeContextIndex;
use crate::history_records::AsmHistoricalTopology;
use crate::records::dimensions::reference_lanes;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use std::collections::BTreeSet;

/// The one edge of `topology` that carries a name of the prefix reference to
/// the edge itself and whose faces are those that the recipe counts.
///
/// A counted prelude stores the ordinal of that reference, a tag, the number
/// of the faces at the edge, and the ordinal and a tag for each face. A free
/// edge of a sheet has one face.
pub(super) fn own_edge(
    operand: &DesignEdgeOperand,
    topology: &AsmHistoricalTopology,
    edge_contexts: &EdgeContextIndex<'_>,
) -> Option<i64> {
    operand.recipe_structure.as_ref()?;
    let [own, _, count, faces @ ..] = operand.recipe_program.as_slice() else {
        return None;
    };
    let lanes = reference_lanes(&operand.recipe_references);
    // A negative Design reference marks what a feature changed and names nothing.
    let names = |ordinal: i32| {
        let lane = lanes.get(usize::try_from(ordinal).ok()?).copied()?;
        Some(
            lane.iter()
                .filter(|reference| reference.design_reference >= 0),
        )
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
    let named = names(*own)?
        .flat_map(|reference| &reference.candidate_edges)
        .filter_map(|edge| stable_ref(edge.as_str()))
        .collect::<BTreeSet<_>>();
    let mut edges = named
        .into_iter()
        .filter(|edge| topology.edges.contains(edge) && bounds(*edge));
    let edge = edges.next()?;
    edges.next().is_none().then_some(edge)
}
