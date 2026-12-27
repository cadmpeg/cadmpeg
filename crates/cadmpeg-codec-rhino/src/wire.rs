// SPDX-License-Identifier: Apache-2.0
//! Archive-wide wire primitives and checked numeric conversions.

use std::fmt;
use std::hash::Hash;

use cadmpeg_core::text::{hex_value, swap_guid_fields};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteReal;

use crate::chunks::{
    bounded_count, checked_count_bytes, chunk_at, ArchiveVersion, BoundedReader, FramingError,
};
use crate::geometry_error::GeometryError;
use crate::layout::uuid_wire_form as uuid_wire;

pub(crate) const ANONYMOUS: u32 = 0x4000_8000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Uuid {
    bytes: [u8; uuid_wire::LEN],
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

/// How far the axes of a stored frame may be from unit length and from right
/// angles.
pub(crate) const EPS_FRAME: f64 = 1.0e-10;

pub(crate) fn orthonormal(axes: &[Vector3]) -> bool {
    axes.iter().enumerate().all(|(index, axis)| {
        (axis.norm() - 1.0).abs() <= EPS_FRAME
            && axes[..index]
                .iter()
                .all(|other| axis.dot(*other).abs() <= EPS_FRAME)
    })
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
    let raw = reader.i32()?;
    let bytes = checked_count_bytes(
        raw,
        width,
        reader.remaining(),
        reader.remaining() / width,
        reader.position() - 4,
    )?;
    Ok(bytes / width)
}

pub(crate) fn anonymous_record<'a>(
    data: &'a [u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
    family: &str,
) -> Result<(BoundedReader<'a>, usize, i32, i32), GeometryError> {
    const ANONYMOUS: u32 = 0x4000_8000;
    let chunk = chunk_at(data, offset, end, archive, false)?;
    if chunk.typecode != ANONYMOUS || chunk.short() {
        return Err(GeometryError::malformed(
            offset,
            format!("{family} is not anonymous"),
        ));
    }
    let mut reader = BoundedReader::new(data, chunk.body().start, chunk.body().end)?;
    let major = reader.i32()?;
    let minor = reader.i32()?;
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

pub(crate) fn read_uuid_list(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<Vec<Uuid>, FramingError> {
    let chunk = chunk_at(
        reader.backing_bytes(),
        reader.position(),
        reader.end(),
        archive,
        false,
    )?;
    if chunk.typecode != ANONYMOUS || chunk.short() {
        return Err(FramingError::structural(
            reader.position(),
            "UUID list wrapper is invalid",
        ));
    }
    let mut payload =
        BoundedReader::new(reader.backing_bytes(), chunk.body().start, chunk.body().end)?;
    let version = (payload.i32()?, payload.i32()?);
    if version.0 != 1 || version.1 < 0 {
        return Err(FramingError::unsupported(
            payload.position(),
            "UUID list version is unsupported",
        ));
    }
    let count = payload.i32()?;
    let bytes = bounded_count(&payload, count, 16)?;
    let mut values = Vec::new();
    for _ in 0..bytes / 16 {
        values.push(uuid(&mut payload)?);
    }
    payload.skip_remaining()?;
    reader.skip(chunk.next_offset() - reader.position())?;
    Ok(values)
}

#[cfg(test)]
mod tests;
