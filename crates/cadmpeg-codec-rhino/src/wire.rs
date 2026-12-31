// SPDX-License-Identifier: Apache-2.0
//! Archive-wide wire primitives and checked numeric conversions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashSet;
use std::fmt;
use std::hash::Hash;

use cadmpeg_core::text::{hex_value, swap_guid_fields};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FiniteBinary32, FiniteReal, FiniteVector};

use crate::chunks::{open_versioned_anonymous, ArchiveVersion, BoundedReader, Chunk, FramingError};
use crate::geometry_error::GeometryError;
use crate::layout::uuid_wire_form as uuid_wire;

pub(crate) const ANONYMOUS: u32 = 0x4000_8000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Uuid {
    bytes: [u8; uuid_wire::LEN],
}

/// The key of a record: its UUID, or `place` for a record without a UUID or
/// with the UUID of a record before it.
pub(crate) fn record_key(seen: &mut HashSet<Uuid>, id: Uuid, place: fmt::Arguments<'_>) -> String {
    if !id.is_nil() && seen.insert(id) {
        id.to_string()
    } else {
        place.to_string()
    }
}

impl Uuid {
    pub(crate) const fn from_canonical(bytes: [u8; uuid_wire::LEN]) -> Self {
        Self { bytes }
    }

    pub(crate) fn from_text(text: &str) -> Option<Self> {
        let mut digits = text
            .trim()
            .trim_matches(['{', '}'])
            .bytes()
            .filter(|byte| *byte != b'-')
            .map(hex_value);
        let mut bytes = [0; uuid_wire::LEN];
        for byte in &mut bytes {
            *byte = (digits.next()?? << 4) | digits.next()??;
        }
        digits.next().is_none().then_some(Self { bytes })
    }

    /// Parses the mixed-endian UUID wire representation.
    pub(crate) fn from_wire(bytes: [u8; uuid_wire::LEN]) -> Self {
        Self {
            bytes: swap_guid_fields(bytes),
        }
    }

    pub(crate) fn to_wire(self) -> [u8; uuid_wire::LEN] {
        swap_guid_fields(self.bytes)
    }

    pub(crate) const fn nil() -> Self {
        Self {
            bytes: [0; uuid_wire::LEN],
        }
    }

    pub(crate) fn is_nil(self) -> bool {
        self == Self::nil()
    }
}

const HEX_DIGITS: [char; 16] = [
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
];

struct UuidTail([u8; uuid_wire::LEN]);

impl fmt::Display for UuidTail {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:x}", self.0[0] & 0x0f)?;
        for (index, byte) in self.0.iter().enumerate().skip(1) {
            if matches!(index, 4 | 6 | 8 | 10) {
                formatter.write_str("-")?;
            }
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let leading = HEX_DIGITS[usize::from(self.bytes[0] >> 4)];
        write!(formatter, "{leading}{}", UuidTail(self.bytes))
    }
}

/// Reads one mixed-endian UUID from the bounded reader.
pub(crate) fn uuid(reader: &mut BoundedReader<'_>) -> Result<Uuid, FramingError> {
    Ok(Uuid::from_wire(reader.array()?))
}

pub(crate) fn flag_i32(reader: &mut BoundedReader<'_>) -> Result<bool, FramingError> {
    Ok(reader.i32()? != 0)
}

pub(crate) fn finite(offset: usize, value: f64, label: &str) -> Result<FiniteReal, FramingError> {
    FiniteReal::new(value)
        .ok_or_else(|| FramingError::structural(offset, format!("{label} is not finite")))
}

pub(crate) fn read_finite(
    reader: &mut BoundedReader<'_>,
    label: &str,
) -> Result<FiniteReal, FramingError> {
    let offset = reader.position();
    let value = reader.f64()?;
    finite(offset, value, label)
}

pub(crate) fn read_finite_view(
    view: &mut cadmpeg_core::decode::View<'_>,
    label: &str,
) -> Result<FiniteReal, FramingError> {
    let offset = view.position();
    let value = view
        .req_f64_le()
        .map_err(|_| FramingError::structural(offset, format!("{label} truncated")))?;
    finite(offset, value, label)
}

pub(crate) trait FiniteWireScalar: Sized + Copy {
    const ZERO: Self;
    fn read_finite_option(reader: &mut BoundedReader<'_>) -> Result<Option<Self>, FramingError>;
}

impl FiniteWireScalar for FiniteReal {
    const ZERO: Self = Self::ZERO;
    fn read_finite_option(reader: &mut BoundedReader<'_>) -> Result<Option<Self>, FramingError> {
        Ok(Self::new(reader.f64()?))
    }
}

impl FiniteWireScalar for FiniteBinary32 {
    const ZERO: Self = Self::ZERO;
    fn read_finite_option(reader: &mut BoundedReader<'_>) -> Result<Option<Self>, FramingError> {
        Ok(Self::new(reader.f32()?))
    }
}

pub(crate) fn read_finite_array<const N: usize, T: FiniteWireScalar>(
    reader: &mut BoundedReader<'_>,
    label: &str,
) -> Result<[T; N], FramingError> {
    let offset = reader.position();
    let mut values = [T::ZERO; N];
    let mut nonfinite = false;
    for slot in &mut values {
        match T::read_finite_option(reader)? {
            Some(value) => *slot = value,
            None => nonfinite = true,
        }
    }
    if nonfinite {
        return Err(FramingError::structural(
            offset,
            format!("{label} is not finite"),
        ));
    }
    Ok(values)
}

pub(crate) fn is_increasing_interval(interval: [f64; 2]) -> bool {
    interval[0].is_finite() && interval[1].is_finite() && interval[0] < interval[1]
}

pub(crate) fn increasing_interval(
    value: FiniteVector<2>,
    offset: usize,
    label: &str,
) -> Result<FiniteVector<2>, GeometryError> {
    if is_increasing_interval(value.get()) {
        Ok(value)
    } else {
        Err(crate::geometry_error::error(offset, label))
    }
}

pub(crate) fn vector(value: [f64; 3]) -> Vector3 {
    Vector3::new(value[0], value[1], value[2])
}

const UNSET_MAGNITUDE: f64 = 1.234_321_012_343_21e308;

pub(crate) fn is_unset(value: f64) -> bool {
    value.abs() == UNSET_MAGNITUDE
}

pub(crate) trait DecoderBound {
    /// The refusal restated as a decoder bound.
    fn decoder_bound(self) -> Self;
}

pub(crate) fn close_vector(left: Vector3, right: Vector3, tolerance: f64) -> bool {
    (left.x - right.x).abs() <= tolerance
        && (left.y - right.y).abs() <= tolerance
        && (left.z - right.z).abs() <= tolerance
}

pub(crate) fn element_count(
    reader: &mut BoundedReader<'_>,
    width: usize,
) -> Result<usize, GeometryError> {
    let offset = reader.position();
    let Some(limit) = reader.remaining().checked_div(width) else {
        return Err(FramingError::structural(offset, "element width is zero").into());
    };
    reader.checked_count(width, limit).map_err(Into::into)
}

pub(crate) fn anonymous_record<'a>(
    data: &'a [u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
    family: &str,
) -> Result<(BoundedReader<'a>, usize, i32, i32), GeometryError> {
    let (chunk, reader, (major, minor)) = crate::chunks::open_versioned_anonymous(
        data,
        offset,
        end,
        archive,
        format!("{family} is not anonymous"),
    )?;
    Ok((reader, chunk.next_offset(), major, minor))
}

impl DecoderBound for FramingError {
    fn decoder_bound(self) -> Self {
        match self {
            Self::Structural { offset, message } => Self::Unsupported { offset, message },
            Self::Unpositioned { message } => Self::Unbound { message },
            other => other,
        }
    }
}

impl DecoderBound for GeometryError {
    fn decoder_bound(self) -> Self {
        match self {
            Self::Malformed(error) => Self::Malformed(error.decoder_bound()),
            other => other,
        }
    }
}

pub(crate) fn open_uuid_list<'a>(
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    label: &str,
    cap: usize,
) -> Result<(Chunk, BoundedReader<'a>, usize), FramingError> {
    let (chunk, mut payload, version) = open_versioned_anonymous(
        reader.backing_bytes(),
        reader.position(),
        reader.end(),
        archive,
        format!("{label} wrapper is invalid"),
    )?;
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            chunk.body().start,
            format!("{label} version is unsupported"),
        ));
    }
    let items = payload.checked_count(uuid_wire::LEN, cap)?;
    Ok((chunk, payload, items))
}

pub(crate) fn read_uuid_list(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<Vec<Uuid>, FramingError> {
    let (chunk, mut payload, count) = open_uuid_list(reader, archive, "UUID list", 1 << 16)?;
    let mut values = Vec::new();
    for _ in 0..count {
        values.push(uuid(&mut payload)?);
    }
    payload.skip_remaining()?;
    reader.advance_past(&chunk)?;
    Ok(values)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod arithmetic_tests {
    use super::element_count;
    use crate::chunks::{BoundedReader, FramingError};
    use crate::geometry_error::GeometryError;

    #[test]
    fn element_count_rejects_zero_width() {
        let bytes = 0_i32.to_le_bytes();
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        assert!(matches!(
            element_count(&mut reader, 0),
            Err(GeometryError::Malformed(FramingError::Structural {
                offset: 0,
                ..
            }))
        ));
    }
}
