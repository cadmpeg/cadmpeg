// SPDX-License-Identifier: Apache-2.0
//! Readers for the fields that the Extrude prologue layouts hold in common.

use cadmpeg_core::decode::{u64_from_index, View};

use super::shared_frames::{extrude_operation_at, marked_record_reference};
use crate::bytes::f64s_at;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};

const PROFILE_NORMAL_UNIT_EPS: f64 = 1.0e-12;

pub(super) fn flag_byte_at(bytes: &[u8], offset: usize) -> Option<bool> {
    match bytes.get(offset)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

pub(super) fn extrude_start_at(bytes: &[u8], offset: usize) -> Option<DesignExtrudeStart> {
    match bytes.get(offset)? {
        0 => Some(DesignExtrudeStart::ProfilePlane),
        1 => Some(DesignExtrudeStart::OffsetProfilePlane),
        2 => Some(DesignExtrudeStart::FromFace),
        _ => None,
    }
}

/// Admit three `f64` values at `offset` that are a finite unit vector.
pub(super) fn unit_normal_at(bytes: &[u8], offset: usize) -> Option<()> {
    let normal = f64s_at::<3>(bytes, offset)?;
    let squared = normal.iter().map(|value| value * value).sum::<f64>();
    (squared.is_finite() && (squared - 1.0).abs() <= PROFILE_NORMAL_UNIT_EPS).then_some(())
}

pub(super) fn u32_pair_at(bytes: &[u8], [first, second]: [usize; 2]) -> Option<[u32; 2]> {
    Some([
        View::u32_le_at(bytes, first)?,
        View::u32_le_at(bytes, second)?,
    ])
}

/// Walk the seven nullable reference slots at `at`. Each slot is present as
/// `presence` states, and each present slot names one of `members`. Returns the
/// offset that follows the last slot.
pub(super) fn reference_slots_end(
    bytes: &[u8],
    at: usize,
    presence: [bool; 7],
    members: &[u32],
) -> Option<usize> {
    let mut cursor = at;
    for expected_present in presence {
        if flag_byte_at(bytes, cursor)? != expected_present {
            return None;
        }
        if expected_present {
            if !members.contains(&marked_record_reference(bytes, cursor)?) {
                return None;
            }
            cursor = cursor.checked_add(11)?;
        } else {
            cursor = cursor.checked_add(1)?;
        }
    }
    Some(cursor)
}

/// Walk the seven nullable reference slots at `at`, each of which is absent or
/// names one of `members`. Returns the offset that follows the last slot.
pub(super) fn member_slots_end(bytes: &[u8], at: usize, members: &[u32]) -> Option<usize> {
    let mut cursor = at;
    for _ in 0..7 {
        if flag_byte_at(bytes, cursor)? {
            if !members.contains(&marked_record_reference(bytes, cursor)?) {
                return None;
            }
            cursor = cursor.checked_add(11)?;
        } else {
            cursor = cursor.checked_add(1)?;
        }
    }
    Some(cursor)
}

/// Frame offsets of the operation fields of one prologue layout.
#[derive(Clone, Copy)]
pub(super) struct FieldOffsets {
    pub(super) operation: usize,
    pub(super) direction: usize,
    pub(super) face_extend: usize,
    pub(super) direction_reversed: usize,
    pub(super) geometry_kind: usize,
    pub(super) start_support: usize,
}

/// The operation fields of one prologue with their byte offsets.
#[derive(Clone, Copy)]
pub(super) struct Fields {
    pub(super) operation_offset: usize,
    pub(super) operation: DesignExtrudeOperation,
    pub(super) direction_face_extend_offsets: [usize; 2],
    pub(super) direction_face_extend_values: [u32; 2],
    pub(super) direction_reversed_offset: usize,
    pub(super) direction_reversed: bool,
    pub(super) solid_operation_offset: usize,
    pub(super) solid_operation: bool,
    pub(super) start_offset: usize,
    pub(super) start: DesignExtrudeStart,
}

impl FieldOffsets {
    pub(super) fn read(self, bytes: &[u8], start: usize) -> Option<Fields> {
        let operation_offset = start.checked_add(self.operation)?;
        let operation = extrude_operation_at(bytes, operation_offset)?;
        let direction_face_extend_offsets = [
            start.checked_add(self.direction)?,
            start.checked_add(self.face_extend)?,
        ];
        let direction_face_extend_values = u32_pair_at(bytes, direction_face_extend_offsets)?;
        let direction_reversed_offset = start.checked_add(self.direction_reversed)?;
        let direction_reversed = flag_byte_at(bytes, direction_reversed_offset)?;
        let solid_operation_offset = start.checked_add(self.geometry_kind)?;
        let solid_operation = flag_byte_at(bytes, solid_operation_offset)?;
        let start_offset = start.checked_add(self.start_support)?;
        Some(Fields {
            operation_offset,
            operation,
            direction_face_extend_offsets,
            direction_face_extend_values,
            direction_reversed_offset,
            direction_reversed,
            solid_operation_offset,
            solid_operation,
            start_offset,
            start: extrude_start_at(bytes, start_offset)?,
        })
    }
}

impl Fields {
    /// A legacy shifted prologue that has no operation prefix marker.
    pub(super) fn legacy_shifted(
        self,
        side_extent_discriminator_offsets: [usize; 2],
        side_extent_discriminators: [u32; 2],
        extent: DesignExtrudeExtent,
    ) -> DesignExtrudePrologue {
        DesignExtrudePrologue::LegacyShifted {
            operation_prefix_marker_offset: None,
            operation: self.operation,
            operation_offset: u64_from_index(self.operation_offset),
            direction_face_extend_values: self.direction_face_extend_values,
            side_extent_discriminators,
            side_extent_discriminator_offsets: side_extent_discriminator_offsets
                .map(u64_from_index),
            extent: Some(extent),
            distance_tail: None,
            direction_face_extend_offsets: self.direction_face_extend_offsets.map(u64_from_index),
            direction_reversed: self.direction_reversed,
            direction_reversed_offset: u64_from_index(self.direction_reversed_offset),
            solid_operation: self.solid_operation,
            solid_operation_offset: u64_from_index(self.solid_operation_offset),
            start: self.start,
            start_offset: u64_from_index(self.start_offset),
        }
    }
}
