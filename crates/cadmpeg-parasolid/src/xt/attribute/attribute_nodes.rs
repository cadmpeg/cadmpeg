// SPDX-License-Identifier: Apache-2.0
//! Attribute records read from a terminated node sequence.

use super::readers::settle;
use super::{
    AttributeAction, AttributeField, Entity51Record, EntityReferences, FieldNamesRecord,
    NameReferences,
};
use crate::records::node_type::{ATTRIBUTE, ATTRIB_DEF, ATT_DEF_ID, FIELD_NAMES};
use crate::records::primary::Node;
use crate::records::{DataType, PrimaryRecords};
use crate::xmt::{NonNullXmt, XmtTarget};
use cadmpeg_core::printable::PrintableString;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

pub(super) fn field_names(primary: &PrimaryRecords<'_>) -> Coalesced<FieldNamesRecord> {
    coalesce(
        primary,
        FIELD_NAMES,
        |node| {
            let names = node
                .pointer_list("names")?
                .into_iter()
                .map(|name| NonNullXmt::try_from(name).ok())
                .collect::<Option<Vec<_>>>()?;
            Some(FieldNamesRecord {
                offset: node.range().start,
                byte_len: node.range().len(),
                xmt: NonNullXmt::try_from(node.index()).ok()?,
                name_xmts: NameReferences::try_from(names).ok()?,
            })
        },
        FieldNamesRecord::states_the_fields_of,
    )
}

pub(super) fn attributes(primary: &PrimaryRecords<'_>) -> Coalesced<Entity51Record> {
    coalesce(
        primary,
        ATTRIBUTE,
        |node| {
            Some(Entity51Record {
                offset: node.range().start,
                byte_len: node.range().len(),
                xmt: NonNullXmt::try_from(node.index()).ok()?,
                sequence: NonZeroU32::new(node.integer("node_id")?)?,
                definition_xmt: node.pointer("definition")?,
                leading_references: node.pointers([
                    "owner",
                    "next",
                    "previous",
                    "next_of_type",
                    "previous_of_type",
                ])?,
                trailing_references: EntityReferences::new(node.pointer_list("fields")?).ok()?,
            })
        },
        Entity51Record::states_the_fields_of,
    )
}

pub(super) struct Declaration<'a> {
    /// Inflated-stream offset of the `00 50` definition tag.
    pub(super) offset: usize,
    pub(super) xmt: NonNullXmt,
    pub(super) next_definition_xmt: Option<XmtTarget>,
    /// Stream-local type-79 identifier identity.
    pub(super) identifier_xmt: NonNullXmt,
    /// Inflated-stream offset of the resolved `00 4f` identifier tag.
    pub(super) identifier_offset: usize,
    pub(super) name: PrintableString<&'a str>,
    pub(super) type_id: NonZeroU32,
    pub(super) action_codes: [AttributeAction; 8],
    pub(super) field_names_xmt: Option<XmtTarget>,
    pub(super) legal_owner_flags: Vec<bool>,
    pub(super) field_codes: Vec<AttributeField>,
}

impl Declaration<'_> {
    pub(super) fn states_the_fields_of(&self, other: &Self) -> bool {
        self.next_definition_xmt == other.next_definition_xmt
            && self.identifier_xmt == other.identifier_xmt
            && self.type_id == other.type_id
            && self.action_codes == other.action_codes
            && self.field_names_xmt == other.field_names_xmt
            && self.legal_owner_flags == other.legal_owner_flags
            && self.field_codes == other.field_codes
    }
}

pub(super) fn declarations<'a>(
    bytes: &'a [u8],
    primary: &PrimaryRecords<'_>,
) -> Coalesced<Declaration<'a>> {
    let keys = primary
        .nodes()
        .filter(|node| node.kind() == ATT_DEF_ID)
        .map(|node| {
            let name = node
                .variable_range("string", DataType::Char)
                .and_then(|range| bytes.get(range))
                .and_then(|name| PrintableString::from_bytes(name).ok());
            (node.index(), node.range().start, name)
        })
        .collect();
    let identifiers: BTreeMap<u32, (usize, PrintableString<&'a str>)> =
        settle(keys, |key| key.0, |first, next| first.2 == next.2)
            .records
            .into_iter()
            .filter_map(|(index, offset, name)| Some((index, (offset, name?))))
            .collect();
    coalesce(
        primary,
        ATTRIB_DEF,
        |node| {
            let identifier_xmt = node.pointer("identifier")?;
            let (identifier_offset, name) = identifiers.get(&identifier_xmt)?;
            Some(Declaration {
                offset: node.range().start,
                xmt: NonNullXmt::try_from(node.index()).ok()?,
                next_definition_xmt: XmtTarget::from_wire(node.pointer("next")?),
                identifier_xmt: NonNullXmt::try_from(identifier_xmt).ok()?,
                identifier_offset: *identifier_offset,
                name: *name,
                type_id: NonZeroU32::new(node.integer("type_id")?)?,
                action_codes: node
                    .byte_array::<8>("actions")?
                    .map(AttributeAction::try_from)
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?
                    .try_into()
                    .ok()?,
                field_names_xmt: match node.field_range("field_names") {
                    Some(_) => XmtTarget::from_wire(node.pointer("field_names")?),
                    None => None,
                },
                legal_owner_flags: node.logicals("legal_owners")?,
                field_codes: node
                    .bytes("fields")?
                    .into_iter()
                    .map(AttributeField::try_from)
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?,
            })
        },
        Declaration::states_the_fields_of,
    )
}

/// The type-99 field-name lists that the declarations reference.
pub(super) fn name_lists(declarations: &[Declaration<'_>]) -> BTreeSet<u32> {
    declarations
        .iter()
        .filter_map(|declaration| declaration.field_names_xmt)
        .map(u32::from)
        .collect()
}

/// The first record of an index, and the offsets of later copies of that record.
pub(super) struct Coalesced<T> {
    pub(super) records: Vec<T>,
    /// Offsets of copies that state the same fields as the kept record.
    pub(super) copy_offsets: Vec<usize>,
    /// The indices that keep nothing. A record of one of them that a scan finds
    /// behind the node sequence is not kept either.
    pub(super) rejected: BTreeSet<u32>,
}

impl<T> Coalesced<T> {
    /// Appends the records that a scan found behind the node sequence, and
    /// returns those of a rejected index, which are not kept.
    pub(super) fn extend_scanned(&mut self, scanned: Vec<T>, index: impl Fn(&T) -> u32) -> Vec<T> {
        let (left, kept): (Vec<_>, Vec<_>) = scanned
            .into_iter()
            .partition(|record| self.rejected.contains(&index(record)));
        self.records.extend(kept);
        left
    }
}

/// Keeps the first node of an index when every node of that index parses and
/// states the same fields. A node that does not parse, or a group whose fields
/// differ, keeps nothing.
fn coalesce<'p, T>(
    primary: &'p PrimaryRecords<'_>,
    kind: u16,
    mut parse: impl FnMut(Node<'p>) -> Option<T>,
    same: impl Fn(&T, &T) -> bool,
) -> Coalesced<T> {
    enum Group<T> {
        First(T),
        Duplicate { value: T, extra_offsets: Vec<usize> },
        Rejected,
    }

    let mut order = Vec::new();
    let mut groups = BTreeMap::<u32, Group<T>>::new();
    for node in primary.nodes().filter(|node| node.kind() == kind) {
        let index = node.index();
        let offset = node.range().start;
        match groups.entry(index) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                order.push(index);
                let state = parse(node).map_or(Group::Rejected, Group::First);
                entry.insert(state);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                if matches!(entry.get(), Group::Rejected) {
                    continue;
                }
                let Some(next) = parse(node) else {
                    entry.insert(Group::Rejected);
                    continue;
                };
                let state = match std::mem::replace(entry.get_mut(), Group::Rejected) {
                    Group::First(value) if same(&value, &next) => Group::Duplicate {
                        value,
                        extra_offsets: vec![offset],
                    },
                    Group::Duplicate {
                        value,
                        mut extra_offsets,
                    } if same(&value, &next) => {
                        extra_offsets.push(offset);
                        Group::Duplicate {
                            value,
                            extra_offsets,
                        }
                    }
                    _ => Group::Rejected,
                };
                *entry.get_mut() = state;
            }
        }
    }

    let mut coalesced = Coalesced {
        records: Vec::new(),
        copy_offsets: Vec::new(),
        rejected: BTreeSet::new(),
    };
    for index in order {
        match groups.remove(&index) {
            Some(Group::First(value)) => coalesced.records.push(value),
            Some(Group::Duplicate {
                value,
                extra_offsets,
            }) => {
                coalesced.copy_offsets.extend(extra_offsets);
                coalesced.records.push(value);
            }
            Some(Group::Rejected) => {
                coalesced.rejected.insert(index);
            }
            None => {}
        }
    }
    coalesced
}

#[cfg(test)]
mod tests;
