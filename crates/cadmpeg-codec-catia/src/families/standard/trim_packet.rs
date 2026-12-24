//! Trim packets: the byte reader, checked handle partitions, and primitive expansion.

use std::sync::{Arc, OnceLock};

use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_ir::units::FiniteVector;

use crate::families::standard::point_run::parse_count;
use crate::families::standard::topology::TrimRecord;

/// The kind byte of a trim packet. Its low nibble is the block mask.
pub(crate) const TRIM_KINDS: std::ops::RangeInclusive<u8> = 0x40..=0x4f;
/// The mask bits of the triangle, strip, and fan blocks.
const DISPLAY_BLOCKS: u8 = 0x07;

/// Packet items that a chain search may read per input byte.
// resource-cap: MAX_TRIM_ITEMS_PER_INPUT_BYTE = 4
const MAX_TRIM_ITEMS_PER_INPUT_BYTE: usize = 16;

// A unit vector is stored as three binary32 values. Rounding a unit
// direction to binary32 changes its squared norm by less than 2.1e-7; this
// bound leaves room for binary32 arithmetic used by a writer without
// admitting a materially non-unit frame.
const FRAME_VECTOR_NORM2_TOLERANCE: f64 = 1.0e-6;

#[derive(Debug, Clone)]
pub(crate) struct TrimPacket {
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
    /// Admits the lanes of one packet. `None` when the primitive lengths do not
    /// consume the handles.
    pub(super) fn from_lanes(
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

    pub(crate) fn handles(&self) -> &[u32] {
        &self.inner.handles
    }

    #[cfg(test)]
    pub(super) fn independent_count(&self) -> usize {
        self.inner.independent_count
    }

    #[cfg(test)]
    pub(super) fn strip_lengths(&self) -> &[usize] {
        &self.inner.strip_lengths
    }

    #[cfg(test)]
    pub(super) fn fan_lengths(&self) -> &[usize] {
        &self.inner.fan_lengths
    }

    pub(crate) fn triangles(&self) -> &[[u32; 3]] {
        self.inner.triangles.get_or_init(|| self.expand_triangles())
    }

    fn expand_triangles(&self) -> Vec<[u32; 3]> {
        let mut triangles = Vec::new();
        let (independent, mut remaining) = self
            .inner
            .handles
            .split_at(3 * self.inner.independent_count);
        for triple in independent.chunks_exact(3) {
            triangles.push([triple[0], triple[1], triple[2]]);
        }
        for &length in &self.inner.strip_lengths {
            let (strip, tail) = remaining.split_at(length);
            remaining = tail;
            for (index, triple) in strip.windows(3).enumerate() {
                triangles.push(if index % 2 == 0 {
                    [triple[0], triple[1], triple[2]]
                } else {
                    [triple[1], triple[0], triple[2]]
                });
            }
        }
        for &length in &self.inner.fan_lengths {
            let (fan, tail) = remaining.split_at(length);
            remaining = tail;
            let Some((&center, rim)) = fan.split_first() else {
                continue;
            };
            for pair in rim.windows(2) {
                triangles.push([center, pair[0], pair[1]]);
            }
        }
        triangles
    }
}

pub(crate) fn read_handle(bytes: &[u8], position: usize, width: usize) -> Option<u32> {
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

#[derive(Debug, Clone, PartialEq)]
pub(super) struct TrimRecordLayout {
    independent_count: usize,
    strip_count: usize,
    lane: TrimLengthLane,
    frame_vector: Option<FiniteVector<3>>,
    pub(super) handle_offset: usize,
    pub(super) handle_count: usize,
    pub(super) end: usize,
}

fn read_trim_length(bytes: &[u8], position: &mut usize, wide_u16be: bool) -> Option<usize> {
    if wide_u16be {
        let value = View::u16_be_at(bytes, *position)?;
        *position += 2;
        Some(usize::from(value))
    } else {
        parse_count(bytes, position)
    }
}

pub(super) fn trim_record_layout(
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
    let kind = *bytes.get(start + 1)?;
    if !TRIM_KINDS.contains(&kind) {
        return None;
    }
    let mask = kind & 0x0f;
    let mut position = start + 2;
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
    position += 1;
    let handle_count = usize::try_from(View::u32_le_at(bytes, position)?).ok()?;
    position += 4;
    // A packet without a triangle, strip, or fan block displays nothing.
    if (handle_count == 0) != (mask & DISPLAY_BLOCKS == 0) {
        return None;
    }
    let frame_vector = if mask & 8 != 0 {
        let components = [
            f64::from(View::f32_le_at(bytes, position)?),
            f64::from(View::f32_le_at(bytes, position + 4)?),
            f64::from(View::f32_le_at(bytes, position + 8)?),
        ];
        position += 12;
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
            .get(position..position + 2)
            .is_some_and(|packed| usize::from(packed[0]) + usize::from(packed[1]) == handle_count);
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
    // Marker candidates become packet layouts only after both the partition
    // and the complete handle lane close. Reject false headers without
    // allocating their declared primitive count.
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

/// The trim packet at `start` and the first byte after it.
pub(super) fn trim_record(
    bytes: &[u8],
    start: usize,
    width: usize,
    wide_u16be: bool,
    budget: &WorkBudget,
) -> Option<(TrimRecord, usize)> {
    let layout = trim_record_layout(bytes, start, width, wide_u16be, budget)?;
    if !budget.charge_by(layout.handle_count) {
        return None;
    }
    let mut position = layout.handle_offset;
    let lengths = match layout.lane {
        TrimLengthLane::Encoded {
            start,
            count,
            wide_u16be,
        } => {
            let mut length_position = start;
            let mut lengths = Vec::new();
            for _ in 0..count {
                let length = read_trim_length(bytes, &mut length_position, wide_u16be)?;
                lengths.push(length);
            }
            lengths
        }
        TrimLengthLane::PackedTwoStrip => {
            let packed = bytes.get(position..position + 2)?;
            position += 2;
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
        position += width;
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
    Some((record, layout.end))
}

/// The work budget of one chain search over `bytes` input bytes.
pub(super) fn chain_budget(bytes: usize) -> WorkBudget {
    WorkBudget::new(
        bytes
            .checked_mul(MAX_TRIM_ITEMS_PER_INPUT_BYTE)
            .unwrap_or(bytes),
    )
}

/// Bytes per trim handle of a coordinate table with `entries` rows.
pub(crate) const fn handle_width(entries: usize) -> usize {
    match entries {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        _ => 3,
    }
}

/// `count` consecutive trim packets from `start` whose handles all select one
/// of `entries` rows, and the first byte after them.
///
/// One length grammar covers the complete chain. Two grammars that close on
/// different packets admit no chain.
pub(crate) fn trim_sequence(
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
        for _ in 0..count {
            let (record, end) = trim_record(bytes, position, width, wide_u16be, budget)?;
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
        Some((records, position))
    };
    let counted = read(false);
    let wide = if width == 2 { read(true) } else { None };
    match (counted, wide) {
        (Some(counted), Some(wide)) if counted == wide => Some(counted),
        (Some(packets), None) | (None, Some(packets)) => Some(packets),
        (Some(_), Some(_)) | (None, None) => None,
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
    fn complete_trim_layout_keeps_lengths_in_the_source_lane() {
        let bytes = [0x01, 0x43, 0x00, 0x01, 0xff, 3, 0, 0, 0, 3, 0, 1, 2];
        let layout = trim_record_layout(&bytes, 0, 1, false, &chain_budget(bytes.len()))
            .expect("complete partition");
        assert_eq!(layout.handle_count, 3);
        assert_eq!(layout.end, bytes.len());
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
    fn packet_reuses_expansion_without_changing_equality() {
        let packet = TrimPacket::from_lanes(1, vec![4], vec![4], (0..11).collect())
            .expect("complete trim handle partition");
        let cold = packet.clone();
        assert!(packet.inner.triangles.get().is_none());
        let first = packet.triangles();
        assert_eq!(first.len(), 5);
        assert!(std::ptr::eq(first, packet.triangles()));
        assert!(std::ptr::eq(first, packet.triangles()));
        assert!(packet.inner.triangles.get().is_some());
        assert!(cold.inner.triangles.get().is_some());
        assert_eq!(packet, cold);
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

    #[test]
    fn cloned_trim_packet_shares_handles_and_expansion() {
        let packet =
            TrimPacket::from_lanes(1, vec![], vec![], vec![1, 2, 3]).expect("complete partition");
        packet.triangles();
        let cloned = packet.clone();
        assert!(std::ptr::eq(packet.handles(), cloned.handles()));
        assert!(std::ptr::eq(packet.triangles(), cloned.triangles()));
    }
}
