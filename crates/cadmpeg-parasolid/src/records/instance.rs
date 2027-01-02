// SPDX-License-Identifier: Apache-2.0
//! Typed field values of status-framed node instances.
#![cfg_attr(not(test), deny(clippy::disallowed_methods, clippy::indexing_slicing))]

use super::{positive, DataType, SchemaPlan};
use crate::xmt::NonNullXmt;
use cadmpeg_core::decode::View;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use std::ops::Range;

/// The exact bit pattern of one big-endian binary64 real.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RealBits(u64);

impl RealBits {
    #[must_use]
    pub(crate) fn to_bits(self) -> u64 {
        self.0
    }
}

impl Serialize for RealBits {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{:016x}", self.0))
    }
}

impl<'de> Deserialize<'de> for RealBits {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_validated::<_, String, _>(
            deserializer,
            |value| {
                (value.len() == 16
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
                .then(|| u64::from_str_radix(&value, 16).ok())
                .flatten()
                .map(Self)
            },
            "real bits require 16 lowercase hexadecimal digits",
        )
    }
}

/// The bytes of one stored hvec value: eleven scalars.
pub(crate) const HVEC_BYTES: usize = 88;

/// One decoded field element of a status-framed instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum FieldValue {
    /// A byte value.
    Byte(u8),
    /// A character byte.
    Char(u8),
    /// A logical value.
    Logical(bool),
    /// A short value.
    Short(u16),
    /// A word value.
    Word(u16),
    /// An integer value.
    Integer(u32),
    /// A non-null pointer target and its trailing status byte.
    Pointer {
        /// Target node index.
        target: NonZeroU32,
        /// Status byte.
        status: bool,
    },
    /// A tag: the index it names and its trailing status byte.
    Tag {
        /// Target node index.
        target: NonZeroU32,
        /// Status byte.
        status: bool,
    },
    /// A real value.
    RealBits(RealBits),
    /// An interval of two reals.
    IntervalBits([RealBits; 2]),
    /// A vector of three reals.
    VectorBits([RealBits; 3]),
    /// A box of six reals.
    BoxBits([RealBits; 6]),
    /// An Hvec of eleven reals.
    HvecBits([RealBits; 11]),
}

impl FieldValue {
    /// Field type code of the value.
    pub fn data_type(&self) -> DataType {
        match self {
            Self::Byte(_) => DataType::Byte,
            Self::Char(_) => DataType::Char,
            Self::Logical(_) => DataType::Logical,
            Self::Short(_) => DataType::Short,
            Self::Word(_) => DataType::Word,
            Self::Integer(_) => DataType::Integer,
            Self::Pointer { .. } => DataType::Pointer,
            Self::Tag { .. } => DataType::Tag,
            Self::RealBits(_) => DataType::Real,
            Self::IntervalBits(_) => DataType::Interval,
            Self::VectorBits(_) => DataType::Vector,
            Self::BoxBits(_) => DataType::Box,
            Self::HvecBits(_) => DataType::Hvec,
        }
    }

    /// Encoded byte length of the value, including the status byte of a pointer or tag.
    pub fn encoded_len(&self) -> u64 {
        match self {
            Self::Byte(_) | Self::Char(_) | Self::Logical(_) => 1,
            Self::Short(_) | Self::Word(_) => 2,
            Self::Integer(_) => 4,
            Self::Pointer { target, .. } | Self::Tag { target, .. } => {
                if target.get() <= 32_767 {
                    3
                } else {
                    5
                }
            }
            Self::RealBits(_) => 8,
            Self::IntervalBits(_) => 16,
            Self::VectorBits(_) => 24,
            Self::BoxBits(_) => 48,
            Self::HvecBits(_) => cadmpeg_core::decode::u64_from_index(HVEC_BYTES),
        }
    }

    /// Read one value of type `kind`, or `None` when the bytes are incomplete or invalid.
    pub fn read(kind: DataType, view: &mut View<'_>) -> Option<Self> {
        Some(match kind {
            DataType::Byte => Self::Byte(view.u8()?),
            DataType::Char => Self::Char(view.u8()?),
            DataType::Logical => Self::Logical(match view.u8()? {
                0 => false,
                1 => true,
                _ => return None,
            }),
            DataType::Short => Self::Short(view.u16_be()?),
            DataType::Word => Self::Word(view.u16_be()?),
            DataType::Integer => Self::Integer(view.u32_be()?),
            DataType::Pointer => {
                let (target, status) = status_reference(view)?;
                Self::Pointer { target, status }
            }
            DataType::Tag => {
                let (target, status) = status_reference(view)?;
                Self::Tag { target, status }
            }
            DataType::Real => Self::RealBits(RealBits(view.u64_be()?)),
            DataType::Interval => Self::IntervalBits(real_bits(view)?),
            DataType::Vector => Self::VectorBits(real_bits(view)?),
            DataType::Box => Self::BoxBits(real_bits(view)?),
            DataType::Hvec => Self::HvecBits(real_bits(view)?),
            DataType::Unestablished(_) => return None,
        })
    }
}

fn status_reference(view: &mut View<'_>) -> Option<(NonZeroU32, bool)> {
    let target = NonZeroU32::new(positive(view)?.checked_add(1)?)?;
    match view.u8()? {
        0 => Some((target, false)),
        1 => Some((target, true)),
        _ => None,
    }
}

fn real_bits<const N: usize>(view: &mut View<'_>) -> Option<[RealBits; N]> {
    let mut values = [RealBits(0); N];
    for value in &mut values {
        *value = RealBits(view.u64_be()?);
    }
    Some(values)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StatusInstance {
    pub(super) identity_at: usize,
    pub(super) xmt: NonNullXmt,
    pub(super) variable_length: Option<u32>,
    pub(super) fields: Vec<Range<usize>>,
}

#[inline]
fn skip_field_values(kind: DataType, count: usize, view: &mut View<'_>) -> Option<()> {
    if count == 0 {
        return Some(());
    }
    match kind {
        DataType::Byte | DataType::Char => {
            view.take(count)?;
            Some(())
        }
        DataType::Short | DataType::Word => {
            view.take(count.checked_mul(2)?)?;
            Some(())
        }
        DataType::Integer => {
            view.take(count.checked_mul(4)?)?;
            Some(())
        }
        DataType::Real => {
            view.take(count.checked_mul(8)?)?;
            Some(())
        }
        DataType::Interval => {
            view.take(count.checked_mul(16)?)?;
            Some(())
        }
        DataType::Vector => {
            view.take(count.checked_mul(24)?)?;
            Some(())
        }
        DataType::Box => {
            view.take(count.checked_mul(48)?)?;
            Some(())
        }
        DataType::Hvec => {
            view.take(count.checked_mul(HVEC_BYTES)?)?;
            Some(())
        }
        DataType::Logical => {
            let bytes = view.take(count)?;
            if bytes.iter().any(|&b| b > 1) {
                return None;
            }
            Some(())
        }
        DataType::Pointer | DataType::Tag => {
            for _ in 0..count {
                status_reference(view)?;
            }
            Some(())
        }
        DataType::Unestablished(_) => None,
    }
}

pub(super) fn read_status_instance(
    view: &mut View<'_>,
    plan: &SchemaPlan,
) -> Option<StatusInstance> {
    let variable_length = if plan.fields.iter().any(|field| field.n_elements == 1) {
        Some(view.u32_be()?)
    } else {
        None
    };
    let identity_at = view.position();
    let xmt = NonNullXmt::try_from(positive(view)?.checked_add(1)?).ok()?;
    let mut fields = Vec::new();
    fields.try_reserve_exact(plan.fields.len()).ok()?;
    for field in &plan.fields {
        let start = view.position();
        let count = if !field.transmit {
            0
        } else if field.n_elements == 1 {
            variable_length.unwrap_or(0)
        } else {
            field.n_elements.max(1)
        };
        let count = usize::try_from(count)
            .ok()
            .filter(|count| *count <= view.remaining())?;
        skip_field_values(field.data_type, count, view)?;
        fields.push(start..view.position());
    }
    Some(StatusInstance {
        identity_at,
        xmt,
        variable_length,
        fields,
    })
}

#[cfg(test)]
mod tests;
