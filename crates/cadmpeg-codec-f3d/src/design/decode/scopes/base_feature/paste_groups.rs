// SPDX-License-Identifier: Apache-2.0
//! Source bodies that the body groups of a paste object select.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;

use super::moved_bodies::{local_reference, MATRIX_LEN};
use super::{PasteNodes, TimelineBodyOwner, GUID_CODE_UNITS};
use crate::design::assembly::OPERAND_PATH_LOCATOR_TYPE_GUID;
use crate::design::decode::body_consumers::{
    entities_of, node_references, OPERAND_GROUP_TYPE_GUID, REMOVE_BODY_TYPE_GUID,
};
use crate::design::decode::body_reference_tails::{for_each_selection, is_selection_type};
use crate::design::decode::scopes::parameter_scope::payload_prologue;
use crate::design::decode::scopes::shared_frames::{rigid_transform_at, zeros};
use crate::layout::assembly_wide_operand_path_locator as wide;
use crate::layout::body_consumer_browser_node_prefix as node_prefix;
use crate::layout::timeline_body_owner_marked_prefix as header;
use crate::metastream::{primary_record_frames, MetaStream, PrimaryRecordFrame};
use cadmpeg_f3d_native::bytes::take_reference;
use cadmpeg_f3d_native::records::feature::base_feature::{DesignMovePlacements, DesignPasteSource};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

pub(in crate::design::decode::scopes) fn group_sources(
    root: View<'_>,
    meta: &MetaStream,
) -> Result<HashMap<u64, DesignPasteSource>, CodecError> {
    let bytes = root.window();
    let frames = record_frames(meta, bytes)?;
    let nodes = selected_nodes(root, meta, &frames);
    Ok(entities_of(meta, |guid| {
        OPERAND_GROUP_TYPE_GUID.eq_ignore_ascii_case(guid)
    })
    .into_iter()
    .filter_map(|group| {
        let (member, _) = only_member(bytes, *frames.get(&group)?)?;
        Some((group, node_source(bytes, *nodes.get(&member)?)?))
    })
    .collect())
}

fn record_frames(
    meta: &MetaStream,
    bytes: &[u8],
) -> Result<HashMap<u64, PrimaryRecordFrame>, CodecError> {
    Ok(primary_record_frames(meta, bytes.len())?
        .into_iter()
        .map(|frame| (frame.entity_id, frame))
        .collect())
}

/// The browser node of each selection record that names one node alone.
fn selected_nodes(
    root: View<'_>,
    meta: &MetaStream,
    frames: &HashMap<u64, PrimaryRecordFrame>,
) -> HashMap<u64, PrimaryRecordFrame> {
    let nodes = entities_of(meta, |guid| {
        BROWSER_NODE_TYPE_GUID.eq_ignore_ascii_case(guid)
    });
    let mut selected = HashMap::new();
    for_each_selection(root, meta, frames, is_selection_type, |frame, _, names| {
        let [node] = names else {
            return;
        };
        if let Some(node) = frames.get(node).filter(|_| nodes.contains(node)) {
            selected.insert(frame.entity_id, *node);
        }
    });
    selected
}

/// The groups that name moved bodies, and the group of each removal scope.
#[derive(Default)]
pub(in crate::design::decode::scopes) struct MoveGroups {
    pub(super) groups: HashMap<u64, MoveGroup>,
    pub(super) removals: HashMap<u64, u64>,
}

impl MoveGroups {
    pub(super) fn group(&self, group: u64) -> Option<&MoveGroup> {
        self.groups.get(&group)
    }

    /// The Design entity suffix of the body that the removal scope `scope`
    /// removes.
    pub(super) fn removed(&self, scope: u64) -> Option<u64> {
        Some(self.group(*self.removals.get(&scope)?)?.source.value)
    }
}

pub(super) struct MoveGroup {
    pub(super) source: Located<u64>,
    pub(super) placement: Placement,
}

/// What the two locator slots of a body group say about the move of its body.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Placement {
    /// Both slots are null: the body stays in its component.
    Kept,
    /// The locators of the target and the source occurrence, which both name
    /// the paste object `object`.
    Between {
        object: u64,
        placements: Box<DesignMovePlacements>,
    },
    Unread,
}

pub(in crate::design::decode::scopes) fn move_groups(
    root: View<'_>,
    meta: &MetaStream,
) -> Result<MoveGroups, CodecError> {
    let bytes = root.window();
    let frames = record_frames(meta, bytes)?;
    let nodes = selected_nodes(root, meta, &frames);
    let locators = meta
        .types
        .iter()
        .filter(|registered| registered.is_type(OPERAND_PATH_LOCATOR_TYPE_GUID))
        .flat_map(|registered| {
            let version = registered.version;
            registered
                .entities
                .values()
                .map(move |record| (*record, version))
        })
        .collect::<HashMap<_, _>>();
    let locator =
        |record: u64| locator_placement(bytes, *frames.get(&record)?, *locators.get(&record)?);
    let groups = entities_of(meta, |guid| {
        OPERAND_GROUP_TYPE_GUID.eq_ignore_ascii_case(guid)
    })
    .into_iter()
    .filter_map(|group| {
        let frame = *frames.get(&group)?;
        let (member, slots_at) = only_member(bytes, frame)?;
        let group_move = MoveGroup {
            source: node_entity(bytes, *nodes.get(&member)?)?,
            placement: bytes
                .get(..frame.member_end)
                .and_then(|bytes| placement(bytes, slots_at, locator))
                .unwrap_or(Placement::Unread),
        };
        Some((group, group_move))
    })
    .collect();
    let removals = entities_of(meta, |guid| {
        REMOVE_BODY_TYPE_GUID.eq_ignore_ascii_case(guid)
    })
    .into_iter()
    .filter_map(|scope| {
        let (bytes, mut view) = after_header(bytes, *frames.get(&scope)?)?;
        Some((scope, local_reference(bytes, &mut view)?))
    })
    .collect();
    Ok(MoveGroups { groups, removals })
}

fn placement(
    bytes: &[u8],
    mut at: usize,
    locator: impl Fn(u64) -> Option<(u64, Located<SketchPlacementMatrix>)>,
) -> Option<Placement> {
    let mut slot = || {
        let reference = take_reference(bytes, &mut at)?;
        match reference.target() {
            None => Some(None),
            Some(_) => Some(Some(reference.into_local()?.0)),
        }
    };
    match (slot()?, slot()?) {
        (None, None) => Some(Placement::Kept),
        (Some(target), Some(source)) => {
            let (object, target) = locator(target)?;
            let (other, source) = locator(source)?;
            (object == other).then_some(Placement::Between {
                object,
                placements: Box::new(DesignMovePlacements { target, source }),
            })
        }
        _ => None,
    }
}

const ZERO_RUN: usize = 10;
const NODE_ENTITY_DELTA: usize = size_of::<u32>() + 2 * GUID_CODE_UNITS + 3;

/// A view after the indexed header and the ten zero bytes of a record.
fn after_header(bytes: &[u8], frame: PrimaryRecordFrame) -> Option<(&[u8], View<'_>)> {
    let bytes = bytes.get(..frame.member_end)?;
    let mut view = View::over_retained(bytes);
    view.seek(frame.start.checked_add(header::ZERO_RUN_9)?)?;
    zeros(&mut view, ZERO_RUN)?;
    Some((bytes, view))
}

/// The paste object that an occurrence locator names, and the placement that
/// the locator stores: the reference to the occurrence, an identity flag with
/// a matrix where it is `0`, the object, the path wrapper, and the path end.
/// Version 3 adds a zero byte before the object, and version 5 also a prefix
/// before the occurrence.
fn locator_placement(
    bytes: &[u8],
    frame: PrimaryRecordFrame,
    version: u32,
) -> Option<(u64, Located<SketchPlacementMatrix>)> {
    let (bytes, mut view) = after_header(bytes, frame)?;
    let gap = match version {
        2 => 0,
        3 => 1,
        5 => {
            zeros(
                &mut view,
                wide::PREFIX_WORD
                    .checked_sub(wide::ZERO_RUN_28)?
                    .checked_sub(ZERO_RUN)?,
            )?;
            view.skip(wide::ZERO_RUN_13.checked_sub(wide::PREFIX_WORD)?)?;
            zeros(
                &mut view,
                wide::NONZERO_RECORD_REFERENCE.checked_sub(wide::ZERO_RUN_13)?,
            )?;
            1
        }
        _ => return None,
    };
    local_reference(bytes, &mut view)?;
    let offset = u64_from_index(view.position());
    let value = match view.u8()? {
        1 => SketchPlacementMatrix::IDENTITY,
        0 => {
            let at = view.position();
            view.skip(MATRIX_LEN)?;
            rigid_transform_at(bytes, at)?
        }
        _ => return None,
    };
    zeros(&mut view, gap)?;
    let object = local_reference(bytes, &mut view)?;
    local_reference(bytes, &mut view)?;
    view.skip(size_of::<u32>())?;
    zeros(&mut view, 2)?;
    view.is_empty()
        .then_some((object, Located { value, offset }))
}

/// The Design entity suffix of the body that a browser node names, with its
/// place after the node GUID and two flag bytes.
fn node_entity(bytes: &[u8], node: PrimaryRecordFrame) -> Option<Located<u64>> {
    let value = node_references(bytes, node)?.entity;
    let guid_at = node.start.checked_add(node_prefix::GUID_CODE_UNIT_COUNT)?;
    let at = guid_at.checked_add(NODE_ENTITY_DELTA)?;
    (View::u64_le_at(bytes, at)? == value).then(|| Located {
        value,
        offset: u64_from_index(at),
    })
}

fn node_source(bytes: &[u8], node: PrimaryRecordFrame) -> Option<DesignPasteSource> {
    let guid_at = node
        .start
        .checked_add(node_prefix::GUID_CODE_UNIT_COUNT)?
        .checked_add(size_of::<u32>())?;
    Some(DesignPasteSource {
        entity_suffix: node_references(bytes, node)?.entity,
        node_guid_offset: u64_from_index(guid_at),
    })
}

/// The one member of a body group, and the offset after its reference.
fn only_member(bytes: &[u8], frame: PrimaryRecordFrame) -> Option<(u64, usize)> {
    let bytes = bytes.get(..frame.member_end)?;
    let zero_start = frame.start.checked_add(header::ZERO_RUN_9)?;
    let prologue_at = zero_start.checked_add(size_of::<u64>())?;
    if bytes.get(zero_start..prologue_at)? != [0; 8] {
        return None;
    }
    let count_at = payload_prologue(bytes, prologue_at, frame.member_end)?;
    if View::u32_le_at(bytes, count_at)? != 1 {
        return None;
    }
    let mut cursor = count_at.checked_add(size_of::<u32>())?;
    let (member, _) = take_reference(bytes, &mut cursor)?.into_local()?;
    Some((member, cursor))
}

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
