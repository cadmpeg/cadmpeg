// SPDX-License-Identifier: Apache-2.0
//! Fusion ACT entity table and change-version channel groups.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::bytes::zeros_in;

use cadmpeg_f3d_native::records::act::is_entity_key;
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};
use std::ops::Range;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use crate::container::ContainerScan;
use crate::design::decode::record::{self, GivenUpFrame};
use crate::layout::indexed_design_record_header as header;
use crate::metastream::{primary_record_frames, MetaStream};
use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_f3d_native::bytes::{lp_ascii_strict, lp_utf16_bounded};
use cadmpeg_f3d_native::records::{
    act::{
        ActChannelGroup, ActComponentLink, ActEntity, ActGuid, ActRegistryChannel,
        ActStreamResidue, ActTableReference, ActTableRow,
    },
    identity::Located,
    references::DesignClassTag,
};
use cadmpeg_ir::unknown::part::Cause;

#[derive(Default)]
pub(crate) struct DecodedAct {
    pub(crate) entities: Vec<ActEntity>,
    pub(crate) guids: Vec<ActGuid>,
    pub(crate) registry_channels: Vec<ActRegistryChannel>,
    pub(crate) component_links: Vec<ActComponentLink>,
    pub(crate) table_references: Vec<ActTableReference>,
    pub(crate) unread: Vec<(String, CodecError)>,
    pub(crate) given_up: Vec<GivenUpFrame>,
}

/// The table rows and change groups of one segment that contradict the rest of
/// it. Each is given up alone, because its extent is known.
struct Rejected<'a> {
    stream: &'a str,
    frames: Vec<GivenUpFrame>,
}

impl Rejected<'_> {
    fn push(&mut self, span: Range<usize>, why: std::fmt::Arguments<'_>) {
        record::RecordFrame::new(self.stream, span.start, span.end).give_up(
            Cause::Unreadable,
            why,
            &mut self.frames,
        );
    }
}

struct RecordFrame {
    start: usize,
    end: usize,
    record_index: u32,
    record_index_offset: usize,
    payload_offset: usize,
    class_tag: DesignClassTag,
}

fn decode_record_frames(bytes: &[u8], meta: &MetaStream) -> Result<Vec<RecordFrame>, CodecError> {
    if meta.records.is_empty() {
        return Err(CodecError::malformed(
            "F3D ACT MetaStream has no primary record index",
        ));
    }
    let registered = meta.registered_entities();
    primary_record_frames(meta, bytes.len())?
        .into_iter()
        .map(|frame| {
            let (tag, _) = meta.registered_tag(&registered, bytes, &frame)?;
            Ok(RecordFrame {
                start: frame.start,
                end: frame.member_end,
                record_index: u32::try_from(frame.entity_id)
                    .map_err(|_| CodecError::malformed("F3D ACT record index exceeds u32"))?,
                record_index_offset: frame
                    .start
                    .checked_add(header::RECORD_INDEX)
                    .ok_or_else(|| CodecError::malformed("F3D ACT record index offset overflow"))?,
                payload_offset: frame
                    .start
                    .checked_add(header::LEN)
                    .ok_or_else(|| CodecError::malformed("F3D ACT payload offset overflow"))?,
                class_tag: DesignClassTag::try_from(tag.to_owned())
                    .map_err(CodecError::malformed)?,
            })
        })
        .collect()
}

pub(crate) fn decode(scan: &ContainerScan<'_>) -> DecodedAct {
    let mut decoded = DecodedAct::default();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_act_stream(entry))
    {
        if let Err(error) = decode_segment(scan, &entry.name, &mut decoded) {
            decoded.unread.push((entry.name.clone(), error));
        }
    }
    decoded
}

fn decode_segment(
    scan: &ContainerScan<'_>,
    stream: &str,
    decoded: &mut DecodedAct,
) -> Result<(), CodecError> {
    let bytes = scan.entry_bytes(stream)?;
    let meta_entry = scan.paired_meta(stream).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "F3D ACT BulkStream has no sibling MetaStream: {stream}"
        ))
    })?;
    let meta = crate::metastream::parse(scan.entry_bytes(&meta_entry.name)?, &meta_entry.name)?;
    let frames = decode_record_frames(bytes, &meta)?;
    let table_frames = frames
        .iter()
        .filter_map(|frame| table_payload_offset(bytes, frame).map(|payload| (frame, payload)))
        .collect::<Vec<_>>();
    let [(table_frame, table_payload)] = table_frames.as_slice() else {
        return Err(CodecError::malformed(format_args!(
            "F3D ACT segment must have exactly one indexed ACTTable record: {stream}"
        )));
    };
    let mut rejected = Rejected {
        stream,
        frames: Vec::new(),
    };
    let mut table = decode_table(bytes, table_frame, *table_payload, stream, &mut rejected)?;
    let frame_indices = frames
        .iter()
        .map(|frame| frame.record_index)
        .collect::<BTreeSet<_>>();
    table.references.retain(|(reference, span)| {
        let target = reference.target_record;
        let known = frame_indices.contains(&target);
        if !known {
            rejected.push(
                span.clone(),
                format_args!("F3D ACTTable reference targets absent record {target}"),
            );
        }
        known
    });
    let mut groups = Vec::new();
    let mut component_links = Vec::new();
    for frame in &frames {
        groups.extend(decode_channel_group(bytes, frame, &mut rejected)?);
        component_links.extend(decode_component_link(bytes, frame, stream)?);
    }
    let entities = merge_entities(stream, table.entries, groups, &mut rejected)?;
    decoded.entities.extend(entities);
    decoded.guids.extend(table.guids);
    decoded.registry_channels.extend(table.registry_channels);
    decoded.component_links.extend(component_links);
    decoded
        .table_references
        .extend(table.references.into_iter().map(|(reference, _)| reference));
    decoded.given_up.append(&mut rejected.frames);
    Ok(())
}

fn table_payload_offset(bytes: &[u8], frame: &RecordFrame) -> Option<usize> {
    let name_offset = frame.payload_offset.checked_add(4)?;
    if name_offset > frame.end || bytes.get(frame.payload_offset..name_offset)? != [0; 4] {
        return None;
    }
    let name_len = usize::try_from(View::u32_le_at(bytes, name_offset)?).ok()?;
    if name_len != b"ACTTable".len() {
        return None;
    }
    let name_start = name_offset.checked_add(4)?;
    let payload = name_start.checked_add(name_len)?;
    (bytes.get(name_start..payload)? == b"ACTTable" && payload <= frame.end).then_some(payload)
}

struct TableEntry {
    span: Range<usize>,
    record_index: u32,
    row: ActTableRow,
    entity_id: String,
}

struct DecodedTable {
    entries: Vec<TableEntry>,
    guids: Vec<ActGuid>,
    references: Vec<(ActTableReference, Range<usize>)>,
    registry_channels: Vec<ActRegistryChannel>,
}

fn decode_table(
    bytes: &[u8],
    frame: &RecordFrame,
    payload: usize,
    stream: &str,
    rejected: &mut Rejected<'_>,
) -> Result<DecodedTable, CodecError> {
    let malformed = |detail: &str| {
        CodecError::malformed(format_args!(
            "invalid F3D ACTTable {detail}: {stream}@{}",
            frame.start
        ))
    };
    let count_offset = payload.checked_add(2).ok_or_else(|| malformed("offset"))?;
    let mut cursor = count_offset
        .checked_add(4)
        .ok_or_else(|| malformed("offset"))?;
    if cursor > frame.end || bytes.get(payload..count_offset) != Some(&[0, 0]) {
        return Err(malformed("prologue"));
    }
    let count =
        usize::try_from(View::u32_le_at(bytes, count_offset).ok_or_else(|| malformed("count"))?)
            .map_err(|_| malformed("count"))?;
    if frame
        .end
        .checked_sub(cursor)
        .is_none_or(|left| count > left / 15)
    {
        return Err(malformed("entry count"));
    }
    let mut entries = Vec::new();
    for _ in 0..count {
        let index_offset = cursor.checked_add(1).ok_or_else(|| malformed("entry"))?;
        let zeros_start = cursor.checked_add(5).ok_or_else(|| malformed("entry"))?;
        let entity_length_offset = cursor.checked_add(11).ok_or_else(|| malformed("entry"))?;
        if bytes.get(cursor) != Some(&1)
            || bytes.get(zeros_start..entity_length_offset) != Some(&[0; 6])
        {
            return Err(malformed("entry reference"));
        }
        let record_index =
            View::u32_le_at(bytes, index_offset).ok_or_else(|| malformed("entry index"))?;
        let (entity_id, end) = lp_utf16_bounded(bytes, entity_length_offset, 1..=1024)
            .filter(|(_, end)| *end <= frame.end)
            .filter(|(entity_id, _)| is_entity_key(entity_id))
            .ok_or_else(|| malformed("entity key"))?;
        entries.push(TableEntry {
            span: cursor..end,
            record_index,
            row: ActTableRow::new(u64_from_index(index_offset)).map_err(CodecError::malformed)?,
            entity_id,
        });
        cursor = end;
    }

    let mut guids = Vec::new();
    while let Some((guid, end)) = lp_utf16_bounded(bytes, cursor, 36..=36)
        .filter(|(guid, end)| *end <= frame.end && is_guid_hyphenated(guid))
    {
        let byte_offset = cursor;
        let ordinal = u32::try_from(guids.len()).map_err(|_| malformed("GUID ordinal"))?;
        guids.push(
            ActGuid::new(
                cadmpeg_f3d_native::ids::native_scoped_id(stream, "act-guid", byte_offset),
                u64_from_index(byte_offset),
                ordinal,
                guid,
            )
            .map_err(|_| malformed("GUID offset"))?,
        );
        cursor = end;
    }

    let reference_count = usize::try_from(
        View::u32_le_at(bytes, cursor).ok_or_else(|| malformed("table-reference count"))?,
    )
    .map_err(|_| malformed("table-reference count"))?;
    cursor = cursor
        .checked_add(4)
        .ok_or_else(|| malformed("table-reference count"))?;
    if frame
        .end
        .checked_sub(cursor)
        .is_none_or(|left| reference_count > left / 11)
    {
        return Err(malformed("table-reference count"));
    }
    let mut table_references = Vec::new();
    for ordinal in 0..reference_count {
        let byte_offset = cursor;
        let (target_record, end) =
            marker_ref(bytes, cursor, 6, frame.end).ok_or_else(|| malformed("table reference"))?;
        table_references.push((
            ActTableReference::new(
                cadmpeg_f3d_native::ids::native_scoped_id(
                    stream,
                    "act-table-reference",
                    byte_offset,
                ),
                u32::try_from(ordinal).map_err(|_| malformed("table-reference ordinal"))?,
                u64_from_index(byte_offset),
                target_record,
            )
            .map_err(CodecError::malformed)?,
            byte_offset..end,
        ));
        cursor = end;
    }

    let registry_count = usize::try_from(
        View::u32_le_at(bytes, cursor).ok_or_else(|| malformed("channel-registry count"))?,
    )
    .map_err(|_| malformed("channel-registry count"))?;
    cursor = cursor
        .checked_add(4)
        .ok_or_else(|| malformed("channel-registry count"))?;
    if frame
        .end
        .checked_sub(cursor)
        .is_none_or(|left| registry_count > left / 81)
    {
        return Err(malformed("channel-registry count"));
    }
    let mut registry_names = BTreeSet::new();
    let mut registry_channels = Vec::new();
    for ordinal in 0..registry_count {
        let byte_offset = cursor;
        let (name, after_name) = lp_ascii_strict(bytes, cursor, 1..=128)
            .filter(|(name, end)| *end <= frame.end && name.is_ascii())
            .ok_or_else(|| malformed("channel-registry name"))?;
        let (guid, end) = lp_utf16_bounded(bytes, after_name, 36..=36)
            .filter(|(guid, end)| *end <= frame.end && is_guid_hyphenated(guid))
            .ok_or_else(|| malformed("channel-registry GUID"))?;
        cursor = end;
        if !registry_names.insert(name) {
            rejected.push(
                byte_offset..end,
                format_args!("F3D ACTTable registers the channel {name:?} twice"),
            );
            continue;
        }
        registry_channels.push(
            ActRegistryChannel::new(
                cadmpeg_f3d_native::ids::native_scoped_id(
                    stream,
                    "act-registry-channel",
                    byte_offset,
                ),
                u32::try_from(ordinal).map_err(|_| malformed("channel-registry ordinal"))?,
                u64_from_index(byte_offset),
                name.to_owned(),
                guid,
            )
            .map_err(|_| malformed("channel-registry entry"))?,
        );
    }
    if cursor != frame.end {
        return Err(malformed("channel-registry extent"));
    }
    Ok(DecodedTable {
        entries,
        guids,
        references: table_references,
        registry_channels,
    })
}

struct ChannelGroup {
    span: Range<usize>,
    record_index: u32,
    record_index_offset: usize,
    entity_id: Option<Located<String, usize>>,
    class_tag: DesignClassTag,
    channels: BTreeMap<String, Located<cadmpeg_f3d_native::records::mesh::DesignGuidText>>,
    class_tail: Option<ActStreamResidue>,
}

fn merge_entities(
    stream: &str,
    table: Vec<TableEntry>,
    groups: Vec<ChannelGroup>,
    rejected: &mut Rejected<'_>,
) -> Result<Vec<ActEntity>, CodecError> {
    let mut table_by_index = BTreeMap::new();
    for item in table {
        let record_index = item.record_index;
        match table_by_index.entry(record_index) {
            Entry::Vacant(entry) => {
                entry.insert(item);
            }
            Entry::Occupied(_) => rejected.push(
                item.span,
                format_args!("F3D ACTTable names change group {record_index} twice"),
            ),
        }
    }
    let mut by_index = BTreeMap::new();
    for group in groups {
        let record_index = group.record_index;
        let (entity_id, row) = if let Some(item) = table_by_index.remove(&record_index) {
            if group
                .entity_id
                .as_ref()
                .is_some_and(|group_id| item.entity_id != group_id.value)
            {
                rejected.push(
                    group.span,
                    format_args!(
                        "F3D ACTTable entity key conflicts with its change group {record_index}"
                    ),
                );
                continue;
            }
            (item.entity_id, Some(item.row))
        } else if let Some(entity_id) = &group.entity_id {
            (entity_id.value.clone(), None)
        } else {
            continue;
        };
        let channel_group = ActChannelGroup::try_new(
            u64_from_index(group.record_index_offset),
            group.entity_id.as_ref().map(|id| u64_from_index(id.offset)),
            group.class_tag,
            group.channels,
            group.class_tail,
        )
        .map_err(CodecError::malformed)?;
        let entity = ActEntity::try_new(
            cadmpeg_f3d_native::ids::native_scoped_id(stream, "act-entity", record_index),
            record_index,
            entity_id,
            row,
            channel_group,
        )
        .map_err(CodecError::malformed)?;
        by_index.insert(record_index, entity);
    }
    for (record_index, item) in table_by_index {
        rejected.push(
            item.span,
            format_args!("F3D ACTTable names the absent change group {record_index}"),
        );
    }
    Ok(by_index.into_values().collect::<Vec<_>>())
}

fn decode_channel_group(
    bytes: &[u8],
    frame: &RecordFrame,
    rejected: &mut Rejected<'_>,
) -> Result<Option<ChannelGroup>, CodecError> {
    let count_offset = frame.payload_offset.checked_add(10).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "F3D ACT channel-group offset overflows: {}",
            rejected.stream
        ))
    })?;
    if count_offset
        .checked_add(4)
        .is_none_or(|end| end > frame.end)
        || bytes.get(frame.payload_offset..count_offset) != Some(&[0; 10])
    {
        return Ok(None);
    }
    let Some(count) = View::u32_le_at(bytes, count_offset).filter(|count| (1..=8).contains(count))
    else {
        return Ok(None);
    };
    let mut cursor = count_offset.checked_add(4).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "F3D ACT channel-group offset overflows: {}",
            rejected.stream
        ))
    })?;
    let mut channels = BTreeMap::new();
    for _ in 0..count {
        let Some((name, after_name)) = lp_ascii_strict(bytes, cursor, 1..=128)
            .filter(|(name, after)| *after <= frame.end && name.is_ascii())
        else {
            return Ok(None);
        };
        let Some((guid, after_guid)) = lp_utf16_bounded(bytes, after_name, 36..=36)
            .filter(|(guid, after)| *after <= frame.end && is_guid_hyphenated(guid))
        else {
            return Ok(None);
        };
        if channels
            .insert(
                name.to_owned(),
                Located {
                    value: guid.try_into().map_err(CodecError::malformed)?,
                    offset: u64_from_index(after_name.checked_add(4).ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "F3D ACT channel GUID offset overflows: {}",
                            rejected.stream
                        ))
                    })?),
                },
            )
            .is_some()
        {
            rejected.push(
                frame.start..frame.end,
                format_args!("F3D ACT change group states the channel {name:?} twice"),
            );
            return Ok(None);
        }
        cursor = after_guid;
    }
    let (entity_id, end) = if let Some((entity_id, end)) = lp_utf16_bounded(bytes, cursor, 1..=1024)
        .filter(|(entity_id, end)| *end <= frame.end && is_entity_key(entity_id))
    {
        (
            Some(Located {
                value: entity_id,
                offset: cursor.checked_add(4).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "F3D ACT entity key offset overflows: {}",
                        rejected.stream
                    ))
                })?,
            }),
            end,
        )
    } else {
        (None, cursor)
    };
    let remainder = &bytes[end..frame.end];
    let class_tail = if zeros_in(bytes, end..frame.end) {
        None
    } else {
        Some(
            ActStreamResidue::new(remainder.to_vec(), u64_from_index(end))
                .map_err(CodecError::malformed)?,
        )
    };
    Ok(Some(ChannelGroup {
        span: frame.start..frame.end,
        record_index: frame.record_index,
        record_index_offset: frame.record_index_offset,
        entity_id,
        class_tag: frame.class_tag.clone(),
        channels,
        class_tail,
    }))
}

fn decode_component_link(
    bytes: &[u8],
    frame: &RecordFrame,
    stream: &str,
) -> Result<Option<ActComponentLink>, CodecError> {
    macro_rules! some {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return Ok(None),
            }
        };
    }
    let mut cursor = some!(frame.payload_offset.checked_add(10));
    if cursor > frame.end || some!(bytes.get(frame.payload_offset..cursor)) != [0; 10] {
        return Ok(None);
    }
    let (instance_root_record, next) = some!(marker_ref(bytes, cursor, 6, frame.end));
    cursor = next;
    let (entity_id, next) = some!(lp_utf16_bounded(bytes, cursor, 1..=1024));
    if next > frame.end || !is_entity_key(&entity_id) {
        return Ok(None);
    }
    cursor = next;
    let (tracked_entity_record, next) = some!(marker_ref(bytes, cursor, 5, frame.end));
    cursor = next;
    let (registry_flag, next) = some!(marker_ref(bytes, cursor, 0, frame.end));
    cursor = next;
    let (display_name, next) = some!(lp_utf16_bounded(bytes, cursor, 0..=1024));
    if next > frame.end {
        return Ok(None);
    }
    cursor = next;
    let mut components_marker = cursor;
    while components_marker < frame.end
        && bytes.get(components_marker) == Some(&0)
        && some!(components_marker.checked_sub(cursor)) < 8
    {
        components_marker = some!(components_marker.checked_add(1));
    }
    let (components_root_record, end) = some!(marker_value(bytes, components_marker, frame.end));
    if !zeros_in(bytes, end..frame.end) {
        return Ok(None);
    }
    let registry_flag =
        some!(cadmpeg_f3d_native::records::act::ActRegistryFlag::from_code(registry_flag));
    let layout = cadmpeg_f3d_native::records::act::ActComponentLayout::new(
        u64_from_index(frame.start),
        entity_id,
        display_name,
        u64_from_index(some!(components_marker.checked_sub(cursor))),
    )
    .ok();
    let layout = some!(layout);
    Ok(Some(some!(ActComponentLink::try_new(
        cadmpeg_f3d_native::ids::native_scoped_id(stream, "act-component-link", frame.start),
        frame.record_index,
        frame.class_tag.clone(),
        cadmpeg_f3d_native::records::act::ActComponentReferences {
            instance_root: instance_root_record,
            tracked_entity: tracked_entity_record,
            components_root: components_root_record,
        },
        registry_flag,
        layout,
    )
    .ok())))
}

fn marker_ref(
    bytes: &[u8],
    position: usize,
    zero_count: usize,
    frame_end: usize,
) -> Option<(u32, usize)> {
    if bytes.get(position) != Some(&1) {
        return None;
    }
    let value = View::u32_le_at(bytes, position.checked_add(1)?)?;
    let zeros_start = position.checked_add(5)?;
    let end = zeros_start.checked_add(zero_count)?;
    if end > frame_end {
        return None;
    }
    zeros_in(bytes, zeros_start..end).then_some((value, end))
}

fn marker_value(bytes: &[u8], position: usize, frame_end: usize) -> Option<(u32, usize)> {
    let end = position.checked_add(5)?;
    if bytes.get(position) != Some(&1) || end > frame_end {
        return None;
    }
    Some((View::u32_le_at(bytes, position.checked_add(1)?)?, end))
}

#[cfg(test)]
mod tests {
    use super::decode_record_frames;
    use crate::metastream::{MetaStream, RecordIndexEntry};
    use crate::test_support::indexed_header;
    use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentTypeData};
    use cadmpeg_f3d_native::records::identity::ReferenceRun;

    #[test]
    fn secondary_record_bounds_act_record_frame_end() {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"256", 7);
        bytes.resize(40, 0);
        // Secondary base-class header placed inside the primary extent.
        bytes[24..28].copy_from_slice(&3u32.to_le_bytes());
        bytes[28..31].copy_from_slice(b"257");
        bytes[31..35].copy_from_slice(&7u32.to_le_bytes());
        let meta = MetaStream {
            types: vec![SegmentTypeData {
                byte_offset: 0,
                type_guid: "00000000-0000-4000-8000-000000000001"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                type_guid_offset: 0,
                base_type_guid: BaseTypeGuid::Absent,
                version: 1,
                version_offset: 0,
                module: "ACT".to_owned(),
                entities: ReferenceRun::unlocated(vec![7]),
            }],
            records: vec![RecordIndexEntry {
                entity_id: 7,
                bulk_offset: 0,
            }],
            secondary_records: vec![RecordIndexEntry {
                entity_id: 7,
                bulk_offset: 24,
            }],
        };
        let frames = decode_record_frames(&bytes, &meta).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].end, 24);
    }
}
