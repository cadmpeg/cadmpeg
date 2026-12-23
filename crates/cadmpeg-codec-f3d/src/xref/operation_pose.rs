// SPDX-License-Identifier: Apache-2.0
//! Definition-local poses from direct operation-table paths (spec §1.4).

use std::collections::BTreeMap;

use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;

use super::{
    decode_rigid_matrix, lp_ascii_strict, take_owned_reference, XrefReference, IDENTITY_ROWS,
};
use crate::layout::operation_table_header as header;
use crate::records::feature::assembly_features::DesignComponentOccurrence;

const ROOT_COMPONENT_TYPE_GUID: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const ACT_INSTANCE_TYPE_GUID: &str = "96E1B59A-1989-4493-AA92-67E6072135F6";
pub(crate) const TYPE_GUID: &str = "549FBB80-B890-473E-A5C0-415D3D9BF4E6";
const POSE_TRANSLATION_MM: f64 = 1.0e-4;
const POSE_ROTATION: f64 = 1.0e-9;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OperationPose {
    pub(crate) matrix: [[f64; 4]; 4],
    pub(crate) frame: Vec<u8>,
    pub(crate) carrier: u64,
    pub(crate) source_root_record_index: u64,
    pub(crate) outer_record_index: Option<u64>,
    pub(crate) path_record_indices: Vec<u64>,
    /// The path-ordinal value of a version-four table.
    pub(crate) path_ordinal: Option<u32>,
    /// The type version of the table.
    pub(crate) table_version: Option<u32>,
    /// The component-path record of the present containing chain, where the one
    /// instance of the occurrence stands at it.
    pub(crate) record: Option<PathRecord>,
    /// Whether the two-element component-path record of the occurrence takes
    /// precedence. The table then places nothing and states the last captured pose
    /// alone.
    pub(crate) overruled: bool,
    /// Whether the innermost containing occurrence that stands at a component-path
    /// record has no usable table to confirm its captured pose.
    pub(crate) container_unconfirmed: bool,
}

/// A component-path record of an occurrence with an operation table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PathRecord {
    /// The world pose of the record.
    pub(crate) pose: Transform,
    /// Whether the table states another pose. The record then places the occurrence.
    pub(crate) overrules: bool,
}

impl OperationPose {
    /// The world pose of the record that places the occurrence in place of the table.
    pub(crate) fn overruling_record(&self) -> Option<Transform> {
        self.record
            .filter(|record| record.overrules)
            .map(|record| record.pose)
    }

    /// Whether the table has a form whose final entry is settled as the pose in the root
    /// component frame (spec §1.4).
    pub(crate) fn has_settled_form(&self) -> bool {
        parse(&self.frame).is_some_and(|table| {
            table.final_flags == [1, 0]
                && matches!(
                    (
                        self.table_version,
                        table.path_record_indices.len(),
                        table.entry_count,
                    ),
                    (Some(1), 1..=2, 2..)
                        | (Some(2), 1..=3, 2..)
                        | (Some(4), 2, _)
                        | (Some(4), 3, 1)
                )
                && (self.table_version != Some(4) || table.crosses_segment)
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DirectPose {
    pub(super) target_record_index: u64,
    pub(super) path_record_indices: Vec<u64>,
    pub(super) matrix: [[f64; 4]; 4],
    source_root_record_index: u64,
    outer_record_index: Option<u64>,
    pub(super) path_ordinal: Option<u32>,
    /// Whether a reference to another segment follows the path ordinals.
    crosses_segment: bool,
    entry_count: u32,
    final_flags: [u8; 2],
}

#[derive(Debug, Clone, PartialEq)]
enum ParsedTable {
    Pose(DirectPose),
    Removed,
    /// A table with no path and no entries, such as that of the root instance: it
    /// states no pose.
    Empty,
}

/// Grammar of an operation table between its name and its entry run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableForm {
    /// A two-byte zero run and a path.
    ShortRun,
    /// A six-byte zero run and a path.
    LongRun,
    /// A six-byte zero run, a path, the path-ordinal field, and an
    /// optional cross-segment reference.
    PathOrdinals,
}

impl TableForm {
    const ALL: [Self; 3] = [Self::ShortRun, Self::LongRun, Self::PathOrdinals];

    /// The forms that a table of type version `version` can store.
    fn of_version(version: u32) -> &'static [Self] {
        match version {
            0 => &[Self::ShortRun],
            1..=3 => &[Self::LongRun],
            4 => &[Self::LongRun, Self::PathOrdinals],
            _ => &[],
        }
    }

    fn zero_run(self) -> usize {
        match self {
            Self::ShortRun => 2,
            Self::LongRun | Self::PathOrdinals => 6,
        }
    }
}

/// Marker byte of the path-ordinal field that follows an explicit occurrence path.
const PATH_ORDINAL_FIELD: u8 = 2;

pub(super) fn parse(body: &[u8]) -> Option<DirectPose> {
    match parse_table(body)? {
        ParsedTable::Pose(pose) => Some(pose),
        ParsedTable::Removed | ParsedTable::Empty => None,
    }
}

/// The table of `body`, where a form of type version `version` reads it and no
/// form of another version does.
fn parse_version(body: &[u8], version: u32) -> Option<ParsedTable> {
    parse_table(body).filter(|_| {
        TableForm::of_version(version)
            .iter()
            .any(|form| parse_form(body, *form).is_some())
    })
}

fn parse_table(body: &[u8]) -> Option<ParsedTable> {
    let mut matches = TableForm::ALL
        .into_iter()
        .filter_map(|form| parse_form(body, form));
    let result = matches.next()?;
    matches.next().is_none().then_some(result)
}

pub(crate) fn direct_table_targets<'a>(
    tables: impl IntoIterator<Item = (u32, &'a [u8])>,
) -> std::collections::HashSet<u64> {
    tables
        .into_iter()
        .filter_map(|(version, body)| match parse_version(body, version)? {
            ParsedTable::Pose(pose) => Some(pose),
            ParsedTable::Removed | ParsedTable::Empty => None,
        })
        .map(|pose| pose.target_record_index)
        .collect()
}

struct TableHeader {
    path_record_indices: Vec<u64>,
    path_ordinal: Option<u32>,
    crosses_segment: bool,
    source_root_record_index: u64,
    next_offset: usize,
}

pub(crate) fn path_record_indices(body: &[u8]) -> Option<Vec<u32>> {
    path_record_indices_for_version(4, body)
}

pub(crate) fn path_record_indices_for_version(version: u32, body: &[u8]) -> Option<Vec<u32>> {
    TableForm::of_version(version)
        .iter()
        .find_map(|form| {
            parse_header(body, *form).filter(|header| !header.path_record_indices.is_empty())
        })?
        .path_record_indices
        .into_iter()
        .map(|index| u32::try_from(index).ok())
        .collect()
}

fn parse_header(body: &[u8], form: TableForm) -> Option<TableHeader> {
    let prefix = form.zero_run();
    class_tag(body)?;
    let (name, mut at) = lp_ascii_strict(body, header::LEN, 0..=body.len())?;
    if !name.is_ascii() {
        return None;
    }
    let end = at.checked_add(prefix)?;
    if body.get(at..end)?.iter().any(|b| *b != 0) {
        return None;
    }
    at = end;
    let deps = View::u32_le_at(body, at)?;
    at += 4;
    bounded_len(u64::from(deps), 1, body.len().checked_sub(at)?)?;
    for _ in 0..deps {
        take_owned_reference(body, &mut at)?;
    }
    let path_count = View::u32_le_at(body, at)?;
    at += 4;
    bounded_len(u64::from(path_count), 11, body.len().checked_sub(at)?)?;
    let mut path_record_indices = Vec::with_capacity(usize::try_from(path_count).ok()?);
    for _ in 0..path_count {
        let (placement, inline) = take_owned_reference(body, &mut at)?.into_local()?;
        if placement == 0
            || inline.is_some_and(|guid| {
                !guid.eq_ignore_ascii_case(super::OCCURRENCE_PLACEMENT_TYPE_GUID)
            })
        {
            return None;
        }
        path_record_indices.push(placement);
    }
    let mut path_ordinal = None;
    if form == TableForm::PathOrdinals {
        if body.get(at) != Some(&PATH_ORDINAL_FIELD) || View::u32_le_at(body, at + 1)? != path_count
        {
            return None;
        }
        at += 5;
        bounded_len(u64::from(path_count), 4, body.len().checked_sub(at)?)?;
        for ordinal in 0..path_count {
            let value = View::u32_le_at(body, at)?;
            if ordinal == 0 {
                path_ordinal = Some(value);
            }
            at += 4;
        }
    }
    let mut reference = take_owned_reference(body, &mut at)?;
    // Its target is a record of another segment; the pose does not read it.
    let crosses_segment = form == TableForm::PathOrdinals
        && matches!(reference, crate::bytes::Reference::CrossSegment { .. });
    if crosses_segment {
        reference = take_owned_reference(body, &mut at)?;
    }
    let (source_root_record_index, root_type) = reference.into_local()?;
    if source_root_record_index == 0
        || root_type.is_some_and(|guid| !guid.eq_ignore_ascii_case(ROOT_COMPONENT_TYPE_GUID))
    {
        return None;
    }
    Some(TableHeader {
        path_record_indices,
        path_ordinal,
        crosses_segment,
        source_root_record_index,
        next_offset: at,
    })
}

fn parse_form(body: &[u8], form: TableForm) -> Option<ParsedTable> {
    let TableHeader {
        path_record_indices,
        path_ordinal,
        crosses_segment,
        source_root_record_index,
        next_offset: mut at,
    } = parse_header(body, form)?;
    let cursor = View::u32_le_at(body, at)?;
    let count = View::u32_le_at(body, at + 4)?;
    at += 8;
    if (cursor, count) == (u32::MAX, 0) {
        // A table that names an occurrence and has no entry for it stays native.
        return (path_record_indices.is_empty() && at == body.len()).then_some(ParsedTable::Empty);
    }
    let target_record_index = *path_record_indices.last()?;
    if count == 0 || cursor != count - 1 {
        return None;
    }
    bounded_len(u64::from(count), 14, body.len().checked_sub(at)?)?;
    let mut matrix = IDENTITY_ROWS;
    let mut final_flags = [0; 2];
    for _ in 0..count {
        final_flags = [*body.get(at)?, *body.get(at + 1)?];
        if !matches!(final_flags, [0 | 1, 0] | [1, 1]) {
            return None;
        }
        at += 2;
        take_owned_reference(body, &mut at)?.into_local()?;
        match body.get(at)? {
            1 => {
                matrix = IDENTITY_ROWS;
                at += 1;
            }
            0 => {
                matrix = decode_rigid_matrix(body, at + 1)?;
                at += 129;
            }
            _ => return None,
        }
    }
    if at != body.len() {
        return None;
    }
    Some(if final_flags == [1, 1] {
        ParsedTable::Removed
    } else {
        ParsedTable::Pose(DirectPose {
            target_record_index,
            matrix,
            source_root_record_index,
            outer_record_index: (path_record_indices.len() >= 2).then(|| path_record_indices[0]),
            path_record_indices,
            path_ordinal,
            crosses_segment,
            entry_count: count,
            final_flags,
        })
    })
}

fn class_tag(body: &[u8]) -> Option<&str> {
    if View::u32_le_at(body, header::CLASS_TAG_LENGTH)? != header::CLASS_TAG_LENGTH_VALUE {
        return None;
    }
    let tag = body.get(header::CLASS_TAG..header::RECORD_INDEX)?;
    if !tag.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(tag).ok()
}

pub(super) fn carrier_index(body: &[u8]) -> Option<u64> {
    View::u64_le_at(body, header::RECORD_INDEX)
}

#[derive(Default)]
pub(crate) struct OperationTables {
    pub(crate) poses: BTreeMap<(String, Vec<u64>), Option<OperationPose>>,
    pub(crate) native: usize,
}

pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    scan: &crate::container::ContainerScan<'_>,
) -> Result<OperationTables, CodecError> {
    let mut table = OperationTables::default();
    for entry in scan.entries.iter().filter(|entry| {
        scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
    }) {
        let Some(prefix) = entry.name.strip_suffix("BulkStream.dat") else {
            continue;
        };
        let meta_name = format!("{prefix}MetaStream.dat");
        if !scan.entries.iter().any(|entry| entry.name == meta_name) {
            continue;
        }
        let meta = scan.parsed_metastream(&meta_name)?;
        if !meta.types.iter().any(|entry| {
            entry.module == "Fusion" && entry.type_guid.as_str().eq_ignore_ascii_case(TYPE_GUID)
        }) {
            continue;
        }
        let mut types = BTreeMap::new();
        for (ordinal, ty) in meta.types.iter().enumerate().filter(|(_, ty)| {
            ty.module == "Fusion" && ty.type_guid.as_str().eq_ignore_ascii_case(TYPE_GUID)
        }) {
            for &entity in ty.entities.values() {
                types
                    .entry(entity)
                    .and_modify(|entry| {
                        if *entry != Some((ordinal, ty.version)) {
                            *entry = None;
                        }
                    })
                    .or_insert(Some((ordinal, ty.version)));
            }
        }
        let bytes = scan.entry_bytes(&entry.name)?;
        for record in crate::metastream::primary_record_frames(&meta, bytes.len())? {
            let Some(binding) = types.get(&record.entity_id) else {
                continue;
            };
            let Some((ordinal, version)) = binding else {
                table.native += 1;
                continue;
            };
            if TableForm::of_version(*version).is_empty() {
                table.native += 1;
                continue;
            }
            let Some(body) = bytes.get(record.start..record.member_end) else {
                table.native += 1;
                continue;
            };
            let class = class_tag(body)
                .and_then(|tag| tag.parse::<usize>().ok())
                .and_then(|tag| tag.checked_sub(256));
            let identity = carrier_index(body);
            if class != Some(*ordinal) || identity != Some(record.entity_id) {
                table.native += 1;
                continue;
            }
            register(ctx, &mut table, &entry.name, body, Some(*version))?;
        }
    }
    Ok(table)
}

/// The occurrence record of each occurrence number, from the ACT instance
/// records of the Design asset. A number of several occurrences names none.
///
/// An ACT instance record names the segment of its occurrence, which is unique
/// in an asset with one Design stream; another asset states no number. An ACT
/// stream that cannot be framed states none.
pub(crate) fn occurrence_numbers(
    scan: &crate::container::ContainerScan<'_>,
) -> Result<BTreeMap<u32, u64>, CodecError> {
    let designs = scan
        .entries
        .iter()
        .filter(|entry| {
            scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
        })
        .count();
    if designs != 1 {
        return Ok(BTreeMap::new());
    }
    let mut numbers = BTreeMap::<u32, Option<u64>>::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_act_stream(entry))
    {
        if let Err(error @ CodecError::ResourceLimit(_)) =
            stream_numbers(scan, &entry.name, &mut numbers)
        {
            return Err(error);
        }
    }
    Ok(numbers
        .into_iter()
        .filter_map(|(number, occurrence)| Some((number, occurrence?)))
        .collect())
}

/// Add the occurrence numbers of the ACT stream `name` to `numbers`.
fn stream_numbers(
    scan: &crate::container::ContainerScan<'_>,
    name: &str,
    numbers: &mut BTreeMap<u32, Option<u64>>,
) -> Result<(), CodecError> {
    let Some(prefix) = name.strip_suffix("BulkStream.dat") else {
        return Ok(());
    };
    let meta_name = format!("{prefix}MetaStream.dat");
    if !scan.entries.iter().any(|entry| entry.name == meta_name) {
        return Ok(());
    }
    let meta = scan.parsed_metastream(&meta_name)?;
    let instances = meta
        .types
        .iter()
        .filter(|ty| {
            ty.type_guid
                .as_str()
                .eq_ignore_ascii_case(ACT_INSTANCE_TYPE_GUID)
        })
        .flat_map(|ty| ty.entities.values().copied())
        .collect::<std::collections::BTreeSet<_>>();
    let bytes = scan.entry_bytes(name)?;
    for record in crate::metastream::primary_record_frames(&meta, bytes.len())? {
        if !instances.contains(&record.entity_id) {
            continue;
        }
        let Some((number, occurrence)) = bytes
            .get(record.start..record.member_end)
            .and_then(|body| instance_number(body, record.entity_id))
        else {
            continue;
        };
        numbers
            .entry(number)
            .and_modify(|found| *found = None)
            .or_insert(Some(occurrence));
    }
    Ok(())
}

/// The occurrence number of the ACT instance record `body` of entity
/// `entity`, with the Design record of its occurrence.
fn instance_number(body: &[u8], entity: u64) -> Option<(u32, u64)> {
    /// Bytes of an indexed header with a three-digit class tag.
    const INDEXED_HEADER: usize = 11;
    class_tag(body)?;
    if u64::from(View::u32_le_at(body, header::RECORD_INDEX)?) != entity
        || body.get(INDEXED_HEADER..INDEXED_HEADER + 4)? != [0; 4]
    {
        return None;
    }
    let (_, after_name) = lp_ascii_strict(body, INDEXED_HEADER + 4, 0..=64)?;
    if body.get(after_name..after_name + 3)? != [0; 3] {
        return None;
    }
    let mut at = after_name + 3;
    let names = View::u32_le_at(body, at)?;
    at += 4;
    for _ in 0..bounded_len(u64::from(names), 5, body.len().checked_sub(at)?)? {
        at = lp_ascii_strict(body, at, 1..=64)?.1;
    }
    if body.get(at) != Some(&0) {
        return None;
    }
    at += 1;
    if take_owned_reference(body, &mut at)?.into_local()? != (entity, None) {
        return None;
    }
    match take_owned_reference(body, &mut at)? {
        crate::bytes::Reference::Null | crate::bytes::Reference::Local { .. } => {}
        _ => return None,
    }
    take_owned_reference(body, &mut at)?.into_local()?;
    at = crate::bytes::lp_utf16_bounded(body, at, 1..=64)?.1;
    if body.get(at) != Some(&0) {
        return None;
    }
    at += 1;
    let crate::bytes::Reference::CrossSegment { target, .. } = take_owned_reference(body, &mut at)?
    else {
        return None;
    };
    Some((View::u32_le_at(body, at)?, target))
}

fn register(
    ctx: &DecodeContext<'_>,
    table: &mut OperationTables,
    stream: &str,
    body: &[u8],
    version: Option<u32>,
) -> Result<(), CodecError> {
    let parsed = version.and_then(|version| parse_version(body, version));
    let pose = match parsed {
        Some(ParsedTable::Pose(pose)) => pose,
        Some(ParsedTable::Removed | ParsedTable::Empty) => return Ok(()),
        None => {
            table.native += 1;
            return Ok(());
        }
    };
    let carrier = carrier_index(body)
        .ok_or_else(|| CodecError::malformed("F3D operation table has no indexed identity"))?;
    let key = (
        crate::ids::native_scope(stream),
        pose.path_record_indices.clone(),
    );
    match table.poses.entry(key) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            let mut frame = ctx.alloc_filled(body.len(), 0, "retain F3D operation-table pose")?;
            frame.copy_from_slice(body);
            entry.insert(Some(OperationPose {
                matrix: pose.matrix,
                frame,
                carrier,
                source_root_record_index: pose.source_root_record_index,
                outer_record_index: pose.outer_record_index,
                path_record_indices: pose.path_record_indices,
                path_ordinal: pose.path_ordinal,
                table_version: version,
                record: None,
                overruled: false,
                container_unconfirmed: false,
            }));
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            table.native += 1 + usize::from(entry.get().is_some());
            entry.insert(None);
        }
    }
    Ok(())
}

pub(crate) fn reference_matches(reference: &XrefReference) -> bool {
    let Some(pose) = &reference.operation_pose else {
        return true;
    };
    reference
        .placement_source
        .as_ref()
        .is_some_and(|source| matches_pose(pose, source.carrier_record_index))
}

pub(crate) fn local_matches(occurrence: &DesignComponentOccurrence) -> bool {
    occurrence
        .operation_pose
        .as_ref()
        .is_none_or(|pose| matches_pose(pose, u64::from(occurrence.record_index)))
}

fn matches_pose(pose: &crate::records::xref::XrefOperationPose, target: u64) -> bool {
    parse(&pose.frame_bytes).is_some_and(|parsed| {
        parsed.target_record_index == target
            && carrier_index(&pose.frame_bytes) == Some(pose.carrier_record_index)
            && pose.transform.map_or(
                IDENTITY_ROWS,
                crate::records::xref::XrefPlacementTransform::rows,
            ) == parsed.matrix
    })
}

pub(crate) fn agree(a: Transform, b: Transform) -> bool {
    a.rows()
        .iter()
        .flatten()
        .zip(b.rows().iter().flatten())
        .enumerate()
        .all(|(i, (a, b))| {
            (a - b).abs()
                <= if i % 4 == 3 {
                    POSE_TRANSLATION_MM
                } else {
                    POSE_ROTATION
                }
        })
}

#[cfg(test)]
mod tests;
