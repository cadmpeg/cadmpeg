// SPDX-License-Identifier: Apache-2.0
//! The property block of a design record
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use super::utf16::Utf16View;
use super::{
    lp_ascii_filtered_view, lp_u32_bytes_at, lp_utf16_bounded_view, take_reference,
    MIN_PROPERTY_LEN,
};
use crate::bytes::Utf16Controls;
use cadmpeg_core::decode::{bounded_count, View};

// resource-cap: MAX_NAME_LEN = 2
const MAX_NAME_LEN: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyType {
    Bool,
    Unsigned,
    Real,
    Text,
    /// A counted UTF-16 string.
    WideText,
    Reference,
}

impl PropertyType {
    pub fn named(name: &str) -> Option<Self> {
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

#[derive(Clone, Copy)]
pub enum PropertyValue<'a> {
    Bool(bool),
    Unsigned(u64),
    Real(f64),
    Text(&'a [u8]),
    WideText(Utf16View<'a>),
    Reference,
}

impl<'a> PropertyValue<'a> {
    fn read(kind: PropertyType, bytes: &'a [u8], at: usize) -> Option<(Self, usize)> {
        Some(match kind {
            PropertyType::Bool => {
                let value = match bytes.get(at)? {
                    0 => false,
                    1 => true,
                    _ => return None,
                };
                (Self::Bool(value), at.checked_add(1)?)
            }
            PropertyType::Unsigned => (
                Self::Unsigned(View::u64_le_at(bytes, at)?),
                at.checked_add(8)?,
            ),
            PropertyType::Real => (Self::Real(View::f64_le_at(bytes, at)?), at.checked_add(8)?),
            PropertyType::Text => {
                let (text, end) = lp_u32_bytes_at(bytes, at)?;
                (Self::Text(text), end)
            }
            PropertyType::WideText => {
                let (text, end) =
                    lp_utf16_bounded_view(bytes, at, 0..=bytes.len() / 2, Utf16Controls::Allow)?;
                (Self::WideText(text), end)
            }
            PropertyType::Reference => {
                let mut end = at;
                take_reference(bytes, &mut end)?;
                (Self::Reference, end)
            }
        })
    }

    pub fn unsigned(self) -> Option<u64> {
        match self {
            Self::Unsigned(value) => Some(value),
            _ => None,
        }
    }
}

pub struct Property<'a> {
    pub key: &'a str,
    pub value: PropertyValue<'a>,
    pub value_at: usize,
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

#[derive(Clone, Copy)]
pub struct PropertyBlock<'a> {
    bytes: &'a [u8],
    first: usize,
    count: usize,
    end: usize,
}

impl<'a> PropertyBlock<'a> {
    pub fn read(bytes: &'a [u8], at: usize) -> Option<Self> {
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

    pub fn read_present(bytes: &'a [u8], at: usize) -> Option<Self> {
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

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn end(&self) -> usize {
        self.end
    }

    pub fn iter(&self) -> impl Iterator<Item = Property<'a>> {
        let bytes = self.bytes;
        let mut at = self.first;
        (0..self.count).map_while(move |_| {
            let (property, end) = Property::read(bytes, at)?;
            at = end;
            Some(property)
        })
    }

    pub fn find(&self, key: &str) -> Option<Property<'a>> {
        self.iter().find(|property| property.key == key)
    }

    pub fn unsigned(&self, key: &str) -> Option<u64> {
        self.find(key)?.value.unsigned()
    }
}
