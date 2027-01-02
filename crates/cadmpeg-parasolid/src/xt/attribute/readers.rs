// SPDX-License-Identifier: Apache-2.0
//! Stream-level attribute record readers.
//!
//! A terminated node sequence is read structurally through the node readers. A
//! payload without a terminator is scanned for the same framed tags. Each entry
//! point here selects the matching path and returns the records this module
//! defines.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::collections::insert_agreeing;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use cadmpeg_core::decode::View;
use cadmpeg_core::printable::PrintableString;
use cadmpeg_core::CodecError;

use crate::pointer::{self, read_at as read_xmt};
use crate::records::node_type;
use crate::records::PrimaryRecords;
use crate::stream;
use crate::stream::{DescriptionKind, TransmitForm, NODE_SEQUENCE_TERMINATOR};
use crate::xmt::past_escape;
use crate::xmt::{NonNullXmt, XmtTarget};

use super::attribute_action::AttributeAction;
use super::attribute_nodes;
use super::counted_values::nonzero_references_end;
use super::entity_references::EntityReferences;
use super::name_references::NameReferences;
use super::value_records;

/// One framed type-81 Parasolid entity/attribute-list record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity51Record {
    /// Inflated-stream offset of the `00 51` tag.
    pub offset: usize,
    /// Exact framed record length.
    pub byte_len: usize,
    /// Stream-local record identity.
    pub xmt: NonNullXmt,
    /// Serialized sequence value.
    pub sequence: NonZeroU32,
    /// Stream-local type-80 attribute-definition identity.
    pub definition_xmt: u32,
    /// Five fixed leading stream-local references.
    pub leading_references: [u32; 5],
    /// Variable trailing stream-local references counted by `flags`.
    pub trailing_references: EntityReferences,
}

impl Entity51Record {
    /// Every reference of the record: the five leading ones, then the
    /// trailing ones.
    pub fn references(&self) -> impl Iterator<Item = u32> + '_ {
        self.leading_references
            .iter()
            .chain(self.trailing_references.values())
            .copied()
    }

    pub(super) fn states_the_fields_of(&self, other: &Self) -> bool {
        self.sequence == other.sequence
            && self.definition_xmt == other.definition_xmt
            && self.leading_references == other.leading_references
            && self.trailing_references == other.trailing_references
    }
}

/// One counted type-99 attribute field-name record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldNamesRecord {
    /// Inflated-stream offset of the `00 63` tag.
    pub offset: usize,
    /// Exact framed record length.
    pub byte_len: usize,
    /// Stream-local record identity.
    pub xmt: NonNullXmt,
    /// Ordered stream-local character or Unicode value references.
    pub name_xmts: NameReferences,
}

impl FieldNamesRecord {
    pub(super) fn states_the_fields_of(&self, other: &Self) -> bool {
        self.name_xmts == other.name_xmts
    }
}

pub(super) struct Settled<T> {
    pub(super) records: Vec<T>,
    pub(super) conflicting: Vec<T>,
}

pub(super) fn settle<T>(
    records: Vec<T>,
    identity: impl Fn(&T) -> u32,
    same: impl Fn(&T, &T) -> bool,
) -> Settled<T> {
    let mut first = BTreeMap::<u32, (usize, bool)>::new();
    for (index, record) in records.iter().enumerate() {
        let (held, agree) = first.entry(identity(record)).or_insert((index, true));
        *agree &= *held == index || same(&records[*held], record);
    }
    let mut settled = Settled {
        records: Vec::new(),
        conflicting: Vec::new(),
    };
    for (index, record) in records.into_iter().enumerate() {
        match first.get(&identity(&record)) {
            Some((held, true)) if *held == index => settled.records.push(record),
            Some((_, true)) => {}
            _ => settled.conflicting.push(record),
        }
    }
    settled
}

/// `records` without the later records that state the identity and the fields
/// of the first record of that identity. Records that conflict with the first
/// all stay, and with them the identity stays contradicted: a later copy of the
/// first is left out all the same.
fn without_copies<T>(
    records: Vec<T>,
    identity: impl Fn(&T) -> u32,
    same: impl Fn(&T, &T) -> bool,
) -> Vec<T> {
    let mut first = BTreeMap::<u32, usize>::new();
    let mut kept = Vec::with_capacity(records.len());
    for record in records {
        match first.entry(identity(&record)) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(kept.len());
            }
            std::collections::btree_map::Entry::Occupied(entry)
                if same(&kept[*entry.get()], &record) =>
            {
                continue
            }
            std::collections::btree_map::Entry::Occupied(_) => {}
        }
        kept.push(record);
    }
    kept
}

/// The type-81 records settled by identity.
pub(super) fn settled_entities(records: Vec<Entity51Record>) -> Settled<Entity51Record> {
    settle(
        records,
        |record| u32::from(record.xmt),
        Entity51Record::states_the_fields_of,
    )
}

/// The type-99 records of the identities that state one name list.
pub(super) fn settled_field_names(records: Vec<FieldNamesRecord>) -> Vec<FieldNamesRecord> {
    settle(
        records,
        |record| u32::from(record.xmt),
        FieldNamesRecord::states_the_fields_of,
    )
    .records
}

/// The node sequence of a stream that a terminator ends.
pub fn terminated_nodes(bytes: &[u8]) -> Option<PrimaryRecords<'_>> {
    PrimaryRecords::read(bytes)
        .ok()
        .flatten()
        .filter(PrimaryRecords::is_terminated)
}

/// One rule for every reader in this module: take framed records from
/// `primary` when it frames records or ends at its terminator, then scan
/// `bytes` from `primary.stop_offset()` when it stopped early.
fn framed_and_tail<T>(
    primary: Option<&PrimaryRecords<'_>>,
    from_framed: impl FnOnce(&PrimaryRecords<'_>) -> T,
    from_scan: impl FnOnce(usize) -> T,
    merge: impl FnOnce(&mut T, T),
) -> T {
    let Some(primary) = primary.filter(|primary| primary.has_records_or_terminated()) else {
        return from_scan(0);
    };
    let mut records = from_framed(primary);
    if let Some(stop) = primary.stop_offset() {
        merge(&mut records, from_scan(stop));
    }
    records
}

/// [`framed_and_tail`] over records that have an identity: a scanned record of
/// an identity that the framed records reject is left out.
fn framed_and_scanned<R>(
    primary: Option<&PrimaryRecords<'_>>,
    from_framed: impl FnOnce(&PrimaryRecords<'_>) -> attribute_nodes::Coalesced<R>,
    from_scan: impl FnOnce(usize) -> Vec<R>,
    identity: impl Fn(&R) -> u32,
) -> Vec<R> {
    framed_and_tail(
        primary,
        from_framed,
        |start| attribute_nodes::Coalesced {
            records: from_scan(start),
            copy_offsets: Vec::new(),
            rejected: BTreeSet::new(),
        },
        |framed, scanned| {
            framed.extend_scanned(scanned.records, identity);
        },
    )
    .records
}

/// The node sequence of a stream holding complete framed records or a terminator.
pub(super) fn framed_nodes(bytes: &[u8]) -> Option<PrimaryRecords<'_>> {
    PrimaryRecords::read(bytes)
        .ok()
        .flatten()
        .filter(PrimaryRecords::has_records_or_terminated)
}

/// Decode unique snapshot values.
pub fn referenced_value_records(
    bytes: &[u8],
) -> Result<value_records::EntityValueRecords<'_>, CodecError> {
    referenced_value_records_in(bytes, framed_nodes(bytes).as_ref())
}

/// [`referenced_value_records`] over the stream's already framed node
/// sequence, plus any records scanned behind an early stop.
///
/// # Errors
///
/// Returns [`CodecError`] when a value record exceeds its admitted bounds.
pub fn referenced_value_records_in<'a>(
    bytes: &'a [u8],
    primary: Option<&PrimaryRecords<'_>>,
) -> Result<value_records::EntityValueRecords<'a>, CodecError> {
    let primary = primary.filter(|primary| primary.has_records_or_terminated());
    value_records_of_references(bytes, primary, &referenced_value_xmts(bytes, primary))
}

pub(super) fn value_records_of_references<'a>(
    bytes: &'a [u8],
    primary: Option<&PrimaryRecords<'_>>,
    references: &BTreeSet<u32>,
) -> Result<value_records::EntityValueRecords<'a>, CodecError> {
    let offsets = value_offsets_with_references(bytes, primary, references);
    let Some(primary) = primary.filter(|primary| primary.has_records_or_terminated()) else {
        return value_records::entity_value_records_at(bytes, offsets);
    };
    let Some(stop) = primary.stop_offset() else {
        return value_records::entity_value_records_of_nodes(
            bytes,
            primary,
            &offsets.into_iter().collect(),
        );
    };
    let mut framed_offsets = BTreeSet::new();
    let mut tail_offsets = Vec::new();
    for offset in offsets {
        if offset < stop {
            framed_offsets.insert(offset);
        } else {
            tail_offsets.push(offset);
        }
    }
    let mut records =
        value_records::entity_value_records_of_nodes(bytes, primary, &framed_offsets)?;
    value_records::append_value_records_at(bytes, tail_offsets, &mut records)?;
    Ok(records)
}

/// Locate the unique value-record offsets that owner references select.
pub fn referenced_value_record_offsets(bytes: &[u8]) -> Vec<usize> {
    value_offsets(bytes, framed_nodes(bytes).as_ref())
}

fn value_offsets(bytes: &[u8], primary: Option<&PrimaryRecords<'_>>) -> Vec<usize> {
    let references = referenced_value_xmts(bytes, primary);
    value_offsets_with_references(bytes, primary, &references)
}

fn value_offsets_with_references(
    bytes: &[u8],
    primary: Option<&PrimaryRecords<'_>>,
    references: &BTreeSet<u32>,
) -> Vec<usize> {
    let candidates = framed_and_tail(
        primary,
        |primary| {
            let mut framed = BTreeMap::<(u16, u32), Vec<usize>>::new();
            for node in primary.nodes() {
                if VALUE_NODE_TYPES.contains(&node.kind()) && references.contains(&node.index()) {
                    framed
                        .entry((node.kind(), node.index()))
                        .or_default()
                        .push(node.range().start);
                }
            }
            framed
        },
        |start| {
            let mut scanned = BTreeMap::<(u16, u32), Vec<usize>>::new();
            for (xmt, positions) in
                value_records::value_record_candidates_from(bytes, start, references)
            {
                for offset in positions {
                    if let Some(&tag) = offset.checked_add(1).and_then(|at| bytes.get(at)) {
                        scanned
                            .entry((u16::from(tag), xmt))
                            .or_default()
                            .push(offset);
                    }
                }
            }
            scanned
        },
        |base, extra| {
            for (key, positions) in extra {
                base.entry(key).or_default().extend(positions);
            }
        },
    );
    candidates
        .into_values()
        .filter_map(|positions| {
            let (first, copies) = positions.split_first()?;
            let value = || value_records::stored_value(bytes, *first);
            copies
                .iter()
                .all(|copy| value_records::stored_value(bytes, *copy) == value())
                .then_some(*first)
        })
        .collect()
}

const VALUE_NODE_TYPES: [u16; 9] = [
    node_type::INT_VALUES,
    node_type::REAL_VALUES,
    node_type::CHAR_VALUES,
    node_type::POINT_VALUES,
    node_type::VECTOR_VALUES,
    node_type::AXIS_VALUES,
    node_type::TAG_VALUES,
    node_type::DIRECTION_VALUES,
    node_type::UNICODE_VALUES,
];

/// Collect the identities that settled owners reference.
pub fn referenced_value_xmts(bytes: &[u8], primary: Option<&PrimaryRecords<'_>>) -> BTreeSet<u32> {
    let referenced_lists = framed_and_tail(
        primary,
        |primary| {
            attribute_nodes::name_lists(&attribute_nodes::declarations(bytes, primary).records)
        },
        |start| {
            let identifiers = attribute_identifiers(bytes);
            let scan = scanned_definition_prefixes_from(bytes, start, &identifiers);
            scanned_name_lists(&scan.prefixes, &identifiers)
        },
        Extend::extend,
    );
    referenced_xmts(
        &settled_entities(entity_51_records_in(bytes, primary)).records,
        &settled_field_names(field_names_records_in(bytes, primary)),
        &referenced_lists,
    )
}

pub(super) fn referenced_xmts(
    entities: &[Entity51Record],
    field_names: &[FieldNamesRecord],
    referenced_lists: &BTreeSet<u32>,
) -> BTreeSet<u32> {
    let values = entities
        .iter()
        .flat_map(|record| record.trailing_references.values().iter().copied());
    let names = field_names
        .iter()
        .filter(|record| referenced_lists.contains(&u32::from(record.xmt)))
        .flat_map(|record| record.name_xmts.as_slice().iter().copied().map(u32::from));
    values.chain(names).collect()
}

/// Decode counted type-99 attribute field-name records.
pub fn field_names_records(bytes: &[u8]) -> Vec<FieldNamesRecord> {
    field_names_records_in(bytes, framed_nodes(bytes).as_ref())
}

/// [`field_names_records`] over the stream's already framed node sequence,
/// plus any records scanned behind an early stop.
pub fn field_names_records_in(
    bytes: &[u8],
    primary: Option<&PrimaryRecords<'_>>,
) -> Vec<FieldNamesRecord> {
    without_copies(
        framed_and_scanned(
            primary,
            attribute_nodes::field_names,
            |start| scanned_field_names_from(bytes, start),
            |record| u32::from(record.xmt),
        ),
        |record| u32::from(record.xmt),
        FieldNamesRecord::states_the_fields_of,
    )
}

fn scanned_field_names_from(bytes: &[u8], start: usize) -> Vec<FieldNamesRecord> {
    let mut records = Vec::new();
    let mut offset = start;
    while offset < bytes.len() {
        if let Some(record) = field_names_record_at(bytes, offset) {
            let Some(next) = offset.checked_add(record.byte_len) else {
                break;
            };
            offset = next;
            records.push(record);
        } else {
            let Some(next) = offset.checked_add(1) else {
                break;
            };
            offset = next;
        }
    }
    records
}

/// Read one counted type-99 field-name record whose tag starts at `offset`.
pub fn field_names_record_at(bytes: &[u8], offset: usize) -> Option<FieldNamesRecord> {
    let tag_end = offset.checked_add(2)?;
    (bytes.get(offset..tag_end) == Some(&[0, 0x63])).then_some(())?;
    let mut at = past_escape(bytes, tag_end)?;
    let count = usize::try_from(View::u32_be_at(bytes, at)?).ok()?;
    at = at.checked_add(4)?;
    let xmt = NonNullXmt::try_from(read_xmt(bytes, &mut at)?).ok()?;
    (count <= bytes.len().checked_sub(at)?.checked_div(2)?).then_some(())?;
    let mut name_xmts = Vec::new();
    for _ in 0..count {
        name_xmts.push(NonNullXmt::try_from(read_xmt(bytes, &mut at)?).ok()?);
    }
    Some(FieldNamesRecord {
        offset,
        byte_len: at.checked_sub(offset)?,
        xmt,
        name_xmts: NameReferences::try_from(name_xmts).ok()?,
    })
}

/// Decode framed type-81 entity/attribute-list records.
pub fn entity_51_records(bytes: &[u8]) -> Vec<Entity51Record> {
    entity_51_records_in(bytes, framed_nodes(bytes).as_ref())
}

/// [`entity_51_records`] over the stream's already framed node sequence,
/// plus any records scanned behind an early stop.
pub fn entity_51_records_in(
    bytes: &[u8],
    primary: Option<&PrimaryRecords<'_>>,
) -> Vec<Entity51Record> {
    without_copies(
        framed_and_scanned(
            primary,
            attribute_nodes::attributes,
            |start| scanned_entity_51_from(bytes, start).records,
            |record| u32::from(record.xmt),
        ),
        |record| u32::from(record.xmt),
        Entity51Record::states_the_fields_of,
    )
}

/// The scanned type-81 records of a stream and the headers that frame none.
pub(super) struct ScannedEntity51 {
    pub(super) records: Vec<Entity51Record>,
    pub(super) refused: Vec<(usize, NonNullXmt)>,
}

/// Scan the framed type-81 records of a payload without a terminator.
pub(super) fn scanned_entity_51(bytes: &[u8]) -> ScannedEntity51 {
    scanned_entity_51_from(bytes, 0)
}

/// Scan the framed type-81 records of `bytes` starting at `start`, keeping the
/// full buffer so header checks (`names_plain_pointers`) see the transmit header.
pub(super) fn scanned_entity_51_from(bytes: &[u8], start: usize) -> ScannedEntity51 {
    let mut records = Vec::new();
    let mut refused = Vec::new();
    let mut offset = start;
    while offset < bytes.len() {
        let Some(header) = entity_51_header_at(bytes, offset) else {
            let Some(next) = offset.checked_add(1) else {
                break;
            };
            offset = next;
            continue;
        };
        let xmt = header.xmt;
        let framed = entity_51_frame(bytes, offset, header).and_then(|frame| {
            let next = frame.next_offset()?;
            Some((entity_51_record_from_frame(bytes, &frame)?, next))
        });
        if let Some((record, next)) = framed {
            records.push(record);
            offset = next;
        } else {
            refused.push((offset, xmt));
            let Some(next) = offset.checked_add(1) else {
                break;
            };
            offset = next;
        }
    }
    ScannedEntity51 { records, refused }
}

struct Entity51Frame {
    offset: usize,
    end: usize,
    header: Entity51Header,
    prefixed: bool,
}

impl Entity51Frame {
    fn next_offset(&self) -> Option<usize> {
        if self.prefixed {
            self.end.checked_sub(1)
        } else {
            Some(self.end)
        }
    }
}

/// The fields of a type-81 record before its references.
struct Entity51Header {
    xmt: NonNullXmt,
    sequence: NonZeroU32,
    definition_xmt: u32,
    references_at: usize,
    reference_count: usize,
}

fn entity_51_header_at(bytes: &[u8], offset: usize) -> Option<Entity51Header> {
    let tag_end = offset.checked_add(2)?;
    (bytes.get(offset..tag_end) == Some(&[0x00, 0x51])).then_some(())?;
    let mut at = past_escape(bytes, tag_end)?;
    let flags = View::u32_be_at(bytes, at)?;
    at = at.checked_add(4)?;
    let xmt = NonNullXmt::try_from(read_xmt(bytes, &mut at)?).ok()?;
    let sequence = NonZeroU32::new(View::u32_be_at(bytes, at)?)?;
    at = at.checked_add(4)?;
    let definition_xmt = read_xmt(bytes, &mut at)?;
    let states_an_owner = || read_xmt(bytes, &mut { at }).is_some_and(|owner| owner > 1);
    (flags <= 0x20 && (flags > 0 || states_an_owner())).then_some(())?;
    Some(Entity51Header {
        xmt,
        sequence,
        definition_xmt,
        references_at: at,
        reference_count: usize::try_from(flags).ok()?.checked_add(5)?,
    })
}

fn entity_51_frame(bytes: &[u8], offset: usize, header: Entity51Header) -> Option<Entity51Frame> {
    let (end, prefixed) =
        entity_51_reference_end(bytes, header.references_at, header.reference_count)?;
    Some(Entity51Frame {
        offset,
        end,
        header,
        prefixed,
    })
}

fn entity_51_record_from_frame(bytes: &[u8], frame: &Entity51Frame) -> Option<Entity51Record> {
    let header = &frame.header;
    let mut at = header.references_at;
    let mut leading_references = [0; 5];
    for reference in &mut leading_references {
        if frame.prefixed {
            matches!(bytes.get(at), Some(0 | 1)).then_some(())?;
            at = at.checked_add(1)?;
        }
        *reference = read_xmt(bytes, &mut at)?;
    }
    let mut trailing = Vec::new();
    for _ in 5..header.reference_count {
        if frame.prefixed {
            matches!(bytes.get(at), Some(0 | 1)).then_some(())?;
            at = at.checked_add(1)?;
        }
        trailing.push(read_xmt(bytes, &mut at)?);
    }
    Some(Entity51Record {
        offset: frame.offset,
        byte_len: frame.end.checked_sub(frame.offset)?,
        xmt: header.xmt,
        sequence: header.sequence,
        definition_xmt: header.definition_xmt,
        leading_references,
        trailing_references: EntityReferences::new(trailing).ok()?,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaneFault {
    Cut,
    Invalid,
}

fn reference_lane_end(
    bytes: &[u8],
    start: usize,
    count: usize,
    prefixed: bool,
) -> Result<usize, LaneFault> {
    let mut at = start;
    let prefix = |at: &mut usize, least: u8| match bytes.get(*at) {
        _ if !prefixed => Ok(()),
        Some(byte) if (least..=1).contains(byte) => {
            *at = at.checked_add(1).ok_or(LaneFault::Invalid)?;
            Ok(())
        }
        Some(_) => Err(LaneFault::Invalid),
        None => Err(LaneFault::Cut),
    };
    for ordinal in 0..count {
        prefix(&mut at, u8::from(ordinal == 0))?;
        if read_xmt(bytes, &mut at).is_none() {
            let left = bytes.get(at..).map_or(0, <[u8]>::len);
            return Err(if left < pointer::TWO_WORD_LEN {
                LaneFault::Cut
            } else {
                LaneFault::Invalid
            });
        }
    }
    prefix(&mut at, 0)?;
    Ok(at)
}

/// The end of a type-81 reference lane, and whether the lane has the prefixed
/// form (`parasolid.md` §7).
fn entity_51_reference_end(bytes: &[u8], start: usize, count: usize) -> Option<(usize, bool)> {
    let plain = reference_lane_end(bytes, start, count, false);
    let prefixed = reference_lane_end(bytes, start, count, true);
    match (plain, prefixed) {
        (Ok(plain), Err(LaneFault::Invalid)) => Some((plain, false)),
        (Ok(plain), Err(LaneFault::Cut)) => starts_a_record(bytes, plain).then_some((plain, false)),
        (Err(_), Ok(prefixed)) => Some((prefixed, true)),
        (Ok(plain), Ok(prefixed)) => {
            let plain_joins = starts_a_record(bytes, plain);
            let prefixed_joins = starts_a_record(bytes, prefixed)
                || prefixed
                    .checked_sub(1)
                    .is_some_and(|at| starts_a_record(bytes, at));
            let is_prefixed = if plain_joins == prefixed_joins {
                !names_plain_pointers(bytes)
            } else {
                prefixed_joins
            };
            Some(if is_prefixed {
                (prefixed, true)
            } else {
                (plain, false)
            })
        }
        (Err(_), Err(_)) => None,
    }
}

fn starts_a_record(bytes: &[u8], at: usize) -> bool {
    match bytes.get(at..) {
        Some([]) => true,
        Some([0, tag, ..]) if node_type::name(u16::from(*tag)).is_some() => true,
        Some(rest) => rest == NODE_SEQUENCE_TERMINATOR,
        None => false,
    }
}

/// Whether the transmit description names a stream that stores its pointers
/// without a prefix (`parasolid.md` §1).
fn names_plain_pointers(bytes: &[u8]) -> bool {
    stream::read(bytes, TransmitForm::Transmit).is_some_and(|header| {
        matches!(
            stream::description_kind(header.description),
            DescriptionKind::Partition | DescriptionKind::Plain
        )
    })
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AttributeIdentifier<'a> {
    pub(super) offset: usize,
    pub(super) xmt: NonNullXmt,
    pub(super) name: PrintableString<&'a str>,
}

/// Index type-79 identifiers by XMT; an XMT that states different names indexes
/// no identifier.
///
/// Candidate names overlap, but a name is printable ASCII and every tag starts
/// with a zero byte, so a name check stops before the next candidate's tag.
pub(super) fn attribute_identifiers(
    bytes: &[u8],
) -> BTreeMap<u32, Option<AttributeIdentifier<'_>>> {
    let mut index = BTreeMap::new();
    for offset in 0..bytes.len() {
        let candidate = (|| {
            let tag_end = offset.checked_add(2)?;
            (bytes.get(offset..tag_end) == Some(&[0x00, 0x4f])).then_some(())?;
            let mut at = past_escape(bytes, tag_end)?;
            let name_len = usize::try_from(View::u32_be_at(bytes, at)?).ok()?;
            at = at.checked_add(4)?;
            let xmt = NonNullXmt::try_from(read_xmt(bytes, &mut at)?).ok()?;
            let name_end = at.checked_add(name_len)?;
            Some(AttributeIdentifier {
                offset,
                xmt,
                name: PrintableString::from_bytes(bytes.get(at..name_end)?).ok()?,
            })
        })();
        if let Some(identifier) = candidate {
            insert_agreeing(
                &mut index,
                u32::from(identifier.xmt),
                identifier,
                |held, next| held.name == next.name,
            );
        }
    }
    index
}

/// The extent-independent fields of a scanned type-80 declaration.
#[derive(Debug, Clone, Copy)]
pub(super) struct DefinitionPrefix {
    /// Inflated-stream offset of the `00 50` tag.
    pub(super) offset: usize,
    pub(super) field_count: u32,
    pub(super) xmt: NonNullXmt,
    pub(super) next_definition_xmt: Option<XmtTarget>,
    /// Stream-local type-79 identifier reference.
    pub(super) identifier_xmt: NonNullXmt,
    pub(super) type_id: NonZeroU32,
    pub(super) action_codes: [AttributeAction; 8],
    pub(super) field_names_xmt: Option<XmtTarget>,
    pub(super) flags_at: usize,
}

/// The scanned type-80 declarations of a stream before their extents.
pub(super) struct ScannedDefinitionPrefixes {
    pub(super) prefixes: Vec<DefinitionPrefix>,
    pub(super) refused: Vec<(usize, NonNullXmt)>,
}

/// Scan the extent-independent fields of every type-80 declaration.
pub(super) fn scanned_definition_prefixes(
    bytes: &[u8],
    identifiers: &BTreeMap<u32, Option<AttributeIdentifier<'_>>>,
) -> ScannedDefinitionPrefixes {
    scanned_definition_prefixes_from(bytes, 0, identifiers)
}

/// Scan type-80 declarations in `bytes` starting at `start`.
pub(super) fn scanned_definition_prefixes_from(
    bytes: &[u8],
    start: usize,
    identifiers: &BTreeMap<u32, Option<AttributeIdentifier<'_>>>,
) -> ScannedDefinitionPrefixes {
    let mut prefixes = Vec::new();
    let mut refused = Vec::new();
    for offset in start..bytes.len() {
        match definition_prefix_at(bytes, offset, identifiers) {
            Some(Ok(prefix)) => prefixes.push(prefix),
            Some(Err(xmt)) => refused.push((offset, xmt)),
            None => {}
        }
    }
    ScannedDefinitionPrefixes { prefixes, refused }
}

/// The type-99 field-name lists that the scanned declarations with a resolved
/// identifier reference.
pub(super) fn scanned_name_lists(
    prefixes: &[DefinitionPrefix],
    identifiers: &BTreeMap<u32, Option<AttributeIdentifier<'_>>>,
) -> BTreeSet<u32> {
    prefixes
        .iter()
        .filter(|prefix| {
            identifiers
                .get(&u32::from(prefix.identifier_xmt))
                .is_some_and(Option::is_some)
        })
        .filter_map(|prefix| prefix.field_names_xmt)
        .map(u32::from)
        .collect()
}

/// Read the extent-independent fields of a scanned type-80 declaration, or the
/// identity of a declaration with a later field that does not read.
fn definition_prefix_at(
    bytes: &[u8],
    offset: usize,
    identifiers: &BTreeMap<u32, Option<AttributeIdentifier<'_>>>,
) -> Option<Result<DefinitionPrefix, NonNullXmt>> {
    let tag_end = offset.checked_add(2)?;
    (bytes.get(offset..tag_end) == Some(&[0x00, 0x50])).then_some(())?;
    let mut at = past_escape(bytes, tag_end)?;
    let field_count = View::u32_be_at(bytes, at)?;
    at = at.checked_add(4)?;
    let xmt = NonNullXmt::try_from(read_xmt(bytes, &mut at)?).ok()?;
    let next_at = at;
    let next_definition_xmt = match read_xmt(bytes, &mut at) {
        Some(raw) => XmtTarget::from_wire(raw),
        None => {
            let first = View::u16_be_at(bytes, next_at)?.cast_signed();
            let mut id_at = next_at.checked_add(if first < 0 { 4 } else { 2 })?;
            let id = NonNullXmt::try_from(read_xmt(bytes, &mut id_at)?).ok()?;
            return identifiers.contains_key(&u32::from(id)).then_some(Err(xmt));
        }
    };
    let identifier_at = at;
    let Some(identifier_xmt) =
        read_xmt(bytes, &mut at).and_then(|raw| NonNullXmt::try_from(raw).ok())
    else {
        let first = View::u16_be_at(bytes, identifier_at)?.cast_signed();
        let mut tail_at = identifier_at.checked_add(if first < 0 { 4 } else { 2 })?;
        let valid_type_id = View::u32_be_at(bytes, tail_at).is_some_and(|id| id != 0);
        tail_at = tail_at.checked_add(4)?;
        let valid_actions =
            cadmpeg_core::bytes::take_at(bytes, &mut tail_at, 8).is_some_and(|actions| {
                actions
                    .iter()
                    .all(|byte| AttributeAction::try_from(*byte).is_ok())
            });
        let valid_names = valid_actions && read_xmt(bytes, &mut tail_at).is_some();
        return (valid_type_id && valid_names).then_some(Err(xmt));
    };
    let mut prefix = || -> Option<DefinitionPrefix> {
        let type_id = NonZeroU32::new(View::u32_be_at(bytes, at)?)?;
        at = at.checked_add(4)?;
        let mut action_codes = [AttributeAction::Code0; 8];
        for (action, byte) in action_codes
            .iter_mut()
            .zip(cadmpeg_core::bytes::take_at(bytes, &mut at, 8)?)
        {
            *action = AttributeAction::try_from(*byte).ok()?;
        }
        let field_names_xmt = XmtTarget::from_wire(read_xmt(bytes, &mut at)?);
        Some(DefinitionPrefix {
            offset,
            field_count,
            xmt,
            next_definition_xmt,
            identifier_xmt,
            type_id,
            action_codes,
            field_names_xmt,
            flags_at: at,
        })
    };
    let known = identifiers.contains_key(&u32::from(identifier_xmt));
    prefix().map(Ok).or(known.then_some(Err(xmt)))
}

/// The number of values of one type-88 record that a byte scan reads.
// resource-cap: MAX_SCANNED_TAG_VALUES = 2
const MAX_SCANNED_TAG_VALUES: usize = 8_192;

/// The first byte after a complete attribute-family record starting at `offset`.
///
/// A type-80 definition counts only its leading fields, because its field list
/// has no self-contained extent.
#[must_use]
pub(crate) fn attribute_record_end(bytes: &[u8], offset: usize) -> Option<usize> {
    if let Some(header) = entity_51_header_at(bytes, offset) {
        if let Some(frame) = entity_51_frame(bytes, offset, header) {
            return frame.next_offset();
        }
    }
    let tag = *bytes.get(offset.checked_add(1)?)?;
    let width = match tag {
        0x4f | 0x54 => 1,
        0x52 => 4,
        0x53 => 8,
        0x50 | 0x58 => 0,
        _ => return None,
    };
    (bytes.get(offset) == Some(&0)).then_some(())?;
    let (count, at) = counted_payload_at(bytes, offset)?;
    if u16::from(tag) == node_type::TAG_VALUES {
        (count <= MAX_SCANNED_TAG_VALUES).then_some(())?;
        return nonzero_references_end(bytes, at, count);
    }
    let end = at.checked_add(count.checked_mul(width)?)?;
    bytes.get(at..end).map(|_| end)
}

/// Whether a type-88 record starts at `offset`. A count above the scan limit
/// needs the bytes of its shortest encoding, and its first values are read.
#[must_use]
pub(crate) fn tag_values_start(bytes: &[u8], offset: usize) -> bool {
    let read = || {
        let tag = bytes.get(offset..offset.checked_add(2)?)?;
        (tag == node_type::TAG_VALUES.to_be_bytes()).then_some(())?;
        let (count, at) = counted_payload_at(bytes, offset)?;
        bytes.get(at..at.checked_add(count.checked_mul(2)?)?)?;
        nonzero_references_end(bytes, at, count.min(MAX_SCANNED_TAG_VALUES))
    };
    read().is_some()
}

/// The count of the counted record at `offset` and the offset after its
/// non-null identity.
fn counted_payload_at(bytes: &[u8], offset: usize) -> Option<(usize, usize)> {
    let mut at = past_escape(bytes, offset.checked_add(2)?)?;
    let count = usize::try_from(View::u32_be_at(bytes, at)?).ok()?;
    at = at.checked_add(4)?;
    NonNullXmt::try_from(read_xmt(bytes, &mut at)?).ok()?;
    Some((count, at))
}

#[cfg(test)]
mod tests;
