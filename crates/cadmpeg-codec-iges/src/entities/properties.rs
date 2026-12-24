// SPDX-License-Identifier: Apache-2.0
//! The Name, Drawing Size and Drawing Units properties that an entity names in
//! its property group.

use crate::directory::DirectoryEntry;
use crate::parameter::{ParameterRecord, TrailingPointerAnalysis};
use cadmpeg_ir::units::FiniteVector;
use std::collections::BTreeMap;

/// The value of one Type 406 property of Form 15, 16 or 17.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PropertyValue<'a> {
    Name(&'a [u8]),
    Size(FiniteVector<2>),
    Units(i64, &'a [u8]),
}

/// The value of the Type 406 property `record` of `form`.
pub(crate) fn property_value(form: i64, record: &ParameterRecord) -> Option<PropertyValue<'_>> {
    let text = |index| record.string(index).filter(|text| !text.is_empty());
    match (form, record.integer(1)?) {
        (15, 1) => text(2).map(PropertyValue::Name),
        (16, 2) => {
            FiniteVector::new([record.number(2)?, record.number(3)?]).map(PropertyValue::Size)
        }
        (17, 2) => {
            let units = record.integer(2).filter(|units| (1..=11).contains(units))?;
            Some(PropertyValue::Units(units, text(3)?))
        }
        _ => None,
    }
}

/// What the attached properties of one form state.
pub(crate) enum PropertyRead<'a> {
    Absent,
    /// Every property that reads states `value`. `sequence` is the lowest of
    /// their Directory sequences.
    Value {
        value: PropertyValue<'a>,
        sequence: u32,
    },
    Conflicting,
    /// No property of the form reads.
    Unreadable,
}

/// What the Type 406 properties of `form` among `properties` state.
pub(crate) fn attached_property<'a>(
    properties: &[u32],
    form: i64,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &'a ParameterRecord>,
) -> PropertyRead<'a> {
    let mut read = PropertyRead::Absent;
    for property in properties.iter().copied().filter(|property| {
        entries
            .get(property)
            .is_some_and(|entry| entry.entity_type == 406 && entry.form == form)
    }) {
        let stated = records
            .get(&property)
            .copied()
            .and_then(|record| property_value(form, record));
        read = match (read, stated) {
            (PropertyRead::Absent, None) => PropertyRead::Unreadable,
            (PropertyRead::Absent | PropertyRead::Unreadable, Some(value)) => PropertyRead::Value {
                value,
                sequence: property,
            },
            (PropertyRead::Value { value, .. }, Some(other)) if value != other => {
                return PropertyRead::Conflicting;
            }
            (PropertyRead::Value { value, sequence }, Some(_)) => PropertyRead::Value {
                value,
                sequence: sequence.min(property),
            },
            (read, _) => read,
        };
    }
    read
}

/// The properties that the entity at Directory sequence `owner` names, or none
/// when its pointer groups do not read.
pub(crate) fn attached_properties(
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
    owner: u32,
) -> &[u32] {
    match trailing_pointer_analysis.get(&owner) {
        Some(TrailingPointerAnalysis::Unambiguous(groups)) => groups.properties(),
        _ => &[],
    }
}
