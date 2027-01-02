// SPDX-License-Identifier: Apache-2.0
//! Active-body selection policy for NX decode.
//!
//! `RMFastLoad` object-id membership and terminal feature lineage select the body
//! images a part's active site leaves current. The shared driver asks for the
//! selection before carrier construction and asks the host to apply it after
//! topology projection.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::queries::body_reach::{BodyIndex, ReachedIds, UsedRecord};
use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::current_bodies::{
    exported_streams, stated_colors, states_no_body, RecordSelection, StatedColors,
};
use crate::container::Container;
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

pub(super) const MODEL_BODY_RECORD_SELECTOR: &str = "model_body_records";

/// The payload that holds the segment index.
fn segment_payload<'a>(container: &'a Container<'_>) -> Option<(u64, &'a [u8])> {
    let (entry, _) = container.segment_index()?;
    let (start, _) = entry.file_span()?;
    Some((start, container.bounded_entry_tail(start)?))
}

/// Whether the segment index and the model section state that the part has no
/// body.
pub(super) fn part_states_no_body(container: &Container<'_>) -> bool {
    segment_payload(container).is_some_and(|(_, payload)| states_no_body(payload))
}

/// The ordinal of each body stream, and its offset from `start`.
pub(super) fn body_stream_offsets(start: u64, streams: &[Stream]) -> Option<Vec<(usize, usize)>> {
    let start = usize::try_from(start).ok()?;
    Some(
        streams
            .iter()
            .enumerate()
            .filter(|(_, stream)| {
                matches!(stream.kind(), StreamKind::Partition | StreamKind::Plain)
            })
            .filter_map(|(ordinal, stream)| Some((ordinal, stream.file_offset.checked_sub(start)?)))
            .collect(),
    )
}

/// The bodies that the body records of the model section state as exported, or `None` when the part states no complete selection.
pub(super) fn model_record_streams(
    container: &Container<'_>,
    streams: &[Stream],
) -> Option<RecordSelection> {
    let (start, payload) = segment_payload(container)?;
    exported_streams(payload, &body_stream_offsets(start, streams)?)
}

/// The colors that the body and face records of the part content state.
pub(super) fn model_record_colors(
    container: &Container<'_>,
    streams: &[Stream],
) -> Option<StatedColors> {
    let (start, _) = container.part_entry()?.file_span()?;
    let payload = container.bounded_entry_tail(start)?;
    Some(stated_colors(
        payload,
        &body_stream_offsets(start, streams)?,
    ))
}

/// The emitted bodies of the given streams.
pub(super) fn bodies_of_streams(ir: &CadIr, streams: &BTreeSet<usize>) -> BTreeSet<BodyId> {
    ir.geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .filter(|body| body_stream_index(body).is_some_and(|stream| streams.contains(&stream)))
        .cloned()
        .collect()
}

pub(super) const RMFASTLOAD_MEMBERSHIP_SELECTOR: &str = "rmfastload_object_id_membership";
pub(super) const TERMINAL_FEATURE_BODY_LINEAGE_SELECTOR: &str = "terminal_feature_body_lineage";

use crate::parasolid::body_stream_index;

pub(super) fn rmfastload_stream_indices(selected: &BTreeSet<BodyId>) -> Option<BTreeSet<usize>> {
    let mut streams = BTreeSet::new();
    for body in selected {
        streams.insert(body_stream_index(body)?);
    }
    Some(streams)
}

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
            TERMINAL_FEATURE_BODY_LINEAGE_SELECTOR => (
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
    let Some(selected) =
        crate::native::model::terminal_feature_body_ids(&emitted, bindings, statuses)
    else {
        return false;
    };
    apply_preselected_active_body_selection(
        ir,
        &selected,
        TERMINAL_FEATURE_BODY_LINEAGE_SELECTOR,
        None,
    )
}

fn prune_inactive_topology(ir: &mut CadIr, selected: &BTreeSet<BodyId>) {
    let used: HashSet<String, FastBuildHasher> = {
        let geometry = &ir.geometry;
        let index = BodyIndex::new(geometry);
        let mut reached = ReachedIds::default();
        for body in &geometry.bodies {
            if selected.contains(&body.id) {
                index.walk(UsedRecord::Body(&body.id), |record| {
                    reached.insert(record.as_str())
                });
            }
        }
        reached.extend(geometry.surfaces.iter().map(|row| row.id.as_str()));
        reached.extend(geometry.curves.iter().map(|row| row.id.as_str()));
        reached.extend(
            geometry
                .procedural_surfaces
                .iter()
                .map(|row| row.id.as_str()),
        );
        reached.extend(geometry.procedural_curves.iter().map(|row| row.id.as_str()));
        reached.into_iter().map(str::to_owned).collect()
    };
    ir.geometry.cut_to(|id| used.contains(id));
}

#[cfg(test)]
mod tests;
