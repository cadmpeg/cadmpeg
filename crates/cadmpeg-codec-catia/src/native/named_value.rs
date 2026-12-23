// SPDX-License-Identifier: Apache-2.0
//! The value in the suffix of an entity record (`catia.md` §7.3).

use super::entity_record::CatiaEntityRecord;
use super::feature_tree::{compact_entries, field_at};
use super::properties::{kind, real};
use super::{CatiaCatalog, CatiaCatalogEntry};
use crate::wire::tokens::entity_identity;

/// Lead of an entity record whose suffix holds a value.
const VALUE_LEAD: u8 = 2;

/// Value in a record suffix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StoredValue<'c> {
    /// An `ANGLE` is in degrees, a `LENGTH` in millimetres.
    Real(f64),
    Integer(i32),
    Boolean(bool),
    Text(&'c str),
    /// A value with no reading, or no value.
    Unread,
}

/// The suffix `<identity> <type> <identity> (FE | <class field>) <value>
/// [<trailer>]` of a value record.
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
            (None, at + 1)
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

/// The value type, the name and the value of one entity record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct NamedValue<'c> {
    pub(crate) value_type: &'c str,
    pub(crate) name: &'c str,
    pub(crate) value: StoredValue<'c>,
}

/// The named value of `entity`. A compact definition states the value type and
/// the name, and the class slot of the suffix repeats the type or is empty.
/// Another definition states the role of the value, and the class slot states
/// the type. A value without a reading after an empty slot is no named value.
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
        ("Boolean", StoredValue::Integer(1)) => StoredValue::Boolean(false),
        ("Boolean", StoredValue::Integer(2)) => StoredValue::Boolean(true),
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

/// The value token at `at` and the offset after it.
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
        kind::TEXT => {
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
