// SPDX-License-Identifier: Apache-2.0
//! Source bodies that the body groups of a paste object select.

use std::collections::HashMap;

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;

use super::{PasteNodes, TimelineBodyOwner};
use crate::bytes::take_reference;
use crate::design::decode::body_consumers::{
    entities_of, node_references, OPERAND_GROUP_TYPE_GUID,
};
use crate::design::decode::body_reference_tails::{for_each_selection, is_selection_type};
use crate::design::decode::scopes::parameter_scope::payload_prologue;
use crate::layout::body_consumer_browser_node_prefix as node_prefix;
use crate::layout::timeline_body_owner_marked_prefix as header;
use crate::metastream::{primary_record_frames, MetaStream, PrimaryRecordFrame};
use crate::records::feature::base_feature::DesignPasteSource;
use crate::records::presentation::BROWSER_NODE_TYPE_GUID;

/// Each operand group whose one member is a whole-body selection of one
/// browser node, with the body that the node names.
pub(in crate::design::decode::scopes) fn group_sources(
    root: View<'_>,
    meta: &MetaStream,
) -> Result<HashMap<u64, DesignPasteSource>, CodecError> {
    let bytes = root.window();
    let frames: HashMap<_, _> = primary_record_frames(meta, bytes.len())?
        .into_iter()
        .map(|frame| (frame.entity_id, frame))
        .collect();
    let nodes = entities_of(meta, |guid| {
        BROWSER_NODE_TYPE_GUID.eq_ignore_ascii_case(guid)
    });
    let mut selected = HashMap::new();
    for_each_selection(root, meta, &frames, is_selection_type, |frame, _, names| {
        let [node] = names else {
            return;
        };
        let source = frames
            .get(node)
            .filter(|_| nodes.contains(node))
            .and_then(|node| node_source(bytes, *node));
        if let Some(source) = source {
            selected.insert(frame.entity_id, source);
        }
    });
    Ok(entities_of(meta, |guid| {
        OPERAND_GROUP_TYPE_GUID.eq_ignore_ascii_case(guid)
    })
    .into_iter()
    .filter_map(|group| {
        let member = only_member(bytes, *frames.get(&group)?)?;
        Some((group, *selected.get(&member)?))
    })
    .collect())
}

fn node_source(bytes: &[u8], node: PrimaryRecordFrame) -> Option<DesignPasteSource> {
    let guid_at = node.start.checked_add(node_prefix::GUID_CODE_UNIT_COUNT)? + size_of::<u32>();
    Some(DesignPasteSource {
        entity_suffix: node_references(bytes, node)?.entity,
        node_guid_offset: u64_from_index(guid_at),
    })
}

/// The member of the operand group at `frame`, when it stores exactly one.
fn only_member(bytes: &[u8], frame: PrimaryRecordFrame) -> Option<u64> {
    let bytes = bytes.get(..frame.member_end)?;
    // The u64 record index of the indexed header and the empty record name
    // end eight bytes after the u32 index.
    let prologue_at = frame.start.checked_add(header::ZERO_RUN_9)? + size_of::<u64>();
    if bytes.get(frame.start + header::ZERO_RUN_9..prologue_at)? != [0; 8] {
        return None;
    }
    let count_at = payload_prologue(bytes, prologue_at, frame.member_end)?;
    if View::u32_le_at(bytes, count_at)? != 1 {
        return None;
    }
    let mut cursor = count_at + size_of::<u32>();
    Some(take_reference(bytes, &mut cursor)?.into_local()?.0)
}

/// The source that each body group of the paste object `owner` selects, in
/// group order. `None` unless every group selects one source.
pub(super) fn selected_sources(
    bytes: &[u8],
    owner: TimelineBodyOwner,
    nodes: &PasteNodes,
) -> Option<Vec<DesignPasteSource>> {
    let mut cursor = owner.groups_at;
    (0..owner.body_count)
        .map(|_| {
            let (group, _) = take_reference(bytes, &mut cursor)?.into_local()?;
            nodes.groups.get(&group).copied()
        })
        .collect()
}

#[cfg(test)]
mod tests;
