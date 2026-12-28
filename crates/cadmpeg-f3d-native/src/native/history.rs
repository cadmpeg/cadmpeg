// SPDX-License-Identifier: Apache-2.0
//! The arenas that hold the parts of the ASM construction histories, and how
//! the parts join again.

use std::collections::{hash_map::Entry, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::{parallelism, Schedule};
use cadmpeg_core::text::hex_value;
use cadmpeg_ir::{NativeConvertError, NativeNamespace};
use serde::Serialize;

use super::arenas::{collect_rows, read_rows};
use super::F3dNative;
use crate::history_records::{
    AsmBulletinBoard, AsmDeltaState, AsmEntityChange, AsmEntityChangeKind, AsmHistoricalTransition,
    AsmHistory, AsmHistoryRecord, AsmHistoryRecordFraming, AsmTopologyScope,
};

pub(super) const DELTA_STATES: &str = "asm_delta_states";
const BULLETIN_BOARDS: &str = "asm_bulletin_boards";
const ENTITY_CHANGES: &str = "asm_entity_changes";
const HISTORY_RECORDS: &str = "asm_history_records";

/// The arenas of the records that a delta state holds.
pub const HISTORY_CHILD_ARENAS: [&str; 3] = [BULLETIN_BOARDS, ENTITY_CHANGES, HISTORY_RECORDS];

/// The position of each owner. An identifier that two owners have gives none.
struct Owners<'a> {
    positions: HashMap<&'a str, Option<usize>>,
    count: usize,
}

impl<'a> Owners<'a> {
    fn new(ids: impl ExactSizeIterator<Item = &'a str>) -> Self {
        let count = ids.len();
        let mut positions = HashMap::with_capacity(count);
        for (position, id) in ids.enumerate() {
            match positions.entry(id) {
                Entry::Vacant(entry) => {
                    entry.insert(Some(position));
                }
                Entry::Occupied(mut entry) => {
                    entry.insert(None);
                }
            }
        }
        Self { positions, count }
    }

    /// The records of each owner.
    fn group<T>(
        &self,
        records: Vec<T>,
        id: impl Fn(&T) -> &str,
        owner: impl Fn(&T) -> &str,
        mut skipped: Option<&mut Vec<String>>,
    ) -> Result<Vec<Vec<T>>, NativeConvertError> {
        let mut grouped = (0..self.count).map(|_| Vec::new()).collect::<Vec<_>>();
        for record in records {
            let parent = owner(&record);
            if let Some(position) = self.positions.get(parent).copied().flatten() {
                grouped[position].push(record);
                continue;
            }
            let reason = format!(
                "orphaned or ambiguously parented records: child {} refers to missing parent {parent}",
                id(&record)
            );
            match skipped.as_deref_mut() {
                Some(skipped) => skipped.push(reason),
                None => return Err(NativeConvertError::InvalidOwner(reason)),
            }
        }
        Ok(grouped)
    }
}

/// Reads the delta states with their records and gives each to its history.
pub(super) fn read_states(
    ctx: &DecodeContext<'_>,
    namespace: &NativeNamespace,
    histories: &mut [AsmHistory],
    mut skipped: Option<&mut Vec<String>>,
) -> Result<(), NativeConvertError> {
    let mut states: Vec<AsmDeltaState> =
        read_rows(ctx, namespace, DELTA_STATES, skipped.as_deref_mut())?;
    let mut boards: Vec<AsmBulletinBoard> =
        read_rows(ctx, namespace, BULLETIN_BOARDS, skipped.as_deref_mut())?;
    let changes = collect_rows(
        ctx,
        ENTITY_CHANGES,
        namespace.arena_iter_as_for_decode_fast(
            ctx,
            ENTITY_CHANGES,
            try_parse_canonical_asm_entity_change,
        ),
        skipped.as_deref_mut(),
    )?;
    let records = collect_rows(
        ctx,
        HISTORY_RECORDS,
        namespace.arena_iter_as_for_decode_fast(
            ctx,
            HISTORY_RECORDS,
            try_parse_canonical_asm_history_record,
        ),
        skipped.as_deref_mut(),
    )?;
    let changes = Owners::new(boards.iter().map(|board| board.id.as_str())).group(
        changes,
        |change| &change.id,
        |change| &change.parent,
        skipped.as_deref_mut(),
    )?;
    for (board, mut changes) in boards.iter_mut().zip(changes) {
        for change in &mut changes {
            change.parent = board.id.clone();
        }
        board.changes = changes;
    }
    let state_owners = Owners::new(states.iter().map(|state| state.id.as_str()));
    let boards = state_owners.group(
        boards,
        |board| &board.id,
        |board| &board.parent,
        skipped.as_deref_mut(),
    )?;
    let records = state_owners.group(
        records,
        |record| &record.id,
        |record| &record.parent,
        skipped.as_deref_mut(),
    )?;
    for ((state, boards), records) in states.iter_mut().zip(boards).zip(records) {
        state.bulletin_boards = boards;
        state.records = records;
    }
    let states = Owners::new(histories.iter().map(|history| history.id.as_str())).group(
        states,
        |state| &state.id,
        |state| &state.parent,
        skipped,
    )?;
    for (history, states) in histories.iter_mut().zip(states) {
        *history.states_mut() = states;
    }
    Ok(())
}

#[derive(Serialize)]
struct FlatAsmHistory<'a> {
    id: &'a str,
    byte_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    larger_stream_size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    history_entry_count: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    binding_budget_exceeded: bool,
    #[serde(skip_serializing_if = "crate::history_records::is_default")]
    topology_scope: AsmTopologyScope,
    states: EmptyList,
}

impl<'a> From<&'a AsmHistory> for FlatAsmHistory<'a> {
    fn from(history: &'a AsmHistory) -> Self {
        Self {
            id: &history.id,
            byte_offset: history.byte_offset,
            stream_size: history.stream_size(),
            larger_stream_size: history.larger_stream_size(),
            history_entry_count: history.history_entry_count(),
            binding_budget_exceeded: history.binding_budget_exceeded,
            topology_scope: history.topology_scope,
            states: EmptyList,
        }
    }
}

#[derive(Serialize)]
struct FlatAsmDeltaState<'a> {
    id: &'a str,
    bulletin_boards: EmptyList,
    byte_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_ref: Option<i64>,
    node_index: i64,
    owner_ref: i64,
    parent: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    partner_ref: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_ref: Option<i64>,
    records: EmptyList,
    state_flag: i64,
    state_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    transition: Option<&'a AsmHistoricalTransition>,
    version_flag: i64,
}

impl<'a> From<&'a AsmDeltaState> for FlatAsmDeltaState<'a> {
    fn from(state: &'a AsmDeltaState) -> Self {
        Self {
            id: &state.id,
            parent: &state.parent,
            byte_offset: state.byte_offset,
            state_id: state.state_id,
            version_flag: state.version_flag,
            state_flag: state.state_flag,
            previous_ref: state.previous_ref,
            next_ref: state.next_ref,
            node_index: state.node_index,
            partner_ref: state.partner_ref,
            owner_ref: state.owner_ref,
            bulletin_boards: EmptyList,
            records: EmptyList,
            transition: state.transition.as_ref(),
        }
    }
}

impl<'a> FlatAsmDeltaState<'a> {
    fn header_only(state: &'a AsmDeltaState) -> Self {
        Self {
            transition: None,
            ..Self::from(state)
        }
    }
}

#[derive(Serialize)]
struct FlatAsmBulletinBoard<'a> {
    id: &'a str,
    byte_offset: u64,
    changes: EmptyList,
    number: i64,
    owner_ref: i64,
    parent: &'a str,
}

impl<'a> From<&'a AsmBulletinBoard> for FlatAsmBulletinBoard<'a> {
    fn from(board: &'a AsmBulletinBoard) -> Self {
        Self {
            id: &board.id,
            parent: &board.parent,
            byte_offset: board.byte_offset,
            owner_ref: board.owner_ref,
            number: board.number,
            changes: EmptyList,
        }
    }
}

#[inline]
fn take_unescaped_json_str(input: &str) -> Option<(&str, &str)> {
    let bytes = input.as_bytes();
    let end = memchr::memchr2(b'"', b'\\', bytes)?;
    if bytes[end] == b'\\' || bytes[..end].iter().any(|&b| b < 0x20) {
        return None;
    }
    Some((&input[..end], &input[end + 1..]))
}

#[inline]
fn take_json_integer<T: std::str::FromStr>(input: &str) -> Option<(T, &str)> {
    let bytes = input.as_bytes();
    let mut i = 0;
    if bytes.first() == Some(&b'-') {
        i = 1;
    }
    let digits_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let digit_len = i - digits_start;
    if digit_len == 0 || (digit_len > 1 && bytes[digits_start] == b'0') {
        return None;
    }
    let val = input[..i].parse::<T>().ok()?;
    Some((val, &input[i..]))
}

pub(super) fn try_parse_canonical_asm_entity_change(json: &str) -> Option<AsmEntityChange> {
    let rest = json.strip_prefix("{\"id\":\"")?;
    let (id, rest) = take_unescaped_json_str(rest)?;
    let rest = rest.strip_prefix(",\"byte_offset\":")?;
    let (byte_offset, rest) = take_json_integer::<u64>(rest)?;
    let rest = rest.strip_prefix(",\"kind\":\"")?;
    let (kind, rest) = if let Some(rest) = rest.strip_prefix("insert\",\"new_ref\":") {
        let (new, rest) = take_json_integer::<i64>(rest)?;
        (AsmEntityChangeKind::Insert { new }, rest)
    } else if let Some(rest) = rest.strip_prefix("delete\",\"old_ref\":") {
        let (old, rest) = take_json_integer::<i64>(rest)?;
        (AsmEntityChangeKind::Delete { old }, rest)
    } else {
        let rest = rest.strip_prefix("update\",\"new_ref\":")?;
        let (new, rest) = take_json_integer::<i64>(rest)?;
        let rest = rest.strip_prefix(",\"old_ref\":")?;
        let (old, rest) = take_json_integer::<i64>(rest)?;
        (AsmEntityChangeKind::Update { old, new }, rest)
    };
    let rest = rest.strip_prefix(",\"parent\":\"")?;
    let (parent, rest) = take_unescaped_json_str(rest)?;
    if rest != "}" {
        return None;
    }
    Some(AsmEntityChange {
        id: id.into(),
        parent: parent.into(),
        byte_offset,
        kind,
    })
}

pub(super) fn try_parse_canonical_asm_history_record(json: &str) -> Option<AsmHistoryRecord> {
    let rest = json.strip_prefix("{\"id\":\"")?;
    let (id, rest) = take_unescaped_json_str(rest)?;
    let rest = rest.strip_prefix(",\"byte_offset\":")?;
    let (byte_offset, mut rest) = take_json_integer::<u64>(rest)?;
    let mut entity_references = Vec::new();
    if let Some(mut arr) = rest.strip_prefix(",\"entity_references\":[") {
        if let Some(after) = arr.strip_prefix(']') {
            rest = after;
        } else {
            loop {
                let (val, after) = take_json_integer::<i64>(arr)?;
                entity_references.push(val);
                if let Some(next) = after.strip_prefix(',') {
                    arr = next;
                } else {
                    rest = after.strip_prefix(']')?;
                    break;
                }
            }
        }
    }
    let rest = rest.strip_prefix(",\"index\":")?;
    let (index, rest) = take_json_integer::<u64>(rest)?;
    let rest = rest.strip_prefix(",\"name\":\"")?;
    let (name, rest) = take_unescaped_json_str(rest)?;
    let rest = rest.strip_prefix(",\"parent\":\"")?;
    let (parent, rest) = take_unescaped_json_str(rest)?;
    let rest = rest.strip_prefix(",\"raw_bytes\":\"")?;
    let (hex_str, mut rest) = take_unescaped_json_str(rest)?;
    let hex_bytes = hex_str.as_bytes();
    if !hex_bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut raw_bytes = Vec::new();
    for pair in hex_bytes.chunks_exact(2) {
        raw_bytes.push((hex_value(pair[0])? << 4) | hex_value(pair[1])?);
    }
    let revision_id = if let Some(after) = rest.strip_prefix(",\"revision_id\":") {
        let (rev, after) = take_json_integer::<i64>(after)?;
        rest = after;
        Some(rev)
    } else {
        None
    };
    if rest != "}" {
        return None;
    }
    Some(AsmHistoryRecord {
        id: id.into(),
        parent: parent.into(),
        revision_id,
        byte_offset,
        framing: AsmHistoryRecordFraming::Framed {
            index,
            name: name.to_owned(),
            entity_references,
        },
        raw_bytes: raw_bytes.into(),
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct EmptyList;

impl Serialize for EmptyList {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(std::iter::empty::<()>())
    }
}

fn states(model: &F3dNative) -> impl Iterator<Item = &AsmDeltaState> {
    model.asm_histories.iter().flat_map(AsmHistory::states)
}

pub(super) fn store_histories(
    model: &F3dNative,
    ctx: &DecodeContext<'_>,
    namespace: &mut NativeNamespace,
    arena: &str,
) -> Result<(), NativeConvertError> {
    let histories = model.asm_histories.iter().map(FlatAsmHistory::from);
    namespace.set_arena_from(ctx, arena, histories)
}

pub(super) fn store_delta_states(
    model: &F3dNative,
    ctx: &DecodeContext<'_>,
    namespace: &mut NativeNamespace,
    arena: &str,
) -> Result<(), NativeConvertError> {
    let states = states(model)
        .map(FlatAsmDeltaState::from)
        .collect::<Vec<_>>();
    namespace.set_arena_forked(ctx, Schedule::at_once(parallelism()), arena, &states, 1)
}

pub(super) fn store_delta_state_headers(
    model: &F3dNative,
    ctx: &DecodeContext<'_>,
    namespace: &mut NativeNamespace,
    arena: &str,
) -> Result<(), NativeConvertError> {
    let states = states(model)
        .map(FlatAsmDeltaState::header_only)
        .collect::<Vec<_>>();
    namespace.set_arena_forked(ctx, Schedule::at_once(parallelism()), arena, &states, 1)
}

pub(super) fn store_bulletin_boards(
    model: &F3dNative,
    ctx: &DecodeContext<'_>,
    namespace: &mut NativeNamespace,
    arena: &str,
) -> Result<(), NativeConvertError> {
    let boards = states(model).flat_map(|state| &state.bulletin_boards);
    namespace.set_arena_from(ctx, arena, boards.map(FlatAsmBulletinBoard::from))
}

fn shared_identity(
    id: &crate::history_records::SharedText,
) -> Result<cadmpeg_ir::ids::Identity, NativeConvertError> {
    cadmpeg_ir::ids::Identity::from_shared(id.shared()).map_err(NativeConvertError::InvalidIdentity)
}

pub(super) fn store_entity_changes(
    model: &F3dNative,
    ctx: &DecodeContext<'_>,
    namespace: &mut NativeNamespace,
    arena: &str,
) -> Result<(), NativeConvertError> {
    let records = states(model)
        .flat_map(|state| &state.bulletin_boards)
        .flat_map(|board| &board.changes)
        .map(|change| {
            let mut w = cadmpeg_ir::native::writer::CanonicalWriter::record(
                &change.id,
                change.id.len() + change.parent.len() + 96,
            );
            let mut obj = w.root();
            obj.u64("byte_offset", change.byte_offset);
            match change.kind {
                AsmEntityChangeKind::Insert { new } => {
                    obj.str("kind", "insert");
                    obj.i64("new_ref", new);
                }
                AsmEntityChangeKind::Delete { old } => {
                    obj.str("kind", "delete");
                    obj.i64("old_ref", old);
                }
                AsmEntityChangeKind::Update { old, new } => {
                    obj.str("kind", "update");
                    obj.i64("new_ref", new);
                    obj.i64("old_ref", old);
                }
            }
            obj.str("parent", &change.parent);
            let (json, depth) = w.finish().ok_or(NativeConvertError::NonObject)?;
            Ok((shared_identity(&change.id)?, json, depth))
        });
    namespace.set_canonical_arena(ctx, arena, records)
}

pub(super) fn store_history_records(
    model: &F3dNative,
    ctx: &DecodeContext<'_>,
    namespace: &mut NativeNamespace,
    arena: &str,
) -> Result<(), NativeConvertError> {
    let records = states(model)
        .flat_map(|state| &state.records)
        .map(|record| {
            let (index, name, framing_error, entity_references) = match &record.framing {
                AsmHistoryRecordFraming::Framed {
                    index,
                    name,
                    entity_references,
                } => (*index, name.as_str(), None, entity_references.as_slice()),
                AsmHistoryRecordFraming::Opaque { error } => {
                    (0, "opaque_history_payload", Some(error.as_str()), &[][..])
                }
            };
            let raw = record.raw_bytes.as_slice();
            let mut w = cadmpeg_ir::native::writer::CanonicalWriter::record(
                &record.id,
                record.id.len()
                    + record.parent.len()
                    + name.len()
                    + raw.len() * 2
                    + entity_references.len() * 6
                    + 128,
            );
            let mut obj = w.root();
            obj.u64("byte_offset", record.byte_offset);
            if !entity_references.is_empty() {
                obj.array("entity_references", |arr| {
                    for &r in entity_references {
                        arr.i64(r);
                    }
                });
            }
            if let Some(error) = framing_error {
                obj.str("framing_error", error);
            }
            obj.u64("index", index);
            obj.str("name", name);
            obj.str("parent", &record.parent);
            obj.hex("raw_bytes", raw);
            if let Some(revision_id) = record.revision_id {
                obj.i64("revision_id", revision_id);
            }
            let (json, depth) = w.finish().ok_or(NativeConvertError::NonObject)?;
            Ok((shared_identity(&record.id)?, json, depth))
        });
    namespace.set_canonical_arena(ctx, arena, records)
}
