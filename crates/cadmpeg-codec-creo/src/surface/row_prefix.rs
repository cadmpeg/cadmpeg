// SPDX-License-Identifier: Apache-2.0
//! Compact-integer fields of `srf_array` row headers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::find_from as find;

use super::{BoundaryType, SurfaceKind, SurfaceRow};
use crate::psb;

const FRAME_END_LABELS: [&[u8]; 4] = [
    b"srf_array\0",
    b"crv_array\0",
    b"lo_array\0",
    b"qlt_array\0",
];

const ROW_CLOSE: u8 = 0xe3;

const POSITIONAL_HEADER_MAX: usize = 12;

const PACKED_FIELD_LEN: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowReading {
    Compact,
    /// The packed `c0..df XX YY` tier where it applies, then the compact
    /// reading. A packed `geom_id` applies only at a frame start or after an
    /// `e3`, where no one- or two-byte identifier ending at the same type byte
    /// starts.
    Packed,
}

/// A canonical packed `c0..df XX YY` field that ends at or before `limit`
/// and before the next frame label, and whose two value bytes start no
/// named-record header. Its value bytes are raw big-endian integer bits and
/// may equal `e3` (the compound-close token byte).
fn packed_field(payload: &[u8], offset: usize, limit: usize) -> Option<(u32, usize)> {
    matches!(payload.get(offset), Some(0xc0..=0xdf)).then_some(())?;
    let limit = limit.min(label_limit(payload, offset, PACKED_FIELD_LEN));
    let (value, end) = psb::canonical_packed_int(payload.get(..limit)?, offset)?;
    (offset.checked_add(1)?..end)
        .all(|at| super::named_record_length(payload, at).is_none())
        .then_some((value, end))
}

fn field_readings(
    payload: &[u8],
    offset: usize,
    limit: usize,
    reading: RowReading,
) -> impl Iterator<Item = (u32, usize)> {
    let packed = match reading {
        RowReading::Packed => packed_field(payload, offset, limit),
        RowReading::Compact => None,
    };
    packed.into_iter().chain(psb::compact_int(payload, offset))
}

fn row_field(
    payload: &[u8],
    offset: usize,
    limit: usize,
    reading: RowReading,
) -> Option<(u32, usize)> {
    field_readings(payload, offset, limit, reading).next()
}

pub(super) fn named_row_field(
    payload: &[u8],
    offset: usize,
    end: usize,
    reading: RowReading,
) -> Option<u32> {
    row_field(payload, offset, end, reading).map(|(value, _)| value)
}

pub(crate) fn named_row_identifier(
    payload: &[u8],
    offset: usize,
    packed: bool,
) -> Option<(u32, usize)> {
    packed
        .then(|| packed_field(payload, offset, payload.len()))
        .flatten()
        .or_else(|| psb::reference_id(payload, offset).ok())
}

fn label_limit(payload: &[u8], from: usize, span: usize) -> usize {
    let mut limit = payload.len();
    for label in FRAME_END_LABELS {
        let window_end = match from
            .checked_add(span)
            .and_then(|end| end.checked_add(label.len()))
        {
            Some(end) => payload.len().min(end),
            None => payload.len(),
        };
        if let Some(found) = payload
            .get(from..window_end)
            .and_then(|window| find(window, label, 0))
            .and_then(|at| from.checked_add(at))
        {
            limit = limit.min(found);
        }
    }
    limit
}

pub(super) fn frame_label_offsets(payload: &[u8]) -> Vec<usize> {
    let mut offsets = Vec::new();
    for label in FRAME_END_LABELS {
        let mut search = 0_usize;
        while let Some(at) = find(payload, label, search) {
            offsets.push(at);
            let Some(next) = at.checked_add(label.len()) else {
                break;
            };
            search = next;
        }
    }
    offsets.sort_unstable();
    offsets
}

#[derive(Debug, Clone, Copy)]
pub(super) struct RowPrefix {
    pub(super) feature_id: u32,
    pub(super) reversed: bool,
    pub(super) boundary_type: BoundaryType,
    pub(super) next_surface: u32,
    pub(super) end: usize,
}

pub(super) fn row_prefix(
    payload: &[u8],
    type_offset: usize,
    limit: usize,
    reading: RowReading,
) -> Option<RowPrefix> {
    let start = type_offset.checked_add(1_usize)?;
    field_readings(payload, start, limit, reading).find_map(|(feature_id, pos)| {
        let orientation = *payload.get(pos)?;
        matches!(orientation, 0x01 | 0xf6).then_some(())?;
        let boundary_type = BoundaryType::from_byte(*payload.get(pos.checked_add(1_usize)?)?)?;
        let (next_surface, end) = row_field(payload, pos.checked_add(2_usize)?, limit, reading)?;
        Some(RowPrefix {
            feature_id,
            reversed: orientation == 0xf6,
            boundary_type,
            next_surface,
            end,
        })
    })
}

pub(super) fn packed_id_ending_at(
    payload: &[u8],
    type_offset: usize,
    lower: usize,
) -> Option<(u32, usize)> {
    let start = type_offset
        .checked_sub(PACKED_FIELD_LEN)
        .filter(|start| *start >= lower)?;
    packed_field(payload, start, type_offset)
        .filter(|(_, end)| *end == type_offset)
        .map(|(value, _)| (value, start))
}

/// Whether an identifier starts where a row can: at the start of its frame, or
/// after a compound close.
pub(super) fn id_anchored(payload: &[u8], offset: usize, frame_start: Option<usize>) -> bool {
    frame_start == Some(offset)
        || offset.checked_sub(1).and_then(|before| payload.get(before)) == Some(&ROW_CLOSE)
}

pub(crate) fn positional_body_start(payload: &[u8], row: &SurfaceRow) -> Option<usize> {
    let limit = label_limit(payload, row.offset, POSITIONAL_HEADER_MAX);
    let (_, after_id) = row_field(payload, row.offset, limit, RowReading::Packed)?;
    (payload
        .get(after_id)
        .and_then(|byte| SurfaceKind::from_byte(*byte))
        == Some(row.kind))
    .then_some(())?;
    [RowReading::Packed, RowReading::Compact]
        .into_iter()
        .filter_map(|reading| row_prefix(payload, after_id, limit, reading))
        .find(|prefix| {
            prefix.feature_id == row.feature_id && prefix.next_surface == row.next_surface
        })
        .map(|prefix| prefix.end)
}
