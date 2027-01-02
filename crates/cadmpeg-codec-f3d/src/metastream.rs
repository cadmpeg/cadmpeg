// SPDX-License-Identifier: Apache-2.0
//! Shared Fusion `MetaStream` segment framing.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_core::bytes::take_at;
use std::collections::HashSet;

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::{bounded_len, u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};

use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_f3d_native::bytes::{lp_ascii_filtered_view, lp_ascii_strict, lp_utf16_bounded};
use cadmpeg_f3d_native::records::entity_header::SegmentTypeData;
use cadmpeg_f3d_native::records::references::tagged_row;

/// Serializer magic that selects the modern `MetaStream` header group.
pub(crate) const MODERN_SERIALIZER_MAGIC: u32 = 1234;

const MIN_VERSION_CONTEXT_LEN: usize = 8 + 2 * (4 + 36 * 2) + 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RecordIndexEntry {
    pub(crate) entity_id: u64,
    pub(crate) bulk_offset: u64,
}

#[derive(Clone)]
pub(crate) struct MetaStream {
    pub(crate) types: Vec<SegmentTypeData>,
    pub(crate) records: Vec<RecordIndexEntry>,
    pub(crate) secondary_records: Vec<RecordIndexEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PrimaryRecordFrame {
    pub(crate) entity_id: u64,
    pub(crate) start: usize,
    pub(crate) member_end: usize,
    pub(crate) end: usize,
}

/// The class tag of the header of record `record_index` that stands at `at`.
pub(crate) fn exact_indexed_header_at(
    bytes: &[u8],
    at: usize,
    record_index: impl Into<u64>,
) -> Option<&str> {
    let record_index = record_index.into();
    let (tag, after_tag) = lp_ascii_filtered_view(bytes, at, 3..=3, u8::is_ascii_digit)?;
    let index = bytes.get(after_tag..)?;
    (View::u32_le_at(index, 0).map(u64::from) == Some(record_index)
        || View::u64_le_at(index, 0) == Some(record_index))
    .then_some(tag)
}

/// The `(type_guid, module)` of a sketch curve base row in a Design metastream.
pub(crate) const SKETCH_CURVE_BASE_TYPE: (&str, &str) =
    ("9FF71F46-205F-484B-A2B5-A245D0D8FE33", "Geometry");

/// The version of the sole type row matching `guid` (and `module`, if stated).
pub(crate) fn sole_type_version<'a>(
    rows: impl Iterator<Item = (&'a str, &'a str, u32)>,
    (guid, module): (&str, Option<&str>),
) -> Option<u32> {
    let mut matched = rows
        .filter(|&(row_module, row_guid, _)| {
            module.is_none_or(|m| row_module == m) && row_guid.eq_ignore_ascii_case(guid)
        })
        .map(|(_, _, version)| version);
    let version = matched.next()?;
    matched.next().is_none().then_some(version)
}

/// The ordinal of the only row of `rows` that registers each entity, and `None`
/// for an entity that two rows register. A repeat in one row is one
/// registration.
pub(crate) fn sole_rows<'a>(
    rows: impl IntoIterator<Item = (usize, &'a SegmentTypeData)>,
) -> FastMap<u64, Option<usize>> {
    let mut sole = FastMap::default();
    for (ordinal, row) in rows {
        for &entity in row.entities.values() {
            insert_consistent(&mut sole, entity, ordinal);
        }
    }
    sole
}

/// The type row of each entity that only one of `rows` registers.
pub(crate) fn sole_types<'a>(
    rows: impl IntoIterator<Item = &'a SegmentTypeData>,
) -> FastMap<u64, &'a SegmentTypeData> {
    let rows = rows.into_iter().collect::<Vec<_>>();
    sole_rows(rows.iter().copied().enumerate())
        .into_iter()
        .filter_map(|(entity, row)| Some((entity, rows[row?])))
        .collect()
}

/// The answer of [`sole_rows`] for one entity.
pub(crate) fn sole_row<'a>(
    rows: impl IntoIterator<Item = (usize, &'a SegmentTypeData)>,
    entity: u64,
) -> Option<(usize, &'a SegmentTypeData)> {
    let mut rows = rows
        .into_iter()
        .filter(|(_, row)| row.entities.values().any(|value| *value == entity));
    rows.next().filter(|_| rows.next().is_none())
}

/// Whether any of `rows` registers `entity` with the type `guid`.
pub(crate) fn registered_as<'a>(
    rows: impl IntoIterator<Item = &'a SegmentTypeData>,
    entity: u64,
    guid: &str,
) -> bool {
    rows.into_iter()
        .any(|row| row.is_type(guid) && row.entities.values().any(|value| *value == entity))
}

/// The type GUIDs of all the rows that register each entity. A reference that
/// states a type agrees with any of them ([`registered_as`]); a reader that
/// needs the one type of an entity asks [`sole_types`].
#[derive(Default)]
pub(crate) struct RegisteredTypes<'a>(FastMap<u64, Vec<&'a str>>);

impl<'a> RegisteredTypes<'a> {
    pub(crate) fn insert(&mut self, entity: u64, guid: &'a str) {
        self.0.entry(entity).or_default().push(guid);
    }

    pub(crate) fn of(&self, entity: u64) -> &[&'a str] {
        self.0.get(&entity).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn has(&self, entity: u64, guid: &str) -> bool {
        self.of(entity)
            .iter()
            .any(|registered| registered.eq_ignore_ascii_case(guid))
    }
}

impl<'a> FromIterator<(u64, &'a str)> for RegisteredTypes<'a> {
    fn from_iter<I: IntoIterator<Item = (u64, &'a str)>>(rows: I) -> Self {
        let mut types = Self::default();
        for (entity, guid) in rows {
            types.insert(entity, guid);
        }
        types
    }
}

impl MetaStream {
    pub(crate) fn registered_types(&self) -> RegisteredTypes<'_> {
        self.types
            .iter()
            .flat_map(|row| {
                let guid = row.type_guid.as_str();
                row.entities.values().map(move |entity| (*entity, guid))
            })
            .collect()
    }

    /// The only type row of each entity ([`sole_rows`]).
    pub(crate) fn registrations(&self) -> FastMap<u64, Option<usize>> {
        sole_rows(self.types.iter().enumerate())
    }

    /// Entity IDs registered by any type row satisfying `predicate`.
    pub(crate) fn entities_matching<'a>(
        &'a self,
        predicate: impl Fn(&SegmentTypeData) -> bool + 'a,
    ) -> impl Iterator<Item = u64> + 'a {
        self.types
            .iter()
            .filter(move |row| predicate(row))
            .flat_map(|row| row.entities.values().copied())
    }

    /// Entity IDs registered by any type row whose GUID matches `guid`.
    pub(crate) fn entities_for_guid<'a>(&'a self, guid: &'a str) -> impl Iterator<Item = u64> + 'a {
        self.entities_matching(move |row| row.is_type(guid))
    }

    /// The version of each entity that a row of type `guid` registers, and
    /// `None` where another row of any type registers the entity too.
    pub(crate) fn typed_versions(&self, guid: &str) -> FastMap<u64, Option<u32>> {
        let typed = || self.types.iter().filter(|row| row.is_type(guid));
        if typed().next().is_none() {
            return FastMap::default();
        }
        let sole = self.registrations();
        typed()
            .flat_map(|row| row.entities.values())
            .map(|entity| {
                let row = sole.get(entity).copied().flatten();
                (*entity, row.map(|row| self.types[row].version))
            })
            .collect()
    }

    pub(crate) fn tagged_type(&self, tag: &str) -> Option<(usize, &SegmentTypeData)> {
        let row = tagged_row(tag)?;
        Some((row, self.types.get(row)?))
    }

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

    pub(crate) fn registered_tag<'b>(
        &self,
        registered: &HashSet<(usize, u64)>,
        bytes: &'b [u8],
        frame: &PrimaryRecordFrame,
    ) -> Result<(&'b str, usize), CodecError> {
        let entity = frame.entity_id;
        let tag = exact_indexed_header_at(&bytes[..frame.member_end], frame.start, entity)
            .ok_or_else(|| {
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

pub(crate) fn primary_record_frames(
    meta: &MetaStream,
    bulk_len: usize,
) -> Result<Vec<PrimaryRecordFrame>, CodecError> {
    index_frames(meta, bulk_len).map(|(frames, _)| frames)
}

fn index_frames(
    meta: &MetaStream,
    bulk_len: usize,
) -> Result<(Vec<PrimaryRecordFrame>, FastMap<u64, usize>), CodecError> {
    let mut frames = Vec::new();
    frames
        .try_reserve_exact(meta.records.len())
        .map_err(|_| CodecError::Malformed("F3D primary record frame allocation failed".into()))?;

    let mut primary_by_entity = FastMap::with_capacity_and_hasher(
        meta.records.len(),
        cadmpeg_ir::identity_hash::FastBuildHasher::default(),
    );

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
        let end = ordinal
            .checked_add(1)
            .and_then(|next| meta.records.get(next))
            .map_or_else(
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

    let mut secondary_entities = FastSet::with_capacity_and_hasher(
        meta.secondary_records.len(),
        cadmpeg_ir::identity_hash::FastBuildHasher::default(),
    );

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

#[derive(Clone, Copy)]
pub(crate) struct TypedRecord<'a> {
    pub(crate) frame: PrimaryRecordFrame,
    pub(crate) members: &'a [u8],
    pub(crate) design_type: &'a SegmentTypeData,
}

pub(crate) struct RecordIndex<'a> {
    bytes: &'a [u8],
    types: &'a [SegmentTypeData],
    frames: Vec<PrimaryRecordFrame>,
    by_entity: FastMap<u64, usize>,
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

    pub(crate) fn frames(&self) -> &[PrimaryRecordFrame] {
        &self.frames
    }

    pub(crate) fn record(&self, entity: u64, row: usize) -> Option<TypedRecord<'a>> {
        self.read(self.frames[*self.by_entity.get(&entity)?], row)
    }

    /// The records of a type.
    pub(crate) fn typed(&self, module: &str, type_guid: &str) -> Vec<TypedRecord<'a>> {
        (self.registered(module, type_guid))
            .filter_map(|(_, record)| record)
            .collect()
    }

    /// The frames that the type table gives to a type, each with its record
    /// where the class tag selects a row of that type.
    pub(crate) fn registered(
        &self,
        module: &str,
        type_guid: &str,
    ) -> impl Iterator<Item = (PrimaryRecordFrame, Option<TypedRecord<'a>>)> + '_ {
        let mut rows = FastMap::<u64, Vec<usize>>::default();
        for (ordinal, row) in self.types.iter().enumerate() {
            if row.module == module && row.is_type(type_guid) {
                for &entity in row.entities.values() {
                    rows.entry(entity).or_default().push(ordinal);
                }
            }
        }
        self.frames.iter().filter_map(move |frame| {
            let rows = rows.get(&frame.entity_id)?;
            let record = rows.iter().find_map(|&row| self.read(*frame, row));
            Some((*frame, record))
        })
    }

    fn read(&self, frame: PrimaryRecordFrame, row: usize) -> Option<TypedRecord<'a>> {
        let members = self.bytes.get(frame.start..frame.member_end)?;
        let tag = exact_indexed_header_at(members, 0, frame.entity_id)?;
        (tagged_row(tag) == Some(row)).then_some(TypedRecord {
            frame,
            members,
            design_type: self.types.get(row)?,
        })
    }
}

fn take_counted_run(bytes: &[u8], at: &mut usize, stride: usize) -> Option<()> {
    let count = usize::try_from(View::u32_le_at(bytes, *at)?).ok()?;
    let mut start = at.checked_add(4)?;
    cadmpeg_core::bytes::take_at(bytes, &mut start, count.checked_mul(stride)?)?;
    *at = start;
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
        require(take_at(bytes, at, 8), "version-context token", *at)?;
        take_version_asset(bytes, at)?;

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

pub(crate) fn serializer_magic(bytes: &[u8], stream: &str) -> Result<u32, CodecError> {
    parse_segment_header(bytes)
        .map(|(magic, _)| magic)
        .map_err(|failure| parse_error(failure, stream))
}

fn parse_inner(bytes: &[u8]) -> Result<(MetaStream, [usize; 2]), ParseFailure> {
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
                cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(guid.to_owned())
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
                    cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                        guid.to_owned(),
                    )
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
            entity_rows.push(cadmpeg_f3d_native::records::identity::Located {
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
                cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Absent,
                |value| cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
                    value,
                    offset: u64_from_index(base_type_guid_offset),
                },
            ),
            version,
            version_offset: u64_from_index(version_offset),
            module: module.to_owned(),
            entities: cadmpeg_f3d_native::records::identity::ReferenceRun::located(entity_rows),
        });
    }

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

    if at < bytes.len() {
        let counter_at = at;
        require(
            take_at(bytes, &mut at, 8),
            "next-entity counter",
            counter_at,
        )?;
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

pub(crate) fn parse(bytes: &[u8], stream: &str) -> Result<MetaStream, CodecError> {
    parse_inner(bytes)
        .map(|(meta, _)| meta)
        .map_err(|failure| parse_error(failure, stream))
}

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
        let lanes_start = index
            .checked_add(4)
            .ok_or_else(|| CodecError::malformed("F3D MetaStream index offset overflows"))?;
        let lanes = out[lanes_start..].chunks_exact_mut(16);
        for (entry, lane) in records.into_iter().zip(lanes) {
            let offset = relocate(entry.bulk_offset).ok_or_else(|| {
                CodecError::malformed("F3D Design record offset cannot be relocated")
            })?;
            lane[8..].copy_from_slice(&offset.to_le_bytes());
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnindexedRecordRun {
    pub(crate) start: usize,
    pub(crate) first_record_index: u32,
    pub(crate) headers: usize,
}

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
    (first.record_index < preceding.record_index).then(|| {
        let start = tail_start.checked_add(first.offset)?;
        let header_count = 1_usize.checked_add(headers.count())?;
        Some(UnindexedRecordRun {
            start,
            first_record_index: first.record_index,
            headers: header_count,
        })
    })?
}

#[derive(Clone, Copy)]
pub(crate) struct RawIndexedRecordHeader {
    pub(crate) offset: usize,
    pub(crate) record_index: u32,
    pub(crate) class_tag: [u8; 3],
}

impl RawIndexedRecordHeader {
    pub(crate) fn design_class_tag(
        &self,
    ) -> Option<cadmpeg_f3d_native::records::references::DesignClassTag> {
        let s = std::str::from_utf8(&self.class_tag).ok()?;
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from(s.to_owned()).ok()
    }
}

/// `BulkStream` offsets the primary index names, by entity id.
pub(crate) fn primary_header_offsets(primary: &[RecordIndexEntry]) -> FastMap<u64, usize> {
    primary
        .iter()
        .filter_map(|entry| Some((entry.entity_id, usize::try_from(entry.bulk_offset).ok()?)))
        .collect()
}

pub(crate) struct IndexedRecordOffsets {
    headers: Vec<RawIndexedRecordHeader>,
    offsets_pool: Vec<usize>,
    /// Pre-sorted `(record_index, start, len)` slices into `offsets_pool`.
    entries: Vec<(u32, usize, usize)>,
    by_record_index: cadmpeg_f3d_native::history_records::fast_map::FastMap<u32, (usize, usize)>,
}

static LEN3_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&[3, 0, 0, 0]));

impl IndexedRecordOffsets {
    pub(crate) fn build(bytes: &[u8]) -> Self {
        let mut headers = Vec::new();
        for at in LEN3_FINDER.find_iter(bytes) {
            let Some(header) = raw_indexed_record_header_at(bytes, at) else {
                continue;
            };
            headers.push(header);
        }
        Self::from_headers(headers)
    }

    pub(crate) fn from_headers(headers: Vec<RawIndexedRecordHeader>) -> Self {
        let mut order: Vec<(u32, usize)> =
            headers.iter().map(|h| (h.record_index, h.offset)).collect();
        order.sort_unstable_by_key(|&(record_index, offset)| (record_index, offset));
        let mut offsets_pool = Vec::new();
        let mut entries = Vec::new();
        let mut by_record_index = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
        let mut i = 0_usize;
        while let Some(&(record_index, _)) = order.get(i) {
            let start = offsets_pool.len();
            while let Some(&(next_record_index, offset)) = order.get(i) {
                if next_record_index != record_index {
                    break;
                }
                offsets_pool.push(offset);
                let Some(next) = i.checked_add(1) else {
                    break;
                };
                i = next;
            }
            let mut len = 0_usize;
            if let Some(diff) = offsets_pool.len().checked_sub(start) {
                len = diff;
            }
            entries.push((record_index, start, len));
            by_record_index.insert(record_index, (start, len));
        }
        Self {
            headers,
            offsets_pool,
            entries,
            by_record_index,
        }
    }

    pub(crate) fn headers(&self) -> &[RawIndexedRecordHeader] {
        &self.headers
    }

    pub(crate) fn contains_index(&self, record_index: u32) -> bool {
        self.by_record_index.contains_key(&record_index)
    }

    /// The start of the one frame of `record_index`. The paired header that
    /// closes a frame has another class tag than its primary header, so a
    /// second header with the same tag starts a second frame.
    pub(crate) fn sole_start(&self, bytes: &[u8], record_index: u32) -> Option<usize> {
        let tag = |at: usize| bytes.get(at.checked_add(4)?..at.checked_add(7)?);
        match self.offsets(record_index) {
            [start] => Some(*start),
            [start, paired] if tag(*start) != tag(*paired) => Some(*start),
            _ => None,
        }
    }

    /// The bytes of a record that has one frame and no paired header: from its
    /// start to the next header.
    pub(crate) fn open_frame(&self, bytes: &[u8], record_index: u32) -> Option<(usize, usize)> {
        let start = self.sole_start(bytes, record_index)?;
        let end = self.next_offset(start.checked_add(1)?);
        Some((start, end.unwrap_or(bytes.len())))
    }

    /// The bytes of a record that has one frame: from its start to its paired
    /// header.
    pub(crate) fn sole_frame(&self, bytes: &[u8], record_index: u32) -> Option<(usize, usize)> {
        self.sole_start(bytes, record_index)?;
        self.frames(record_index).next()
    }

    pub(crate) fn offsets(&self, record_index: u32) -> &[usize] {
        self.by_record_index
            .get(&record_index)
            .and_then(|&(start, len)| self.offsets_pool.get(start..start.checked_add(len)?))
            .unwrap_or(&[])
    }

    /// Offset of the live sibling of `record_index`.
    ///
    /// `primary` maps an entity id to the `BulkStream` offset the primary index
    /// names. That offset is the sibling. A header-shaped run at another offset
    /// is payload. An entity the index does not name, or an empty index, keeps
    /// the earliest header-shaped offset.
    pub(crate) fn live_offset(
        &self,
        primary: &FastMap<u64, usize>,
        record_index: u32,
    ) -> Option<usize> {
        let offsets = self.offsets(record_index);
        match primary.get(&u64::from(record_index)) {
            Some(&named) => offsets.iter().copied().find(|offset| *offset == named),
            None => offsets.first().copied(),
        }
    }

    pub(crate) fn records(&self) -> impl Iterator<Item = (u32, &[usize])> {
        self.entries
            .iter()
            .filter_map(|&(record_index, start, len)| {
                Some((
                    record_index,
                    self.offsets_pool.get(start..start.checked_add(len)?)?,
                ))
            })
    }

    pub(crate) fn first_at_or_after(&self, position: usize, record_index: u32) -> Option<usize> {
        let offsets = self.offsets(record_index);
        offsets
            .get(offsets.partition_point(|offset| *offset < position))
            .copied()
    }

    pub(crate) fn next_header(&self, position: usize) -> Option<RawIndexedRecordHeader> {
        let idx = self
            .headers
            .partition_point(|header| header.offset < position);
        self.headers.get(idx).copied()
    }

    pub(crate) fn next_offset(&self, position: usize) -> Option<usize> {
        self.next_header(position).map(|header| header.offset)
    }

    pub(crate) fn header_at(&self, offset: usize) -> Option<RawIndexedRecordHeader> {
        self.headers
            .binary_search_by_key(&offset, |header| header.offset)
            .ok()
            .map(|idx| self.headers[idx])
    }

    pub(crate) fn frames(&self, record_index: u32) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.offsets(record_index)
            .windows(2)
            .map(|pair| (pair[0], pair[1]))
    }
}

pub(crate) struct IndexedRecordHeader {
    pub(crate) offset: usize,
    pub(crate) record_index: u32,
    pub(crate) class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
}

pub(crate) fn raw_indexed_record_header_at(
    bytes: &[u8],
    at: usize,
) -> Option<RawIndexedRecordHeader> {
    if View::u32_le_at(bytes, at)? != 3 {
        return None;
    }
    let tag_start = at.checked_add(4)?;
    let tag_end = at.checked_add(7)?;
    let tag: [u8; 3] = bytes.get(tag_start..tag_end)?.try_into().ok()?;
    if !tag.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(RawIndexedRecordHeader {
        offset: at,
        record_index: View::u32_le_at(bytes, tag_end)?,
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
        .and_then(|header| position.checked_add(header.offset))
}

pub(crate) fn indexed_record_offsets(
    bytes: &[u8],
) -> impl Iterator<Item = IndexedRecordHeader> + '_ {
    LEN3_FINDER
        .find_iter(bytes)
        .filter_map(|at| indexed_record_header_at(bytes, at))
}

#[cfg(test)]
mod tests {
    use super::{MetaStream, RecordIndex, RecordIndexEntry};
    use crate::test_support::lp_utf16;
    use crate::test_support::streams_fixture::design_metastream;
    use cadmpeg_test_support::bytes::push_lp;

    use super::primary_record_frames;

    use super::parse;

    fn stream_prefix() -> Vec<u8> {
        let mut bytes = Vec::new();
        push_lp(&mut bytes, "ACT");
        bytes.extend_from_slice(&0u32.to_le_bytes());
        lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
        bytes.extend_from_slice(&1234u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 12]);
        push_lp(&mut bytes, "FusionACTSegmentType");
        push_lp(&mut bytes, "Fusion");
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&[0; 16]);
        bytes
    }

    #[test]
    fn live_offset_follows_the_primary_index_and_otherwise_the_earliest_header() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(b"690");
        bytes.extend_from_slice(&7u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 5]);
        let named = bytes.len();
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(b"256");
        bytes.extend_from_slice(&7u32.to_le_bytes());
        let offsets = super::IndexedRecordOffsets::build(&bytes);
        let primary = super::primary_header_offsets(&[RecordIndexEntry {
            entity_id: 7,
            bulk_offset: u64::try_from(named).unwrap(),
        }]);
        assert_eq!(offsets.live_offset(&primary, 7), Some(named));
        assert_eq!(
            offsets.live_offset(&super::primary_header_offsets(&[]), 7),
            Some(0)
        );
        let other = super::primary_header_offsets(&[RecordIndexEntry {
            entity_id: 9,
            bulk_offset: u64::try_from(named).unwrap(),
        }]);
        assert_eq!(offsets.live_offset(&other, 7), Some(0));
        let missing = super::primary_header_offsets(&[RecordIndexEntry {
            entity_id: 7,
            bulk_offset: 1,
        }]);
        assert_eq!(offsets.live_offset(&missing, 7), None);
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

    const TYPE: &str = "11111111-2222-3333-4444-555555555555";

    fn two_records(first: u64, tag: &str) -> (Vec<u8>, MetaStream) {
        let mut bytes = Vec::new();
        push_lp(&mut bytes, tag);
        bytes.extend_from_slice(&first.to_le_bytes());
        let second = u64::try_from(bytes.len()).unwrap();
        push_lp(&mut bytes, "256");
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
    fn a_row_of_another_type_takes_the_version_of_an_entity() {
        const OTHER: &str = "66666666-7777-8888-9999-AAAAAAAAAAAA";
        let row = |guid, version, entities| {
            crate::design::test_support::design_type(guid, None, version, "Test", entities)
        };
        let meta = MetaStream {
            types: vec![
                row(TYPE, 3, vec![7, 7, 8, 9]),
                row(OTHER, 4, vec![8, 10]),
                row(TYPE, 5, vec![9]),
            ],
            records: Vec::new(),
            secondary_records: Vec::new(),
        };
        let versions = meta.typed_versions(TYPE);
        let versions = [7, 8, 9, 10].map(|entity| versions.get(&entity).copied());
        assert_eq!(versions, [Some(Some(3)), Some(None), Some(None), None]);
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
        let bytes = design_metastream(&[
            (first, base, 3, "Fusion", &[10, 11]),
            (second, "", 7, "MSketch", &[20]),
            (third, second, 11, "Body", &[30, 31, 32]),
        ]);
        let types = parse(&bytes, "synthetic MetaStream")
            .expect("a segment closing on its own end parses")
            .types;
        assert_eq!(types.len(), 3);

        assert_eq!(types[0].type_guid.as_str(), first);
        assert_eq!(
            types[0]
                .base_type_guid
                .value()
                .map(cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::as_str),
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
            cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Absent
        );

        assert_eq!(types[1].version, 7);
        assert_eq!(
            types[1].module,
            cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_SKETCH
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
                .map(cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::as_str),
            Some(second)
        );
        assert_eq!(types[2].version, 11);
        assert_eq!(
            types[2].module,
            cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_BODY
        );
        assert_eq!(
            types[2].entities.values().copied().collect::<Vec<_>>(),
            [30, 31, 32]
        );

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
            if let cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
                value,
                offset,
            } = &design_type.base_type_guid
            {
                assert_eq!(string_at(*offset, 36), value.as_str());
            }
            let Some(entities) = design_type.entities.located_rows() else {
                panic!("parsed entity locations");
            };
            for cadmpeg_f3d_native::records::identity::Located {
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

    #[test]
    fn flat_indexed_record_offsets_returns_sorted_groups() {
        let push_header = |buf: &mut Vec<u8>, tag: [u8; 3], index: u32| {
            buf.extend_from_slice(&3_u32.to_le_bytes());
            buf.extend_from_slice(&tag);
            buf.extend_from_slice(&index.to_le_bytes());
            buf.extend_from_slice(&0_u32.to_le_bytes());
        };
        let mut bytes = Vec::new();
        let off0 = bytes.len();
        push_header(&mut bytes, *b"001", 7);
        let off1 = bytes.len();
        push_header(&mut bytes, *b"002", 2);
        let off2 = bytes.len();
        push_header(&mut bytes, *b"003", 7);
        let off3 = bytes.len();
        push_header(&mut bytes, *b"004", 5);
        let off4 = bytes.len();
        push_header(&mut bytes, *b"005", 2);

        let idx = super::IndexedRecordOffsets::build(&bytes);
        let records: Vec<(u32, Vec<usize>)> =
            idx.records().map(|(k, offs)| (k, offs.to_vec())).collect();
        assert_eq!(
            records,
            vec![
                (2, vec![off1, off4]),
                (5, vec![off3]),
                (7, vec![off0, off2]),
            ]
        );
        assert_eq!(idx.offsets(7), &[off0, off2]);
        assert!(idx.offsets(99).is_empty());
        assert!(idx.contains_index(5));
        assert!(!idx.contains_index(99));
    }
}
