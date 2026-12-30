// SPDX-License-Identifier: Apache-2.0
//! Select the face that a bounded-face recipe bounds by its named edges.
//!
//! A bounded-face recipe names the edges that bound its face. When the recipe
//! program has no parsed nodes and the history fallback offers faces that
//! share no edge with the named ones, a named face whose complete boundary is
//! exactly the named edge set is the selected face.

use super::body_closures::stable_ref;
use super::topology_cache::TopologyQueryCache;
use crate::design::face_resolve::effective_faces;
use cadmpeg_f3d_native::history_records::face_points::FaceBoundaries;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use std::collections::BTreeSet;

fn complete_face_edges(boundaries: &FaceBoundaries<'_>, slot: i64) -> Option<Vec<i64>> {
    let mut edges = Vec::new();
    boundaries.visit_complete_edges(slot, |edge| {
        edges.push(edge);
        Some(())
    })?;
    edges.sort_unstable();
    edges.dedup();
    Some(edges)
}

pub(super) fn unique_edge_bounded_face<'a>(
    operand: &DesignFaceOperand,
    fallback: &[i64],
    topology: &'a AsmHistoricalTopology,
    _topology_queries: &mut TopologyQueryCache<'a>,
) -> Option<i64> {
    if operand.recipe_kind
        != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
        || !operand.recipe_nodes.is_empty()
        || fallback.is_empty()
    {
        return None;
    }
    let mut named = BTreeSet::new();
    for reference in &operand.recipe_references {
        let edges = if reference.candidate_edges.is_empty() {
            &reference.alternate_selector_edges
        } else {
            &reference.candidate_edges
        };
        for edge in edges {
            named.insert(stable_ref(edge.as_str())?);
        }
    }
    if named.is_empty() {
        return None;
    }
    let named = named.into_iter().collect::<Vec<_>>();
    let boundaries = FaceBoundaries::new(topology);
    for slot in fallback {
        let edges = complete_face_edges(&boundaries, *slot)?;
        if edges.is_empty() || edges.iter().any(|edge| named.contains(edge)) {
            return None;
        }
    }
    let referenced = super::selection::faces_in_topology(
        operand.recipe_references.iter().flat_map(effective_faces),
        topology,
    );
    let mut selected = None;
    for face in &referenced {
        let slot = stable_ref(face.as_str())?;
        let Some(edges) = complete_face_edges(&boundaries, slot) else {
            continue;
        };
        if edges != named {
            continue;
        }
        if selected.is_some_and(|previous| previous != slot) {
            return None;
        }
        selected = Some(slot);
    }
    selected
}

#[cfg(test)]
mod tests;
