// SPDX-License-Identifier: Apache-2.0
//! Parse the legacy class-415 Extrude grammar variants.

use cadmpeg_core::decode::{index_from_u32, u64_from_index};

use super::prologue_fields::{u32_pair_at, unit_normal_at, FieldOffsets};
use crate::layout::legacy_class_415_one_sided_distance_extrude_prefix as distance;
use crate::layout::legacy_class_415_one_sided_to_face_extrude_prefix as to_face;
use crate::layout::legacy_class_415_symmetric_extrude_prefix as symmetric;
use crate::records::feature::extrude::DesignExtrudePrologue;
use cadmpeg_core::decode::View;

#[derive(Clone, Copy)]
enum OneSidedVariant {
    ToFace,
    Distance,
}

pub(crate) fn is_symmetric_distance_layout(
    class_tag: &str,
    paired_class_tag: &str,
    frame_length: u64,
    reference_count_delta: u64,
    reference_member_count: usize,
) -> bool {
    class_tag == "415"
        && paired_class_tag == "265"
        && reference_count_delta == u64_from_index(symmetric::REFERENCE_COUNT)
        && matches!((frame_length, reference_member_count), (447, 5) | (469, 7))
}

fn variant(
    class_tag: &str,
    paired_class_tag: &str,
    frame_length: u64,
    reference_count_delta: u64,
    reference_member_count: usize,
) -> Option<OneSidedVariant> {
    if class_tag != "415" || paired_class_tag != "265" {
        return None;
    }
    match (frame_length, reference_count_delta, reference_member_count) {
        (481, 278, 9) => Some(OneSidedVariant::ToFace),
        (449, 268, 7) => Some(OneSidedVariant::Distance),
        _ => None,
    }
}

pub(crate) fn is_one_sided_layout(
    class_tag: &str,
    paired_class_tag: &str,
    frame_length: u64,
    reference_count_delta: u64,
    reference_member_count: usize,
) -> bool {
    variant(
        class_tag,
        paired_class_tag,
        frame_length,
        reference_count_delta,
        reference_member_count,
    )
    .is_some()
}

pub(super) fn exact_one_sided_extrude_prologue(
    bytes: &[u8],
    start: usize,
    canonical_frame_length: usize,
    class_tag: &str,
    paired_class_tag: &str,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    let reference_count_delta = reference_count_at.checked_sub(start)?;
    let variant = variant(
        class_tag,
        paired_class_tag,
        u64::try_from(canonical_frame_length).ok()?,
        u64::try_from(reference_count_delta).ok()?,
        reference_members.len(),
    )?;
    let (
        expected_frame_length,
        reference_count_offset,
        reference_count,
        first_side_extent_offset,
        first_side_extent,
        face_extend,
        first_side_offset_reference,
    ) = match variant {
        OneSidedVariant::ToFace => (
            481,
            to_face::REFERENCE_COUNT,
            index_from_u32(to_face::REFERENCE_COUNT_VALUE),
            to_face::FIRST_SIDE_EXTENT,
            to_face::FIRST_SIDE_EXTENT_VALUE,
            to_face::FACE_EXTEND_VALUE,
            Some(to_face::FIRST_SIDE_OFFSET_REFERENCE),
        ),
        OneSidedVariant::Distance => (
            449,
            distance::REFERENCE_COUNT,
            index_from_u32(distance::REFERENCE_COUNT_VALUE),
            distance::FIRST_SIDE_EXTENT,
            distance::FIRST_SIDE_EXTENT_VALUE,
            distance::FACE_EXTEND_VALUE,
            None,
        ),
    };
    if canonical_frame_length != expected_frame_length
        || reference_count_at != start.checked_add(reference_count_offset)?
        || reference_members.len() != reference_count
        || View::u32_le_at(bytes, start.checked_add(to_face::PREFIX_CONSTANT)?)?
            != to_face::PREFIX_CONSTANT_VALUE
        || bytes.get(
            start.checked_add(to_face::ZERO_RUN_3)?
                ..start.checked_add(to_face::OPERATION_PREFIX_MARKER)?,
        )? != [0; 3]
        || bytes.get(start.checked_add(to_face::OPERATION_PREFIX_MARKER)?)
            != Some(&to_face::OPERATION_PREFIX_MARKER_VALUE)
        || bytes.get(
            start.checked_add(to_face::ZERO_RUN_3_AFTER_START)?
                ..start.checked_add(to_face::PROFILE_NORMAL)?,
        )? != [0; 3]
    {
        return None;
    }
    let offsets = FieldOffsets {
        operation: to_face::OPERATION,
        direction: to_face::DIRECTION,
        face_extend: to_face::FACE_EXTEND,
        direction_reversed: to_face::DIRECTION_REVERSED,
        geometry_kind: to_face::GEOMETRY_KIND,
        start_support: to_face::START_SUPPORT,
    };
    let fields = offsets.read(bytes, start)?;
    let direction_face_extend_values = fields.direction_face_extend_values;
    if direction_face_extend_values != [to_face::DIRECTION_VALUE, face_extend] {
        return None;
    }
    unit_normal_at(bytes, start.checked_add(to_face::PROFILE_NORMAL)?)?;
    let first_side_extent_offset = start.checked_add(first_side_extent_offset)?;
    let second_side_extent_offset = reference_count_at.checked_sub(4)?;
    let side_extent_discriminators =
        u32_pair_at(bytes, [first_side_extent_offset, second_side_extent_offset])?;
    if side_extent_discriminators != [first_side_extent, 0]
        || second_side_extent_offset.checked_add(4)? != reference_count_at
    {
        return None;
    }
    let extent = super::extrude::exact_extrude_extent(
        direction_face_extend_values[0],
        side_extent_discriminators,
    )?;
    if let Some(offset) = first_side_offset_reference {
        let record_index =
            super::shared_frames::marked_record_reference(bytes, start.checked_add(offset)?)?;
        if !reference_members.contains(&record_index) {
            return None;
        }
    }
    if View::u32_le_at(bytes, reference_count_at)? != u32::try_from(reference_count).ok()? {
        return None;
    }
    let first_reference_marker = reference_count_at.checked_add(4)?;
    for (ordinal, record_index) in reference_members.iter().enumerate() {
        let marker = first_reference_marker.checked_add(ordinal.checked_mul(11)?)?;
        if super::shared_frames::marked_record_reference(bytes, marker)? != *record_index {
            return None;
        }
    }
    Some(DesignExtrudePrologue::ReferenceAware {
        reference: None,
        operation: fields.operation,
        operation_offset: u64_from_index(fields.operation_offset),
        direction_face_extend_values,
        side_extent_discriminators,
        side_extent_discriminator_offsets: [
            u64_from_index(first_side_extent_offset),
            u64_from_index(second_side_extent_offset),
        ],
        first_side_target_ordinal: None,
        distance_tail: None,
        opaque_distance_word: None,
        extent,
        direction_face_extend_offsets: fields.direction_face_extend_offsets.map(u64_from_index),
        direction_reversed: fields.direction_reversed,
        direction_reversed_offset: u64_from_index(fields.direction_reversed_offset),
        solid_operation: fields.solid_operation,
        solid_operation_offset: u64_from_index(fields.solid_operation_offset),
        start: fields.start,
        start_offset: u64_from_index(fields.start_offset),
    })
}
