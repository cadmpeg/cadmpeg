// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{u64_from_index, View};

use crate::bytes::f64s_at;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::layout::class_323_two_sided_through_all_extrude_frame as frame;
use crate::layout::class_323_two_sided_through_all_extrude_prefix as layout;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};
use crate::records::feature::scope::DesignParameterScope;

const PROFILE_NORMAL_UNIT_EPS: f64 = 1.0e-12;

pub(super) fn matches_frame(
    length: u64,
    reference_count_offset: u64,
    reference_count: usize,
) -> bool {
    length == u64_from_index(frame::LEN)
        && reference_count_offset == u64_from_index(frame::REFERENCE_COUNT)
        && u32::try_from(reference_count) == Ok(frame::REFERENCE_COUNT_VALUE)
}

pub(super) fn states_two_sided_through_all(bytes: &[u8], start: usize) -> bool {
    [
        (layout::DIRECTION, layout::DIRECTION_VALUE),
        (layout::FIRST_SIDE_EXTENT, layout::FIRST_SIDE_EXTENT_VALUE),
        (layout::SECOND_SIDE_EXTENT, layout::SECOND_SIDE_EXTENT_VALUE),
    ]
    .into_iter()
    .all(|(offset, expected)| {
        start
            .checked_add(offset)
            .and_then(|at| View::u32_le_at(bytes, at))
            == Some(expected)
    })
}

pub(super) fn matches_scope(scope: &DesignParameterScope) -> bool {
    if scope.class_tag.as_str() != "323" || scope.paired_class_tag.as_str() != "263" {
        return false;
    }
    if !matches!(scope.extrude_prologue(), Some(DesignExtrudePrologue::LegacyShifted {
        operation_prefix_marker_offset: None, operation_offset,
        extent: Some(DesignExtrudeExtent::TwoSidedThroughAll), ..
    }) if scope.byte_offset().checked_add(u64_from_index(layout::OPERATION)) == Some(operation_offset))
    {
        return false;
    }
    scope
        .canonical_name_frame_length()
        .zip(
            scope
                .reference_count_offset()
                .checked_sub(scope.byte_offset()),
        )
        .is_some_and(|(frame_length, offset)| {
            matches_frame(frame_length, offset, scope.reference_members().len())
        })
}

pub(super) fn exact(
    bytes: &[u8],
    start: usize,
    references: &[u32],
) -> Option<DesignExtrudePrologue> {
    for (offset, expected) in [
        (layout::PREFIX_CONSTANT, layout::PREFIX_CONSTANT_VALUE),
        (layout::OPERATION, layout::OPERATION_VALUE),
        (layout::DIRECTION, layout::DIRECTION_VALUE),
        (layout::FACE_EXTEND, layout::FACE_EXTEND_VALUE),
        (layout::FIRST_SIDE_EXTENT, layout::FIRST_SIDE_EXTENT_VALUE),
        (layout::SECOND_SIDE_EXTENT, layout::SECOND_SIDE_EXTENT_VALUE),
    ] {
        if View::u32_le_at(bytes, start.checked_add(offset)?)? != expected {
            return None;
        }
    }
    for (offset, expected) in [
        (layout::DIRECTION_REVERSED, layout::DIRECTION_REVERSED_VALUE),
        (layout::GEOMETRY_KIND, layout::GEOMETRY_KIND_VALUE),
        (layout::START_SUPPORT, layout::START_SUPPORT_VALUE),
        (layout::ABSENT_FIRST_BODY_GROUP, 0),
    ] {
        if bytes.get(start.checked_add(offset)?).copied()? != expected {
            return None;
        }
    }
    for (offset, expected) in [
        (layout::ZERO_RUN_9, layout::ZERO_RUN_9_VALUE.as_slice()),
        (layout::ZERO_RUN_3, layout::ZERO_RUN_3_VALUE.as_slice()),
        (
            layout::NORMAL_PADDING,
            layout::NORMAL_PADDING_VALUE.as_slice(),
        ),
        (layout::ABSENT_SLOTS, layout::ABSENT_SLOTS_VALUE.as_slice()),
        (
            layout::EXTENT_SEPARATOR,
            layout::EXTENT_SEPARATOR_VALUE.as_slice(),
        ),
        (
            layout::SECOND_TAPER_PADDING,
            layout::SECOND_TAPER_PADDING_VALUE.as_slice(),
        ),
    ] {
        let at = start.checked_add(offset)?;
        if bytes.get(at..at.checked_add(expected.len())?)? != expected {
            return None;
        }
    }
    for (offset, ordinal) in [
        (layout::TRAILING_REFERENCE, 8),
        (layout::SECOND_BODY_GROUP_REFERENCE, 5),
        (layout::FIRST_TAPER_REFERENCE, 4),
        (layout::SECOND_TAPER_REFERENCE, 7),
    ] {
        if marked_record_reference(bytes, start.checked_add(offset)?)?
            != *references.get(ordinal)?
        {
            return None;
        }
    }
    let normal = f64s_at::<3>(bytes, start.checked_add(layout::PROFILE_NORMAL)?)?;
    let squared = normal.iter().map(|value| value * value).sum::<f64>();
    if !squared.is_finite() || (squared - 1.0).abs() > PROFILE_NORMAL_UNIT_EPS {
        return None;
    }
    prologue(start)
}

pub(super) fn valid_prologue(scope: &DesignParameterScope, value: DesignExtrudePrologue) -> bool {
    matches_scope(scope)
        && usize::try_from(scope.byte_offset()).ok().and_then(prologue) == Some(value)
}

fn prologue(start: usize) -> Option<DesignExtrudePrologue> {
    Some(DesignExtrudePrologue::LegacyShifted {
        operation_prefix_marker_offset: None,
        operation: DesignExtrudeOperation::Cut,
        operation_offset: u64_from_index(start.checked_add(layout::OPERATION)?),
        direction_face_extend_values: [layout::DIRECTION_VALUE, layout::FACE_EXTEND_VALUE],
        side_extent_discriminators: [
            layout::FIRST_SIDE_EXTENT_VALUE,
            layout::SECOND_SIDE_EXTENT_VALUE,
        ],
        side_extent_discriminator_offsets: [
            u64_from_index(start.checked_add(layout::FIRST_SIDE_EXTENT)?),
            u64_from_index(start.checked_add(layout::SECOND_SIDE_EXTENT)?),
        ],
        extent: Some(DesignExtrudeExtent::TwoSidedThroughAll),
        direction_face_extend_offsets: [
            u64_from_index(start.checked_add(layout::DIRECTION)?),
            u64_from_index(start.checked_add(layout::FACE_EXTEND)?),
        ],
        direction_reversed: false,
        direction_reversed_offset: u64_from_index(start.checked_add(layout::DIRECTION_REVERSED)?),
        solid_operation: true,
        solid_operation_offset: u64_from_index(start.checked_add(layout::GEOMETRY_KIND)?),
        start: DesignExtrudeStart::ProfilePlane,
        start_offset: u64_from_index(start.checked_add(layout::START_SUPPORT)?),
    })
}

#[cfg(test)]
mod tests;
