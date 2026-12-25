// SPDX-License-Identifier: Apache-2.0
//! Readers for the fields that the Extrude prologue layouts hold in common.

use cadmpeg_core::decode::{u64_from_index, View};

use super::shared_frames::{extrude_operation_at, MARKED_REFERENCE_LEN};
use crate::bytes::{f64s_at, local_reference_target, TYPED_LOCAL_REFERENCE_LEN};
use crate::layout::current_extrude_operation_fields as operation_fields;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};

pub(super) const PROFILE_NORMAL_UNIT_EPS: f64 = 1.0e-12;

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

/// Whether the bytes of `range` exist and are zero.
pub(super) fn zeros_in(bytes: &[u8], range: std::ops::Range<usize>) -> bool {
    bytes
        .get(range)
        .is_some_and(|run| run.iter().all(|byte| *byte == 0))
}

/// The targets of the seven nullable reference slots at `at`, whose references
/// have the plain or the `typed` spelling, and the offset that follows the last
/// slot.
pub(super) fn nullable_slots(
    bytes: &[u8],
    at: usize,
    typed: bool,
) -> Option<([Option<u32>; 7], usize)> {
    let width = if typed {
        TYPED_LOCAL_REFERENCE_LEN
    } else {
        MARKED_REFERENCE_LEN
    };
    let mut cursor = at;
    let mut slots = [None; 7];
    for slot in &mut slots {
        if flag_byte_at(bytes, cursor)? {
            *slot = Some(local_reference_target(bytes, cursor, typed)?);
            cursor = cursor.checked_add(width)?;
        } else {
            cursor = cursor.checked_add(1)?;
        }
    }
    Some((slots, cursor))
}

/// The offset that follows the seven plain nullable reference slots at `at`,
/// when each slot is present as `presence` states and each present slot names
/// one of `members`.
pub(super) fn reference_slots_end(
    bytes: &[u8],
    at: usize,
    presence: [bool; 7],
    members: &[u32],
) -> Option<usize> {
    let (slots, end) = nullable_slots(bytes, at, false)?;
    (slots.map(|slot| slot.is_some()) == presence && all_members(&slots, members)).then_some(end)
}

/// The offset that follows the seven plain nullable reference slots at `at`,
/// when each present slot names one of `members`.
pub(super) fn member_slots_end(bytes: &[u8], at: usize, members: &[u32]) -> Option<usize> {
    let (slots, end) = nullable_slots(bytes, at, false)?;
    all_members(&slots, members).then_some(end)
}

fn all_members(slots: &[Option<u32>], members: &[u32]) -> bool {
    slots
        .iter()
        .flatten()
        .all(|target| members.contains(target))
}

/// The operation fields of one prologue. Each field has a fixed distance from
/// the operation word.
#[derive(Clone, Copy)]
pub(super) struct Fields {
    pub(super) prefix_marker_offset: Option<usize>,
    pub(super) operation_offset: usize,
    pub(super) operation: DesignExtrudeOperation,
    pub(super) direction_face_extend_values: [u32; 2],
    pub(super) direction_reversed: bool,
    pub(super) solid_operation: bool,
    pub(super) start: DesignExtrudeStart,
}

impl Fields {
    /// Read the fields whose operation word is at `operation_offset`.
    pub(super) fn read(bytes: &[u8], operation_offset: usize) -> Option<Self> {
        let field = |offset: usize| operation_offset.checked_add(offset);
        Some(Self {
            prefix_marker_offset: None,
            operation_offset,
            operation: extrude_operation_at(bytes, operation_offset)?,
            direction_face_extend_values: u32_pair_at(
                bytes,
                [
                    field(operation_fields::DIRECTION)?,
                    field(operation_fields::FACE_EXTEND)?,
                ],
            )?,
            direction_reversed: flag_byte_at(bytes, field(operation_fields::DIRECTION_REVERSED)?)?,
            solid_operation: flag_byte_at(bytes, field(operation_fields::GEOMETRY_KIND)?)?,
            start: extrude_start_at(bytes, field(operation_fields::START_SUPPORT)?)?,
        })
    }

    /// The fields that `prologue` states, at `operation_offset`.
    pub(super) fn stated(prologue: DesignExtrudePrologue, operation_offset: usize) -> Option<Self> {
        operation_offset.checked_add(operation_fields::LEN)?;
        Some(Self {
            prefix_marker_offset: None,
            operation_offset,
            operation: prologue.operation(),
            direction_face_extend_values: prologue.direction_face_extend_values()?,
            direction_reversed: prologue.direction_reversed(),
            solid_operation: prologue.solid_operation(),
            start: prologue.start(),
        })
    }

    fn offset(self, field: usize) -> u64 {
        u64_from_index(self.operation_offset + field)
    }

    fn direction_face_extend_offsets(self) -> [u64; 2] {
        [
            self.offset(operation_fields::DIRECTION),
            self.offset(operation_fields::FACE_EXTEND),
        ]
    }

    pub(super) fn legacy_shifted(
        self,
        side_extent_discriminator_offsets: [usize; 2],
        side_extent_discriminators: [u32; 2],
        extent: DesignExtrudeExtent,
    ) -> DesignExtrudePrologue {
        DesignExtrudePrologue::LegacyShifted {
            operation_prefix_marker_offset: self.prefix_marker_offset.map(u64_from_index),
            operation: self.operation,
            operation_offset: self.offset(operation_fields::OPERATION),
            direction_face_extend_values: self.direction_face_extend_values,
            side_extent_discriminators,
            side_extent_discriminator_offsets: side_extent_discriminator_offsets
                .map(u64_from_index),
            extent: Some(extent),
            distance_tail: None,
            direction_face_extend_offsets: self.direction_face_extend_offsets(),
            direction_reversed: self.direction_reversed,
            direction_reversed_offset: self.offset(operation_fields::DIRECTION_REVERSED),
            solid_operation: self.solid_operation,
            solid_operation_offset: self.offset(operation_fields::GEOMETRY_KIND),
            start: self.start,
            start_offset: self.offset(operation_fields::START_SUPPORT),
        }
    }

    pub(super) fn shifted_reference_aware(
        self,
        side_extent_discriminator_offsets: [usize; 2],
        side_extent_discriminators: [u32; 2],
        extent: DesignExtrudeExtent,
    ) -> DesignExtrudePrologue {
        DesignExtrudePrologue::ShiftedReferenceAware {
            operation: self.operation,
            operation_offset: self.offset(operation_fields::OPERATION),
            direction_face_extend_values: self.direction_face_extend_values,
            side_extent_discriminators,
            side_extent_discriminator_offsets: side_extent_discriminator_offsets
                .map(u64_from_index),
            extent,
            direction_face_extend_offsets: self.direction_face_extend_offsets(),
            direction_reversed: self.direction_reversed,
            direction_reversed_offset: self.offset(operation_fields::DIRECTION_REVERSED),
            solid_operation: self.solid_operation,
            solid_operation_offset: self.offset(operation_fields::GEOMETRY_KIND),
            start: self.start,
            start_offset: self.offset(operation_fields::START_SUPPORT),
        }
    }

    /// A reference-aware prologue without a prologue reference, a target
    /// ordinal or a distance tail.
    pub(super) fn reference_aware(
        self,
        side_extent_discriminator_offsets: [usize; 2],
        side_extent_discriminators: [u32; 2],
        extent: DesignExtrudeExtent,
    ) -> DesignExtrudePrologue {
        DesignExtrudePrologue::ReferenceAware {
            reference: None,
            operation: self.operation,
            operation_offset: self.offset(operation_fields::OPERATION),
            direction_face_extend_values: self.direction_face_extend_values,
            side_extent_discriminators,
            side_extent_discriminator_offsets: side_extent_discriminator_offsets
                .map(u64_from_index),
            first_side_target_ordinal: None,
            distance_tail: None,
            opaque_distance_word: None,
            extent,
            direction_face_extend_offsets: self.direction_face_extend_offsets(),
            direction_reversed: self.direction_reversed,
            direction_reversed_offset: self.offset(operation_fields::DIRECTION_REVERSED),
            solid_operation: self.solid_operation,
            solid_operation_offset: self.offset(operation_fields::GEOMETRY_KIND),
            start: self.start,
            start_offset: self.offset(operation_fields::START_SUPPORT),
        }
    }
}
