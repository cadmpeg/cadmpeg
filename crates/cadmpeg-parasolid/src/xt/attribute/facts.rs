// SPDX-License-Identifier: Apache-2.0
//! Owned attribute facts of one Parasolid stream.
//!
//! The readers return the individual attribute records. This module joins them
//! into the material a host maps: every type-80 declaration as an
//! [`AttributeClass`], every type-81 record as an [`AttributeInstance`], and one
//! [`AttributeUnresolved`] fact for every relation the stream does not settle.
//! The facts are owned and name no host vocabulary; the host assigns loss codes.
//!
//! A terminated node sequence supplies the facts first. A payload without a
//! terminator supplies them from the framed scan instead. [`AttributeFacts`]
//! records which source produced the facts.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use cadmpeg_core::CodecError;

use crate::records::node_type::{ATTRIBUTE, ATTRIB_DEF};
use crate::records::PrimaryRecords;
use crate::xmt::{NonNullXmt, XmtTarget};
use crate::xt::grouping::group_pairs;

use super::attribute_nodes::Declaration;
use super::readers;
use super::{
    AttributeAction, AttributeField, Entity51Record, EntityValueRecords, FieldNamesRecord,
};

/// The stream source that supplied the attribute facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeFactsPath {
    /// A terminated node sequence.
    Terminated,
    /// The framed scan of a payload without a terminator.
    Scanned,
}

/// The owned attribute facts of one stream.
#[derive(Debug, Clone, PartialEq)]
pub struct AttributeFacts {
    /// The source that supplied the facts.
    pub(crate) path: AttributeFactsPath,
    /// Type-80 declarations joined to their type-79 identifiers.
    pub classes: Vec<AttributeClass>,
    /// Type-81 records with their declared field values.
    pub instances: Vec<AttributeInstance>,
    /// One fact for every attribute relation the stream does not settle.
    pub unresolved: Vec<AttributeUnresolved>,
}

/// One type-80 attribute declaration joined to its type-79 identifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeClass {
    /// Inflated-stream offset of the `00 50` declaration tag.
    pub offset: usize,
    /// Stream-local declaration identity.
    pub xmt: NonNullXmt,
    /// Optional stream-local next-declaration target.
    pub next_definition_xmt: Option<XmtTarget>,
    /// Stream-local type-79 identifier identity.
    pub identifier_xmt: NonNullXmt,
    /// Inflated-stream offset of the resolved `00 4f` identifier tag.
    pub identifier_offset: usize,
    /// Exact printable class name from the type-79 identifier.
    pub name: String,
    /// Numeric attribute type identifier.
    pub type_id: NonZeroU32,
    /// Ordered actions for the eight logged event families.
    pub actions: [AttributeAction; 8],
    /// Ordered legal-owner flags in the extent the effective field list
    /// declares.
    pub legal_owner_flags: Vec<bool>,
    /// One declared storage code for every field.
    pub field_codes: Vec<AttributeField>,
    /// Optional stream-local field-name-list target.
    pub field_names_xmt: Option<XmtTarget>,
    /// The type-99 field names, when the name list resolves.
    pub field_names: Option<AttributeFieldNames>,
}

/// The resolved type-99 field-name list of one declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeFieldNames {
    /// Inflated-stream offset of the `00 63` list tag.
    pub offset: usize,
    /// One name for every declared field.
    pub names: Vec<AttributeFieldName>,
}

/// One declared field name and the value record that states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeFieldName {
    /// Inflated-stream offset of the type-84 or type-98 value record.
    pub value_offset: usize,
    /// The name.
    pub text: String,
}

/// One type-81 attribute record with its declared field values.
#[derive(Debug, Clone, PartialEq)]
pub struct AttributeInstance {
    /// Inflated-stream offset of the `00 51` record tag.
    pub(crate) offset: usize,
    /// Stream-local record identity.
    pub(crate) xmt: NonNullXmt,
    /// Serialized sequence value.
    pub(crate) sequence: NonZeroU32,
    /// Raw first leading reference, the owner identity.
    pub owner_xmt: u32,
    /// Raw second leading reference, the next record of the owner's
    /// attribute list.
    pub(crate) next_xmt: u32,
    /// Raw type-80 declaration reference.
    pub(crate) definition_xmt: u32,
    /// Index of the joined class in [`AttributeFacts::classes`].
    pub class_index: Option<usize>,
    /// Ordered trailing-reference values; entry `i` supplies declared field `i`.
    pub fields: Vec<AttributeFieldValue>,
}

/// One declared attribute field value.
#[derive(Debug, Clone, PartialEq)]
pub enum AttributeFieldValue {
    /// A type-82 unsigned-integer lane.
    Integer(Vec<u32>),
    /// A type-83 finite binary64 lane.
    Real(Vec<f64>),
    /// A type-84 printable character value.
    Text(String),
    /// A type-98 Unicode value.
    Unicode(String),
    /// A type-85 point lane, one `[x, y, z]` per value.
    Point(Vec<[f64; 3]>),
    /// A type-86 vector lane, one `[x, y, z]` per value.
    Vector(Vec<[f64; 3]>),
    /// A type-89 direction lane, one `[x, y, z]` per value.
    Direction(Vec<[f64; 3]>),
    /// A type-87 axis lane; each axis is a consecutive vector pair.
    Axis(Vec<[[f64; 3]; 2]>),
    /// A type-88 tag lane.
    Tag(Vec<u32>),
    /// The declared field assigns no value: a null reference, an ignored code-0
    /// field, or a pointer code-9 field.
    Absent,
    /// A non-null reference names no unique value record of the declared family.
    Unresolved,
}

/// One attribute relation the stream does not settle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeUnresolved {
    /// A framed type-80 declaration resolves no class.
    DefinitionRefused {
        /// Inflated-stream offset of the declaration tag.
        offset: usize,
        /// Stream-local declaration identity.
        xmt: u32,
    },
    /// A framed type-81 record resolves no instance.
    InstanceRefused {
        /// Inflated-stream offset of the record tag.
        offset: usize,
        /// Stream-local record identity.
        xmt: u32,
    },
    /// A type-81 definition reference names no unique type-80 declaration.
    ClassUnresolved {
        /// Inflated-stream offset of the type-81 record.
        instance_offset: usize,
        /// Raw type-80 declaration reference.
        definition_xmt: u32,
    },
    /// A trailing reference names no unique value record of its declared family.
    ValueUnresolved {
        /// Inflated-stream offset of the type-81 record.
        instance_offset: usize,
        /// Zero-based declared field position.
        field_ordinal: u32,
        /// Raw trailing reference value.
        reference: u32,
    },
    /// A type-80 field-name reference resolves no ordered name list.
    FieldNamesUnresolved {
        /// Inflated-stream offset of the declaration tag.
        definition_offset: usize,
        /// Raw type-99 field-name-list reference.
        field_names_xmt: u32,
    },
    /// A scanned type-80 declaration has no owner-flag extent that the
    /// referencing instances support.
    OwnerFlagExtentUnresolved {
        /// Inflated-stream offset of the declaration tag.
        offset: usize,
        /// Stream-local declaration identity.
        xmt: u32,
    },
    /// A topology attribute list reaches a type-81 record that did not
    /// decode, a duplicated record, or a record with no resolved class, or
    /// the topology owns a record with no resolved class.
    ListUnresolved {
        /// Inflated-stream offset of the topology record's attribute-list
        /// field.
        offset: usize,
        /// Raw attribute-list head reference.
        list_xmt: u32,
    },
}

impl AttributeUnresolved {
    /// The loss message that states this relation and what it leaves out.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::DefinitionRefused { offset, .. } => format!(
                "type-80 attribute declaration at stream byte {offset} resolves no class; its \
                 attributes are not transferred"
            ),
            Self::InstanceRefused { offset, .. } => format!(
                "type-81 attribute record at stream byte {offset} resolves no instance; its \
                 attribute row is not transferred"
            ),
            Self::ClassUnresolved {
                instance_offset,
                definition_xmt,
            } => format!(
                "type-81 attribute record at stream byte {instance_offset} names definition XMT \
                 {definition_xmt}, which no unique type-80 declaration states; the attribute row \
                 is not transferred"
            ),
            Self::ValueUnresolved {
                instance_offset,
                field_ordinal,
                reference,
            } => format!(
                "type-81 attribute record at stream byte {instance_offset} field {field_ordinal} \
                 names value reference {reference}, which no unique declared-family value record \
                 states; the field is not transferred"
            ),
            Self::FieldNamesUnresolved {
                definition_offset,
                field_names_xmt,
            } => format!(
                "type-80 attribute declaration at stream byte {definition_offset} field-name list \
                 {field_names_xmt} does not resolve; its declared field names are not transferred"
            ),
            Self::ListUnresolved { offset, list_xmt } => format!(
                "topology attribute list {list_xmt} at stream byte {offset} reaches a type-81 \
                 record that did not decode or has no resolved class; the list's attributes are \
                 not all transferred"
            ),
            Self::OwnerFlagExtentUnresolved { offset, .. } => format!(
                "type-80 attribute declaration at stream byte {offset} states no owner-flag extent \
                 that its instances support; the declaration keeps the extended layout"
            ),
        }
    }
}

/// Build the owned attribute facts of one stream.
///
/// # Errors
///
/// Returns an error when an admitted value lane cannot be materialized.
pub fn attribute_facts(bytes: &[u8]) -> Result<AttributeFacts, CodecError> {
    let primary = readers::terminated_nodes(bytes);
    attribute_facts_with_primary(bytes, primary.as_ref())
}

/// [`attribute_facts`] over the stream's already framed node sequence, when it
/// ends at its terminator.
///
/// # Errors
///
/// Returns an error when an admitted value lane cannot be materialized.
pub fn attribute_facts_with_primary(
    bytes: &[u8],
    primary: Option<&PrimaryRecords<'_>>,
) -> Result<AttributeFacts, CodecError> {
    let primary = primary.filter(|primary| primary.is_terminated());
    let path = match primary {
        Some(_) => AttributeFactsPath::Terminated,
        None => AttributeFactsPath::Scanned,
    };
    let (instances, refused_scans) = match primary {
        Some(_) => (readers::entity_51_records_in(bytes, primary), Vec::new()),
        None => {
            let scan = readers::scanned_entity_51(bytes);
            (scan.records, scan.refused)
        }
    };
    let readers::Settled {
        records: instances,
        conflicting,
    } = readers::settled_entities(instances);
    let field_names = readers::settled_field_names(readers::field_names_records_in(bytes, primary));
    let mut unresolved = Vec::new();
    let (definitions, values) = match primary {
        Some(primary) => {
            let declarations = super::attribute_nodes::declarations(bytes, primary);
            refused_definitions(primary, &declarations, &mut unresolved);
            let references = readers::referenced_xmts(
                &instances,
                &field_names,
                &super::attribute_nodes::name_lists(&declarations),
            );
            let value_records =
                readers::value_records_of_references(bytes, Some(primary), &references)?;
            (declarations, ValueIndex::new(&value_records))
        }
        None => {
            let identifiers = readers::attribute_identifiers(bytes);
            let readers::ScannedDefinitionPrefixes { prefixes, refused } =
                readers::scanned_definition_prefixes(bytes, &identifiers);
            unresolved.extend(refused.into_iter().map(|(offset, xmt)| {
                AttributeUnresolved::DefinitionRefused {
                    offset,
                    xmt: u32::from(xmt),
                }
            }));
            let references = readers::referenced_xmts(
                &instances,
                &field_names,
                &readers::scanned_name_lists(&prefixes, &identifiers),
            );
            let values = ValueIndex::new(&readers::value_records_of_references(
                bytes,
                None,
                &references,
            )?);
            let declarations = scanned_definitions(
                bytes,
                &prefixes,
                &identifiers,
                &instances,
                &values,
                &mut unresolved,
            );
            (declarations, values)
        }
    };
    let field_names = field_names
        .into_iter()
        .map(|record| (u32::from(record.xmt), record))
        .collect();
    let classes = class_facts(&definitions, &field_names, &values, &mut unresolved);

    for record in &conflicting {
        unresolved.push(AttributeUnresolved::InstanceRefused {
            offset: record.offset,
            xmt: u32::from(record.xmt),
        });
    }
    match primary {
        Some(primary) => refused_instances(primary, &instances, &mut unresolved),
        None => unresolved.extend(refused_scans.into_iter().map(|(offset, xmt)| {
            AttributeUnresolved::InstanceRefused {
                offset,
                xmt: u32::from(xmt),
            }
        })),
    }
    let instances = instance_facts(instances, &classes, &values, &mut unresolved);

    Ok(AttributeFacts {
        path,
        classes,
        instances,
        unresolved,
    })
}

impl AttributeFacts {
    /// The identities of the framed declarations that resolve no class.
    pub fn refused_definitions(&self) -> impl Iterator<Item = u32> + '_ {
        self.unresolved.iter().filter_map(|fact| match fact {
            AttributeUnresolved::DefinitionRefused { xmt, .. }
            | AttributeUnresolved::OwnerFlagExtentUnresolved { xmt, .. } => Some(*xmt),
            _ => None,
        })
    }
}

/// Every framed declaration in a terminated node sequence that yields no class.
fn refused_definitions(
    primary: &PrimaryRecords<'_>,
    definitions: &[Declaration<'_>],
    unresolved: &mut Vec<AttributeUnresolved>,
) {
    let accepted = definitions
        .iter()
        .map(|definition| definition.offset)
        .collect::<BTreeSet<_>>();
    for node in primary.nodes().filter(|node| node.kind() == ATTRIB_DEF) {
        let offset = node.range().start;
        if !accepted.contains(&offset) {
            unresolved.push(AttributeUnresolved::DefinitionRefused {
                offset,
                xmt: node.index(),
            });
        }
    }
}

/// Every framed instance in a terminated node sequence that yields no record.
fn refused_instances(
    primary: &PrimaryRecords<'_>,
    records: &[Entity51Record],
    unresolved: &mut Vec<AttributeUnresolved>,
) {
    let accepted = records
        .iter()
        .map(|record| record.offset)
        .collect::<BTreeSet<_>>();
    for node in primary.nodes().filter(|node| node.kind() == ATTRIBUTE) {
        let offset = node.range().start;
        if !accepted.contains(&offset) {
            unresolved.push(AttributeUnresolved::InstanceRefused {
                offset,
                xmt: node.index(),
            });
        }
    }
}

/// Every scanned type-80 declaration with a resolved identifier, keeping the
/// owner-flag extent that the referencing instances support.
fn scanned_definitions<'a>(
    bytes: &[u8],
    prefixes: &[readers::DefinitionPrefix],
    identifiers: &BTreeMap<u32, Option<readers::AttributeIdentifier<'a>>>,
    instances: &[Entity51Record],
    values: &ValueIndex,
    unresolved: &mut Vec<AttributeUnresolved>,
) -> Vec<Declaration<'a>> {
    let instances = group_pairs(
        instances
            .iter()
            .map(|instance| (instance.definition_xmt, instance)),
    );
    let mut definitions = Vec::new();
    for prefix in prefixes {
        let offset = prefix.offset;
        let xmt = u32::from(prefix.xmt);
        let Some(identifier) = identifiers
            .get(&u32::from(prefix.identifier_xmt))
            .and_then(Option::as_ref)
        else {
            unresolved.push(AttributeUnresolved::DefinitionRefused { offset, xmt });
            continue;
        };
        let Ok(field_count) = usize::try_from(prefix.field_count) else {
            unresolved.push(AttributeUnresolved::OwnerFlagExtentUnresolved { offset, xmt });
            continue;
        };
        let mut candidates = [16_usize, 14].into_iter().filter_map(|flag_count| {
            let flags = bytes.get(prefix.flags_at..prefix.flags_at.checked_add(flag_count)?)?;
            let legal_owner_flags = flags
                .iter()
                .map(|flag| match flag {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            let field_codes_start = prefix.flags_at.checked_add(flag_count)?;
            let field_codes_end = field_codes_start.checked_add(field_count)?;
            let field_codes = bytes
                .get(field_codes_start..field_codes_end)?
                .iter()
                .map(|code| AttributeField::try_from(*code).ok())
                .collect::<Option<Vec<_>>>()?;
            Some((legal_owner_flags, field_codes))
        });
        let extent = match (candidates.next(), candidates.next()) {
            (Some(only), None) => only,
            (Some(extended), Some(compact)) => {
                let instances = instances.get(&xmt).map_or(&[][..], Vec::as_slice);
                let extended_valid = extent_agrees(instances, values, &extended.1);
                let compact_valid = extent_agrees(instances, values, &compact.1);
                if !extended_valid && !compact_valid {
                    unresolved.push(AttributeUnresolved::OwnerFlagExtentUnresolved { offset, xmt });
                }
                if compact_valid && !extended_valid {
                    compact
                } else {
                    extended
                }
            }
            (None, _) => {
                unresolved.push(AttributeUnresolved::OwnerFlagExtentUnresolved { offset, xmt });
                continue;
            }
        };
        definitions.push(Declaration {
            offset,
            xmt: prefix.xmt,
            next_definition_xmt: prefix.next_definition_xmt,
            identifier_xmt: prefix.identifier_xmt,
            identifier_offset: identifier.offset,
            name: identifier.name,
            type_id: prefix.type_id,
            action_codes: prefix.action_codes,
            field_names_xmt: prefix.field_names_xmt,
            legal_owner_flags: extent.0,
            field_codes: extent.1,
        });
    }
    let readers::Settled {
        records: definitions,
        conflicting,
    } = readers::settle(
        definitions,
        |definition| u32::from(definition.xmt),
        Declaration::states_the_fields_of,
    );
    for definition in &conflicting {
        unresolved.push(AttributeUnresolved::DefinitionRefused {
            offset: definition.offset,
            xmt: u32::from(definition.xmt),
        });
    }
    definitions
}

/// Whether the value families referenced by the instances of one definition
/// admit the candidate field codes. A resolved record of another family
/// contradicts the extent.
fn extent_agrees(
    instances: &[&Entity51Record],
    values: &ValueIndex,
    field_codes: &[AttributeField],
) -> bool {
    for instance in instances {
        for (field_ordinal, reference) in (0_u32..).zip(instance.trailing_references.values()) {
            let Some(field) = usize::try_from(field_ordinal)
                .ok()
                .and_then(|ordinal| field_codes.get(ordinal))
            else {
                break;
            };
            if *reference == 1 {
                continue;
            }
            let Some(declared) = value_family(*field) else {
                continue;
            };
            if let Some(resolved) = values.family(*reference) {
                if resolved != declared {
                    return false;
                }
            }
        }
    }
    true
}

/// The value families a declared field code assigns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueFamily {
    Integer,
    Real,
    Text,
    Point,
    Vector,
    Direction,
    Axis,
    Tag,
    Unicode,
}

/// The value family of a declared field code; ignored and pointer codes assign
/// no value family.
fn value_family(field: AttributeField) -> Option<ValueFamily> {
    match field {
        AttributeField::Integer => Some(ValueFamily::Integer),
        AttributeField::Real => Some(ValueFamily::Real),
        AttributeField::Character => Some(ValueFamily::Text),
        AttributeField::Point => Some(ValueFamily::Point),
        AttributeField::Vector => Some(ValueFamily::Vector),
        AttributeField::Direction => Some(ValueFamily::Direction),
        AttributeField::Axis => Some(ValueFamily::Axis),
        AttributeField::Tag => Some(ValueFamily::Tag),
        AttributeField::Unicode => Some(ValueFamily::Unicode),
        AttributeField::Ignored | AttributeField::Pointer => None,
    }
}

/// Join every declaration to its resolved field names.
fn class_facts(
    definitions: &[Declaration<'_>],
    field_names: &BTreeMap<u32, FieldNamesRecord>,
    values: &ValueIndex,
    unresolved: &mut Vec<AttributeUnresolved>,
) -> Vec<AttributeClass> {
    definitions
        .iter()
        .map(|definition| AttributeClass {
            offset: definition.offset,
            xmt: definition.xmt,
            next_definition_xmt: definition.next_definition_xmt,
            identifier_xmt: definition.identifier_xmt,
            identifier_offset: definition.identifier_offset,
            name: definition.name.as_str().to_owned(),
            type_id: definition.type_id,
            actions: definition.action_codes,
            legal_owner_flags: definition.legal_owner_flags.clone(),
            field_codes: definition.field_codes.clone(),
            field_names_xmt: definition.field_names_xmt,
            field_names: resolved_field_names(definition, field_names, values, unresolved),
        })
        .collect()
}

/// The ordered names of a declaration whose name list and name values resolve.
fn resolved_field_names(
    definition: &Declaration<'_>,
    field_names: &BTreeMap<u32, FieldNamesRecord>,
    values: &ValueIndex,
    unresolved: &mut Vec<AttributeUnresolved>,
) -> Option<AttributeFieldNames> {
    let field_names_xmt = u32::from(definition.field_names_xmt?);
    let names = field_names.get(&field_names_xmt).and_then(|record| {
        let names = record.name_xmts.as_slice();
        if names.len() != definition.field_codes.len() {
            return None;
        }
        Some(AttributeFieldNames {
            offset: record.offset,
            names: names
                .iter()
                .map(|name| values.name(u32::from(*name)))
                .collect::<Option<Vec<_>>>()?,
        })
    });
    if names.is_none() {
        unresolved.push(AttributeUnresolved::FieldNamesUnresolved {
            definition_offset: definition.offset,
            field_names_xmt,
        });
    }
    names
}

/// Join every instance to its class and resolve its declared field values.
fn instance_facts(
    instances: Vec<Entity51Record>,
    classes: &[AttributeClass],
    values: &ValueIndex,
    unresolved: &mut Vec<AttributeUnresolved>,
) -> Vec<AttributeInstance> {
    let class_by_xmt = classes
        .iter()
        .enumerate()
        .map(|(index, class)| (u32::from(class.xmt), index))
        .collect::<BTreeMap<_, _>>();
    let mut facts = Vec::new();
    for record in instances {
        let class_index = class_by_xmt.get(&record.definition_xmt).copied();
        let class = class_index.map(|index| &classes[index]);
        if class.is_none() {
            unresolved.push(AttributeUnresolved::ClassUnresolved {
                instance_offset: record.offset,
                definition_xmt: record.definition_xmt,
            });
        }
        let states_no_field = record.trailing_references.values().is_empty();
        if states_no_field && class.is_some_and(|class| !class.field_codes.is_empty()) {
            unresolved.push(AttributeUnresolved::InstanceRefused {
                offset: record.offset,
                xmt: u32::from(record.xmt),
            });
            continue;
        }
        let mut fields = Vec::new();
        for (field_ordinal, reference) in (0_u32..).zip(record.trailing_references.values()) {
            fields.push(field_value(
                record.offset,
                field_ordinal,
                *reference,
                class,
                values,
                unresolved,
            ));
        }
        facts.push(AttributeInstance {
            offset: record.offset,
            xmt: record.xmt,
            sequence: record.sequence,
            owner_xmt: record.leading_references[0],
            next_xmt: record.leading_references[1],
            definition_xmt: record.definition_xmt,
            class_index,
            fields,
        });
    }
    facts
}

/// Resolve one trailing reference through the declared field code.
fn field_value(
    instance_offset: usize,
    field_ordinal: u32,
    reference: u32,
    class: Option<&AttributeClass>,
    values: &ValueIndex,
    unresolved: &mut Vec<AttributeUnresolved>,
) -> AttributeFieldValue {
    if reference == 1 {
        return AttributeFieldValue::Absent;
    }
    let Some(class) = class else {
        return values
            .any(reference)
            .unwrap_or(AttributeFieldValue::Unresolved);
    };
    let declared = usize::try_from(field_ordinal)
        .ok()
        .and_then(|ordinal| class.field_codes.get(ordinal));
    let Some(declared) = declared else {
        return unresolved_value(instance_offset, field_ordinal, reference, unresolved);
    };
    if value_family(*declared).is_none() {
        return AttributeFieldValue::Absent;
    }
    values
        .value(*declared, reference)
        .unwrap_or_else(|| unresolved_value(instance_offset, field_ordinal, reference, unresolved))
}

/// Record one unresolved value relation.
fn unresolved_value(
    instance_offset: usize,
    field_ordinal: u32,
    reference: u32,
    unresolved: &mut Vec<AttributeUnresolved>,
) -> AttributeFieldValue {
    unresolved.push(AttributeUnresolved::ValueUnresolved {
        instance_offset,
        field_ordinal,
        reference,
    });
    AttributeFieldValue::Unresolved
}

/// The materialized value records indexed by stream-local identity.
struct ValueIndex {
    families: BTreeMap<u32, Option<IndexedValue>>,
}

/// One materialized value record.
struct IndexedValue {
    offset: usize,
    family: ValueFamily,
    value: AttributeFieldValue,
}

impl ValueIndex {
    fn new(records: &EntityValueRecords<'_>) -> Self {
        let mut families = BTreeMap::new();
        for record in &records.integers {
            retain_value(
                &mut families,
                record.offset,
                record.xmt,
                ValueFamily::Integer,
                AttributeFieldValue::Integer(record.value.as_slice().to_vec()),
            );
        }
        for record in &records.doubles {
            retain_value(
                &mut families,
                record.offset,
                record.xmt,
                ValueFamily::Real,
                AttributeFieldValue::Real(
                    record.value.as_slice().iter().map(|v| v.get()).collect(),
                ),
            );
        }
        for record in &records.strings {
            retain_value(
                &mut families,
                record.offset,
                record.xmt,
                ValueFamily::Text,
                AttributeFieldValue::Text(record.value.as_str().to_owned()),
            );
        }
        for record in &records.points {
            retain_value(
                &mut families,
                record.offset,
                record.xmt,
                ValueFamily::Point,
                AttributeFieldValue::Point(
                    record.value.as_slice().iter().map(|v| v.get()).collect(),
                ),
            );
        }
        for record in &records.vectors {
            retain_value(
                &mut families,
                record.offset,
                record.xmt,
                ValueFamily::Vector,
                AttributeFieldValue::Vector(
                    record.value.as_slice().iter().map(|v| v.get()).collect(),
                ),
            );
        }
        for record in &records.directions {
            retain_value(
                &mut families,
                record.offset,
                record.xmt,
                ValueFamily::Direction,
                AttributeFieldValue::Direction(
                    record.value.as_slice().iter().map(|v| v.get()).collect(),
                ),
            );
        }
        for record in &records.axes {
            retain_value(
                &mut families,
                record.offset,
                record.xmt,
                ValueFamily::Axis,
                AttributeFieldValue::Axis(
                    record
                        .value
                        .as_slice()
                        .iter()
                        .map(|axis| [axis[0].get(), axis[1].get()])
                        .collect(),
                ),
            );
        }
        for record in &records.tags {
            retain_value(
                &mut families,
                record.offset,
                record.xmt,
                ValueFamily::Tag,
                AttributeFieldValue::Tag(record.value.as_slice().to_vec()),
            );
        }
        for record in &records.unicode {
            retain_value(
                &mut families,
                record.offset,
                record.xmt,
                ValueFamily::Unicode,
                AttributeFieldValue::Unicode(record.value.as_str().to_owned()),
            );
        }
        Self { families }
    }

    /// The value family of one materialized record identity.
    fn family(&self, xmt: u32) -> Option<ValueFamily> {
        self.families
            .get(&xmt)
            .and_then(|entry| entry.as_ref())
            .map(|entry| entry.family)
    }

    /// The value of the one record of any family at one identity.
    fn any(&self, xmt: u32) -> Option<AttributeFieldValue> {
        self.families
            .get(&xmt)?
            .as_ref()
            .map(|entry| entry.value.clone())
    }

    /// The value of one declared field code at one record identity.
    fn value(&self, field: AttributeField, xmt: u32) -> Option<AttributeFieldValue> {
        let declared = value_family(field)?;
        let entry = self.families.get(&xmt)?.as_ref()?;
        (entry.family == declared).then(|| entry.value.clone())
    }

    /// The name that a type-84 or type-98 record identity states.
    fn name(&self, xmt: u32) -> Option<AttributeFieldName> {
        let entry = self.families.get(&xmt)?.as_ref()?;
        match &entry.value {
            AttributeFieldValue::Text(text) | AttributeFieldValue::Unicode(text) => {
                Some(AttributeFieldName {
                    value_offset: entry.offset,
                    text: text.clone(),
                })
            }
            _ => None,
        }
    }
}

/// Retain one value record identity; a repeated identity keeps none.
fn retain_value(
    families: &mut BTreeMap<u32, Option<IndexedValue>>,
    offset: usize,
    xmt: NonNullXmt,
    family: ValueFamily,
    value: AttributeFieldValue,
) {
    families
        .entry(u32::from(xmt))
        .and_modify(|entry| *entry = None)
        .or_insert(Some(IndexedValue {
            offset,
            family,
            value,
        }));
}

#[cfg(test)]
mod tests;
