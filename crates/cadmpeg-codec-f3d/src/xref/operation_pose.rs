// SPDX-License-Identifier: Apache-2.0
//! Definition-local poses from direct operation-table paths (spec §1.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::transform::Transform;

use super::{
    decode_matrix, lp_ascii_strict, take_owned_reference, XrefPlacementTransform, XrefReference,
    IDENTITY_ROWS,
};
use crate::layout::operation_table_header as header;
use crate::loss::named_records::NamedRecords;
use cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;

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
    pub(crate) path_ordinal: Option<u32>,
    pub(crate) table_version: Option<u32>,
    pub(crate) record: Option<PathRecord>,
    pub(crate) overruled: bool,
    pub(crate) container_unconfirmed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PathRecord {
    pub(crate) pose: Transform,
    pub(crate) overrules: bool,
}

impl OperationPose {
    pub(crate) fn overruling_record(&self) -> Option<Transform> {
        self.record
            .filter(|record| record.overrules)
            .map(|record| record.pose)
    }

    /// Whether the table has a form whose current entry is settled as the pose in the root
    /// component frame (spec §1.4).
    pub(crate) fn has_settled_form(&self) -> bool {
        parse(&self.frame).is_some_and(|table| {
            table.current_flags == [1, 0]
                && matches!(
                    (
                        self.table_version,
                        table.path_record_indices.len(),
                        table.applied_count,
                        table.rolled_back,
                    ),
                    (Some(1), 1..=2, 2.., _)
                        | (Some(2), 1..=3, 2.., _)
                        | (Some(4), 2, _, _)
                        | (Some(4), 3, 1, false)
                )
                && (self.table_version != Some(4)
                    || self.path_ordinal.is_some() && table.crosses_segment)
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
    crosses_segment: bool,
    /// The number of entries up to the cursor.
    applied_count: u32,
    /// Whether entries of rolled-back items follow the cursor.
    rolled_back: bool,
    current_flags: [u8; 2],
}

#[derive(Debug, Clone, PartialEq)]
enum ParsedTable {
    Pose(DirectPose),
    Removed,
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableForm {
    ShortRun,
    LongRun,
    PathOrdinals,
}

impl TableForm {
    const ALL: [Self; 3] = [Self::ShortRun, Self::LongRun, Self::PathOrdinals];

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

const PATH_ORDINAL_FIELD: u8 = 2;

/// Marker byte of the path-ordinal field of a table with an empty path.
const EMPTY_PATH_ORDINAL_FIELD: u8 = 3;

pub(super) fn parse(body: &[u8]) -> Option<DirectPose> {
    match parse_table(body)? {
        ParsedTable::Pose(pose) => Some(pose),
        ParsedTable::Removed | ParsedTable::Empty => None,
    }
}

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
    /// Empty where the table's creation operation alone names its occurrence.
    path_record_indices: Vec<u64>,
    /// The numbers of the occurrences along the path, outermost first.
    path_numbers: Vec<u32>,
    crosses_segment: bool,
    source_root_record_index: u64,
    next_offset: usize,
}

/// Whether a form of the version-4 table reads the header of `body`, with or
/// without an occurrence path.
pub(crate) fn table_header_reads(body: &[u8]) -> bool {
    TableForm::of_version(4)
        .iter()
        .any(|form| parse_header(body, *form).is_some())
}

pub(crate) fn path_record_indices(body: &[u8]) -> Option<Vec<u32>> {
    path_record_indices_for_version(4, body)
}

/// The occurrence path of the table `body` of type version `version`, by the
/// first form of that version that reads a header with a path.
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
    if !cadmpeg_f3d_native::bytes::zeros_in(body, at..end) {
        return None;
    }
    at = end;
    let deps = View::u32_le_at(body, at)?;
    at = at.checked_add(4)?;
    bounded_len(u64::from(deps), 1, body.len().checked_sub(at)?)?;
    for _ in 0..deps {
        take_owned_reference(body, &mut at)?;
    }
    let path_count = View::u32_le_at(body, at)?;
    at = at.checked_add(4)?;
    bounded_len(u64::from(path_count), 11, body.len().checked_sub(at)?)?;
    let mut path_record_indices = Vec::new();
    path_record_indices
        .try_reserve_exact(usize::try_from(path_count).ok()?)
        .ok()?;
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
    let mut path_numbers = Vec::new();
    if form == TableForm::PathOrdinals {
        let ordinal_count = View::u32_le_at(body, at.checked_add(1)?)?;
        let admitted = match *body.get(at)? {
            PATH_ORDINAL_FIELD => ordinal_count == path_count,
            EMPTY_PATH_ORDINAL_FIELD => path_count == 0,
            _ => false,
        };
        if !admitted {
            return None;
        }
        at = at.checked_add(5)?;
        bounded_len(u64::from(ordinal_count), 4, body.len().checked_sub(at)?)?;
        for _ in 0..ordinal_count {
            path_numbers.push(View::u32_le_at(body, at)?);
            at = at.checked_add(4)?;
        }
    }
    let mut reference = take_owned_reference(body, &mut at)?;
    let crosses_segment = form == TableForm::PathOrdinals
        && matches!(
            reference,
            cadmpeg_f3d_native::bytes::Reference::CrossSegment { .. }
        );
    if crosses_segment {
        reference = take_owned_reference(body, &mut at)?;
    }
    let (source_root_record_index, root_type) = reference.into_local()?;
    if source_root_record_index == 0
        || root_type.is_some_and(|guid| !guid.eq_ignore_ascii_case(COMPONENT_GUID))
    {
        return None;
    }
    Some(TableHeader {
        path_record_indices,
        path_numbers,
        crosses_segment,
        source_root_record_index,
        next_offset: at,
    })
}

fn parse_form(body: &[u8], form: TableForm) -> Option<ParsedTable> {
    let header = parse_header(body, form)?;
    let (cursor, entries) = parse_entries(body, header.next_offset)?;
    if entries.is_empty() {
        // A table that names an occurrence, by record or by number, and has no entry
        // for it stays native.
        return (header.path_record_indices.is_empty() && header.path_numbers.is_empty())
            .then_some(ParsedTable::Empty);
    }
    let target_record_index = *header.path_record_indices.last()?;
    // Entries after the cursor belong to rolled-back items.
    let cursor = cursor?;
    let current = entries.get(cursor)?;
    Some(if current.removed() {
        ParsedTable::Removed
    } else {
        ParsedTable::Pose(DirectPose {
            target_record_index,
            matrix: current.matrix,
            source_root_record_index: header.source_root_record_index,
            outer_record_index: (header.path_record_indices.len() >= 2)
                .then(|| header.path_record_indices[0]),
            path_record_indices: header.path_record_indices,
            path_ordinal: header.path_numbers.first().copied(),
            crosses_segment: header.crosses_segment,
            applied_count: u32::try_from(cursor).ok()?.checked_add(1)?,
            rolled_back: cursor.checked_add(1)? < entries.len(),
            current_flags: current.flags,
        })
    })
}

/// The pose that one operation gives the occurrence of a table.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PoseEntry {
    pub(crate) operation_record_index: u64,
    flags: [u8; 2],
    pub(crate) matrix: [[f64; 4]; 4],
}

impl PoseEntry {
    /// Flag pair `01 01`: the entry gives no pose.
    pub(crate) fn removed(&self) -> bool {
        self.flags == [1, 1]
    }

    /// Flag pair `00 00`, whose meaning is not settled (DR-4065R).
    pub(crate) fn unsettled(&self) -> bool {
        self.flags == [0, 0]
    }
}

#[cfg(test)]
impl PoseEntry {
    /// The entry of an operation with the flag pair `01 00`.
    pub(crate) fn of_operation(operation_record_index: u64, matrix: [[f64; 4]; 4]) -> Self {
        Self {
            operation_record_index,
            flags: [1, 0],
            matrix,
        }
    }

    /// The entry with the flag pair `00 00`.
    pub(crate) fn with_unsettled_flags(self) -> Self {
        Self {
            flags: [0, 0],
            ..self
        }
    }
}

/// The poses that the operations of a design give one occurrence.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PoseHistory {
    /// The occurrence records along the table's path, outermost first. Empty
    /// where the table stores the numbers of the occurrences alone.
    pub(crate) path_record_indices: Vec<u64>,
    /// The numbers of the occurrences along the path, outermost first.
    pub(crate) path_numbers: Vec<u32>,
    /// The entry of the saved timeline position, if one is.
    pub(crate) cursor: Option<usize>,
    pub(crate) entries: Vec<PoseEntry>,
}

/// The operation tables of one Design stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct StreamPoseHistories {
    /// The tables with entries, in record order.
    pub(crate) histories: Vec<PoseHistory>,
    /// Tables that no grammar reads, and tables that name an occurrence and
    /// have no entry for it.
    pub(crate) unread: usize,
    /// The occurrence record of each occurrence number that one ACT instance
    /// record states.
    pub(crate) numbers: BTreeMap<u32, u64>,
    /// The native id of each decoded local occurrence, by its record.
    pub(crate) occurrences: BTreeMap<u64, String>,
}

impl StreamPoseHistories {
    /// Adds the table with the poses `history`, or one that no grammar reads.
    fn add(&mut self, history: Option<PoseHistory>) -> Result<(), CodecError> {
        match history {
            Some(history) if !history.entries.is_empty() => self.histories.push(history),
            Some(history)
                if history.path_record_indices.is_empty() && history.path_numbers.is_empty() => {}
            _ => {
                self.unread = self.unread.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("F3D unread operation-table count overflow")
                })?;
            }
        }
        Ok(())
    }
}

/// The cursor and the entry run at `at`, which ends the table.
fn parse_entries(body: &[u8], mut at: usize) -> Option<(Option<usize>, Vec<PoseEntry>)> {
    let cursor = View::u32_le_at(body, at)?;
    let count = View::u32_le_at(body, at.checked_add(4)?)?;
    at = at.checked_add(8)?;
    let cursor = match cursor {
        u32::MAX => None,
        cursor if cursor < count => Some(usize::try_from(cursor).ok()?),
        _ => return None,
    };
    let count = bounded_len(u64::from(count), 14, body.len().checked_sub(at)?)?;
    let mut entries = Vec::new();
    entries.try_reserve_exact(count).ok()?;
    for _ in 0..count {
        let flags = [*body.get(at)?, *body.get(at.checked_add(1)?)?];
        if !matches!(flags, [0 | 1, 0] | [1, 1]) {
            return None;
        }
        at = at.checked_add(2)?;
        let (operation_record_index, _) = take_owned_reference(body, &mut at)?.into_local()?;
        let matrix = match body.get(at)? {
            1 => {
                at = at.checked_add(1)?;
                IDENTITY_ROWS
            }
            0 => {
                let matrix = decode_matrix::<XrefPlacementTransform>(body, at.checked_add(1)?)?;
                at = at.checked_add(129)?;
                matrix
            }
            _ => return None,
        };
        entries.push(PoseEntry {
            operation_record_index,
            flags,
            matrix,
        });
    }
    (at == body.len()).then_some((cursor, entries))
}

/// The pose history of a table of type version `version`, where exactly one
/// form of that version reads it.
pub(crate) fn parse_history(body: &[u8], version: u32) -> Option<PoseHistory> {
    let mut matches = TableForm::of_version(version).iter().filter_map(|form| {
        let header = parse_header(body, *form)?;
        let (cursor, entries) = parse_entries(body, header.next_offset)?;
        Some(PoseHistory {
            path_record_indices: header.path_record_indices,
            path_numbers: header.path_numbers,
            cursor,
            entries,
        })
    });
    let history = matches.next()?;
    matches.next().is_none().then_some(history)
}

/// The operation of the final entry of each operation table that gives a pose.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LastOperations {
    /// By stream and record of the placed occurrence, then by the occurrence
    /// path of the table. `None` where several tables store one path.
    by_target: BTreeMap<(String, u64), BTreeMap<Vec<u64>, Option<u64>>>,
}

impl LastOperations {
    pub(crate) fn read(scan: &crate::container::ContainerScan<'_>) -> Result<Self, CodecError> {
        let numbers = occurrence_numbers(scan)?;
        let mut last = Self::default();
        for_each_table(scan, |stream, _, record| {
            if let Some(history) = record.and_then(|(version, body)| parse_history(body, version)) {
                last.add(
                    cadmpeg_f3d_native::ids::native_scope(stream),
                    &history,
                    &numbers,
                );
            }
            Ok(())
        })?;
        Ok(last)
    }

    /// Adds the table with the poses `history` of the Design stream with the
    /// native scope `stream`.
    pub(crate) fn add(
        &mut self,
        stream: String,
        history: &PoseHistory,
        numbers: &BTreeMap<u32, u64>,
    ) {
        let path = if history.path_record_indices.is_empty() {
            let records = history.path_numbers.iter();
            records.map(|number| numbers.get(number).copied()).collect()
        } else {
            Some(history.path_record_indices.clone())
        };
        let entry = history
            .cursor
            .and_then(|cursor| history.entries.get(cursor));
        let (Some(path), Some(entry)) = (path, entry.filter(|entry| !entry.removed())) else {
            return;
        };
        let Some(&target) = path.last() else {
            return;
        };
        self.by_target
            .entry((stream, target))
            .or_default()
            .entry(path)
            .and_modify(|operation| *operation = None)
            .or_insert(Some(entry.operation_record_index));
    }

    /// The last operation that gave the occurrence `placement` of `stream` a
    /// pose: that of the table whose path is the placement alone, or else of
    /// the only table that names it.
    pub(crate) fn of(&self, stream: &str, placement: u64) -> Option<u64> {
        let tables = self.by_target.get(&(stream.to_owned(), placement))?;
        if let Some(operation) = tables.get([placement].as_slice()) {
            return *operation;
        }
        let mut operations = tables.values();
        match (operations.next(), operations.next()) {
            (Some(operation), None) => *operation,
            _ => None,
        }
    }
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
    pub(crate) native: NamedRecords,
}

/// Visits each operation table of the Design streams of `scan`: its stream, its
/// record index, and its type version and record, or `None` where its
/// registration does not select a table form.
fn for_each_table(
    scan: &crate::container::ContainerScan<'_>,
    mut visit: impl FnMut(&str, u64, Option<(u32, &[u8])>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    for entry in scan.entries.iter().filter(|entry| {
        scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
    }) {
        let Some(meta_entry) = scan.paired_meta(&entry.name) else {
            continue;
        };
        let meta = scan.parsed_metastream(&meta_entry.name)?;
        let index = crate::metastream::RecordIndex::new(scan.entry_bytes(&entry.name)?, &meta)?;
        for (frame, record) in index.registered("Fusion", TYPE_GUID) {
            let table = record
                .filter(|record| {
                    !TableForm::of_version(record.design_type.version).is_empty()
                        && carrier_index(record.members) == Some(frame.entity_id)
                })
                .map(|record| (record.design_type.version, record.members));
            visit(&entry.name, frame.entity_id, table)?;
        }
    }
    Ok(())
}

pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    scan: &crate::container::ContainerScan<'_>,
) -> Result<OperationTables, CodecError> {
    let mut table = OperationTables::default();
    for_each_table(scan, |stream, carrier, record| match record {
        Some((version, body)) => register(ctx, &mut table, stream, body, Some(version)),
        None => {
            table.native.push(&table_name(stream, carrier));
            Ok(())
        }
    })?;
    Ok(table)
}

/// The pose histories of each Design stream of `scan`, by native scope, with
/// the local occurrences of `ir` that they can name. None are given where a
/// record index that they need is malformed, or where they do not fit the
/// resource limits that `ctx` has left: the states then hold the current poses.
/// `ctx` is not charged; the poses are admitted where they are stated.
pub(crate) fn histories(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &crate::container::ContainerScan<'_>,
    ir: &cadmpeg_ir::CadIr,
) -> Result<BTreeMap<String, StreamPoseHistories>, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let local = ctx.checkpoint().resume(&arena);
    match read_histories(&local, token, scan, ir) {
        Err(error @ CodecError::Io(_)) => Err(error),
        Ok(streams) if local.resource_refusal().is_none() => Ok(streams),
        Ok(_) | Err(_) => Ok(BTreeMap::new()),
    }
}

fn read_histories(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &crate::container::ContainerScan<'_>,
    ir: &cadmpeg_ir::CadIr,
) -> Result<BTreeMap<String, StreamPoseHistories>, CodecError> {
    let mut streams = BTreeMap::<String, StreamPoseHistories>::new();
    for_each_table(scan, |stream, _, record| {
        let found = streams
            .entry(cadmpeg_f3d_native::ids::native_scope(stream))
            .or_default();
        let history = record.and_then(|(version, body)| parse_history(body, version));
        let entries = history.as_ref().map_or(0, |history| history.entries.len());
        ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(entries),
            "read F3D operation-table poses",
        )?;
        found.add(history)?;
        Ok(())
    })?;
    if streams.is_empty() {
        return Ok(streams);
    }
    if let Some(namespace) = ir.native.own(token) {
        for occurrence in namespace.arena_iter_as_for_decode::<DesignComponentOccurrence>(
            ctx,
            "design_component_occurrences",
        ) {
            let occurrence = occurrence?;
            let Some(found) = cadmpeg_f3d_native::ids::native_stream(&occurrence.id)
                .and_then(|stream| streams.get_mut(stream))
            else {
                continue;
            };
            found
                .occurrences
                .insert(u64::from(occurrence.record_index), occurrence.id.clone());
        }
    }
    let numbers = occurrence_numbers(scan)?;
    for found in streams.values_mut() {
        found.numbers.clone_from(&numbers);
    }
    Ok(streams)
}

fn table_name(stream: &str, carrier: u64) -> String {
    format!(
        "{} record {carrier}",
        cadmpeg_f3d_native::ids::native_scope(stream)
    )
}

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
        match stream_numbers(scan, &entry.name, &mut numbers) {
            Err(error) if error.is_fatal() => return Err(error),
            Ok(()) | Err(_) => {}
        }
    }
    Ok(numbers
        .into_iter()
        .filter_map(|(number, occurrence)| Some((number, occurrence?)))
        .collect())
}

fn stream_numbers(
    scan: &crate::container::ContainerScan<'_>,
    name: &str,
    numbers: &mut BTreeMap<u32, Option<u64>>,
) -> Result<(), CodecError> {
    let Some(meta_entry) = scan.paired_meta(name) else {
        return Ok(());
    };
    let meta = scan.parsed_metastream(&meta_entry.name)?;
    let instances = meta
        .types
        .iter()
        .filter(|ty| ty.is_type(ACT_INSTANCE_TYPE_GUID))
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
        cadmpeg_core::decode::insert_unique(numbers, number, occurrence);
    }
    Ok(())
}

fn instance_number(body: &[u8], entity: u64) -> Option<(u32, u64)> {
    const INDEXED_HEADER: usize = 11;
    class_tag(body)?;
    if u64::from(View::u32_le_at(body, header::RECORD_INDEX)?) != entity
        || body.get(INDEXED_HEADER..INDEXED_HEADER.checked_add(4)?)? != [0; 4]
    {
        return None;
    }
    let (_, after_name) = lp_ascii_strict(body, INDEXED_HEADER.checked_add(4)?, 0..=64)?;
    if body.get(after_name..after_name.checked_add(3)?)? != [0; 3] {
        return None;
    }
    let mut at = after_name.checked_add(3)?;
    let names = View::u32_le_at(body, at)?;
    at = at.checked_add(4)?;
    for _ in 0..bounded_len(u64::from(names), 5, body.len().checked_sub(at)?)? {
        at = lp_ascii_strict(body, at, 1..=64)?.1;
    }
    if body.get(at) != Some(&0) {
        return None;
    }
    at = at.checked_add(1)?;
    if take_owned_reference(body, &mut at)?.into_local()? != (entity, None) {
        return None;
    }
    match take_owned_reference(body, &mut at)? {
        cadmpeg_f3d_native::bytes::Reference::Null
        | cadmpeg_f3d_native::bytes::Reference::Local { .. } => {}
        _ => return None,
    }
    take_owned_reference(body, &mut at)?.into_local()?;
    at = cadmpeg_f3d_native::bytes::lp_utf16_bounded(body, at, 1..=64)?.1;
    if body.get(at) != Some(&0) {
        return None;
    }
    at = at.checked_add(1)?;
    let cadmpeg_f3d_native::bytes::Reference::CrossSegment { target, .. } =
        take_owned_reference(body, &mut at)?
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
            table.native.push(&carrier_index(body).map_or_else(
                || cadmpeg_f3d_native::ids::native_scope(stream),
                |carrier| table_name(stream, carrier),
            ));
            return Ok(());
        }
    };
    let carrier = carrier_index(body)
        .ok_or_else(|| CodecError::malformed("F3D operation table has no indexed identity"))?;
    let key = (
        cadmpeg_f3d_native::ids::native_scope(stream),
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
            if let Some(earlier) = entry.get() {
                table.native.push(&table_name(stream, earlier.carrier));
            }
            table.native.push(&table_name(stream, carrier));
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

fn matches_pose(pose: &cadmpeg_f3d_native::records::xref::XrefOperationPose, target: u64) -> bool {
    parse(&pose.frame_bytes).is_some_and(|parsed| {
        parsed.target_record_index == target
            && carrier_index(&pose.frame_bytes) == Some(pose.carrier_record_index)
            && super::pose_rows(pose.transform) == parsed.matrix
    })
}

pub(crate) fn agree(a: Transform, b: Transform) -> bool {
    a.agrees_with(b, POSE_TRANSLATION_MM, POSE_ROTATION)
}

#[cfg(test)]
mod tests;
