// SPDX-License-Identifier: Apache-2.0
//! Archive-wide wire primitives and checked numeric conversions.

use std::fmt;
use std::hash::Hash;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint3;

use crate::chunks::{checked_count_bytes, chunk_at, ArchiveVersion, BoundedReader, FramingError};
use crate::curves::GeometryError;
use crate::layout::uuid_wire_form as uuid_wire;
use crate::settings::MillimeterScale;

/// A UUID in canonical textual byte order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Uuid {
    bytes: [u8; uuid_wire::LEN],
}

impl Uuid {
    /// Creates a UUID from bytes in canonical textual order.
    pub(crate) const fn from_canonical(bytes: [u8; uuid_wire::LEN]) -> Self {
        Self { bytes }
    }

    /// Parses the mixed-endian UUID wire representation.
    pub(crate) fn from_wire(bytes: [u8; uuid_wire::LEN]) -> Self {
        let mut canonical = [0; uuid_wire::LEN];
        for index in 0..4 {
            canonical[index] = bytes[3 - index];
        }
        for index in 0..2 {
            canonical[uuid_wire::DATA2 + index] = bytes[5 - index];
            canonical[uuid_wire::DATA3 + index] = bytes[7 - index];
        }
        canonical[uuid_wire::DATA4..].copy_from_slice(&bytes[uuid_wire::DATA4..]);
        Self { bytes: canonical }
    }

    /// Inverse of [`Uuid::from_wire`].
    pub(crate) fn to_wire(self) -> [u8; uuid_wire::LEN] {
        let mut wire = [0; uuid_wire::LEN];
        for index in 0..4 {
            wire[3 - index] = self.bytes[index];
        }
        for index in 0..2 {
            wire[5 - index] = self.bytes[uuid_wire::DATA2 + index];
            wire[7 - index] = self.bytes[uuid_wire::DATA3 + index];
        }
        wire[uuid_wire::DATA4..].copy_from_slice(&self.bytes[uuid_wire::DATA4..]);
        wire
    }

    /// Returns the nil UUID.
    pub(crate) const fn nil() -> Self {
        Self {
            bytes: [0; uuid_wire::LEN],
        }
    }

    /// Returns whether this UUID is nil.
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

/// Reads one archive boolean stored as a 32-bit integer flag.
pub(crate) fn flag_i32(reader: &mut BoundedReader<'_>) -> Result<bool, FramingError> {
    Ok(reader.i32()? != 0)
}

/// Admits a finite `f64` and refuses a non-finite one at `offset`, the first
/// byte of the value.
pub(crate) fn finite(offset: usize, value: f64, label: &str) -> Result<FiniteReal, FramingError> {
    FiniteReal::new(value)
        .ok_or_else(|| FramingError::structural(offset, format!("{label} is not finite")))
}

/// Reads one `f64` and admits it finite, refusing a non-finite value at the
/// value's first byte.
pub(crate) fn read_finite(
    reader: &mut BoundedReader<'_>,
    label: &str,
) -> Result<FiniteReal, FramingError> {
    let offset = reader.position();
    let value = reader.f64()?;
    finite(offset, value, label)
}

/// Converts archive vector components to the model vector type.
pub(crate) fn vector(value: [f64; 3]) -> Vector3 {
    Vector3::new(value[0], value[1], value[2])
}

/// Why a scaled archive coordinate has no finite millimetre value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unscaled {
    /// The archive value is not finite.
    NonFinite,
    /// The archive value is finite, and its product with the unit scale
    /// passes the range of an f64.
    Overflow,
}

impl Unscaled {
    /// The charge of the refusal `error`: `error` for a non-finite archive
    /// value, and `error` restated as a decoder bound for an overflow.
    pub(crate) fn charge<E: DecoderBound>(self, error: E) -> E {
        match self {
            Self::NonFinite => error,
            Self::Overflow => error.decoder_bound(),
        }
    }
}

/// A refusal that a decoder bound, and no broken rule, can cause.
pub(crate) trait DecoderBound {
    /// The refusal restated as a decoder bound.
    fn decoder_bound(self) -> Self;
}

/// Multiplies an archive coordinate by a unit scale and admits the product
/// when it is finite.
///
/// A `MillimeterScale` is finite and greater than zero, so a finite input
/// value fails only by overflow.
pub(crate) fn scaled_coordinate(
    value: f64,
    scale: MillimeterScale,
) -> Result<FiniteReal, Unscaled> {
    FiniteReal::new(value * scale.value()).ok_or(if value.is_finite() {
        Unscaled::Overflow
    } else {
        Unscaled::NonFinite
    })
}

/// Multiplies the three archive coordinates of a point by a unit scale and
/// admits the product when every coordinate is finite.
pub(crate) fn scaled_point(
    value: [f64; 3],
    scale: MillimeterScale,
) -> Result<FinitePoint3, Unscaled> {
    FinitePoint3::new(Point3::new(
        value[0] * scale.value(),
        value[1] * scale.value(),
        value[2] * scale.value(),
    ))
    .ok_or(if value.iter().all(|value| value.is_finite()) {
        Unscaled::Overflow
    } else {
        Unscaled::NonFinite
    })
}

/// Whether two vectors agree on every component within a tolerance.
pub(crate) fn close_vector(left: Vector3, right: Vector3, tolerance: f64) -> bool {
    (left.x - right.x).abs() <= tolerance
        && (left.y - right.y).abs() <= tolerance
        && (left.z - right.z).abs() <= tolerance
}

/// Reads a `width`-byte element count proven against the remaining window.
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

/// Frames the anonymous chunk at `offset` and reads its version. Returns the
/// body reader, the offset after the chunk, and the major and minor version.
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

#[cfg(test)]
mod tests;
