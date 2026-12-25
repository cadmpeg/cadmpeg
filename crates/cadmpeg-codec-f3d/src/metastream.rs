// SPDX-License-Identifier: Apache-2.0
//! Shared Fusion `MetaStream` segment framing.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{bounded_len, u64_from_index, View};
use cadmpeg_core::CodecError;

use crate::bytes::{lp_ascii_filtered_view, lp_ascii_strict, lp_utf16_bounded};
use crate::records::entity_header::SegmentTypeData;
use crate::records::references::DesignClassTag;
use cadmpeg_core::text::is_guid_hyphenated;

/// Serializer magic that selects the modern `MetaStream` header group.
pub(crate) const MODERN_SERIALIZER_MAGIC: u32 = 1234;

/// A short version context without zero prefixes: u64 token, two LP-UTF16
/// 36-unit GUIDs, and a u32 revision.
const MIN_VERSION_CONTEXT_LEN: usize = 8 + 2 * (4 + 36 * 2) + 4;

/// One record-index entry locating a header in the sibling `BulkStream`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RecordIndexEntry {
    pub(crate) entity_id: u64,
    pub(crate) bulk_offset: u64,
}

/// One completely framed `MetaStream` segment.
#[derive(Clone)]
pub(crate) struct MetaStream {
    pub(crate) types: Vec<SegmentTypeData>,
    /// Live sibling records, in strictly increasing `BulkStream` order.
    pub(crate) records: Vec<RecordIndexEntry>,
    /// Nested class-record headers, in strictly increasing `BulkStream` order.
    pub(crate) secondary_records: Vec<RecordIndexEntry>,
}

/// One exact sibling-BulkStream extent from the primary record index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PrimaryRecordFrame {
    pub(crate) entity_id: u64,
    pub(crate) start: usize,
    /// End of the class-member sequence, before a secondary indexed header.
    pub(crate) member_end: usize,
    /// End of the complete top-level primary record.
    pub(crate) end: usize,
}

/// The class tag of the indexed header at `at`, where the header ends by `end`
/// and repeats `entity_id` as its u32 or u64 record index.
pub(crate) fn indexed_header_tag(
    bytes: &[u8],
    at: usize,
    end: usize,
    entity_id: u64,
) -> Option<&str> {
    let (tag, after_tag) = lp_ascii_filtered_view(bytes, at, 3..=3, u8::is_ascii_digit)?;
    let index = bytes.get(after_tag..end)?;
    (View::u32_le_at(index, 0).map(u64::from) == Some(entity_id)
        || View::u64_le_at(index, 0) == Some(entity_id))
    .then_some(tag)
}

/// The class tag that selects the first type-table row.
const FIRST_ROW_TAG: usize = 256;

/// The type-table row that a three-digit class tag selects.
pub(crate) fn tagged_row(tag: &str) -> Option<usize> {
    tag.parse::<usize>().ok()?.checked_sub(FIRST_ROW_TAG)
}

/// The class tag that selects the type-table row `row`, where three digits
/// hold it.
pub(crate) fn row_tag(row: usize) -> Option<DesignClassTag> {
    DesignClassTag::try_from(row.checked_add(FIRST_ROW_TAG)?.to_string()).ok()
}

impl MetaStream {
    /// The type-table row that `tag` selects, and its ordinal.
    pub(crate) fn tagged_type(&self, tag: &str) -> Option<(usize, &SegmentTypeData)> {
        let row = tagged_row(tag)?;
        Some((row, self.types.get(row)?))
    }

    /// Each entity with the ordinal of each type-table row that registers it.
    pub(crate) fn registered_entities(&self) -> HashSet<(usize, u64)> {
        self.types
            .iter()
            .enumerate()
            .flat_map(|(row, registered)| {
                registered
                    .entities
                    .values()
                    .map(move |&entity| (row, entity))
            })
            .collect()
    }

    /// The class tag of the record `frame` and the ordinal of the type-table
    /// row that it selects. The header repeats the indexed entity, and the row
    /// registers it in `registered`.
    pub(crate) fn registered_tag<'b>(
        &self,
        registered: &HashSet<(usize, u64)>,
        bytes: &'b [u8],
        frame: &PrimaryRecordFrame,
    ) -> Result<(&'b str, usize), CodecError> {
        let entity = frame.entity_id;
        let tag =
            indexed_header_tag(bytes, frame.start, frame.member_end, entity).ok_or_else(|| {
                CodecError::Malformed(
                    "F3D primary record index points to an invalid record header".into(),
                )
            })?;
        let (row, _) = self.tagged_type(tag).ok_or_else(|| {
            CodecError::Malformed("F3D primary record class tag is outside its type table".into())
        })?;
        if !registered.contains(&(row, entity)) {
            return Err(CodecError::Malformed(
                "F3D primary record type does not register its indexed entity ID".into(),
            ));
        }
        Ok((tag, row))
    }
}

/// Resolve the primary index to nonempty, strictly ordered sibling-BulkStream
/// extents.
pub(crate) fn primary_record_frames(
    meta: &MetaStream,
    bulk_len: usize,
) -> Result<Vec<PrimaryRecordFrame>, CodecError> {
    index_frames(meta, bulk_len).map(|(frames, _)| frames)
}

/// The primary record extents in stream order, and the place of each entity in
/// them.
fn index_frames(
    meta: &MetaStream,
    bulk_len: usize,
) -> Result<(Vec<PrimaryRecordFrame>, HashMap<u64, usize>), CodecError> {
    let mut frames = Vec::new();

    let mut primary_by_entity = HashMap::new();

    for (ordinal, record) in meta.records.iter().enumerate() {
        if primary_by_entity
            .insert(record.entity_id, ordinal)
            .is_some()
        {
            return Err(CodecError::Malformed(
                "F3D primary record index repeats an entity ID".into(),
            ));
        }
        let start = usize::try_from(record.bulk_offset)
            .map_err(|_| CodecError::Malformed("F3D primary record offset exceeds usize".into()))?;
        let end = meta.records.get(ordinal + 1).map_or_else(
            || Ok(bulk_len),
            |next| {
                usize::try_from(next.bulk_offset).map_err(|_| {
                    CodecError::Malformed("F3D primary record end exceeds usize".into())
                })
            },
        )?;
        if start >= end || end > bulk_len {
            return Err(CodecError::Malformed(
                "F3D primary record extents are not nonempty and strictly increasing within the BulkStream"
                    .into(),
            ));
        }
        frames.push(PrimaryRecordFrame {
            entity_id: record.entity_id,
            start,
            member_end: end,
            end,
        });
    }

    let mut previous_secondary_offset = None;

    let mut secondary_entities = HashSet::new();

    for record in &meta.secondary_records {
        let secondary = usize::try_from(record.bulk_offset).map_err(|_| {
            CodecError::Malformed("F3D secondary record offset exceeds usize".into())
        })?;
        if previous_secondary_offset.is_some_and(|previous| secondary <= previous) {
            return Err(CodecError::Malformed(
                "F3D secondary record offsets are not strictly increasing".into(),
            ));
        }
        previous_secondary_offset = Some(secondary);
        if !secondary_entities.insert(record.entity_id) {
            return Err(CodecError::Malformed(
                "F3D secondary record index repeats an entity ID".into(),
            ));
        }
        let Some(&ordinal) = primary_by_entity.get(&record.entity_id) else {
            return Err(CodecError::Malformed(
                "F3D secondary record index names an entity absent from the primary index".into(),
            ));
        };
        let frame = &mut frames[ordinal];
        if secondary <= frame.start || secondary >= frame.end {
            return Err(CodecError::Malformed(
                "F3D secondary record offset is not strictly inside its primary record".into(),
            ));
        }
        frame.member_end = secondary;
    }
    Ok((frames, primary_by_entity))
}

/// One primary record whose header selects a row of the type table.
#[derive(Clone, Copy)]
pub(crate) struct TypedRecord<'a> {
    pub(crate) frame: PrimaryRecordFrame,
    /// The class-member bytes, header included.
    pub(crate) members: &'a [u8],
    pub(crate) design_type: &'a SegmentTypeData,
}

/// The primary records of one stream pair, found by entity and by type. A
/// record whose header does not read is absent; the prerequisite pass gives it
/// up once.
pub(crate) struct RecordIndex<'a> {
    bytes: &'a [u8],
    types: &'a [SegmentTypeData],
    frames: Vec<PrimaryRecordFrame>,
    by_entity: HashMap<u64, usize>,
}

impl<'a> RecordIndex<'a> {
    pub(crate) fn new(bytes: &'a [u8], meta: &'a MetaStream) -> Result<Self, CodecError> {
        let (frames, by_entity) = index_frames(meta, bytes.len())?;
        Ok(Self {
            bytes,
            types: &meta.types,
            frames,
            by_entity,
        })
    }

    /// Every primary record extent, in stream order.
    pub(crate) fn frames(&self) -> &[PrimaryRecordFrame] {
        &self.frames
    }

    /// The record of `entity`, when its header selects the type-table row
    /// `row`.
    pub(crate) fn record(&self, entity: u64, row: usize) -> Option<TypedRecord<'a>> {
        self.read(self.frames[*self.by_entity.get(&entity)?], row)
    }

    /// The records of the type `type_guid` of `module`, in stream order: the
    /// header selects a row of that type, and the row registers the entity.
    pub(crate) fn typed(&self, module: &str, type_guid: &str) -> Vec<TypedRecord<'a>> {
        let rows = self
            .types
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.module == module && row.type_guid.as_str().eq_ignore_ascii_case(type_guid)
            })
            .map(|(ordinal, _)| ordinal)
            .collect::<Vec<_>>();
        let registered = rows
            .iter()
            .flat_map(|&row| {
                self.types[row]
                    .entities
                    .values()
                    .map(move |&entity| (row, entity))
            })
            .collect::<HashSet<_>>();
        if registered.is_empty() {
            return Vec::new();
        }
        self.frames
            .iter()
            .filter_map(|frame| {
                rows.iter()
                    .filter(|&&row| registered.contains(&(row, frame.entity_id)))
                    .find_map(|&row| self.read(*frame, row))
            })
            .collect()
    }

    fn read(&self, frame: PrimaryRecordFrame, row: usize) -> Option<TypedRecord<'a>> {
        let members = self.bytes.get(frame.start..frame.member_end)?;
        let tag = indexed_header_tag(members, 0, members.len(), frame.entity_id)?;
        (tagged_row(tag) == Some(row)).then_some(TypedRecord {
            frame,
            members,
            design_type: self.types.get(row)?,
        })
    }
}

fn take_counted_run(bytes: &[u8], at: &mut usize, stride: usize) -> Option<()> {
    let count = usize::try_from(View::u32_le_at(bytes, *at)?).ok()?;
    let start = at.checked_add(4)?;
    let end = count.checked_mul(stride)?.checked_add(start)?;
    bytes.get(start..end)?;
    *at = end;
    Some(())
}

fn take_record_index(bytes: &[u8], at: &mut usize) -> Option<Vec<RecordIndexEntry>> {
    let count = View::u32_le_at(bytes, *at)?;
    let records_at = at.checked_add(4)?;
    let Ok(count_usize) = usize::try_from(count) else {
        return None;
    };
    let records_end = count_usize
        .checked_mul(16)
        .and_then(|size| records_at.checked_add(size))?;
    bytes.get(records_at..records_end)?;

    let mut records = Vec::new();

    let mut view = View::over_retained(bytes);
    view.seek(records_at)?;
    for _ in 0..count {
        let entity_id = view.u64_le()?;
        let bulk_offset = view.u64_le()?;
        records.push(RecordIndexEntry {
            entity_id,
            bulk_offset,
        });
    }
    *at = view.position();
    Some(records)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ParseFailure {
    field: &'static str,
    offset: usize,
}

fn lp_graphic(
    bytes: &[u8],
    at: usize,
    bounds: std::ops::RangeInclusive<usize>,
) -> Option<(&str, usize)> {
    lp_ascii_strict(bytes, at, bounds)
        .filter(|(value, _)| value.as_bytes().iter().all(u8::is_ascii_graphic))
}

fn require<T>(value: Option<T>, field: &'static str, offset: usize) -> Result<T, ParseFailure> {
    value.ok_or(ParseFailure { field, offset })
}

/// Take one LP-UTF16 string of `lengths` code units that `accepts` takes,
/// after a zero u32 where `allow_zero_prefix` permits one.
fn take_version_string(
    bytes: &[u8],
    at: &mut usize,
    field: &'static str,
    lengths: std::ops::RangeInclusive<usize>,
    allow_zero_prefix: bool,
    accepts: impl Fn(&str) -> bool,
) -> Result<(), ParseFailure> {
    let initial = *at;
    for prefix_len in [0, 4] {
        if prefix_len != 0 && (!allow_zero_prefix || View::u32_le_at(bytes, initial) != Some(0)) {
            continue;
        }
        let Some(text_at) = initial.checked_add(prefix_len) else {
            continue;
        };
        let Some((text, next)) = lp_utf16_bounded(bytes, text_at, lengths.clone()) else {
            continue;
        };
        if accepts(&text) {
            *at = next;
            return Ok(());
        }
    }
    Err(ParseFailure {
        field,
        offset: initial,
    })
}

fn take_version_guid(
    bytes: &[u8],
    at: &mut usize,
    field: &'static str,
    allow_zero_prefix: bool,
) -> Result<(), ParseFailure> {
    take_version_string(
        bytes,
        at,
        field,
        36..=36,
        allow_zero_prefix,
        is_guid_hyphenated,
    )
}

/// Take the context's asset identity: a GUID, or a GUID joined to its version
/// URN by `_` in one LP-UTF16 string.
fn take_version_asset(bytes: &[u8], at: &mut usize) -> Result<(), ParseFailure> {
    const FIELD: &str = "version-context asset GUID";
    let initial = *at;
    if take_version_guid(bytes, at, FIELD, true).is_ok() {
        return Ok(());
    }
    for prefix_len in [0, 4] {
        if prefix_len != 0 && View::u32_le_at(bytes, initial) != Some(0) {
            continue;
        }
        let Some(text_at) = initial.checked_add(prefix_len) else {
            continue;
        };
        let Some((text, next)) = lp_utf16_bounded(bytes, text_at, 42..=1100) else {
            continue;
        };
        let Some((guid, urn)) = text.split_at_checked(36) else {
            continue;
        };
        let Some(urn) = urn.strip_prefix('_') else {
            continue;
        };
        if is_guid_hyphenated(guid)
            && urn.len() > 4
            && urn.as_bytes()[..4].eq_ignore_ascii_case(b"urn:")
            && urn.as_bytes().iter().all(u8::is_ascii_graphic)
        {
            *at = next;
            return Ok(());
        }
    }
    *at = initial;
    Err(ParseFailure {
        field: FIELD,
        offset: initial,
    })
}

fn take_version_urn(bytes: &[u8], at: &mut usize) -> Result<(), ParseFailure> {
    take_version_string(
        bytes,
        at,
        "version-context version URN",
        1..=1024,
        true,
        |urn| {
            let urn = urn.as_bytes();
            urn.len() > 4
                && urn[..4].eq_ignore_ascii_case(b"urn:")
                && urn[4..].iter().all(u8::is_ascii_graphic)
        },
    )
}

fn take_version_context(bytes: &[u8], at: &mut usize) -> Result<(), ParseFailure> {
    let count_at = *at;
    let count = require(View::u32_le_at(bytes, *at), "version-context count", *at)?;
    *at = require(at.checked_add(4), "version-context count", *at)?;
    let remaining = require(
        bytes.len().checked_sub(*at),
        "version-context count",
        count_at,
    )?;
    require(
        bounded_len(u64::from(count), MIN_VERSION_CONTEXT_LEN, remaining),
        "version-context count",
        count_at,
    )?;
    for _ in 0..count {
        let token_end = require(at.checked_add(8), "version-context token", *at)?;
        require(bytes.get(*at..token_end), "version-context token", *at)?;
        *at = token_end;
        take_version_asset(bytes, at)?;

        // Legacy full contexts omit the separate revision GUID and place the
        // version URN directly after the asset GUID.
        let legacy_full_at = *at;
        if take_version_urn(bytes, at).is_ok() {
            take_version_guid(bytes, at, "version-context asset revision GUID", true)?;
            require(View::u32_le_at(bytes, *at), "version-context revision", *at)?;
            *at = require(at.checked_add(4), "version-context revision", *at)?;
            continue;
        }
        *at = legacy_full_at;
        take_version_guid(bytes, at, "version-context revision GUID", true)?;

        let full_at = *at;
        let full: Result<(), ParseFailure> = (|| {
            if View::u32_le_at(bytes, *at) == Some(0) {
                let empty_urn_at = *at;
                *at = require(at.checked_add(4), "version-context version URN", *at)?;
                if take_version_guid(bytes, at, "version-context asset revision GUID", false)
                    .is_ok()
                {
                    require(View::u32_le_at(bytes, *at), "version-context revision", *at)?;
                    *at = require(at.checked_add(4), "version-context revision", *at)?;
                    return Ok(());
                }
                *at = empty_urn_at;
            }
            take_version_urn(bytes, at)?;
            take_version_guid(bytes, at, "version-context asset revision GUID", true)?;
            require(View::u32_le_at(bytes, *at), "version-context revision", *at)?;
            *at = require(at.checked_add(4), "version-context revision", *at)?;
            Ok(())
        })();
        if full.is_err() {
            *at = full_at;
            require(View::u32_le_at(bytes, *at), "version-context revision", *at)?;
            *at = require(at.checked_add(4), "version-context revision", *at)?;
        }
    }
    Ok(())
}

fn parse_segment_header(bytes: &[u8]) -> Result<(u32, usize), ParseFailure> {
    let (_, at) = require(lp_graphic(bytes, 0, 1..=256), "short segment type name", 0)?;
    let at = require(at.checked_add(4), "segment id", at)?;
    let (_, at) = require(lp_utf16_bounded(bytes, at, 0..=256), "asset GUID", at)?;
    let magic = require(View::u32_le_at(bytes, at), "serializer magic", at)?;
    let at = require(
        at.checked_add(if magic == MODERN_SERIALIZER_MAGIC {
            16
        } else {
            8
        }),
        "serializer integer group",
        at,
    )?;
    require(
        bytes.get(..at),
        "serializer integer group",
        at.min(bytes.len()),
    )?;
    Ok((magic, at))
}

fn parse_error(failure: ParseFailure, stream: &str) -> CodecError {
    CodecError::malformed(format_args!(
        "invalid F3D MetaStream {} at byte {}: {stream}",
        failure.field, failure.offset
    ))
}

/// Read the serializer magic from a `MetaStream` header.
pub(crate) fn serializer_magic(bytes: &[u8], stream: &str) -> Result<u32, CodecError> {
    parse_segment_header(bytes)
        .map(|(magic, _)| magic)
        .map_err(|failure| parse_error(failure, stream))
}

fn parse_inner(bytes: &[u8]) -> Result<(MetaStream, [usize; 2]), ParseFailure> {
    // Header: short segment type name, segment id, asset GUID, serializer
    // magic and its magic-gated integer group, full segment type name, add-in
    // name, and the segment type code.
    let (_, at) = parse_segment_header(bytes)?;
    let (_, at) = require(lp_graphic(bytes, at, 1..=256), "full segment type name", at)?;
    let (_, at) = require(lp_graphic(bytes, at, 0..=256), "add-in name", at)?;
    let mut at = require(at.checked_add(8), "segment type code", at)?;
    require(bytes.get(..at), "segment type code", at.min(bytes.len()))?;

    let count = require(View::u32_le_at(bytes, at), "type count", at)?;
    at = require(at.checked_add(4), "type count", at)?;

    let mut types = Vec::new();

    for _ in 0..count {
        let entry_at = at;
        let type_guid_offset = require(at.checked_add(4), "type GUID", at)?;
        let (type_guid, next) = require(
            lp_graphic(bytes, at, 1..=256).and_then(|(guid, next)| {
                crate::records::mesh::DesignRelaxedGuidText::try_from(guid.to_owned())
                    .ok()
                    .map(|guid| (guid, next))
            }),
            "type GUID",
            at,
        )?;
        at = next;
        let base_type_guid_offset = require(at.checked_add(4), "base type GUID", at)?;
        let (base_type_guid, next) = require(
            lp_graphic(bytes, at, 0..=256).and_then(|(guid, next)| {
                if guid.is_empty() {
                    Some((None, next))
                } else {
                    crate::records::mesh::DesignRelaxedGuidText::try_from(guid.to_owned())
                        .ok()
                        .map(|guid| (Some(guid), next))
                }
            }),
            "base type GUID",
            at,
        )?;
        at = next;
        let version_offset = at;
        let version = require(View::u32_le_at(bytes, at), "type version", at)?;
        at = require(at.checked_add(4), "type version", at)?;
        let (module, next) = require(lp_graphic(bytes, at, 0..=256), "type module", at)?;
        at = next;
        let id_count = usize::try_from(require(
            View::u32_le_at(bytes, at),
            "type entity count",
            at,
        )?)
        .map_err(|_| ParseFailure {
            field: "type entity count",
            offset: at,
        })?;
        let ids_at = require(at.checked_add(4), "type entity count", at)?;
        let ids_end = require(
            id_count
                .checked_mul(8)
                .and_then(|length| length.checked_add(ids_at)),
            "type entity ids",
            ids_at,
        )?;
        require(bytes.get(ids_at..ids_end), "type entity ids", ids_at)?;

        let mut entity_rows = Vec::new();

        let mut id_view = View::over_retained(bytes);
        require(id_view.seek(ids_at), "type entity ids", ids_at)?;
        for index in 0..id_count {
            let value = require(id_view.u64_le(), "type entity ids", id_view.position())?;
            let offset = ids_at
                .checked_add(index.checked_mul(8).ok_or(ParseFailure {
                    field: "type entity ids",
                    offset: ids_at,
                })?)
                .ok_or(ParseFailure {
                    field: "type entity ids",
                    offset: ids_at,
                })?;
            entity_rows.push(crate::records::identity::Located {
                value,
                offset: u64::try_from(offset).map_err(|_| ParseFailure {
                    field: "type entity ids",
                    offset: ids_at,
                })?,
            });
        }
        at = ids_end;
        types.push(SegmentTypeData {
            byte_offset: u64_from_index(entry_at),
            type_guid,
            type_guid_offset: u64_from_index(type_guid_offset),
            base_type_guid: base_type_guid.map_or(
                crate::records::entity_header::BaseTypeGuid::Absent,
                |value| crate::records::entity_header::BaseTypeGuid::Guid {
                    value,
                    offset: u64_from_index(base_type_guid_offset),
                },
            ),
            version,
            version_offset: u64_from_index(version_offset),
            module: module.to_owned(),
            entities: crate::records::identity::ReferenceRun::located(entity_rows),
        });
    }

    // Named entities, the primary record index, and the secondary index.
    let named_entities_at = at;
    require(
        take_counted_run(bytes, &mut at, 8),
        "named-entity index",
        named_entities_at,
    )?;
    let primary_index_at = at;
    let records = require(
        take_record_index(bytes, &mut at),
        "primary record index",
        primary_index_at,
    )?;
    let secondary_index_at = at;
    let secondary_records = require(
        take_record_index(bytes, &mut at),
        "secondary record index",
        secondary_index_at,
    )?;

    // A legacy segment can end after the secondary index, after the
    // next-entity counter, or after the version-context/property suffix.
    if at < bytes.len() {
        let end = require(at.checked_add(8), "next-entity counter", at)?;
        require(bytes.get(at..end), "next-entity counter", at)?;
        at += 8;
    }
    if at < bytes.len() {
        take_version_context(bytes, &mut at)?;
        if at < bytes.len() {
            let properties = require(View::u32_le_at(bytes, at), "property count", at)?;
            at = require(at.checked_add(4), "property count", at)?;
            for _ in 0..properties {
                let (_, next) = require(lp_graphic(bytes, at, 0..=256), "property name", at)?;
                at = require(next.checked_add(4), "property value", next)?;
                require(bytes.get(..at), "property value", at.min(bytes.len()))?;
            }
        }
    }
    if at != bytes.len() {
        return Err(ParseFailure {
            field: "trailing bytes",
            offset: at,
        });
    }
    Ok((
        MetaStream {
            types,
            records,
            secondary_records,
        },
        [primary_index_at, secondary_index_at],
    ))
}

/// Parse one complete `MetaStream` segment and reject any unframed remainder.
pub(crate) fn parse(bytes: &[u8], stream: &str) -> Result<MetaStream, CodecError> {
    parse_inner(bytes)
        .map(|(meta, _)| meta)
        .map_err(|failure| parse_error(failure, stream))
}

/// Change only the `BulkStream` offset of every indexed record.
pub(crate) fn relocate_records(
    bytes: &[u8],
    stream: &str,
    bulk_len: usize,
    relocate: impl Fn(u64) -> Option<u64>,
) -> Result<Vec<u8>, CodecError> {
    let (meta, offsets) = parse_inner(bytes).map_err(|failure| parse_error(failure, stream))?;
    primary_record_frames(&meta, bulk_len)?;
    let mut out = bytes.to_vec();
    for (index, records) in offsets
        .into_iter()
        .zip([meta.records, meta.secondary_records])
    {
        let lanes = out[index + 4..].chunks_exact_mut(16);
        for (entry, lane) in records.into_iter().zip(lanes) {
            let offset = relocate(entry.bulk_offset).ok_or_else(|| {
                CodecError::malformed("F3D Design record offset cannot be relocated")
            })?;
            lane[8..].copy_from_slice(&offset.to_le_bytes());
        }
    }
    Ok(out)
}

/// A run of records after a Design `BulkStream`'s last indexed record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnindexedRecordRun {
    /// Offset of the run's first indexed header, where the indexed extent ends.
    pub(crate) start: usize,
    /// Record index of the run's first header.
    pub(crate) first_record_index: u32,
    /// Indexed headers in the run.
    pub(crate) headers: usize,
}

/// The unindexed suffix whose first header has a lower record index than
/// the header at the greatest offset in either `MetaStream` index.
pub(crate) fn unindexed_record_run(bulk: &[u8], meta: &MetaStream) -> Option<UnindexedRecordRun> {
    let last_indexed = usize::try_from(
        meta.records
            .iter()
            .chain(&meta.secondary_records)
            .map(|record| record.bulk_offset)
            .max()?,
    )
    .ok()?;
    let preceding = indexed_record_header_at(bulk, last_indexed)?;
    let tail_start = last_indexed.checked_add(1)?;
    let mut headers = indexed_record_offsets(bulk.get(tail_start..)?);
    let first = headers.next()?;
    (first.record_index < preceding.record_index).then(|| UnindexedRecordRun {
        start: tail_start + first.offset,
        first_record_index: first.record_index,
        headers: 1 + headers.count(),
    })
}

/// Compact raw indexed-record header stored without allocating a `String` tag.
#[derive(Clone, Copy)]
pub(crate) struct RawIndexedRecordHeader {
    pub(crate) offset: usize,
    pub(crate) record_index: u32,
    pub(crate) class_tag: [u8; 3],
}

impl RawIndexedRecordHeader {
    pub(crate) fn design_class_tag(&self) -> Option<crate::records::references::DesignClassTag> {
        let s = std::str::from_utf8(&self.class_tag).ok()?;
        crate::records::references::DesignClassTag::try_from(s.to_owned()).ok()
    }
}

/// Byte offsets of every indexed-record header in one `BulkStream`, grouped by
/// the record index carried at header offset seven.
pub(crate) struct IndexedRecordOffsets {
    headers: Vec<RawIndexedRecordHeader>,
    by_record_index: std::collections::HashMap<u32, Vec<usize>>,
}

impl IndexedRecordOffsets {
    /// Index every exact indexed-record header in `bytes` in one forward pass.
    pub(crate) fn build(bytes: &[u8]) -> Self {
        let mut headers = Vec::new();
        let mut by_record_index = std::collections::HashMap::<u32, Vec<usize>>::new();
        for at in memchr::memmem::find_iter(bytes, &[3, 0, 0, 0]) {
            let Some(header) = raw_indexed_record_header_at(bytes, at) else {
                continue;
            };
            by_record_index
                .entry(header.record_index)
                .or_default()
                .push(header.offset);
            headers.push(header);
        }
        Self {
            headers,
            by_record_index,
        }
    }

    /// Ascending raw indexed-record headers in stream byte order.
    pub(crate) fn headers(&self) -> &[RawIndexedRecordHeader] {
        &self.headers
    }

    /// Whether any indexed header carries `record_index`.
    pub(crate) fn contains_index(&self, record_index: u32) -> bool {
        self.by_record_index.contains_key(&record_index)
    }

    /// Ascending header offsets carrying `record_index`.
    pub(crate) fn offsets(&self, record_index: u32) -> &[usize] {
        self.by_record_index
            .get(&record_index)
            .map_or(&[], Vec::as_slice)
    }

    /// Record indexes and their ascending header offsets, in ascending record
    /// index order, so that output built from them does not vary between runs.
    pub(crate) fn records(&self) -> impl Iterator<Item = (u32, &[usize])> {
        let mut records = self
            .by_record_index
            .iter()
            .map(|(record_index, offsets)| (*record_index, offsets.as_slice()))
            .collect::<Vec<_>>();
        records.sort_unstable_by_key(|(record_index, _)| *record_index);
        records.into_iter()
    }

    /// The first header at or after `position` that carries `record_index`.
    pub(crate) fn first_at_or_after(&self, position: usize, record_index: u32) -> Option<usize> {
        let offsets = self.offsets(record_index);
        offsets
            .get(offsets.partition_point(|offset| *offset < position))
            .copied()
    }

    /// The first indexed header at or after `position`.
    pub(crate) fn next_header(&self, position: usize) -> Option<RawIndexedRecordHeader> {
        let idx = self
            .headers
            .partition_point(|header| header.offset < position);
        self.headers.get(idx).copied()
    }

    /// The byte offset of the first indexed header at or after `position`.
    pub(crate) fn next_offset(&self, position: usize) -> Option<usize> {
        self.next_header(position).map(|header| header.offset)
    }

    /// The exact raw indexed header starting at `offset`, if present.
    pub(crate) fn header_at(&self, offset: usize) -> Option<RawIndexedRecordHeader> {
        self.headers
            .binary_search_by_key(&offset, |header| header.offset)
            .ok()
            .map(|idx| self.headers[idx])
    }

    /// Consecutive header offsets carrying `record_index`, each pair delimiting
    /// one frame of that record.
    pub(crate) fn frames(&self, record_index: u32) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.offsets(record_index)
            .windows(2)
            .map(|pair| (pair[0], pair[1]))
    }
}

/// Validated indexed-record identity and byte offset.
pub(crate) struct IndexedRecordHeader {
    pub(crate) offset: usize,
    pub(crate) record_index: u32,
    pub(crate) class_tag: crate::records::references::DesignClassTag,
}

pub(crate) fn raw_indexed_record_header_at(
    bytes: &[u8],
    at: usize,
) -> Option<RawIndexedRecordHeader> {
    if View::u32_le_at(bytes, at)? != 3 {
        return None;
    }
    let tag: [u8; 3] = bytes.get(at + 4..at + 7)?.try_into().ok()?;
    if !tag.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(RawIndexedRecordHeader {
        offset: at,
        record_index: View::u32_le_at(bytes, at + 7)?,
        class_tag: tag,
    })
}

pub(crate) fn indexed_record_header_at(bytes: &[u8], at: usize) -> Option<IndexedRecordHeader> {
    let raw = raw_indexed_record_header_at(bytes, at)?;
    Some(IndexedRecordHeader {
        offset: raw.offset,
        record_index: raw.record_index,
        class_tag: raw.design_class_tag()?,
    })
}

pub(crate) fn next_indexed_record_offset(bytes: &[u8], position: usize) -> Option<usize> {
    indexed_record_offsets(bytes.get(position..)?)
        .next()
        .map(|header| position + header.offset)
}

/// Header offsets of every indexed record whose class tag is three characters.
///
/// A class tag is `256` plus an index into the segment's own type table, so a
/// tag reaches four characters only in a segment registering more than 744
/// types. No segment registers that many.
pub(crate) fn indexed_record_offsets(
    bytes: &[u8],
) -> impl Iterator<Item = IndexedRecordHeader> + '_ {
    memchr::memmem::find_iter(bytes, &[3, 0, 0, 0])
        .filter_map(|at| indexed_record_header_at(bytes, at))
}

pub(crate) fn next_indexed_record_offset_with_index(
    bytes: &[u8],
    mut position: usize,
    record_index: u32,
) -> Option<usize> {
    loop {
        let offset = next_indexed_record_offset(bytes, position)?;
        if indexed_record_header_at(bytes, offset)
            .is_some_and(|header| header.record_index == record_index)
        {
            return Some(offset);
        }
        position = offset.checked_add(1)?;
    }
}

#[cfg(test)]
mod tests {
    use super::{MetaStream, RecordIndex, RecordIndexEntry};
    use crate::test_support::streams_fixture::design_metastream;
    use crate::test_support::{lp_ascii, lp_utf16};

    use super::primary_record_frames;

    use super::parse;

    fn stream_prefix() -> Vec<u8> {
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, "ACT");
        bytes.extend_from_slice(&0u32.to_le_bytes());
        lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
        bytes.extend_from_slice(&1234u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 12]);
        lp_ascii(&mut bytes, "FusionACTSegmentType");
        lp_ascii(&mut bytes, "Fusion");
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&[0; 16]);
        bytes
    }

    #[test]
    fn rejects_unframed_empty_input() {
        assert!(parse(&[], "empty").is_err());
    }

    #[test]
    fn parses_asset_identity_joined_to_version_urn() {
        let mut bytes = stream_prefix();
        bytes.extend_from_slice(&15u64.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        lp_utf16(
            &mut bytes,
            "11111111-2222-3333-4444-555555555555_urn:synthetic:version:1",
        );
        lp_utf16(&mut bytes, "66666666-7777-8888-9999-aaaaaaaaaaaa");
        lp_utf16(&mut bytes, "urn:synthetic:version:2");
        lp_utf16(&mut bytes, "bbbbbbbb-cccc-dddd-eeee-ffffffffffff");
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        parse(&bytes, "joined-asset").expect("joined asset identity");

        let mut bad = bytes.clone();
        let at = bad.windows(2).position(|w| w == b"_\0").expect("separator");
        bad[at] = b'-';
        assert!(parse(&bad, "bad-joined-asset").is_err());
    }

    #[test]
    fn parses_present_version_context_before_properties() {
        let mut bytes = stream_prefix();
        bytes.extend_from_slice(&15u64.to_le_bytes());
        let presence_at = bytes.len();
        bytes.extend_from_slice(&1u32.to_le_bytes());
        let context_at = bytes.len();
        bytes.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        let asset_guid_at = bytes.len();
        for value in [
            "11111111-2222-3333-4444-555555555555",
            "66666666-7777-8888-9999-aaaaaaaaaaaa",
        ] {
            lp_utf16(&mut bytes, value);
        }
        lp_utf16(&mut bytes, "urn:synthetic:version:2");
        lp_utf16(&mut bytes, "bbbbbbbb-cccc-dddd-eeee-ffffffffffff");
        bytes.extend_from_slice(&2u32.to_le_bytes());
        let properties_at = bytes.len();
        bytes.extend_from_slice(&2u32.to_le_bytes());
        for (name, value) in [("Application", 1u32), ("Server", 1)] {
            lp_ascii(&mut bytes, name);
            bytes.extend_from_slice(&value.to_le_bytes());
        }

        let parsed = parse(&bytes, "version-context").expect("framed version context");
        assert!(parsed.types.is_empty());
        assert!(parsed.records.is_empty());

        let mut padded = bytes.clone();
        padded.splice(asset_guid_at..asset_guid_at, [0; 4]);
        parse(&padded, "padded-version-context").expect("zero-padded version context");

        let mut alternate_presence = bytes.clone();
        alternate_presence[presence_at..presence_at + 4].copy_from_slice(&4u32.to_le_bytes());
        let context = bytes[context_at..properties_at].to_vec();
        for _ in 0..3 {
            alternate_presence.splice(properties_at..properties_at, context.iter().copied());
        }
        parse(&alternate_presence, "alternate-version-context").expect("four version contexts");

        let mut short = stream_prefix();
        short.extend_from_slice(&15u64.to_le_bytes());
        short.extend_from_slice(&1u32.to_le_bytes());
        short.extend_from_slice(&0x8877_6655_4433_2211u64.to_le_bytes());
        for guid in [
            "11111111-2222-3333-4444-555555555555",
            "66666666-7777-8888-9999-aaaaaaaaaaaa",
        ] {
            short.extend_from_slice(&0u32.to_le_bytes());
            lp_utf16(&mut short, guid);
        }
        short.extend_from_slice(&0u32.to_le_bytes());
        parse(&short, "short-version-context").expect("short version context");

        let mut legacy_full = stream_prefix();
        legacy_full.extend_from_slice(&15u64.to_le_bytes());
        legacy_full.extend_from_slice(&1u32.to_le_bytes());
        legacy_full.extend_from_slice(&0x7766_5544_3322_1100u64.to_le_bytes());
        legacy_full.extend_from_slice(&0u32.to_le_bytes());
        lp_utf16(&mut legacy_full, "11111111-2222-3333-4444-555555555555");
        lp_utf16(&mut legacy_full, "urn:synthetic:legacy-version:3");
        lp_utf16(&mut legacy_full, "bbbbbbbb-cccc-dddd-eeee-ffffffffffff");
        legacy_full.extend_from_slice(&3u32.to_le_bytes());
        legacy_full.extend_from_slice(&0u32.to_le_bytes());
        parse(&legacy_full, "legacy-full-version-context")
            .expect("legacy full version context without a revision GUID");

        let mut invalid_presence = stream_prefix();
        invalid_presence.extend_from_slice(&15u64.to_le_bytes());
        invalid_presence.extend_from_slice(&65u32.to_le_bytes());
        assert!(parse(&invalid_presence, "invalid-version-context").is_err());
        assert!(parse(&bytes[..bytes.len() - 1], "truncated-version-context").is_err());
    }

    fn empty_urn_contexts(urn_to_guid: &[u8]) -> Vec<u8> {
        let mut bytes = stream_prefix();
        bytes.extend_from_slice(&15u64.to_le_bytes());
        bytes.extend_from_slice(&2u32.to_le_bytes());
        for (token, revision_guid) in [
            (
                0x1122_3344_5566_7788u64,
                "00000000-0000-0000-0000-000000000000",
            ),
            (
                0x8877_6655_4433_2211,
                "66666666-7777-8888-9999-aaaaaaaaaaaa",
            ),
        ] {
            bytes.extend_from_slice(&token.to_le_bytes());
            lp_utf16(&mut bytes, "11111111-2222-3333-4444-555555555555");
            lp_utf16(&mut bytes, revision_guid);
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(urn_to_guid);
            lp_utf16(&mut bytes, "bbbbbbbb-cccc-dddd-eeee-ffffffffffff");
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn parses_a_full_version_context_with_an_empty_version_urn() {
        let mut bytes = empty_urn_contexts(&[]);
        parse(&bytes, "empty-urn-contexts").expect("contexts close the stream");

        bytes.extend_from_slice(&1u32.to_le_bytes());
        lp_ascii(&mut bytes, "Synthetic");
        bytes.extend_from_slice(&29u32.to_le_bytes());
        parse(&bytes, "empty-urn-contexts-properties").expect("properties close the stream");
    }

    #[test]
    fn an_empty_version_urn_is_directly_followed_by_its_asset_revision_guid() {
        let zero_prefixed = empty_urn_contexts(&[0; 4]);
        assert!(parse(&zero_prefixed, "empty-urn-zero-prefixed-guid").is_err());

        let bytes = empty_urn_contexts(&[]);
        assert!(parse(&bytes[..bytes.len() - 4], "empty-urn-without-revision").is_err());
    }

    #[test]
    fn rejects_primary_index_count_beyond_the_stream_extent() {
        let mut bytes = stream_prefix();
        let primary_count = bytes.len() - 8;
        bytes[primary_count..primary_count + 4].copy_from_slice(&u32::MAX.to_le_bytes());

        assert!(parse(&bytes, "oversized-primary-index").is_err());
    }

    fn version_contexts(count: u32) -> (Vec<u8>, usize) {
        let mut bytes = stream_prefix();
        bytes.extend_from_slice(&17u64.to_le_bytes());
        let count_at = bytes.len();
        bytes.extend_from_slice(&count.to_le_bytes());
        for ordinal in 0..count {
            bytes.extend_from_slice(&19u64.to_le_bytes());
            lp_utf16(&mut bytes, "11111111-2222-3333-4444-555555555555");
            lp_utf16(&mut bytes, "66666666-7777-8888-9999-aaaaaaaaaaaa");
            if ordinal % 2 == 0 {
                lp_utf16(&mut bytes, "urn:synthetic:version:23");
                lp_utf16(&mut bytes, "bbbbbbbb-cccc-dddd-eeee-ffffffffffff");
            }
            bytes.extend_from_slice(&23u32.to_le_bytes());
        }
        (bytes, count_at)
    }

    #[test]
    fn parses_version_context_count_above_64() {
        let (mut bytes, _) = version_contexts(67);
        parse(&bytes, "counted-contexts").expect("contexts close the stream");

        bytes.extend_from_slice(&1u32.to_le_bytes());
        lp_ascii(&mut bytes, "Synthetic");
        bytes.extend_from_slice(&29u32.to_le_bytes());
        let parsed =
            parse(&bytes, "counted-contexts-properties").expect("properties close the stream");
        assert!(parsed.types.is_empty());
        assert!(parsed.records.is_empty());
        assert!(parsed.secondary_records.is_empty());
    }

    #[test]
    fn rejects_version_context_count_mismatches_and_unframed_tail() {
        let (bytes, count_at) = version_contexts(67);
        for count in [66u32, 68, u32::MAX] {
            let mut invalid = bytes.clone();
            invalid[count_at..count_at + 4].copy_from_slice(&count.to_le_bytes());
            assert!(parse(&invalid, "context-count-mismatch").is_err());
        }
        assert!(parse(&bytes[..bytes.len() - 1], "truncated-contexts").is_err());
        let mut trailing = bytes;
        trailing.push(0);
        assert!(parse(&trailing, "context-trailing-byte").is_err());
    }

    #[test]
    fn retains_both_record_indexes() {
        let mut bytes = stream_prefix();
        bytes.truncate(bytes.len() - 8);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&11u64.to_le_bytes());
        bytes.extend_from_slice(&3u64.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&11u64.to_le_bytes());
        bytes.extend_from_slice(&5u64.to_le_bytes());

        let parsed = parse(&bytes, "indexed").expect("both indexes are framed");
        assert_eq!(
            parsed.records,
            [RecordIndexEntry {
                entity_id: 11,
                bulk_offset: 3,
            }]
        );
        assert_eq!(
            parsed.secondary_records,
            [RecordIndexEntry {
                entity_id: 11,
                bulk_offset: 5,
            }]
        );
    }

    const TYPE: &str = "11111111-2222-3333-4444-555555555555";

    /// The records `first`, whose header holds `tag` and a u64 index, and 9 of
    /// the first type row. The second row of the type registers `first` too.
    fn two_records(first: u64, tag: &str) -> (Vec<u8>, MetaStream) {
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, tag);
        bytes.extend_from_slice(&first.to_le_bytes());
        let second = u64::try_from(bytes.len()).unwrap();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&9_u32.to_le_bytes());
        let row =
            |entities| crate::design::test_support::design_type(TYPE, None, 0, "Test", entities);
        let record = |entity_id, bulk_offset| RecordIndexEntry {
            entity_id,
            bulk_offset,
        };
        let meta = MetaStream {
            types: vec![row(vec![first, 9]), row(vec![first])],
            records: vec![record(first, 0), record(9, second)],
            secondary_records: Vec::new(),
        };
        (bytes, meta)
    }

    #[test]
    fn an_unread_header_costs_its_own_record() {
        for (tag, entities) in [("256", vec![7, 9]), ("300", vec![9]), ("bad", vec![9])] {
            let (bytes, meta) = two_records(7, tag);
            let index = RecordIndex::new(&bytes, &meta).unwrap();
            let typed = index.typed("Test", &TYPE.to_ascii_uppercase());
            let read = typed.iter().map(|record| record.frame.entity_id);
            assert_eq!(read.collect::<Vec<_>>(), entities, "{tag}");
            assert!(index.typed("Other", TYPE).is_empty());
            assert_eq!(index.frames().len(), 2);
        }
    }

    #[test]
    fn a_header_stores_its_entity_in_four_or_eight_bytes() {
        let wide = u64::from(u32::MAX) + 9;
        let (bytes, meta) = two_records(wide, "256");
        let index = RecordIndex::new(&bytes, &meta).unwrap();
        assert_eq!(index.record(wide, 0).unwrap().members.len(), 15);
        assert_eq!(index.record(9, 0).unwrap().members.len(), 11);
        assert!(index.record(8, 0).is_none());
    }

    #[test]
    fn the_header_selects_the_row_of_an_entity_that_two_rows_register() {
        for (tag, row) in [("256", 0), ("257", 1)] {
            let (bytes, meta) = two_records(7, tag);
            let index = RecordIndex::new(&bytes, &meta).unwrap();
            assert!(index.record(7, row).is_some());
            assert!(index.record(7, 1 - row).is_none());
            assert!(std::ptr::eq(
                index.typed("Test", TYPE)[0].design_type,
                &raw const meta.types[row]
            ));
        }
    }

    #[test]
    fn primary_index_frames_use_the_secondary_header_as_the_member_boundary() {
        let meta = MetaStream {
            types: Vec::new(),
            records: vec![
                RecordIndexEntry {
                    entity_id: 11,
                    bulk_offset: 3,
                },
                RecordIndexEntry {
                    entity_id: 12,
                    bulk_offset: 9,
                },
            ],
            secondary_records: vec![RecordIndexEntry {
                entity_id: 11,
                bulk_offset: 7,
            }],
        };

        let frames = primary_record_frames(&meta, 14).expect("ordered primary extents");
        assert_eq!(frames[0].start, 3);
        assert_eq!(frames[0].member_end, 7);
        assert_eq!(frames[0].end, 9);
        assert_eq!(frames[1].start, 9);
        assert_eq!(frames[1].member_end, 14);
        assert_eq!(frames[1].end, 14);

        let empty = MetaStream {
            types: Vec::new(),
            records: Vec::new(),
            secondary_records: Vec::new(),
        };
        assert!(primary_record_frames(&empty, 0)
            .expect("an empty primary index has no frames")
            .is_empty());

        let empty_last = MetaStream {
            types: Vec::new(),
            records: vec![RecordIndexEntry {
                entity_id: 11,
                bulk_offset: 14,
            }],
            secondary_records: Vec::new(),
        };
        assert!(primary_record_frames(&empty_last, 14).is_err());

        let repeated_offset = MetaStream {
            types: Vec::new(),
            records: vec![
                RecordIndexEntry {
                    entity_id: 11,
                    bulk_offset: 3,
                },
                RecordIndexEntry {
                    entity_id: 12,
                    bulk_offset: 3,
                },
            ],
            secondary_records: Vec::new(),
        };
        assert!(primary_record_frames(&repeated_offset, 14).is_err());

        let secondary_outside_primary = MetaStream {
            types: Vec::new(),
            records: vec![RecordIndexEntry {
                entity_id: 11,
                bulk_offset: 3,
            }],
            secondary_records: vec![RecordIndexEntry {
                entity_id: 11,
                bulk_offset: 14,
            }],
        };
        assert!(matches!(
            primary_record_frames(&secondary_outside_primary, 14),
            Err(cadmpeg_core::CodecError::Malformed(_))
        ));
    }
    #[test]
    fn design_type_table_attributes_each_entry_to_its_own_type() {
        let first = "11111111-1111-1111-1111-111111111111";
        let second = "22222222-2222-2222-2222-222222222222";
        let third = "33333333-3333-3333-3333-333333333333";
        let base = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        // The middle entry is a root type: its base GUID is the empty string, so
        // its length prefix is a four-byte zero run rather than a GUID.
        let bytes = design_metastream(&[
            (first, base, 3, "Fusion", &[10, 11]),
            (second, "", 7, "MSketch", &[20]),
            (third, second, 11, "Body", &[30, 31, 32]),
        ]);
        let types = parse(&bytes, "synthetic MetaStream")
            .expect("a segment closing on its own end parses")
            .types;
        assert_eq!(types.len(), 3);

        // Every field of an entry belongs to that entry, not to its successor.
        assert_eq!(types[0].type_guid.as_str(), first);
        assert_eq!(
            types[0]
                .base_type_guid
                .value()
                .map(crate::records::mesh::DesignRelaxedGuidText::as_str),
            Some(base)
        );
        assert_eq!(types[0].version, 3);
        assert_eq!(types[0].module, "Fusion");
        assert_eq!(
            types[0].entities.values().copied().collect::<Vec<_>>(),
            [10, 11]
        );

        assert_eq!(types[1].type_guid.as_str(), second);
        assert_eq!(
            types[1].base_type_guid,
            crate::records::entity_header::BaseTypeGuid::Absent
        );

        assert_eq!(types[1].version, 7);
        assert_eq!(
            types[1].module,
            crate::records::entity_header::DESIGN_MODULE_SKETCH
        );
        assert_eq!(
            types[1].entities.values().copied().collect::<Vec<_>>(),
            [20]
        );

        assert_eq!(types[2].type_guid.as_str(), third);
        assert_eq!(
            types[2]
                .base_type_guid
                .value()
                .map(crate::records::mesh::DesignRelaxedGuidText::as_str),
            Some(second)
        );
        assert_eq!(types[2].version, 11);
        assert_eq!(
            types[2].module,
            crate::records::entity_header::DESIGN_MODULE_BODY
        );
        assert_eq!(
            types[2].entities.values().copied().collect::<Vec<_>>(),
            [30, 31, 32]
        );

        // Every reported offset addresses the field it names.
        let string_at = |offset: u64, length: usize| {
            std::str::from_utf8(
                &bytes[usize::try_from(offset).expect("fixture offset fits address space")
                    ..usize::try_from(offset).expect("fixture offset fits address space") + length],
            )
            .expect("ASCII field")
            .to_owned()
        };
        let u32_at = |offset: u64| {
            u32::from_le_bytes(
                bytes[usize::try_from(offset).expect("fixture offset fits address space")
                    ..usize::try_from(offset).expect("fixture offset fits address space") + 4]
                    .try_into()
                    .expect("4-byte field"),
            )
        };
        for design_type in &types {
            assert!(design_type.byte_offset < design_type.type_guid_offset);
            assert_eq!(
                string_at(design_type.type_guid_offset, 36),
                design_type.type_guid.as_str()
            );
            assert_eq!(u32_at(design_type.version_offset), design_type.version);
            if let crate::records::entity_header::BaseTypeGuid::Guid { value, offset } =
                &design_type.base_type_guid
            {
                assert_eq!(string_at(*offset, 36), value.as_str());
            }
            let Some(entities) = design_type.entities.located_rows() else {
                panic!("parsed entity locations");
            };
            for crate::records::identity::Located {
                value: entity_id,
                offset,
            } in entities
            {
                assert_eq!(
                    u64::from_le_bytes(
                        bytes[usize::try_from(*offset).expect("fixture offset fits address space")
                            ..usize::try_from(*offset).expect("fixture offset fits address space")
                                + 8]
                            .try_into()
                            .expect("8-byte field")
                    ),
                    *entity_id
                );
            }
        }

        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(parse(&trailing, "trailing MetaStream").is_err());
        assert!(parse(&bytes[..bytes.len() - 1], "truncated MetaStream").is_err());
        assert!(parse(&bytes[..bytes.len() - 4], "property-free MetaStream").is_ok());
    }
}
