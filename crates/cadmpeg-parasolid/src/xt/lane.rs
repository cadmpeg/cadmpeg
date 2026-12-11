// SPDX-License-Identifier: Apache-2.0
//! Counted-lane extents of the unframed Parasolid scan.
//!
//! A stream stores counted value lanes at offsets that carry no reference from
//! a descriptor: type-127 and type-128 arrays, the type-45 control-value node
//! after a type-125 surface payload, and the type-135 curve payload. The
//! scanners read one lane at a time; [`counted_lane_extents`] lists every lane
//! an unframed scan admits so a caller can exclude bytes that a record family
//! owns.

use std::ops::Range;

use cadmpeg_core::decode::View;

use crate::pointer;
use crate::xmt::NonNullXmt;

/// The raw values of a counted array record.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ArrayValues<'a> {
    /// Type-127 values, two bytes each.
    U16(&'a [u8]),
    /// Type-128 values, eight bytes each.
    F64(&'a [u8]),
}

impl ArrayValues<'_> {
    /// Every retained type-127 value.
    #[must_use]
    pub(crate) fn u16_values(&self) -> Option<Vec<u16>> {
        let ArrayValues::U16(raw) = self else {
            return None;
        };
        self.u16_prefix(raw.len() / 2)
    }

    /// Every retained type-128 value.
    #[must_use]
    pub(crate) fn f64_values(&self) -> Option<Vec<f64>> {
        let ArrayValues::F64(raw) = self else {
            return None;
        };
        self.f64_prefix(raw.len() / 8)
    }

    /// The first `count` type-127 values.
    #[must_use]
    pub(crate) fn u16_prefix(&self, count: usize) -> Option<Vec<u16>> {
        let ArrayValues::U16(raw) = self else {
            return None;
        };
        let raw = count.checked_mul(2).and_then(|end| raw.get(..end))?;

        let mut values = Vec::new();
        for bytes in raw.chunks_exact(2) {
            values.push(View::u16_be_at(bytes, 0)?);
        }
        Some(values)
    }

    /// The first `count` type-128 values.
    #[must_use]
    pub(crate) fn f64_prefix(&self, count: usize) -> Option<Vec<f64>> {
        let ArrayValues::F64(raw) = self else {
            return None;
        };
        let raw = count.checked_mul(8).and_then(|end| raw.get(..end))?;

        let mut values = Vec::new();
        for bytes in raw.chunks_exact(8) {
            values.push(View::f64_be_at(bytes, 0)?);
        }
        Some(values)
    }
}

/// One complete counted array record.
#[derive(Debug, Clone)]
pub(crate) struct ArrayRecord<'a> {
    /// Stream-local identity of the array.
    pub(crate) reference: u32,
    /// The array values.
    pub(crate) values: ArrayValues<'a>,
    /// The record from its type to its last value.
    pub(crate) extent: Range<usize>,
}

/// One complete control-value payload of a counted lane.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Payload<'a> {
    /// The retained control values, eight bytes each.
    pub(crate) raw: &'a [u8],
    /// The identity of the type-45 node that holds the values.
    pub(crate) vertices: u32,
}

impl Payload<'_> {
    /// The number of control values.
    #[must_use]
    pub(crate) fn value_count(self) -> usize {
        self.raw.len() / 8
    }

    /// The control value at `index`.
    #[must_use]
    pub(crate) fn value_at(self, index: usize) -> Option<f64> {
        View::f64_be_at(self.raw, index.checked_mul(8)?)
    }

    /// Every control value.
    #[must_use]
    pub(crate) fn values(self) -> Option<Vec<f64>> {
        (0..self.value_count())
            .map(|index| self.value_at(index))
            .collect()
    }
}

/// The extents of the counted lanes the unframed scan reads: each type-127
/// and type-128 array from its type, and each type-45 lane after a type-125
/// or type-135 node from its count.
#[must_use]
pub(crate) fn counted_lane_extents(bytes: &[u8]) -> Vec<Range<usize>> {
    (0..bytes.len())
        .filter_map(|pos| {
            array_record_at(bytes, pos)
                .map(|record| record.extent)
                .or_else(|| surface_payload_at(bytes, pos).map(|(_, _, lanes)| lanes))
                .or_else(|| inline_vertex_payload_at(bytes, pos).map(|(_, _, lanes)| lanes))
                .or_else(|| curve_payload_at(bytes, pos).map(|(_, _, lanes)| lanes))
        })
        .collect()
}

/// The counted array record that starts at `pos`, when one does.
#[must_use]
pub(crate) fn array_record_at(bytes: &[u8], pos: usize) -> Option<ArrayRecord<'_>> {
    let tag = *bytes.get(pos + 1)?;
    let width = match bytes.get(pos..pos + 2)? {
        [0, 127] => 2,
        [0, 128] => 8,
        _ => return None,
    };
    let escape = usize::from(bytes.get(pos + 2) == Some(&0xff));
    let count = usize::try_from(View::u32_be_at(bytes, pos + 2 + escape)?).ok()?;
    (count > 0).then_some(())?;
    let (reference, reference_len) = xmt_at(bytes, pos + 6 + escape)?;
    NonNullXmt::try_from(reference).ok()?;
    let data = pos + 6 + escape + reference_len;
    let end = data.checked_add(count.checked_mul(width)?)?;
    let raw = bytes.get(data..end)?;
    let values = if tag == 127 {
        ArrayValues::U16(raw)
    } else {
        finite_f64_bytes(raw)?;
        ArrayValues::F64(raw)
    };
    Some(ArrayRecord {
        reference,
        values,
        extent: pos..end,
    })
}

/// The type-125 surface payload that starts at `pos`, with the extent of its
/// counted lane.
#[must_use]
pub(crate) fn surface_payload_at(
    bytes: &[u8],
    pos: usize,
) -> Option<(u32, Payload<'_>, Range<usize>)> {
    (bytes.get(pos..pos + 2) == Some(&[0, 125])).then_some(())?;
    let escape = usize::from(bytes.get(pos + 2) == Some(&0xff));
    let (xmt, xmt_len) = xmt_at(bytes, pos + 2 + escape)?;
    NonNullXmt::try_from(xmt).ok()?;
    let shift = escape + xmt_len - 2;
    let count_escape = usize::from(bytes.get(pos + 91 + shift) == Some(&0xff));
    let count_at = pos + 91 + shift + count_escape;
    let nested_same_record = (pos + 2..count_at).any(|candidate| {
        if bytes.get(candidate..candidate + 2) != Some(&[0, 125]) {
            return false;
        }
        let escape = usize::from(bytes.get(candidate + 2) == Some(&0xff));
        xmt_at(bytes, candidate + 2 + escape).is_some_and(|(candidate_xmt, _)| candidate_xmt == xmt)
    });
    (!nested_same_record).then_some(())?;
    let count = usize::try_from(View::u32_be_at(bytes, count_at)?).ok()?;
    (count > 0).then_some(())?;
    let (vertices, first_len) = xmt_at(bytes, count_at + 4)?;
    let data = count_at + 4 + first_len;
    let end = data.checked_add(count.checked_mul(8)?)?;
    let raw = bytes.get(data..end)?;
    finite_f64_bytes(raw)?;
    Some((xmt, Payload { raw, vertices }, count_at..end))
}

/// A `BSPLINE_VERTICES` node written directly after its surface descriptor:
/// a type-45 tag, a big-endian value count, the vertex identity, and the
/// control values.
#[must_use]
pub(crate) fn inline_vertex_payload_at(
    bytes: &[u8],
    pos: usize,
) -> Option<(u32, Payload<'_>, Range<usize>)> {
    (bytes.get(pos..pos + 2) == Some(&[0, 45])).then_some(())?;
    let escape = usize::from(bytes.get(pos + 2) == Some(&0xff));
    let count = usize::try_from(View::u32_be_at(bytes, pos + 2 + escape)?).ok()?;
    (count > 0).then_some(())?;
    let (vertices, len) = xmt_at(bytes, pos + 6 + escape)?;
    NonNullXmt::try_from(vertices).ok()?;
    let data = pos + 6 + escape + len;
    let end = data.checked_add(count.checked_mul(8)?)?;
    let raw = bytes.get(data..end)?;
    finite_f64_bytes(raw)?;
    Some((vertices, Payload { raw, vertices }, pos..end))
}

/// The type-135 curve payload that starts at `pos`, with the extent of its
/// counted lane.
#[must_use]
pub(crate) fn curve_payload_at(
    bytes: &[u8],
    pos: usize,
) -> Option<(u32, Payload<'_>, Range<usize>)> {
    (bytes.get(pos..pos + 2) == Some(&[0, 135])).then_some(())?;
    let escape = usize::from(bytes.get(pos + 2) == Some(&0xff));
    let (xmt, xmt_len) = xmt_at(bytes, pos + 2 + escape)?;
    NonNullXmt::try_from(xmt).ok()?;
    let shift = escape + xmt_len - 2;
    let count_escape = usize::from(bytes.get(pos + 9 + shift) == Some(&0xff));
    let count_at = pos + 9 + shift + count_escape;
    let count = usize::try_from(View::u32_be_at(bytes, count_at)?).ok()?;
    (count > 0).then_some(())?;
    let (vertices, control_ref_len) = xmt_at(bytes, count_at + 4)?;
    let data = count_at + 4 + control_ref_len;
    let end = data.checked_add(count.checked_mul(8)?)?;
    let raw = bytes.get(data..end)?;
    finite_f64_bytes(raw)?;
    Some((xmt, Payload { raw, vertices }, count_at..end))
}

/// Read the encoded XMT at `at` and its full width: `2` or `4` bytes.
fn xmt_at(bytes: &[u8], at: usize) -> Option<(u32, usize)> {
    let mut end = at;
    let value = pointer::read_at(bytes, &mut end)?;
    Some((value, end.checked_sub(at)?))
}

/// Whether `raw` is a whole number of finite big-endian `f64` values.
#[must_use]
pub(crate) fn finite_f64_bytes(raw: &[u8]) -> Option<()> {
    if !raw.len().is_multiple_of(8) {
        return None;
    }
    for index in 0..raw.len() / 8 {
        if View::f64_be_at(raw, index * 8).is_none_or(|value| !value.is_finite()) {
            return None;
        }
    }
    Some(())
}
