// SPDX-License-Identifier: Apache-2.0
//! Active-body selection policy for NX decode.
//!
//! `RMFastLoad` object-id membership and terminal feature lineage select the body
//! images a part's active site leaves current. The shared driver asks for the
//! selection before carrier construction and asks the host to apply it after
//! topology projection.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, VertexId};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_parasolid::xt::identity::XtIdScope;

use super::xt_host::NX_PROFILES;
use crate::parasolid::{Stream, StreamKind};

pub(super) fn rmfastload_selected_bodies(
    body_node_ids: &BTreeMap<BodyId, BTreeSet<u32>>,
    rmfastload_ids: &[u32],
) -> BTreeSet<BodyId> {
    let mut active = BTreeSet::new();
    for id in rmfastload_ids {
        active.insert(*id);
    }
    let mut selected = BTreeSet::new();
    for (body, ids) in body_node_ids {
        if !ids.is_empty() && ids.is_subset(&active) {
            selected.insert(body.clone());
        }
    }
    selected
}

pub(super) fn rmfastload_allows_terminal_lineage(
    body_count: usize,
    rmfastload_selected: &BTreeSet<BodyId>,
) -> bool {
    body_count > 1 && rmfastload_selected.is_empty()
}

/// Selector name of the `RMFastLoad` object-id membership rule.
pub(super) const RMFASTLOAD_MEMBERSHIP_SELECTOR: &str = "rmfastload_object_id_membership";

/// The stream ordinal a body identity names.
fn body_stream_index(body: &BodyId) -> Option<usize> {
    XtIdScope::of_identity(NX_PROFILES.identity.format(), body.as_str())?.stream_index()
}

/// Return the stream ordinals that can contain selected body images. A
/// malformed body identity disables preselection rather than guessing a
/// stream owner.
pub(super) fn rmfastload_stream_indices(selected: &BTreeSet<BodyId>) -> Option<BTreeSet<usize>> {
    let mut streams = BTreeSet::new();
    for body in selected {
        streams.insert(body_stream_index(body)?);
    }
    Some(streams)
}

/// Whether a part has both partition streams and plain cached-body streams.
pub(super) fn has_plain_beside_partition_streams(
    kinds: impl IntoIterator<Item = StreamKind>,
) -> bool {
    let (mut partition, mut plain) = (false, false);
    for kind in kinds {
        match kind {
            StreamKind::Partition => partition = true,
            StreamKind::Plain => plain = true,
            StreamKind::Deltas | StreamKind::Preview => {}
        }
    }
    partition && plain
}

/// The stream-level preselection. Plain history images beside partition
/// streams are withheld before terminal lineage selects, so terminal-lineage
/// preselection runs only for a part without them.
pub(super) fn body_preselection<T>(
    membership: Option<T>,
    terminal_lineage: Option<T>,
    plain_beside_partition: bool,
) -> Option<T> {
    if plain_beside_partition {
        membership
    } else {
        membership.or(terminal_lineage)
    }
}

/// The plain-stream bodies of a part that also has partition-stream bodies.
/// A body identity without a known stream withholds nothing.
pub(super) fn plain_history_images<'a>(
    stream_kind: impl Fn(usize) -> Option<StreamKind>,
    bodies: impl IntoIterator<Item = &'a BodyId>,
) -> Option<BTreeSet<BodyId>> {
    let mut plain = BTreeSet::new();
    let mut partition = false;
    for body in bodies {
        match stream_kind(body_stream_index(body)?)? {
            StreamKind::Partition => partition = true,
            StreamKind::Plain => {
                plain.insert(body.clone());
            }
            StreamKind::Deltas | StreamKind::Preview => {}
        }
    }
    (partition && !plain.is_empty()).then_some(plain)
}

/// Remove plain-stream history images and return their count.
pub(super) fn withhold_plain_history_images(ir: &mut CadIr, streams: &[Stream]) -> usize {
    let Some(images) = plain_history_images(
        |index| streams.get(index).map(Stream::kind),
        ir.geometry.bodies.iter().map(|body| &body.id),
    ) else {
        return 0;
    };
    let mut kept = BTreeSet::new();
    for body in &ir.geometry.bodies {
        if !images.contains(&body.id) {
            kept.insert(body.id.clone());
        }
    }
    prune_inactive_topology(ir, &kept);
    images.len()
}

pub(super) fn apply_preselected_active_body_selection(
    ir: &mut CadIr,
    selected: &BTreeSet<BodyId>,
    selector: &str,
    selected_hits: Option<usize>,
) -> bool {
    if selected.is_empty() {
        return false;
    }
    let mut emitted = BTreeSet::new();
    for body in &ir.geometry.bodies {
        emitted.insert(body.id.clone());
    }
    if !selected.is_subset(&emitted) {
        return false;
    }
    prune_inactive_topology(ir, selected);
    if let Some(source) = &mut ir.source {
        insert_body_selection_attribute(
            &mut source.attributes,
            cadmpeg_core::nonblank_literal!("active_body_selector"),
            selector,
        );
        let (hit_attribute, count_attribute) = match selector {
            RMFASTLOAD_MEMBERSHIP_SELECTOR => (
                Some(cadmpeg_core::nonblank_literal!("rmfastload_hits")),
                cadmpeg_core::nonblank_literal!("rmfastload_active_body_count"),
            ),
            "terminal_feature_body_lineage" => (
                None,
                cadmpeg_core::nonblank_literal!("feature_terminal_body_count"),
            ),
            _ => (None, cadmpeg_core::nonblank_literal!("active_body_count")),
        };
        if let (Some(attribute), Some(selected_hits)) = (hit_attribute, selected_hits) {
            insert_body_selection_attribute(&mut source.attributes, attribute, selected_hits);
        }
        insert_body_selection_attribute(&mut source.attributes, count_attribute, selected.len());
    }
    true
}

fn insert_body_selection_attribute(
    attributes: &mut BTreeMap<cadmpeg_core::text::NonBlankString, String>,
    key: cadmpeg_core::text::NonBlankString,
    value: impl std::fmt::Display,
) {
    attributes.insert(key, value.to_string());
}

pub(super) fn select_active_body(
    ir: &mut CadIr,
    body_node_ids: &BTreeMap<BodyId, BTreeSet<u32>>,
    rmfastload_ids: &[u32],
) -> bool {
    if rmfastload_ids.is_empty() || ir.geometry.bodies.len() <= 1 {
        return false;
    }
    let selected = rmfastload_selected_bodies(body_node_ids, rmfastload_ids);
    if selected.is_empty() {
        return false;
    }
    let selected_hits = selected
        .iter()
        .filter_map(|body| body_node_ids.get(body))
        .map(BTreeSet::len)
        .sum::<usize>();
    apply_preselected_active_body_selection(
        ir,
        &selected,
        RMFASTLOAD_MEMBERSHIP_SELECTOR,
        Some(selected_hits),
    )
}

pub(super) fn select_terminal_feature_bodies(
    ir: &mut CadIr,
    bindings: &[crate::native::segments::SegmentBodyBinding],
    statuses: &[crate::native::segments::SegmentBodyLineageStatus],
) -> bool {
    if ir.geometry.bodies.len() <= 1 {
        return false;
    }
    let mut emitted = BTreeSet::new();
    for body in &ir.geometry.bodies {
        emitted.insert(body.id.clone());
    }
    // A complete terminal mapping resolves composition even when every emitted
    // body is terminal. The absence of pruning is a valid result: it means the
    // retained body images are all final, not that lineage was unresolved.
    let Some(selected) =
        crate::native::model::terminal_feature_body_ids(&emitted, bindings, statuses)
    else {
        return false;
    };
    apply_preselected_active_body_selection(ir, &selected, "terminal_feature_body_lineage", None)
}

/// Drop the topology of every body outside `selected`. The host drops the
/// carriers this leaves unreferenced through
/// [`cadmpeg_parasolid::xt::project::prune_unreferenced_carriers`].
fn prune_inactive_topology(ir: &mut CadIr, selected: &BTreeSet<BodyId>) {
    ir.geometry
        .bodies
        .retain(|body| selected.contains(&body.id));
    ir.geometry
        .regions
        .retain(|region| selected.contains(&region.body));
    let mut regions: BTreeSet<RegionId> = BTreeSet::new();
    for region in &ir.geometry.regions {
        regions.insert(region.id.clone());
    }
    ir.geometry
        .shells
        .retain(|shell| regions.contains(&shell.region));
    let mut shells: BTreeSet<ShellId> = BTreeSet::new();
    for shell in &ir.geometry.shells {
        shells.insert(shell.id.clone());
    }
    ir.geometry
        .faces
        .retain(|face| shells.contains(&face.shell));
    let mut faces: BTreeSet<FaceId> = BTreeSet::new();
    for face in &ir.geometry.faces {
        faces.insert(face.id.clone());
    }
    ir.geometry
        .loops
        .retain(|loop_| faces.contains(&loop_.face));
    let mut loops: BTreeSet<LoopId> = BTreeSet::new();
    for loop_ in &ir.geometry.loops {
        loops.insert(loop_.id.clone());
    }
    ir.geometry
        .coedges
        .retain(|coedge| loops.contains(&coedge.owner_loop));
    let mut edges: BTreeSet<EdgeId> = BTreeSet::new();
    for coedge in &ir.geometry.coedges {
        edges.insert(coedge.edge.clone());
    }
    for shell in &ir.geometry.shells {
        for edge in shell.wire_edges() {
            edges.insert(edge.clone());
        }
    }
    ir.geometry.edges.retain(|edge| edges.contains(&edge.id));
    let mut vertices: BTreeSet<VertexId> = BTreeSet::new();
    for edge in &ir.geometry.edges {
        vertices.extend(edge.vertices().cloned());
    }
    for shell in &ir.geometry.shells {
        for vertex in shell.free_vertices() {
            vertices.insert(vertex.clone());
        }
    }
    for loop_ in &ir.geometry.loops {
        vertices.extend(loop_.vertices().cloned());
    }
    ir.geometry
        .vertices
        .retain(|vertex| vertices.contains(&vertex.id));
    let mut points: BTreeSet<PointId> = BTreeSet::new();
    for vertex in &ir.geometry.vertices {
        points.insert(vertex.point.clone());
    }
    ir.geometry
        .points
        .retain(|point| points.contains(&point.id));
}

#[cfg(test)]
mod tests;
