// SPDX-License-Identifier: Apache-2.0
//! Free-function byte readers shared across CATIA record families.
//!
//! Absolute-offset scalar and reference readers used by the per-family scan
//! loops: finite `f64` scalars, points, and vectors, returned as the IR's
//! finite types; 24-bit and compact integer decoders; persistent and
//! allocation reference tokens; and fixed-size finite `f64` array reads.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

/// Read `N` consecutive little-endian `f64` values, each finite.
pub(crate) fn read_f64_array<const N: usize>(data: &[u8], start: usize) -> Option<[FiniteReal; N]> {
    let mut values = [FiniteReal::ZERO; N];
    for (index, value) in values.iter_mut().enumerate() {
        *value = f64_le(data, start.checked_add(index.checked_mul(8)?)?)?;
    }
    Some(values)
}

/// Read one finite little-endian `f64`.
pub(crate) fn f64_le(bytes: &[u8], at: usize) -> Option<FiniteReal> {
    FiniteReal::new(View::f64_le_at(bytes, at)?)
}

/// Read three little-endian `f64` coordinates as a finite point.
pub(crate) fn f64_point(bytes: &[u8], at: usize) -> Option<FinitePoint3> {
    let [x, y, z] = View::f64s_le_at(bytes, at)?;
    FinitePoint3::new(Point3::new(x, y, z))
}

/// Read three little-endian `f64` components as a finite vector.
pub(crate) fn f64_vector(bytes: &[u8], at: usize) -> Option<FiniteVector3> {
    let [x, y, z] = View::f64s_le_at(bytes, at)?;
    FiniteVector3::new(Vector3::new(x, y, z))
}

/// Read the three little-endian `f64` components of a direction or a point that
/// omits its zeros. Bits 0, 1 and 2 of `omitted` name the omitted components,
/// and the other bits have no meaning here.
pub(crate) fn components_without_zeros(view: &mut View<'_>, omitted: u8) -> Option<[f64; 3]> {
    let mut values = [0.0; 3];
    for (axis, value) in values.iter_mut().enumerate() {
        let shift = u32::try_from(axis).ok()?;
        if omitted.checked_shr(shift)? & 1 == 0 {
            *value = view.f64_le()?;
        }
    }
    Some(values)
}

pub(crate) fn u32_le_24(bytes: &[u8], at: usize) -> Option<u32> {
    View::u24_le_at(bytes, at)
}

pub(crate) fn compact_int(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let mut view = View::over_retained(bytes);
    view.seek(*at)?;
    let value = compact_uint(&mut view)?;
    *at = view.position();
    Some(value)
}

/// Read the compact unsigned integer at `view`, advancing past it.
///
/// A lead byte with `lead % 4 == 1` encodes `(lead - 1) / 4` in one byte.
/// A nonzero lead with `lead % 4 == 0` encodes a `lead / 4`-byte
/// little-endian value (width at most four).
pub(crate) fn compact_uint(view: &mut View<'_>) -> Option<u32> {
    let mut next = *view;
    let lead = next.u8()?;
    let value = if lead % 4 == 1 {
        u32::from(lead.checked_sub(1)? / 4)
    } else if lead != 0 && lead % 4 == 0 {
        let width = usize::from(lead / 4);
        if width > 4 {
            return None;
        }
        let mut value = 0_u32;
        for shift in 0..width {
            let bits = u32::try_from(shift.checked_mul(8)?).ok()?;
            value |= u32::from(next.u8()?).checked_shl(bits)?;
        }
        value
    } else {
        return None;
    };
    *view = next;
    Some(value)
}

pub(crate) fn persistent_ref(bytes: &[u8], at: &mut usize) -> Option<u32> {
    if bytes.get(*at) == Some(&0x0a) {
        let value = u32::from(View::u16_le_at(bytes, at.checked_add(1)?)?);
        *at = at.checked_add(3)?;
        Some(value)
    } else {
        compact_int(bytes, at)
    }
}

/// Addressing form carried by one allocation reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AllocationReferenceEncoding {
    /// `4n+1`: backward framed-record distance.
    BackwardDistance,
    /// `4n+3`: zero-based ordinal in the immediately owned allocation.
    OwnedChild,
    /// `4w` followed by a `w`-byte little-endian value.
    WidthCoded,
    /// `4n+2`, excluding the tagged `0x06` and `0x0a` forms.
    Selector2,
    /// `06 <u8>`.
    TaggedU8,
    /// `0a <u16le>`.
    TaggedU16,
    /// `0e <u24le>`.
    TaggedU24,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct AllocationReference {
    pub(crate) value: u32,
    pub(crate) encoding: AllocationReferenceEncoding,
}

impl AllocationReference {
    /// The allocation address that this reference names in a record at `own`.
    pub(crate) fn target_address(self, own: u64) -> Option<u64> {
        let value = u64::from(self.value);
        match self.encoding {
            AllocationReferenceEncoding::BackwardDistance
            | AllocationReferenceEncoding::WidthCoded => {
                own.checked_sub(value).filter(|_| value != 0)
            }
            AllocationReferenceEncoding::OwnedChild
            | AllocationReferenceEncoding::TaggedU8
            | AllocationReferenceEncoding::TaggedU16
            | AllocationReferenceEncoding::TaggedU24 => own.checked_add(value)?.checked_add(1),
            AllocationReferenceEncoding::Selector2 => None,
        }
    }
}

pub(crate) fn allocation_reference(bytes: &[u8], at: &mut usize) -> Option<AllocationReference> {
    match *bytes.get(*at)? {
        0x06 => {
            let value = u32::from(*bytes.get(at.checked_add(1)?)?);
            *at = at.checked_add(2)?;
            Some(AllocationReference {
                value,
                encoding: AllocationReferenceEncoding::TaggedU8,
            })
        }
        0x0a => {
            let value = u32::from(View::u16_le_at(bytes, at.checked_add(1)?)?);
            *at = at.checked_add(3)?;
            Some(AllocationReference {
                value,
                encoding: AllocationReferenceEncoding::TaggedU16,
            })
        }
        byte if byte != 0 && matches!(byte % 4, 2 | 3) => {
            *at = at.checked_add(1)?;
            Some(AllocationReference {
                value: u32::from(byte >> 2),
                encoding: if byte % 4 == 3 {
                    AllocationReferenceEncoding::OwnedChild
                } else {
                    AllocationReferenceEncoding::Selector2
                },
            })
        }
        byte if byte % 4 == 1 => {
            let value = compact_int(bytes, at)?;
            Some(AllocationReference {
                value,
                encoding: AllocationReferenceEncoding::BackwardDistance,
            })
        }
        byte if byte != 0 => {
            let value = compact_int(bytes, at)?;
            Some(AllocationReference {
                value,
                encoding: AllocationReferenceEncoding::WidthCoded,
            })
        }
        _ => None,
    }
}

/// Read a complete lane of finite little-endian scalars.
pub(crate) fn finite_f64_lane(bytes: &[u8]) -> Option<Vec<FiniteReal>> {
    if !bytes.len().is_multiple_of(8) {
        return None;
    }
    let mut view = View::over_retained(bytes);
    let mut values = Vec::new();
    while !view.is_empty() {
        values.push(FiniteReal::new(view.f64_le()?)?);
    }
    Some(values)
}

pub(crate) fn parse_count(bytes: &[u8], position: &mut usize) -> Option<usize> {
    let first = *bytes.get(*position)?;
    *position = position.checked_add(1)?;
    if first != 0xff {
        return Some(usize::from(first));
    }
    let value = View::u32_le_at(bytes, *position)?;
    *position = position.checked_add(4)?;
    usize::try_from(value).ok()
}

/// A nonzero reference or element count: `08 <u8>`, `18 <u16le>`, or `80 + n`.
pub(crate) fn leading_count(data: &[u8]) -> Option<(usize, usize)> {
    let (count, at) = match *data.first()? {
        0x08 => (usize::from(*data.get(1)?), 2),
        0x18 => (usize::from(View::u16_le_at(data, 1)?), 3),
        lead => (usize::from(lead.checked_sub(0x80)?), 1),
    };
    (count != 0).then_some((count, at))
}

#[cfg(test)]
mod tests {
    use super::{
        allocation_reference, compact_uint, components_without_zeros, AllocationReferenceEncoding,
    };
    use cadmpeg_core::decode::View;

    #[test]
    fn compact_uint_matches_single_and_multi_byte_encodings() {
        let read = |bytes: &[u8]| {
            let mut view = View::over_retained(bytes);
            (compact_uint(&mut view), view.position())
        };
        assert_eq!(read(&[0x05]), (Some(1), 1));
        assert_eq!(read(&[0x08, 0x2a, 0x00]), (Some(42), 3));
        assert_eq!(read(&[0x14, 0x01, 0x00, 0x00, 0x00, 0x00]), (None, 0));
    }

    #[test]
    fn an_omitted_component_is_zero_and_takes_no_bytes() {
        let bytes = [1.5_f64, -2.0, 3.0].map(f64::to_le_bytes).concat();
        let read = |omitted| {
            let mut view = View::over_retained(&bytes);
            (
                components_without_zeros(&mut view, omitted),
                view.position(),
            )
        };
        assert_eq!(read(0), (Some([1.5, -2.0, 3.0]), 24));
        assert_eq!(read(0b010), (Some([1.5, 0.0, -2.0]), 16));
        assert_eq!(read(0b1000_0111), (Some([0.0; 3]), 0));
        let mut short = View::over_retained(&bytes[..12]);
        assert_eq!(components_without_zeros(&mut short, 0b100), None);
    }

    #[test]
    fn allocation_refs_strip_single_byte_dialect_bits() {
        for (token, expected) in [(0x03, 0), (0x0b, 2), (0x22, 8), (0x23, 8)] {
            let mut at = 0;
            assert_eq!(
                allocation_reference(&[token], &mut at).map(|reference| reference.value),
                Some(expected)
            );
            assert_eq!(at, 1);
        }
    }

    #[test]
    fn allocation_references_retain_addressing_forms() {
        for (token, value, encoding) in [
            (
                &[0x15][..],
                5,
                AllocationReferenceEncoding::BackwardDistance,
            ),
            (&[0x0b], 2, AllocationReferenceEncoding::OwnedChild),
            (&[0x04, 0xb0], 176, AllocationReferenceEncoding::WidthCoded),
            (&[0x06, 0x8b], 139, AllocationReferenceEncoding::TaggedU8),
            (
                &[0x0a, 0xc1, 0x01],
                449,
                AllocationReferenceEncoding::TaggedU16,
            ),
        ] {
            let mut at = 0;
            assert_eq!(
                allocation_reference(token, &mut at),
                Some(super::AllocationReference { value, encoding })
            );
            assert_eq!(at, token.len());
        }
    }
}
