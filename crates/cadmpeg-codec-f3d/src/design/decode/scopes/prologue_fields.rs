// SPDX-License-Identifier: Apache-2.0
//! Readers for the fields that the Extrude prologue layouts hold in common.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, View};

use super::shared_frames::{extrude_operation_at, MARKED_REFERENCE_LEN};
use crate::layout::current_extrude_operation_fields as operation_fields;
use cadmpeg_f3d_native::bytes::{f64s_at, local_reference_target, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeDistanceTail, DesignExtrudeExtent, DesignExtrudeOpaqueDistanceWord,
    DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudePrologueReference,
    DesignExtrudeStart, DesignExtrudeTargetOrdinal,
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

pub(super) fn nullable_slots<const N: usize>(
    bytes: &[u8],
    at: usize,
    typed: bool,
) -> Option<([Option<u32>; N], usize)> {
    let mut cursor = at;
    let mut slots = [None; N];
    for slot in &mut slots {
        (*slot, cursor) = nullable_reference(bytes, cursor, typed)?;
    }
    Some((slots, cursor))
}

/// The target of the reference that may stand at `at`, and the position after
/// it: the byte 0, or a local reference in the spelling `typed` names.
pub(super) fn nullable_reference(
    bytes: &[u8],
    at: usize,
    typed: bool,
) -> Option<(Option<u32>, usize)> {
    if !flag_byte_at(bytes, at)? {
        return Some((None, at.checked_add(1)?));
    }
    let width = if typed {
        TYPED_LOCAL_REFERENCE_LEN
    } else {
        MARKED_REFERENCE_LEN
    };
    let target = local_reference_target(bytes, at, typed)?;
    Some((Some(target), at.checked_add(width)?))
}

/// [`nullable_reference`] whose target, where it names one, is in `members`.
pub(super) fn nullable_member(
    bytes: &[u8],
    at: usize,
    typed: bool,
    members: &[u32],
) -> Option<(Option<u32>, usize)> {
    nullable_reference(bytes, at, typed)
        .filter(|(target, _)| target.is_none_or(|target| members.contains(&target)))
}

pub(super) fn reference_slots_end(
    bytes: &[u8],
    at: usize,
    presence: [bool; 7],
    members: &[u32],
) -> Option<usize> {
    let (slots, end) = nullable_slots::<7>(bytes, at, false)?;
    (slots.map(|slot| slot.is_some()) == presence && all_members(&slots, members)).then_some(end)
}

pub(super) fn member_slots_end(bytes: &[u8], at: usize, members: &[u32]) -> Option<usize> {
    let (slots, end) = nullable_slots::<7>(bytes, at, false)?;
    all_members(&slots, members).then_some(end)
}

pub(super) fn all_members(slots: &[Option<u32>], members: &[u32]) -> bool {
    slots
        .iter()
        .flatten()
        .all(|target| members.contains(target))
}

#[derive(Clone, Copy)]
struct CommonOffsets {
    operation: u64,
    direction: u64,
    face_extend: u64,
    direction_reversed: u64,
    geometry_kind: u64,
    start_support: u64,
}

impl CommonOffsets {
    fn at(operation_offset: usize) -> Option<Self> {
        let field = |offset: usize| operation_offset.checked_add(offset).map(u64_from_index);
        Some(Self {
            operation: field(operation_fields::OPERATION)?,
            direction: field(operation_fields::DIRECTION)?,
            face_extend: field(operation_fields::FACE_EXTEND)?,
            direction_reversed: field(operation_fields::DIRECTION_REVERSED)?,
            geometry_kind: field(operation_fields::GEOMETRY_KIND)?,
            start_support: field(operation_fields::START_SUPPORT)?,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Fields {
    pub(super) prefix_marker_offset: Option<usize>,
    offsets: CommonOffsets,
    pub(super) operation: DesignExtrudeOperation,
    pub(super) direction_face_extend_values: [u32; 2],
    pub(super) direction_reversed: bool,
    pub(super) solid_operation: bool,
    pub(super) start: DesignExtrudeStart,
}

/// What the current reference-aware prologue stores beside the common fields.
#[derive(Clone, Copy, Default)]
pub(super) struct CurrentParts {
    pub(super) reference: Option<DesignExtrudePrologueReference>,
    pub(super) first_side_target_ordinal: Option<DesignExtrudeTargetOrdinal>,
    pub(super) distance_tail: Option<DesignExtrudeDistanceTail>,
    pub(super) opaque_distance_word: Option<DesignExtrudeOpaqueDistanceWord>,
}

/// A prologue variant from the common fields and the fields of its own.
macro_rules! prologue {
    ($variant:ident, $fields:expr, $offsets:expr, $codes:expr, { $($own:ident: $value:expr,)* }) => {
        DesignExtrudePrologue::$variant {
            $($own: $value,)*
            common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
                operation: $fields.operation,
                operation_offset: $fields.offsets.operation,
                direction_face_extend_values: $fields.direction_face_extend_values,
                side_extent_discriminators: $codes,
                side_extent_discriminator_offsets: $offsets.map(u64_from_index),
                direction_face_extend_offsets: [
                    $fields.offsets.direction,
                    $fields.offsets.face_extend,
                ],
                direction_reversed: $fields.direction_reversed,
                direction_reversed_offset: $fields.offsets.direction_reversed,
                solid_operation: $fields.solid_operation,
                solid_operation_offset: $fields.offsets.geometry_kind,
                start: $fields.start,
                start_offset: $fields.offsets.start_support,
            },
        }
    };
}

impl Fields {
    pub(super) fn read(bytes: &[u8], operation_offset: usize) -> Option<Self> {
        let field = |offset: usize| operation_offset.checked_add(offset);
        Some(Self {
            prefix_marker_offset: None,
            offsets: CommonOffsets::at(operation_offset)?,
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

    pub(super) fn stated(prologue: DesignExtrudePrologue, operation_offset: usize) -> Option<Self> {
        operation_offset.checked_add(operation_fields::LEN)?;
        Some(Self {
            prefix_marker_offset: None,
            offsets: CommonOffsets::at(operation_offset)?,
            operation: prologue.operation(),
            direction_face_extend_values: prologue.direction_face_extend_values()?,
            direction_reversed: prologue.direction_reversed(),
            solid_operation: prologue.solid_operation(),
            start: prologue.start(),
        })
    }

    pub(super) fn legacy_shifted(
        self,
        offsets: [usize; 2],
        codes: [u32; 2],
        extent: DesignExtrudeExtent,
    ) -> DesignExtrudePrologue {
        prologue!(LegacyShifted, self, offsets, codes, {
            operation_prefix_marker_offset: self.prefix_marker_offset.map(u64_from_index),
            extent: Some(extent),
            distance_tail: None,
        })
    }

    pub(super) fn shifted_reference_aware(
        self,
        offsets: [usize; 2],
        codes: [u32; 2],
        extent: DesignExtrudeExtent,
    ) -> DesignExtrudePrologue {
        prologue!(ShiftedReferenceAware, self, offsets, codes, { extent: extent, })
    }

    pub(super) fn reference_aware(
        self,
        offsets: [usize; 2],
        codes: [u32; 2],
        extent: DesignExtrudeExtent,
    ) -> DesignExtrudePrologue {
        self.current(offsets, codes, extent, CurrentParts::default())
    }

    pub(super) fn current(
        self,
        offsets: [usize; 2],
        codes: [u32; 2],
        extent: DesignExtrudeExtent,
        parts: CurrentParts,
    ) -> DesignExtrudePrologue {
        prologue!(ReferenceAware, self, offsets, codes, {
            reference: parts.reference,
            first_side_target_ordinal: parts.first_side_target_ordinal,
            distance_tail: parts.distance_tail,
            opaque_distance_word: parts.opaque_distance_word,
            extent: extent,
        })
    }
}
