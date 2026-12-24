// SPDX-License-Identifier: Apache-2.0
//! The tables of a Design segment that join other records to its scopes
//! (f3d.md §3.1): the persistent-id table, the linked-scope table, and the
//! result owners that list sketches.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;

use super::sketch::SKETCH_CONTAINER_TYPE_GUID;
use crate::bytes::{lp_utf16_bounded, take_reference};
use crate::container::ContainerScan;
use crate::layout::indexed_design_record_header as header;
use crate::metastream::MetaStream;
use crate::records::entity_header::DESIGN_MODULE_FUSION;
use crate::records::feature::scope::DesignParameterScope;

const PERSISTENT_ID_TABLE_TYPE: &str = "5D89B935-3F04-4CAB-81F5-E7B309E7E13F";
const LINKED_SCOPE_TABLE_TYPE: &str = "12D00AC0-B828-48C8-9740-80C4D992DB65";
const RESULT_OWNER_TYPE: &str = "493A89BA-E146-498D-9033-2783FE727AF4";
const TIMELINE_CONTEXT_TYPE: &str = "C3423E04-7E85-4B44-8E31-A5FA9C100052";
pub(super) const RESULT_COMPANION_TYPE: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
/// The base type of the records that a scope owns. Its version 2 adds one
/// byte to each of them.
pub(super) const SCOPE_MEMBER_TYPE: &str = "A0A15D26-1F3B-4120-A3F1-9CDDA189AB74";
/// The value of the byte that version 2 of the scope-member type adds.
pub(super) const SCOPE_MEMBER_BYTE: u8 = 1;

/// The zero bytes after the indexed header of each table.
const ZERO_RUN: usize = 10;
/// The runs of references of a result owner, and the one that lists sketches.
const RESULT_RUNS: usize = 5;
const SKETCH_RUN: usize = 3;
/// The width of the shortest reference.
pub(super) const REFERENCE_LEN: usize = 11;

/// The scope record of each persistent identity of a Design stream.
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

/// The version of the type `guid`, when the type `rows` register only one.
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

/// Whether `version` of the scope-member type adds a byte to each record that
/// a scope owns. `None` for an unknown version.
pub(super) fn member_byte_of_version(version: u32) -> Option<bool> {
    match version {
        0 | 1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// The types that the type table of a segment registers for each record.
pub(super) struct RegisteredTypes<'a>(HashMap<u64, Vec<&'a str>>);

impl<'a> RegisteredTypes<'a> {
    pub(super) fn new(meta: &'a MetaStream) -> Self {
        let mut types = HashMap::<u64, Vec<&str>>::new();
        for row in &meta.types {
            for &entity in row.entities.values() {
                types
                    .entry(entity)
                    .or_default()
                    .push(row.type_guid.as_str());
            }
        }
        Self(types)
    }

    pub(super) fn has(&self, record: u64, guid: &str) -> bool {
        self.0
            .get(&record)
            .is_some_and(|types| types.iter().any(|found| found.eq_ignore_ascii_case(guid)))
    }
}

/// A cursor over one record of a segment whose type table is `types`.
pub(super) struct Fields<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) at: usize,
    pub(super) types: &'a RegisteredTypes<'a>,
    /// Whether a reference with an inline type GUID was read.
    pub(super) inline_type: bool,
}

impl<'a> Fields<'a> {
    /// The fields of `record` after its indexed header.
    pub(super) fn after_header(record: &'a [u8], types: &'a RegisteredTypes<'a>) -> Self {
        Self {
            bytes: record,
            at: header::LEN,
            types,
            inline_type: false,
        }
    }

    pub(super) fn zeros(&mut self, len: usize) -> Option<()> {
        let end = self.at.checked_add(len)?;
        self.bytes
            .get(self.at..end)?
            .iter()
            .all(|byte| *byte == 0)
            .then(|| self.at = end)
    }

    pub(super) fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    pub(super) fn u32(&mut self) -> Option<u32> {
        let value = View::u32_le_at(self.bytes, self.at)?;
        self.at += 4;
        Some(value)
    }

    pub(super) fn u64(&mut self) -> Option<u64> {
        let value = View::u64_le_at(self.bytes, self.at)?;
        self.at += 8;
        Some(value)
    }

    pub(super) fn flag(&mut self) -> Option<bool> {
        match self.byte()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// A u32 count of elements of at least `width` bytes each.
    pub(super) fn count(&mut self, width: usize) -> Option<usize> {
        let count = self.u32()?;
        bounded_len(
            u64::from(count),
            width,
            self.bytes.len().checked_sub(self.at)?,
        )
    }

    /// A reference to a record of the same segment, whose registered type an
    /// inline type GUID repeats.
    pub(super) fn reference(&mut self) -> Option<u64> {
        let (target, inline) = take_reference(self.bytes, &mut self.at)?.into_local()?;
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
        let (guid, end) = lp_utf16_bounded(self.bytes, self.at, 36..=36)?;
        self.at = end;
        Some(guid)
    }

    pub(super) fn end(&self) -> Option<()> {
        (self.at == self.bytes.len()).then_some(())
    }
}

/// The scope of each identity of the persistent-id table `fields` of type
/// version `version`.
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

/// The scopes that the linked-scope table `fields` links to each scope that
/// it names, in stored order.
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

/// The scope that owns the result owner `fields` of type version `version`,
/// and the sketches that it lists.
fn result_sketches(
    mut fields: Fields<'_>,
    version: u32,
    member_byte: bool,
) -> Option<(u32, Vec<u32>)> {
    if !(1..=3).contains(&version) {
        return None;
    }
    fields.zeros(ZERO_RUN - 1)?;
    if fields.flag()? {
        fields.zeros(4)?;
    }
    fields.zeros(4 * usize::try_from(version).ok()?)?;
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

/// What the tables of one Design segment state.
#[derive(Default)]
struct SegmentTables {
    identities: PersistentIdentities,
    linked: BTreeMap<u32, Vec<u32>>,
    sketches: BTreeMap<u32, Vec<u32>>,
}

/// The entries of `tables`, the tables of one type that a segment stores, one
/// for each timeline context. Empty where one of them does not have its
/// grammar, or where two of them state different values of one key.
fn union<K: Ord, V: PartialEq>(tables: Vec<Option<BTreeMap<K, V>>>) -> BTreeMap<K, V> {
    let mut out = BTreeMap::new();
    for table in tables {
        let Some(table) = table else {
            return BTreeMap::new();
        };
        for (key, value) in table {
            if out.get(&key).is_some_and(|held| *held != value) {
                return BTreeMap::new();
            }
            out.insert(key, value);
        }
    }
    out
}

/// Read the tables of the segment `meta` whose bulk stream is `bytes`. A
/// sketch that two result owners list is a result of neither.
fn segment_tables(meta: &MetaStream, bytes: &[u8]) -> Result<SegmentTables, CodecError> {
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
                .any(|guid| row.type_guid.as_str().eq_ignore_ascii_case(guid))
        })
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return Ok(out);
    }
    let index = match crate::metastream::RecordIndex::new(bytes, meta) {
        Ok(index) => index,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(out),
    };
    let types = RegisteredTypes::new(meta);
    let member_byte = stores_member_byte(meta);
    let mut identities = Vec::new();
    let mut linked = Vec::new();
    let mut listed = BTreeMap::<u32, Vec<u32>>::new();
    for (tag, row) in rows {
        for &entity in row.entities.values() {
            let Some(record) = index.record(entity, tag) else {
                continue;
            };
            let fields = Fields::after_header(record.members, &types);
            let guid = row.type_guid.as_str();
            if guid.eq_ignore_ascii_case(PERSISTENT_ID_TABLE_TYPE) {
                identities.push(persistent_identities(fields, row.version));
            } else if guid.eq_ignore_ascii_case(LINKED_SCOPE_TABLE_TYPE) {
                linked.push(linked_scopes(fields).filter(|_| row.version == 0));
            } else if let Some((scope, sketches)) = member_byte
                .and_then(|member_byte| result_sketches(fields, row.version, member_byte))
            {
                for sketch in sketches {
                    listed.entry(sketch).or_default().push(scope);
                }
            }
        }
    }
    out.identities = union(identities);
    out.linked = union(linked);
    for (sketch, scopes) in listed {
        if let [scope] = scopes.as_slice() {
            out.sketches.entry(*scope).or_default().push(sketch);
        }
    }
    Ok(out)
}

/// The scopes that the linked-scope tables of the segment `meta`, whose bulk
/// stream is `bytes`, link to each scope that they name.
pub(super) fn segment_linked_scopes(
    meta: &MetaStream,
    bytes: &[u8],
) -> Result<BTreeMap<u32, Vec<u32>>, CodecError> {
    Ok(segment_tables(meta, bytes)?.linked)
}

/// Give each of `scopes` the scopes that its document links to it and the
/// sketches that its result owners list. Returns the persistent identities of
/// each Design stream.
pub(crate) fn attach(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    scopes: &mut [DesignParameterScope],
) -> Result<HashMap<String, PersistentIdentities>, CodecError> {
    let mut streams = HashMap::<String, SegmentTables>::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Metastream))
    {
        let Some(prefix) = entry.name.strip_suffix("MetaStream.dat") else {
            continue;
        };
        let Some(bulk) = scan
            .entries
            .iter()
            .find(|candidate| candidate.name.strip_prefix(prefix) == Some("BulkStream.dat"))
        else {
            continue;
        };
        let meta = scan.parsed_metastream(&entry.name)?;
        let bytes = scan.entry_bytes(&bulk.name)?;
        let tables = segment_tables(&meta, bytes)?;
        ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(tables.linked.len() + tables.sketches.len()),
            "F3D scope tables",
        )?;
        streams.insert(crate::ids::native_scope(&bulk.name), tables);
    }
    for scope in scopes {
        let Some(tables) =
            crate::ids::native_stream(&scope.id).and_then(|stream| streams.get(stream))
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
