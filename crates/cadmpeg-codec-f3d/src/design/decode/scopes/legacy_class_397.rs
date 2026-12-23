// SPDX-License-Identifier: Apache-2.0
//! Parse the legacy class-397 symmetric-distance Extrude grammar.

use cadmpeg_core::decode::{index_from_u32, u64_from_index};

use super::prologue_fields::{reference_slots_end, u32_pair_at, unit_normal_at, FieldOffsets};
use crate::design::decode::text::fixed_guid_end;
use crate::layout::legacy_class_397_symmetric_extrude_frame as symmetric;
use crate::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudePrologue};
use cadmpeg_core::decode::View;

/// Checked class, frame length, and reference-run layout for the class-397 grammar.
#[derive(Clone, Copy)]
pub(crate) struct Class397SymmetricFrame(());

impl Class397SymmetricFrame {
    /// Admit the fixed class-397 symmetric-distance frame layout.
    pub(crate) fn new(
        class_tag: &str,
        paired_class_tag: &str,
        frame_length: u64,
        reference_count_offset: u64,
        reference_count: usize,
    ) -> Option<Self> {
        (class_tag == "397"
            && paired_class_tag == "262"
            && frame_length == u64_from_index(symmetric::LEN)
            && reference_count_offset == u64_from_index(symmetric::REFERENCE_COUNT)
            && reference_count == index_from_u32(symmetric::REFERENCE_COUNT_VALUE))
        .then_some(Self(()))
    }

    /// The symmetric-distance extent admitted by this frame grammar.
    pub(crate) fn extent(
        self,
        direction: u32,
        side_extent_discriminators: [u32; 2],
    ) -> Option<DesignExtrudeExtent> {
        match (self, direction, side_extent_discriminators) {
            (Self(()), 3, [1, 1]) => Some(DesignExtrudeExtent::SymmetricDistance),
            _ => None,
        }
    }
}

#[cfg(test)]
pub(super) fn exact_symmetric_extrude_prologue(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    class_tag: &str,
    paired_class_tag: &str,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    exact_symmetric_extrude_prologue_with_canonical_length(
        bytes,
        start,
        paired_at.checked_sub(start)?,
        class_tag,
        paired_class_tag,
        reference_count_at,
        reference_members,
    )
}

pub(super) fn exact_symmetric_extrude_prologue_with_canonical_length(
    bytes: &[u8],
    start: usize,
    canonical_frame_length: usize,
    class_tag: &str,
    paired_class_tag: &str,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    let frame = Class397SymmetricFrame::new(
        class_tag,
        paired_class_tag,
        u64::try_from(canonical_frame_length).ok()?,
        u64::try_from(reference_count_at.checked_sub(start)?).ok()?,
        reference_members.len(),
    )?;
    if View::u32_le_at(bytes, start.checked_add(symmetric::PREFIX_CONSTANT)?)?
        != symmetric::PREFIX_CONSTANT_VALUE
        || bytes.get(
            start.checked_add(symmetric::PREFIX_CONSTANT + 4)?
                ..start.checked_add(symmetric::OPERATION)?,
        )? != [0; 3]
    {
        return None;
    }

    let offsets = FieldOffsets {
        operation: symmetric::OPERATION,
        direction: symmetric::DIRECTION,
        face_extend: symmetric::FACE_EXTEND,
        direction_reversed: symmetric::DIRECTION_REVERSED,
        geometry_kind: symmetric::GEOMETRY_KIND,
        start_support: symmetric::START_SUPPORT,
    };
    let fields = offsets.read(bytes, start)?;
    if fields.direction_face_extend_values
        != [symmetric::DIRECTION_VALUE, symmetric::FACE_EXTEND_VALUE]
    {
        return None;
    }
    unit_normal_at(bytes, start.checked_add(symmetric::PROFILE_NORMAL)?)?;
    let slot_end = reference_slots_end(
        bytes,
        start.checked_add(symmetric::REFERENCE_SLOTS)?,
        [true, true, true, true, false, true, false],
        reference_members,
    )?;
    if slot_end != start.checked_add(symmetric::FIRST_SIDE_EXTENT)? {
        return None;
    }

    let first_side_extent_offset = start.checked_add(symmetric::FIRST_SIDE_EXTENT)?;
    let second_side_extent_offset = start.checked_add(symmetric::SECOND_SIDE_EXTENT)?;
    let side_extent_discriminators =
        u32_pair_at(bytes, [first_side_extent_offset, second_side_extent_offset])?;
    let extent = frame.extent(
        fields.direction_face_extend_values[0],
        side_extent_discriminators,
    )?;
    if bytes.get(first_side_extent_offset.checked_add(4)?..second_side_extent_offset)? != [0; 9] {
        return None;
    }

    let guid_offset = start.checked_add(symmetric::GUID)?;
    let guid_end = fixed_guid_end(bytes, guid_offset)?;
    let reference_count_offset = start.checked_add(symmetric::REFERENCE_COUNT)?;
    if guid_end != guid_offset.checked_add(76)?
        || bytes.get(guid_end..reference_count_offset)? != [0; 3]
        || View::u32_le_at(bytes, reference_count_offset)? != symmetric::REFERENCE_COUNT_VALUE
    {
        return None;
    }

    Some(fields.legacy_shifted(
        [first_side_extent_offset, second_side_extent_offset],
        side_extent_discriminators,
        extent,
    ))
}
