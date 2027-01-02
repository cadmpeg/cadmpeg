// SPDX-License-Identifier: Apache-2.0
//! Trim packets: the byte reader, checked handle partitions, and primitive expansion.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::sync::{Arc, OnceLock};

use cadmpeg_core::bytes::take_at;

use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::tessellation::{fan_indices, strip_indices, StripSwap};

use crate::points::parse_count;

/// One trim record.
#[derive(Debug, Clone, PartialEq)]
pub struct TrimRecord {
    /// The handles and their partition.
    pub packet: TrimPacket,
    /// The stored unit vector of the record.
    pub frame_vector: Option<FiniteVector<3>>,
}

/// The record kinds.
pub const TRIM_KINDS: std::ops::RangeInclusive<u8> = 0x40..=0x4f;
const DISPLAY_BLOCKS: u8 = 0x07;

// resource-cap: MAX_TRIM_ITEMS_PER_INPUT_BYTE = 4
const MAX_TRIM_ITEMS_PER_INPUT_BYTE: usize = 16;

// A unit vector is stored as three binary32 values. Rounding a unit
// direction to binary32 changes its squared norm by less than 2.1e-7; this
// bound leaves room for binary32 arithmetic used by a writer without
// admitting a materially non-unit frame.
const FRAME_VECTOR_NORM2_TOLERANCE: f64 = 1.0e-6;

/// The handles of a trim record and their partition into primitives.
#[derive(Debug, Clone)]
pub struct TrimPacket {
    inner: Arc<TrimPacketData>,
}

#[derive(Debug)]
struct TrimPacketData {
    independent_count: usize,
    strip_lengths: Vec<usize>,
    fan_lengths: Vec<usize>,
    handles: Vec<u32>,
    triangles: OnceLock<Vec<[u32; 3]>>,
}

impl PartialEq for TrimPacket {
    fn eq(&self, other: &Self) -> bool {
        self.inner.independent_count == other.inner.independent_count
            && self.inner.strip_lengths == other.inner.strip_lengths
            && self.inner.fan_lengths == other.inner.fan_lengths
            && self.inner.handles == other.inner.handles
    }
}

impl TrimPacket {
    /// A packet whose partition accounts for every handle.
    pub fn from_lanes(
        independent_count: usize,
        strip_lengths: Vec<usize>,
        fan_lengths: Vec<usize>,
        handles: Vec<u32>,
    ) -> Option<Self> {
        let expected = independent_count.checked_mul(3).and_then(|count| {
            strip_lengths
                .iter()
                .chain(&fan_lengths)
                .try_fold(count, |count, length| count.checked_add(*length))
        });
        (expected == Some(handles.len())).then(|| Self {
            inner: Arc::new(TrimPacketData {
                independent_count,
                strip_lengths,
                fan_lengths,
                handles,
                triangles: OnceLock::new(),
            }),
        })
    }

    /// The handles in stream order.
    pub fn handles(&self) -> &[u32] {
        &self.inner.handles
    }

    /// Number of independent triangles.
    pub fn independent_count(&self) -> usize {
        self.inner.independent_count
    }

    /// Corners of each strip.
    pub fn strip_lengths(&self) -> &[usize] {
        &self.inner.strip_lengths
    }

    /// Corners of each fan.
    pub fn fan_lengths(&self) -> &[usize] {
        &self.inner.fan_lengths
    }

    /// The triangles of the independent, strip and fan primitives.
    pub fn triangles(&self) -> &[[u32; 3]] {
        self.inner.triangles.get_or_init(|| self.expand_triangles())
    }

    /// Consumes the packet and returns its triangles without cloning when this
    /// handle uniquely owns the packet.
    pub fn into_triangles(self) -> Vec<[u32; 3]> {
        match Arc::try_unwrap(self.inner) {
            Ok(data) => {
                let TrimPacketData {
                    independent_count,
                    strip_lengths,
                    fan_lengths,
                    handles,
                    triangles,
                } = data;
                triangles.into_inner().unwrap_or_else(|| {
                    expand_lanes(independent_count, &strip_lengths, &fan_lengths, &handles)
                })
            }
            Err(shared) => shared
                .triangles
                .get_or_init(|| expand_packet_triangles(&shared))
                .clone(),
        }
    }

    fn expand_triangles(&self) -> Vec<[u32; 3]> {
        expand_packet_triangles(&self.inner)
    }
}

fn expand_packet_triangles(data: &TrimPacketData) -> Vec<[u32; 3]> {
    expand_lanes(
        data.independent_count,
        &data.strip_lengths,
        &data.fan_lengths,
        &data.handles,
    )
}

fn expand_lanes(
    independent_count: usize,
    strip_lengths: &[usize],
    fan_lengths: &[usize],
    handles: &[u32],
) -> Vec<[u32; 3]> {
    let mut triangles = Vec::new();
    let Some(split) = independent_count.checked_mul(3) else {
        return triangles;
    };
    let (independent, mut remaining) = handles.split_at(split);
    for triple in independent.chunks_exact(3) {
        triangles.push([triple[0], triple[1], triple[2]]);
    }
    for &length in strip_lengths {
        let (strip, tail) = remaining.split_at(length);
        remaining = tail;
        triangles.extend(strip_indices(strip.iter().copied(), StripSwap::Leading));
    }
    for &length in fan_lengths {
        let (fan, tail) = remaining.split_at(length);
        remaining = tail;
        triangles.extend(fan_indices(fan.iter().copied()));
    }
    triangles
}

/// The big-endian handle of `width` bytes at `position`.
pub fn read_handle(bytes: &[u8], position: usize, width: usize) -> Option<u32> {
    match width {
        1 => bytes.get(position).copied().map(u32::from),
        2 => View::u16_be_at(bytes, position).map(u32::from),
        3 => View::u24_be_at(bytes, position),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum TrimLengthLane {
    Encoded {
        start: usize,
        count: usize,
        wide_u16be: bool,
    },
    PackedTwoStrip,
}

/// Where the parts of one record are.
#[derive(Debug, Clone, PartialEq)]
pub struct TrimRecordLayout {
    independent_count: usize,
    strip_count: usize,
    lane: TrimLengthLane,
    frame_vector: Option<FiniteVector<3>>,
    /// Offset of the handle lane.
    pub handle_offset: usize,
    /// Number of handles.
    pub handle_count: usize,
    /// Offset after the record.
    pub end: usize,
}

fn read_trim_length(bytes: &[u8], position: &mut usize, wide_u16be: bool) -> Option<usize> {
    if wide_u16be {
        let value = View::u16_be_at(bytes, *position)?;
        *position = position.checked_add(2)?;
        Some(usize::from(value))
    } else {
        parse_count(bytes, position)
    }
}

/// The checked layout of the record at `start`.
pub fn trim_record_layout(
    bytes: &[u8],
    start: usize,
    width: usize,
    wide_u16be: bool,
    budget: &WorkBudget,
) -> Option<TrimRecordLayout> {
    if (wide_u16be && width != 2) || !budget.charge() {
        return None;
    }
    if bytes.get(start) != Some(&0x01) {
        return None;
    }
    let kind = *bytes.get(start.checked_add(1)?)?;
    if !TRIM_KINDS.contains(&kind) {
        return None;
    }
    let mask = kind & 0x0f;
    let mut position = start.checked_add(2)?;
    let a = if mask & 1 != 0 {
        parse_count(bytes, &mut position)?
    } else {
        0
    };
    let b_start = position;
    let b = if mask & 2 != 0 {
        parse_count(bytes, &mut position)?
    } else {
        0
    };
    let c = if mask & 4 != 0 {
        parse_count(bytes, &mut position)?
    } else {
        0
    };
    if bytes.get(position) != Some(&0xff) {
        return None;
    }
    position = position.checked_add(1)?;
    let handle_count = usize::try_from(View::u32_le_at(bytes, position)?).ok()?;
    position = position.checked_add(4)?;
    if (handle_count == 0) != (mask & DISPLAY_BLOCKS == 0) {
        return None;
    }
    let frame_vector = if mask & 8 != 0 {
        let components = [
            f64::from(View::f32_le_at(bytes, position)?),
            f64::from(View::f32_le_at(bytes, position.checked_add(4)?)?),
            f64::from(View::f32_le_at(bytes, position.checked_add(8)?)?),
        ];
        position = position.checked_add(12)?;
        let norm2 = components.iter().map(|value| value * value).sum::<f64>();
        let components = FiniteVector::new(components)?;
        if (norm2 - 1.0).abs() >= FRAME_VECTOR_NORM2_TOLERANCE {
            return None;
        }
        Some(components)
    } else {
        None
    };

    // A two-strip packet stores K0 and K1 as two raw bytes before the H lane
    // when both strip lengths fit in a single byte and sum to `handle_count`.
    // Larger two-strip packets use standard `parse_count` (`0xff` + u32 LE)
    // length encoding and fall through to `TrimLengthLane::Encoded`.
    let packed_two_strip_lengths = kind == 0x42
        && b == 2
        && bytes.get(b_start).is_some_and(|encoded| *encoded == 2)
        && handle_count <= usize::from(u8::MAX) * 2
        && bytes
            .get(position..position.checked_add(2)?)
            .is_some_and(|packed| {
                usize::from(packed[0]).checked_add(usize::from(packed[1])) == Some(handle_count)
            });
    let primitive_count = b.checked_add(c)?;
    if !packed_two_strip_lengths && primitive_count > bytes.get(position..).map_or(0, <[u8]>::len) {
        return None;
    }
    let lengths_start = position;
    if !packed_two_strip_lengths {
        let mut expected_handles = 3usize.checked_mul(a)?;
        for _ in 0..primitive_count {
            if !budget.charge() {
                return None;
            }
            let length = read_trim_length(bytes, &mut position, wide_u16be)?;
            expected_handles = expected_handles.checked_add(length)?;
        }
        if expected_handles != handle_count {
            return None;
        }
    }
    let handle_offset = position;
    let byte_count = if packed_two_strip_lengths {
        2usize.checked_add(handle_count.checked_mul(width)?)?
    } else {
        handle_count.checked_mul(width)?
    };
    let end = handle_offset.checked_add(byte_count)?;
    bytes.get(handle_offset..end)?;
    let lane = if packed_two_strip_lengths {
        TrimLengthLane::PackedTwoStrip
    } else {
        TrimLengthLane::Encoded {
            start: lengths_start,
            count: primitive_count,
            wide_u16be,
        }
    };
    Some(TrimRecordLayout {
        independent_count: a,
        strip_count: b,
        lane,
        frame_vector,
        handle_offset,
        handle_count,
        end,
    })
}

/// The record at `start` and the offset after it.
pub fn trim_record(
    bytes: &[u8],
    start: usize,
    width: usize,
    wide_u16be: bool,
    budget: &WorkBudget,
) -> Option<(TrimRecord, usize)> {
    let (record, end, _) = trim_record_with_encoding(bytes, start, width, wide_u16be, budget)?;
    Some((record, end))
}

fn trim_record_with_encoding(
    bytes: &[u8],
    start: usize,
    width: usize,
    wide_u16be: bool,
    budget: &WorkBudget,
) -> Option<(TrimRecord, usize, bool)> {
    let layout = trim_record_layout(bytes, start, width, wide_u16be, budget)?;
    if !budget.charge_by(layout.handle_count) {
        return None;
    }
    let mut position = layout.handle_offset;
    let mut has_encoded_lengths = false;
    let lengths = match layout.lane {
        TrimLengthLane::Encoded {
            start,
            count,
            wide_u16be,
        } => {
            has_encoded_lengths = count > 0;
            let mut length_position = start;
            let mut lengths = Vec::new();
            for _ in 0..count {
                let length = read_trim_length(bytes, &mut length_position, wide_u16be)?;
                lengths.push(length);
            }
            lengths
        }
        TrimLengthLane::PackedTwoStrip => {
            let packed = take_at(bytes, &mut position, 2)?;
            let lengths = vec![usize::from(packed[0]), usize::from(packed[1])];
            if lengths.iter().sum::<usize>() != layout.handle_count {
                return None;
            }
            lengths
        }
    };
    let mut handles = Vec::new();
    for _ in 0..layout.handle_count {
        let handle = read_handle(bytes, position, width)?;
        handles.push(handle);
        position = position.checked_add(width)?;
    }

    let (strip_lengths, fan_lengths) = lengths.split_at_checked(layout.strip_count)?;
    let strip_lengths = strip_lengths.to_vec();
    let fan_lengths = fan_lengths.to_vec();
    let packet = TrimPacket::from_lanes(
        layout.independent_count,
        strip_lengths,
        fan_lengths,
        handles,
    )?;
    let record = TrimRecord {
        packet,
        frame_vector: layout.frame_vector,
    };
    Some((record, layout.end, has_encoded_lengths))
}

/// The work allowance of a packet chain in `bytes` bytes.
pub fn chain_budget(bytes: usize) -> WorkBudget {
    WorkBudget::new(
        bytes
            .checked_mul(MAX_TRIM_ITEMS_PER_INPUT_BYTE)
            .unwrap_or(bytes),
    )
}

/// Bytes of a handle into a table of `entries` rows.
pub const fn handle_width(entries: usize) -> usize {
    match entries {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        _ => 3,
    }
}

/// `count` records from `start`, in the one length encoding that reads them all.
pub fn trim_sequence(
    bytes: &[u8],
    start: usize,
    count: usize,
    entries: usize,
    budget: &WorkBudget,
) -> Option<(Vec<TrimRecord>, usize)> {
    let width = handle_width(entries);
    let read = |wide_u16be| {
        let mut records = Vec::new();
        let mut position = start;
        let mut has_encoded_lengths = false;
        for _ in 0..count {
            let (record, end, encoded) =
                trim_record_with_encoding(bytes, position, width, wide_u16be, budget)?;
            has_encoded_lengths |= encoded;
            let selects_rows = record
                .packet
                .handles()
                .iter()
                .all(|handle| usize::try_from(*handle).is_ok_and(|handle| handle < entries));
            if !selects_rows {
                return None;
            }
            records.push(record);
            position = end;
        }
        Some((records, position, has_encoded_lengths))
    };
    match read(false) {
        Some((packets, end, false)) => Some((packets, end)),
        counted => {
            let wide = if width == 2 { read(true) } else { None };
            match (counted, wide) {
                (Some((counted, c_end, _)), Some((wide, w_end, _)))
                    if counted == wide && c_end == w_end =>
                {
                    Some((counted, c_end))
                }
                (Some((packets, end, _)), None) | (None, Some((packets, end, _))) => {
                    Some((packets, end))
                }
                (Some(_), Some(_)) | (None, None) => None,
            }
        }
    }
}

#[cfg(test)]
mod admission_tests {
    use super::{chain_budget, trim_record, trim_record_layout};

    #[test]
    fn false_trim_partition_is_rejected() {
        let mut bytes = vec![0x01, 0x43, 0, 64, 0xff, 1, 0, 0, 0];
        bytes.extend_from_slice(&[0; 64]);
        assert!(trim_record_layout(&bytes, 0, 2, false, &chain_budget(bytes.len())).is_none());
    }

    #[test]
    fn truncated_trim_handles_are_rejected() {
        let bytes = [0x01, 0x43, 0, 1, 0xff, 3, 0, 0, 0, 3, 0, 1];
        assert!(trim_record_layout(&bytes, 0, 2, false, &chain_budget(bytes.len())).is_none());
    }

    #[test]
    fn two_strip_trim_record_accepts_extended_parse_count_lengths_at_width_three() {
        let first_len = 260usize;
        let second_len = 262usize;
        let handle_count = first_len + second_len;
        let mut bytes = vec![0x01, 0x42, 0x02, 0xff];
        bytes.extend_from_slice(&(u32::try_from(handle_count).expect("fits u32")).to_le_bytes());
        bytes.push(0xff);
        bytes.extend_from_slice(&(u32::try_from(first_len).expect("fits u32")).to_le_bytes());
        bytes.push(0xff);
        bytes.extend_from_slice(&(u32::try_from(second_len).expect("fits u32")).to_le_bytes());
        for handle in 0..handle_count {
            let h = u32::try_from(handle).expect("fits u32");
            bytes.extend_from_slice(&[
                u8::try_from((h >> 16) & 0xff).expect("byte"),
                u8::try_from((h >> 8) & 0xff).expect("byte"),
                u8::try_from(h & 0xff).expect("byte"),
            ]);
        }
        let (record, end) = trim_record(&bytes, 0, 3, false, &chain_budget(bytes.len()))
            .expect("extended parse_count two-strip record at width 3");
        assert_eq!(record.packet.handles().len(), handle_count);
        assert_eq!(end, bytes.len());
        assert_eq!(
            record.packet.triangles().len(),
            (first_len - 2) + (second_len - 2)
        );
    }

    #[test]
    fn trim_sequence_handles_width_two_without_encoded_lengths() {
        use super::trim_sequence;

        // 1 independent triangle (kind 0x41) at width 2 (entries = 300): no encoded lengths.
        let bytes = [0x01, 0x41, 1, 0xff, 3, 0, 0, 0, 0, 1, 0, 2, 0, 3];
        let (records, end) = trim_sequence(&bytes, 0, 1, 300, &chain_budget(bytes.len()))
            .expect("independent triangle at width 2");
        assert_eq!(records.len(), 1);
        assert_eq!(end, bytes.len());
    }
}

#[cfg(test)]
mod tests {
    use super::TrimPacket;

    #[test]
    fn packet_rejects_overflow_and_incomplete_partitions() {
        assert!(TrimPacket::from_lanes(usize::MAX, vec![], vec![], vec![]).is_none());
        assert!(TrimPacket::from_lanes(0, vec![usize::MAX], vec![1], vec![]).is_none());
        assert!(TrimPacket::from_lanes(1, vec![], vec![], vec![0, 1]).is_none());
        assert!(TrimPacket::from_lanes(0, vec![1], vec![], vec![0, 1]).is_none());
    }

    #[test]
    fn packet_preserves_independent_strip_and_fan_order() {
        let packet = TrimPacket::from_lanes(1, vec![4, 1], vec![4], (0..12).collect())
            .expect("complete trim handle partition");
        assert_eq!(
            packet.triangles().to_vec(),
            [[0, 1, 2], [3, 4, 5], [5, 4, 6], [8, 9, 10], [8, 10, 11]]
        );
    }
}
