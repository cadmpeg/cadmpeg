// SPDX-License-Identifier: Apache-2.0
//! The Name, Drawing Size and Drawing Units properties that an entity names in
//! its property group.

use crate::directory::DirectoryEntry;
use crate::parameter::{trailing_groups, ParameterRecord, ResolvedGroups, TrailingPointerAnalysis};
use cadmpeg_ir::scalar::FiniteVector;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PropertyValue<'a> {
    LevelFunction(&'a [u8]),
    Name(&'a [u8]),
    Size(FiniteVector<2>),
    Units(i64, &'a [u8]),
}

pub(crate) fn property_value(form: i64, record: &ParameterRecord) -> Option<PropertyValue<'_>> {
    let text = |index| record.string(index).filter(|text| !text.is_empty());
    match (form, record.integer(1)?) {
        (3, 2) => text(3).map(PropertyValue::LevelFunction),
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

pub(crate) enum PropertyRead<'a> {
    Absent,
    Value {
        value: PropertyValue<'a>,
        sequence: u32,
    },
    Conflicting,
    Unreadable,
}

pub(crate) fn attached_property<'a>(
    properties: &[u32],
    form: i64,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &'a ParameterRecord>,
) -> PropertyRead<'a> {
    let mut read = PropertyRead::Absent;
    for property in properties.iter().copied().filter(|property| {
        entries
            .get(*property)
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

pub(crate) fn attached_properties(
    trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
    owner: u32,
) -> &[u32] {
    trailing_groups(trailing_pointer_analysis, owner).map_or(&[], ResolvedGroups::properties)
}
