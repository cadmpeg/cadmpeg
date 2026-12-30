// SPDX-License-Identifier: Apache-2.0
//! Counted-lane extents of the unframed Parasolid scan.
//!
//! A stream stores counted value lanes at offsets that carry no reference from
//! a descriptor: type-127 and type-128 arrays, the type-45 control-value node
//! after a type-125 surface payload, and the type-135 curve payload. The
//! scanners read one lane at a time; [`counted_lane_extents`] lists every lane
//! an unframed scan admits so a caller can exclude bytes that a record family
//! owns.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use cadmpeg_core::decode::View;

use crate::xmt::NonNullXmt;
use crate::xt::framing::read_xmt_width as xmt_at;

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
        self.u16_prefix(raw.chunks_exact(2).len())
    }

    /// Every retained type-128 value.
    #[must_use]
    pub(crate) fn f64_values(&self) -> Option<Vec<f64>> {
        let ArrayValues::F64(raw) = self else {
            return None;
        };
        self.f64_prefix(raw.chunks_exact(8).len())
    }

    /// The first `count` type-127 values.
    #[must_use]
    pub(crate) fn u16_prefix(&self, count: usize) -> Option<Vec<u16>> {
        let ArrayValues::U16(raw) = self else {
            return None;
        };
        read_prefix(raw, count, 2, View::u16_be_at)
    }

    /// The first `count` type-128 values.
    #[must_use]
    pub(crate) fn f64_prefix(&self, count: usize) -> Option<Vec<f64>> {
        let ArrayValues::F64(raw) = self else {
            return None;
        };
        read_prefix(raw, count, 8, View::f64_be_at)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ArrayHeader {
    pub(crate) reference: u32,
    pub(crate) count: usize,
    pub(crate) data: usize,
    pub(crate) end: usize,
}

/// Parses a counted binary array header (`[0x00, tag]`, optional `0xff`
/// escape, big-endian `u32` count, and variable-width non-null XMT identity),
/// checking `count > 0`, byte bounds, and finite values for 8-byte lanes.
#[must_use]
pub(crate) fn array_header_at(
    bytes: &[u8],
    pos: usize,
    tag: u8,
    stride: usize,
) -> Option<ArrayHeader> {
    use crate::layout::bspline_vertices_header as arr_hdr;

    let tag_end = pos.checked_add(2)?;
    (bytes.get(pos..tag_end) == Some(&[0, tag])).then_some(())?;
    let body = tag_end.checked_add(usize::from(bytes.get(tag_end) == Some(&0xff)))?;
    let count = usize::try_from(View::u32_be_at(bytes, body.checked_add(arr_hdr::COUNT)?)?).ok()?;
    (count > 0).then_some(())?;
    let xmt_start = body.checked_add(arr_hdr::XMT)?;
    let (reference, len) = xmt_at(bytes, xmt_start)?;
    NonNullXmt::try_from(reference).ok()?;
    let data = xmt_start.checked_add(len)?;
    let end = data.checked_add(count.checked_mul(stride)?)?;
    let raw = bytes.get(data..end)?;
    if stride == 8 {
        finite_f64_bytes(raw)?;
    }
    Some(ArrayHeader {
        reference,
        count,
        data,
        end,
    })
}

pub(crate) fn read_prefix<T>(
    raw: &[u8],
    count: usize,
    stride: usize,
    read: fn(&[u8], usize) -> Option<T>,
) -> Option<Vec<T>> {
    let raw = count.checked_mul(stride).and_then(|end| raw.get(..end))?;
    raw.chunks_exact(stride)
        .map(|bytes| read(bytes, 0))
        .collect()
}

#[derive(Debug, Clone)]
pub(crate) struct ArrayRecord<'a> {
    pub(crate) reference: u32,
    pub(crate) values: ArrayValues<'a>,
    pub(crate) extent: Range<usize>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Payload<'a> {
    pub(crate) raw: &'a [u8],
    /// The identity of the type-45 node that holds the values.
    pub(crate) vertices: u32,
}

impl Payload<'_> {
    #[must_use]
    pub(crate) fn value_count(self) -> usize {
        self.raw.chunks_exact(8).len()
    }

    #[must_use]
    pub(crate) fn value_at(self, index: usize) -> Option<f64> {
        View::f64_be_at(self.raw, index.checked_mul(8)?)
    }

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

#[must_use]
pub(crate) fn array_record_at(bytes: &[u8], pos: usize) -> Option<ArrayRecord<'_>> {
    let tag = *bytes.get(pos.checked_add(1)?)?;
    let width = match tag {
        127 => 2,
        128 => 8,
        _ => return None,
    };
    let header = array_header_at(bytes, pos, tag, width)?;
    let raw = bytes.get(header.data..header.end)?;
    let values = if tag == 127 {
        ArrayValues::U16(raw)
    } else {
        ArrayValues::F64(raw)
    };
    Some(ArrayRecord {
        reference: header.reference,
        values,
        extent: pos..header.end,
    })
}

/// The type-125 surface payload that starts at `pos`, with the extent of its
/// counted lane.
#[must_use]
pub(crate) fn surface_payload_at(
    bytes: &[u8],
    pos: usize,
) -> Option<(u32, Payload<'_>, Range<usize>)> {
    let (xmt, count_at) = counted_header(bytes, pos, 125, 91)?;
    let scan_start = pos.checked_add(2)?;
    let nested_same_record = (scan_start..count_at).any(|candidate| {
        let Some(cand_end) = candidate.checked_add(2) else {
            return false;
        };
        if bytes.get(candidate..cand_end) != Some(&[0, 125]) {
            return false;
        }
        let escape = usize::from(bytes.get(cand_end) == Some(&0xff));
        cand_end
            .checked_add(escape)
            .and_then(|at| xmt_at(bytes, at))
            .is_some_and(|(candidate_xmt, _)| candidate_xmt == xmt)
    });
    (!nested_same_record).then_some(())?;
    counted_payload(bytes, xmt, count_at)
}

/// A `BSPLINE_VERTICES` node written directly after its surface descriptor:
/// a type-45 tag, a big-endian value count, the vertex identity, and the
/// control values.
#[must_use]
pub(crate) fn inline_vertex_payload_at(
    bytes: &[u8],
    pos: usize,
) -> Option<(u32, Payload<'_>, Range<usize>)> {
    let header = array_header_at(bytes, pos, 45, 8)?;
    let raw = bytes.get(header.data..header.end)?;
    Some((
        header.reference,
        Payload {
            raw,
            vertices: header.reference,
        },
        pos..header.end,
    ))
}

/// The type-135 curve payload that starts at `pos`, with the extent of its
/// counted lane.
#[must_use]
pub(crate) fn curve_payload_at(
    bytes: &[u8],
    pos: usize,
) -> Option<(u32, Payload<'_>, Range<usize>)> {
    let (xmt, count_at) = counted_header(bytes, pos, 135, 9)?;
    counted_payload(bytes, xmt, count_at)
}

fn counted_header(bytes: &[u8], pos: usize, tag: u8, count_offset: usize) -> Option<(u32, usize)> {
    let tag_end = pos.checked_add(2)?;
    (bytes.get(pos..tag_end) == Some(&[0, tag])).then_some(())?;
    let escape = usize::from(bytes.get(tag_end) == Some(&0xff));
    let xmt_start = tag_end.checked_add(escape)?;
    let (xmt, xmt_len) = xmt_at(bytes, xmt_start)?;
    NonNullXmt::try_from(xmt).ok()?;
    let shift = escape.checked_add(xmt_len)?.checked_sub(2)?;
    let count_base = pos.checked_add(count_offset)?.checked_add(shift)?;
    let count_escape = usize::from(bytes.get(count_base) == Some(&0xff));
    Some((xmt, count_base.checked_add(count_escape)?))
}

fn counted_payload(
    bytes: &[u8],
    xmt: u32,
    count_at: usize,
) -> Option<(u32, Payload<'_>, Range<usize>)> {
    let count = usize::try_from(View::u32_be_at(bytes, count_at)?).ok()?;
    (count > 0).then_some(())?;
    let xmt_start = count_at.checked_add(4)?;
    let (vertices, len) = xmt_at(bytes, xmt_start)?;
    let data = xmt_start.checked_add(len)?;
    let end = data.checked_add(count.checked_mul(8)?)?;
    let raw = bytes.get(data..end)?;
    finite_f64_bytes(raw)?;
    Some((xmt, Payload { raw, vertices }, count_at..end))
}

/// Whether `raw` is a whole number of finite big-endian `f64` values.
#[must_use]
pub(crate) fn finite_f64_bytes(raw: &[u8]) -> Option<()> {
    if !raw.len().is_multiple_of(8) {
        return None;
    }
    for chunk in raw.chunks_exact(8) {
        if View::f64_be_at(chunk, 0).is_none_or(|value| !value.is_finite()) {
            return None;
        }
    }
    Some(())
}
