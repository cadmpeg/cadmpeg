// SPDX-License-Identifier: Apache-2.0
//! The value in the suffix of an entity record (`catia.md` §7.3).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::entity_record::CatiaEntityRecord;
use super::feature_tree::{compact_entries, field_at};
use super::properties::{kind, real};
use super::{CatiaCatalog, CatiaCatalogEntry};
use crate::wire::tokens::entity_identity;

const VALUE_LEAD: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StoredValue<'c> {
    Real(f64),
    Integer(i32),
    Boolean(bool),
    Text(&'c str),
    Unread,
}

impl StoredValue<'_> {
    /// A Boolean is stored as the number one for false and two for true.
    pub(crate) fn boolean(number: i32) -> Self {
        match number {
            1 => Self::Boolean(false),
            2 => Self::Boolean(true),
            _ => Self::Unread,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ValueSuffix<'c> {
    pub(crate) class: Option<&'c CatiaCatalogEntry>,
    pub(crate) value: StoredValue<'c>,
}

impl<'c> ValueSuffix<'c> {
    pub(crate) fn read(entity: &CatiaEntityRecord, catalog: &'c CatiaCatalog) -> Option<Self> {
        (entity.lead == VALUE_LEAD)
            .then(|| Self::of(entity.record_suffix(), catalog))
            .flatten()
    }

    pub(crate) fn of(suffix: &[u8], catalog: &'c CatiaCatalog) -> Option<Self> {
        let (_, at) = entity_identity(suffix, 0)?;
        let (kind, at) = entity_identity(suffix, at)?;
        let (_, at) = entity_identity(suffix, at)?;
        let (class, at) = if suffix.get(at) == Some(&0xfe) {
            (None, at.checked_add(1)?)
        } else {
            let (entry, at) = field_at(suffix, at, catalog)?;
            (Some(entry), at)
        };
        let value = u8::try_from(kind)
            .ok()
            .and_then(|kind| stored_value(suffix, at, kind, catalog))
            .filter(|(_, end)| suffix.get(*end..).is_some_and(is_trailer))
            .map_or(StoredValue::Unread, |(value, _)| value);
        Some(Self { class, value })
    }

    pub(crate) fn real(&self) -> Option<f64> {
        match self.value {
            StoredValue::Real(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn integer(&self) -> Option<i32> {
        match self.value {
            StoredValue::Integer(value) => Some(value),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct NamedValue<'c> {
    pub(crate) value_type: &'c str,
    pub(crate) name: &'c str,
    pub(crate) value: StoredValue<'c>,
}

pub(crate) fn named_value<'c>(
    entity: &CatiaEntityRecord,
    catalog: &'c CatiaCatalog,
) -> Option<NamedValue<'c>> {
    let suffix = ValueSuffix::read(entity, catalog)?;
    let definition = entity.definition_prefix();
    let (value_type, name) = match (compact_entries(definition, catalog), suffix.class) {
        (Some((class, name)), stated) => {
            stated
                .is_none_or(|stated| stated.id == class.id)
                .then_some(())?;
            (class.value.as_str(), name.value.as_str())
        }
        (None, Some(stated)) => (
            stated.value.as_str(),
            field_at(definition, 0, catalog)?.0.value.as_str(),
        ),
        (None, None) => return None,
    };
    let value = match (value_type, suffix.value) {
        ("Boolean", StoredValue::Integer(number)) => StoredValue::boolean(number),
        ("Boolean", _) => StoredValue::Unread,
        (_, value) => value,
    };
    if suffix.class.is_none() && value == StoredValue::Unread {
        return None;
    }
    Some(NamedValue {
        value_type,
        name,
        value,
    })
}

fn stored_value<'c>(
    suffix: &[u8],
    at: usize,
    kind: u8,
    catalog: &'c CatiaCatalog,
) -> Option<(StoredValue<'c>, usize)> {
    Some(match kind {
        kind::REAL | kind::QUANTITY => {
            let (value, end) = real(suffix, at)?;
            (StoredValue::Real(value), end)
        }
        kind::TEXT | kind::PACKED_TEXT => {
            let (entry, end) = field_at(suffix, at, catalog)?;
            (StoredValue::Text(&entry.value), end)
        }
        kind::ENUMERATION | kind::INTEGER => {
            let (value, end) = entity_identity(suffix, at)?;
            (StoredValue::Integer(value.cast_signed()), end)
        }
        _ => return None,
    })
}

fn is_trailer(bytes: &[u8]) -> bool {
    match bytes {
        [] | [0x81, _] => true,
        [0xfe, 0xf6, zeros @ ..] => zeros == [0; 16],
        _ => false,
    }
}

#[cfg(test)]
mod tests;
