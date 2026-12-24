// SPDX-License-Identifier: Apache-2.0
//! Attribute records read from a terminated node sequence.

use super::{
    AttributeAction, AttributeDefinition, AttributeField, Entity51Record, EntityReferences,
    FieldNamesRecord, LegalOwnerFlags, NameReferences,
};
use crate::records::node_type::{ATTRIBUTE, ATTRIB_DEF, ATT_DEF_ID, FIELD_NAMES};
use crate::records::primary::Node;
use crate::records::{DataType, PrimaryRecords};
use crate::xmt::{NonNullXmt, XmtTarget};
use cadmpeg_core::printable::PrintableString;
use std::collections::BTreeMap;
use std::num::NonZeroU32;

/// Every `FIELD_NAMES` node with a unique index and a complete non-null name
/// list.
pub(super) fn field_names(primary: &PrimaryRecords<'_>) -> Vec<FieldNamesRecord> {
    unique_nodes(primary, FIELD_NAMES)
        .filter_map(|node| {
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
        })
        .collect()
}

/// Every `ATTRIBUTE` node with a unique index.
pub(super) fn attributes(primary: &PrimaryRecords<'_>) -> Vec<Entity51Record> {
    unique_nodes(primary, ATTRIBUTE)
        .filter_map(|node| {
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
        })
        .collect()
}

/// One `ATTRIB_DEF` node with its effective field list and ordered actions.
pub(super) struct Declaration<'a> {
    /// Inflated-stream offset of the `00 50` definition tag.
    pub(super) offset: usize,
    /// Stream-local definition record identity.
    pub(super) xmt: NonNullXmt,
    /// Optional stream-local next-definition target.
    pub(super) next_definition_xmt: Option<XmtTarget>,
    /// Stream-local type-79 identifier identity.
    pub(super) identifier_xmt: NonNullXmt,
    /// Inflated-stream offset of the resolved `00 4f` identifier tag.
    pub(super) identifier_offset: usize,
    /// Exact printable class name.
    pub(super) name: PrintableString<&'a str>,
    /// Numeric attribute type identifier.
    pub(super) type_id: NonZeroU32,
    /// Ordered actions for the eight logged event families.
    pub(super) action_codes: [AttributeAction; 8],
    /// Optional stream-local field-name-list target.
    pub(super) field_names_xmt: Option<XmtTarget>,
    /// Ordered legal-owner flags in the extent the effective field list
    /// declares.
    pub(super) legal_owner_flags: Vec<bool>,
    /// One serialized field code for every declared field.
    pub(super) field_codes: Vec<AttributeField>,
}

impl Declaration<'_> {
    /// Whether `other` states the same fields, at any offset.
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

/// Every `ATTRIB_DEF` node with a unique index joined to the `ATT_DEF_ID` node
/// it names, keeping the declared owner-flag extent.
pub(super) fn declarations<'a>(
    bytes: &'a [u8],
    primary: &PrimaryRecords<'_>,
) -> Vec<Declaration<'a>> {
    let mut identifiers = BTreeMap::<u32, Option<(usize, PrintableString<&'a str>)>>::new();
    for node in primary.nodes().filter(|node| node.kind() == ATT_DEF_ID) {
        let identifier = node
            .variable_range("string", DataType::Char)
            .and_then(|range| bytes.get(range))
            .and_then(|name| PrintableString::from_bytes(name).ok())
            .map(|name| (node.range().start, name));
        identifiers
            .entry(node.index())
            .and_modify(|entry| *entry = None)
            .or_insert(identifier);
    }
    unique_nodes(primary, ATTRIB_DEF)
        .filter_map(|node| {
            let identifier_xmt = node.pointer("identifier")?;
            let (identifier_offset, name) = identifiers.get(&identifier_xmt)?.as_ref()?;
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
        })
        .collect()
}

/// Every `ATTRIB_DEF` node with a unique index joined to the `ATT_DEF_ID` node
/// it names; an index that two `ATT_DEF_ID` nodes share names no key.
pub(super) fn definitions<'a>(
    bytes: &'a [u8],
    primary: &PrimaryRecords<'_>,
) -> Vec<AttributeDefinition<'a>> {
    declarations(bytes, primary)
        .into_iter()
        .filter_map(|declaration| {
            let flags = declaration
                .legal_owner_flags
                .iter()
                .map(|flag| u8::from(*flag))
                .collect::<Vec<_>>();
            Some(AttributeDefinition {
                offset: declaration.offset,
                xmt: declaration.xmt,
                next_definition_xmt: declaration.next_definition_xmt,
                identifier_xmt: declaration.identifier_xmt,
                identifier_offset: declaration.identifier_offset,
                name: declaration.name,
                type_id: declaration.type_id,
                action_codes: declaration.action_codes,
                field_names_xmt: declaration.field_names_xmt,
                legal_owner_flags: LegalOwnerFlags::try_from(flags.as_slice()).ok()?,
                field_codes: declaration.field_codes,
            })
        })
        .collect()
}

/// The nodes of `kind` whose index no other node of `kind` shares, counted
/// before any field is read.
fn unique_nodes<'p>(primary: &'p PrimaryRecords<'_>, kind: u16) -> impl Iterator<Item = Node<'p>> {
    let mut counts = BTreeMap::<u32, usize>::new();
    for node in primary.nodes().filter(|node| node.kind() == kind) {
        *counts.entry(node.index()).or_default() += 1;
    }
    primary
        .nodes()
        .filter(move |node| node.kind() == kind && counts.get(&node.index()) == Some(&1))
}

#[cfg(test)]
mod tests;
