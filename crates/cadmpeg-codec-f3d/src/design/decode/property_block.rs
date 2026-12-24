// SPDX-License-Identifier: Apache-2.0
//! The property block of a design record
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use crate::bytes::utf16::Utf16View;
use crate::bytes::{
    lp_ascii_filtered_view, lp_u32_bytes_at, lp_utf16_bounded_view, take_reference,
};
use cadmpeg_core::decode::{bounded_count, View};

/// The longest key and type name that a property can have.
const MAX_NAME_LEN: usize = 256;
/// Two empty names and a Boolean value.
const MIN_PROPERTY_LEN: usize = 9;

/// The type that a property names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PropertyType {
    Bool,
    Unsigned,
    Real,
    /// A counted byte string.
    Text,
    /// A counted UTF-16 string.
    WideText,
    Reference,
}

impl PropertyType {
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "IntrinsicMetaTypebool" => Self::Bool,
            "IntrinsicMetaTypeuint64" => Self::Unsigned,
            "IntrinsicMetaTypedouble" => Self::Real,
            "IntrinsicMetaTypeHString" => Self::Text,
            "IntrinsicMetaTypeIString" => Self::WideText,
            "StrongRefMetaType" => Self::Reference,
            _ => return None,
        })
    }
}

/// The value of a property.
#[derive(Clone, Copy)]
pub(crate) enum PropertyValue<'a> {
    Bool(bool),
    Unsigned(u64),
    Real(f64),
    Text(&'a [u8]),
    WideText(Utf16View<'a>),
    Reference,
}

impl<'a> PropertyValue<'a> {
    /// Reads a value of type `kind` at `at` and gives the offset behind it.
    fn read(kind: PropertyType, bytes: &'a [u8], at: usize) -> Option<(Self, usize)> {
        Some(match kind {
            PropertyType::Bool => {
                let value = match bytes.get(at)? {
                    0 => false,
                    1 => true,
                    _ => return None,
                };
                (Self::Bool(value), at + 1)
            }
            PropertyType::Unsigned => (Self::Unsigned(View::u64_le_at(bytes, at)?), at + 8),
            PropertyType::Real => (Self::Real(View::f64_le_at(bytes, at)?), at + 8),
            PropertyType::Text => {
                let (text, end) = lp_u32_bytes_at(bytes, at)?;
                (Self::Text(text), end)
            }
            PropertyType::WideText => {
                let (text, end) = lp_utf16_bounded_view(bytes, at, 0..=bytes.len() / 2)?;
                (Self::WideText(text), end)
            }
            PropertyType::Reference => {
                let mut end = at;
                take_reference(bytes, &mut end)?;
                (Self::Reference, end)
            }
        })
    }

    pub(crate) fn unsigned(self) -> Option<u64> {
        match self {
            Self::Unsigned(value) => Some(value),
            _ => None,
        }
    }
}

/// One property of a block.
pub(crate) struct Property<'a> {
    pub(crate) key: &'a str,
    pub(crate) value: PropertyValue<'a>,
    /// The offset of the value.
    pub(crate) value_at: usize,
}

impl<'a> Property<'a> {
    fn read(bytes: &'a [u8], at: usize) -> Option<(Self, usize)> {
        let (key, at) = lp_ascii_filtered_view(bytes, at, 0..=MAX_NAME_LEN, u8::is_ascii_graphic)?;
        let (kind, value_at) =
            lp_ascii_filtered_view(bytes, at, 0..=MAX_NAME_LEN, u8::is_ascii_graphic)?;
        let (value, end) = PropertyValue::read(PropertyType::named(kind)?, bytes, value_at)?;
        Some((
            Self {
                key,
                value,
                value_at,
            },
            end,
        ))
    }
}

/// A property block whose properties all read.
///
/// The keys that a record stores vary by record, so a reader takes a property
/// by its key and continues at [`Self::end`].
#[derive(Clone, Copy)]
pub(crate) struct PropertyBlock<'a> {
    bytes: &'a [u8],
    first: usize,
    count: usize,
    end: usize,
}

impl<'a> PropertyBlock<'a> {
    /// Reads the block whose presence byte is at `at`.
    pub(crate) fn read(bytes: &'a [u8], at: usize) -> Option<Self> {
        let after_presence = at.checked_add(1)?;
        match bytes.get(at)? {
            0 => Some(Self {
                bytes,
                first: after_presence,
                count: 0,
                end: after_presence,
            }),
            1 => Self::read_present(bytes, after_presence),
            _ => None,
        }
    }

    /// Reads the block whose property count is at `at`.
    pub(crate) fn read_present(bytes: &'a [u8], at: usize) -> Option<Self> {
        let count = View::u32_le_at(bytes, at)?;
        let first = at.checked_add(4)?;
        let count = bounded_count(
            u64::from(count),
            MIN_PROPERTY_LEN,
            bytes.len().checked_sub(first)?,
        )?
        .get();
        let mut end = first;
        for _ in 0..count {
            (_, end) = Property::read(bytes, end)?;
        }
        Some(Self {
            bytes,
            first,
            count,
            end,
        })
    }

    pub(crate) fn count(&self) -> usize {
        self.count
    }

    /// The offset behind the block.
    pub(crate) fn end(&self) -> usize {
        self.end
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Property<'a>> {
        let bytes = self.bytes;
        let mut at = self.first;
        (0..self.count).map_while(move |_| {
            let (property, end) = Property::read(bytes, at)?;
            at = end;
            Some(property)
        })
    }

    /// The first property with the key `key`.
    pub(crate) fn find(&self, key: &str) -> Option<Property<'a>> {
        self.iter().find(|property| property.key == key)
    }

    /// The value of the property `key`, when that value is a u64.
    pub(crate) fn unsigned(&self, key: &str) -> Option<u64> {
        self.find(key)?.value.unsigned()
    }
}

#[cfg(test)]
mod tests;
