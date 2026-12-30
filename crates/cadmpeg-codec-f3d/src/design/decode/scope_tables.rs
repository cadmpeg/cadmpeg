// SPDX-License-Identifier: Apache-2.0
//! The tables of a Design segment that join other records to its scopes
//! (f3d.md §3.1): the persistent-id table, the linked-scope table, and the
//! result owners that list sketches.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::decode::scopes::shared_frames::zero_run_end;
use crate::design::registrations::RESULT_OWNER_TYPE;
use cadmpeg_f3d_native::bytes::skip_empty_prologue;
use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;

use super::sketch::SKETCH_CONTAINER_TYPE_GUID;
use crate::container::ContainerScan;
use crate::layout::indexed_design_record_header as header;
use crate::loss::{named_records::NamedRecords, F3dLossCode};
use crate::metastream::{MetaStream, RegisteredTypes};
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded, take_reference};
use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_FUSION;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::report::loss::LossNote;

const PERSISTENT_ID_TABLE_TYPE: &str = "5D89B935-3F04-4CAB-81F5-E7B309E7E13F";
const LINKED_SCOPE_TABLE_TYPE: &str = "12D00AC0-B828-48C8-9740-80C4D992DB65";
const TIMELINE_CONTEXT_TYPE: &str = "C3423E04-7E85-4B44-8E31-A5FA9C100052";
pub(super) const RESULT_COMPANION_TYPE: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
/// The base type of the records that a scope owns. Its version 2 adds one
/// byte to each of them.
pub(crate) const SCOPE_MEMBER_TYPE: &str = "A0A15D26-1F3B-4120-A3F1-9CDDA189AB74";
pub(super) const SCOPE_MEMBER_BYTE: u8 = 1;

const ZERO_RUN: usize = 10;
const RESULT_RUNS: usize = 5;
const SKETCH_RUN: usize = 3;
pub(super) const REFERENCE_LEN: usize = 11;

pub(crate) type PersistentIdentities = BTreeMap<u64, u32>;

/// Whether each record that a scope owns stores the byte that version 2 of
/// the scope-member type adds. `None` where the type table of `meta`
/// registers no single version of that type.
pub(super) fn stores_member_byte(meta: &MetaStream) -> Option<bool> {
    let rows = meta
        .types
        .iter()
        .map(|row| (row.type_guid.as_str(), row.version));
    member_byte_of_version(single_version(rows, SCOPE_MEMBER_TYPE)?)
}

pub(super) fn single_version<'r>(
    rows: impl Iterator<Item = (&'r str, u32)>,
    guid: &str,
) -> Option<u32> {
    let mut versions = rows
        .filter(|(row, _)| row.eq_ignore_ascii_case(guid))
        .map(|(_, version)| version);
    let first = versions.next()?;
    versions.all(|version| version == first).then_some(first)
}

pub(super) fn member_byte_of_version(version: u32) -> Option<bool> {
    match version {
        0 | 1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

pub(super) struct Fields<'a> {
    pub(super) view: View<'a>,
    pub(super) types: &'a RegisteredTypes<'a>,
    pub(super) inline_type: bool,
}

impl<'a> Fields<'a> {
    pub(super) fn after_header(record: &'a [u8], types: &'a RegisteredTypes<'a>) -> Option<Self> {
        let mut view = View::over_retained(record);
        view.seek(header::LEN)?;
        Some(Self {
            view,
            types,
            inline_type: false,
        })
    }

    pub(super) fn empty_prologue(&mut self) -> Option<()> {
        skip_empty_prologue(&mut self.view)
    }

    pub(super) fn zeros(&mut self, len: usize) -> Option<()> {
        let end = zero_run_end(self.view.window(), self.view.position(), len)?;
        self.view.seek(end)
    }

    pub(super) fn byte(&mut self) -> Option<u8> {
        self.view.u8()
    }

    pub(super) fn u32(&mut self) -> Option<u32> {
        self.view.u32_le()
    }

    pub(super) fn u64(&mut self) -> Option<u64> {
        self.view.u64_le()
    }

    pub(super) fn flag(&mut self) -> Option<bool> {
        match self.byte()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub(super) fn count(&mut self, width: usize) -> Option<usize> {
        let count = self.u32()?;
        bounded_len(u64::from(count), width, self.view.remaining())
    }

    pub(super) fn reference(&mut self) -> Option<u64> {
        let mut at = self.view.position();
        let (target, inline) = take_reference(self.view.window(), &mut at)?.into_local()?;
        self.view.seek(at)?;
        self.inline_type |= inline.is_some();
        inline
            .is_none_or(|guid| self.is_type(target, guid))
            .then_some(target)
    }

    pub(super) fn is_type(&self, record: u64, guid: &str) -> bool {
        self.types.has(record, guid)
    }

    pub(super) fn reference_to(&mut self, guid: &str) -> Option<u64> {
        let target = self.reference()?;
        self.is_type(target, guid).then_some(target)
    }

    pub(super) fn scope(&mut self) -> Option<u32> {
        u32::try_from(self.reference()?).ok()
    }

    pub(super) fn link(&mut self) -> Option<String> {
        let (guid, end) = lp_utf16_bounded(self.view.window(), self.view.position(), 36..=36)?;
        self.view.seek(end)?;
        Some(guid)
    }

    pub(super) fn end(&self) -> Option<()> {
        self.view.is_empty().then_some(())
    }
}

fn persistent_identities(mut fields: Fields<'_>, version: u32) -> Option<PersistentIdentities> {
    let mut out = PersistentIdentities::new();
    let mut put = |identity: u64, scope: u64| {
        let scope = u32::try_from(scope).ok()?;
        (*out.entry(identity).or_insert(scope) == scope).then_some(())
    };
    fields.zeros(ZERO_RUN)?;
    match version {
        0 => {}
        1 => {
            for _ in 0..fields.count(12)? {
                let scope = fields.u64()?;
                for _ in 0..fields.count(8)? {
                    put(fields.u64()?, scope)?;
                }
            }
        }
        _ => return None,
    }
    for _ in 0..fields.count(16)? {
        let identity = fields.u64()?;
        put(identity, fields.u64()?)?;
    }
    for _ in 0..fields.count(8)? {
        fields.u64()?;
    }
    fields.reference_to(TIMELINE_CONTEXT_TYPE)?;
    fields.end()?;
    Some(out)
}

fn linked_scopes(mut fields: Fields<'_>) -> Option<BTreeMap<u32, Vec<u32>>> {
    fields.zeros(ZERO_RUN)?;
    let mut named = Vec::new();
    for _ in 0..fields.count(REFERENCE_LEN)? {
        named.push((fields.link()?, fields.scope()?));
    }
    let mut links = HashMap::new();
    for _ in 0..fields.count(4)? {
        let link = fields.link()?;
        let mut scopes = Vec::new();
        for _ in 0..fields.count(REFERENCE_LEN)? {
            scopes.push(fields.scope()?);
        }
        if links.insert(link, scopes).is_some() {
            return None;
        }
    }
    fields.reference_to(TIMELINE_CONTEXT_TYPE)?;
    fields.end()?;
    let mut out = BTreeMap::new();
    for (link, scope) in named {
        let linked = links.remove(&link)?;
        if out.insert(scope, linked).is_some() {
            return None;
        }
    }
    links.is_empty().then_some(out)
}

fn result_sketches(
    mut fields: Fields<'_>,
    version: u32,
    member_byte: bool,
) -> Option<(u32, Vec<u32>)> {
    if !(1..=3).contains(&version) {
        return None;
    }
    fields.empty_prologue()?;
    fields.zeros(4_usize.checked_mul(usize::try_from(version).ok()?)?)?;
    let scope = fields.scope()?;
    let mut sketches = Vec::new();
    for run in 0..RESULT_RUNS {
        for _ in 0..fields.count(REFERENCE_LEN)? {
            let member = fields.reference()?;
            if run == SKETCH_RUN {
                if !fields.is_type(member, SKETCH_CONTAINER_TYPE_GUID) {
                    return None;
                }
                sketches.push(u32::try_from(member).ok()?);
            }
        }
    }
    if member_byte && fields.byte()? != SCOPE_MEMBER_BYTE {
        return None;
    }
    fields.flag()?;
    fields.zeros(1)?;
    fields.reference_to(RESULT_COMPANION_TYPE)?;
    fields.zeros(1)?;
    let repeated = fields.scope()?;
    fields.end()?;
    (repeated == scope).then_some((scope, sketches))
}

#[derive(Default)]
struct SegmentTables {
    identities: PersistentIdentities,
    linked: BTreeMap<u32, Vec<u32>>,
    sketches: BTreeMap<u32, Vec<u32>>,
}

fn union<K: Ord, V: PartialEq>(
    tables: Vec<(u64, Option<BTreeMap<K, V>>)>,
    stream: &str,
    label: &str,
    unread: &mut NamedRecords,
) -> BTreeMap<K, V> {
    let mut out = BTreeMap::new();
    let mut failed = false;
    for (entity, table) in tables {
        let Some(table) = table else {
            unread.push(&format!("{label} record {entity} of {stream}"));
            failed = true;
            continue;
        };
        for (key, value) in table {
            if out.get(&key).is_some_and(|held| *held != value) {
                unread.push(&format!("{label} record {entity} of {stream}"));
                failed = true;
                break;
            }
            out.insert(key, value);
        }
    }
    if failed {
        BTreeMap::new()
    } else {
        out
    }
}

fn segment_tables(
    meta: &MetaStream,
    bytes: &[u8],
    stream: &str,
    unread: &mut NamedRecords,
) -> Result<SegmentTables, CodecError> {
    let mut out = SegmentTables::default();
    let rows = meta
        .types
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            row.module == DESIGN_MODULE_FUSION
                && [
                    PERSISTENT_ID_TABLE_TYPE,
                    LINKED_SCOPE_TABLE_TYPE,
                    RESULT_OWNER_TYPE,
                ]
                .iter()
                .any(|guid| row.is_type(guid))
        })
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return Ok(out);
    }
    let Some(index) = readable(crate::metastream::RecordIndex::new(bytes, meta))? else {
        unread.push(&format!("record index of {stream}"));
        return Ok(out);
    };
    let types = meta.registered_types();
    let member_byte = stores_member_byte(meta);
    let mut identities = Vec::new();
    let mut linked = Vec::new();
    let mut listed = BTreeMap::<u32, Vec<u32>>::new();
    for (tag, row) in rows {
        for &entity in row.entities.values() {
            let Some(fields) = index
                .record(entity, tag)
                .and_then(|record| Fields::after_header(record.members, &types))
            else {
                unread.push(&format!("record {entity} of {stream}"));
                continue;
            };
            let guid = row.type_guid.as_str();
            if guid.eq_ignore_ascii_case(PERSISTENT_ID_TABLE_TYPE) {
                identities.push((entity, persistent_identities(fields, row.version)));
            } else if guid.eq_ignore_ascii_case(LINKED_SCOPE_TABLE_TYPE) {
                linked.push((entity, linked_scopes(fields).filter(|_| row.version == 0)));
            } else if let Some((scope, sketches)) = member_byte
                .and_then(|member_byte| result_sketches(fields, row.version, member_byte))
            {
                for sketch in sketches {
                    listed.entry(sketch).or_default().push(scope);
                }
            } else {
                unread.push(&format!("result-owner record {entity} of {stream}"));
            }
        }
    }
    out.identities = union(identities, stream, "persistent-id table", unread);
    out.linked = union(linked, stream, "linked-scope table", unread);
    for (sketch, scopes) in listed {
        if let [scope] = scopes.as_slice() {
            out.sketches.entry(*scope).or_default().push(sketch);
        } else {
            unread.push(&format!("result owners of sketch {sketch} of {stream}"));
        }
    }
    Ok(out)
}

pub(super) fn segment_linked_scopes(
    meta: &MetaStream,
    bytes: &[u8],
) -> Result<BTreeMap<u32, Vec<u32>>, CodecError> {
    let mut unread = NamedRecords::default();
    Ok(segment_tables(meta, bytes, "", &mut unread)?.linked)
}

pub(crate) fn attach(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    scopes: &mut [DesignParameterScope],
    losses: &mut Vec<LossNote>,
) -> Result<HashMap<String, PersistentIdentities>, CodecError> {
    let mut streams = HashMap::<String, SegmentTables>::new();
    let mut unread = NamedRecords::default();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Metastream))
    {
        let Some(bulk) = scan.paired_bulk(&entry.name) else {
            continue;
        };
        let meta = scan.parsed_metastream(&entry.name)?;
        let bytes = scan.entry_bytes(&bulk.name)?;
        let tables = segment_tables(&meta, bytes, &bulk.name, &mut unread)?;
        let entry_count = tables
            .linked
            .len()
            .checked_add(tables.sketches.len())
            .ok_or_else(|| CodecError::malformed("F3D scope table entry count overflow"))?;
        ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(entry_count),
            "F3D scope tables",
        )?;
        streams.insert(cadmpeg_f3d_native::ids::native_scope(&bulk.name), tables);
    }
    if !unread.is_empty() {
        losses.push(F3dLossCode::ScopeTableUnread.note_records(
            &unread,
            "scope table(s) do not read or contradict another table of the segment; what the affected table or record states is not applied.",
        ));
    }
    for scope in scopes {
        let Some(tables) = cadmpeg_f3d_native::ids::native_stream(&scope.id)
            .and_then(|stream| streams.get(stream))
        else {
            continue;
        };
        scope.linked_scopes = tables
            .linked
            .get(&scope.record_index)
            .cloned()
            .unwrap_or_default();
        scope.result_sketches = tables
            .sketches
            .get(&scope.record_index)
            .cloned()
            .unwrap_or_default();
    }
    Ok(streams
        .into_iter()
        .map(|(stream, tables)| (stream, tables.identities))
        .collect())
}

#[cfg(test)]
mod tests;
