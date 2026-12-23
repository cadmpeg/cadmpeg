// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{u64_from_index, View};

use super::through_all::{fixed_prologue, states_fixed_prologue, FixedFrame};
use crate::design::decode::scopes::prologue_fields::FieldOffsets;
use crate::layout::class_323_two_sided_through_all_extrude_frame as frame;
use crate::layout::class_323_two_sided_through_all_extrude_prefix as layout;
use crate::records::feature::extrude::DesignExtrudePrologue;
use crate::records::feature::scope::DesignParameterScope;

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
    states_fixed_prologue(scope, layout::OPERATION, matches_frame)
}

pub(super) fn exact(
    bytes: &[u8],
    start: usize,
    references: &[u32],
) -> Option<DesignExtrudePrologue> {
    FixedFrame {
        words: &[
            (layout::PREFIX_CONSTANT, layout::PREFIX_CONSTANT_VALUE),
            (layout::OPERATION, layout::OPERATION_VALUE),
            (layout::DIRECTION, layout::DIRECTION_VALUE),
            (layout::FACE_EXTEND, layout::FACE_EXTEND_VALUE),
            (layout::FIRST_SIDE_EXTENT, layout::FIRST_SIDE_EXTENT_VALUE),
            (layout::SECOND_SIDE_EXTENT, layout::SECOND_SIDE_EXTENT_VALUE),
        ],
        flags: &[
            (layout::DIRECTION_REVERSED, layout::DIRECTION_REVERSED_VALUE),
            (layout::GEOMETRY_KIND, layout::GEOMETRY_KIND_VALUE),
            (layout::START_SUPPORT, layout::START_SUPPORT_VALUE),
            (layout::ABSENT_FIRST_BODY_GROUP, 0),
        ],
        runs: &[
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
        ],
        references: &[
            (layout::TRAILING_REFERENCE, 8),
            (layout::SECOND_BODY_GROUP_REFERENCE, 5),
            (layout::FIRST_TAPER_REFERENCE, 4),
            (layout::SECOND_TAPER_REFERENCE, 7),
        ],
        profile_normal: layout::PROFILE_NORMAL,
    }
    .admit(bytes, start, references)?;
    prologue(start)
}

pub(super) fn valid_prologue(scope: &DesignParameterScope, value: DesignExtrudePrologue) -> bool {
    matches_scope(scope)
        && usize::try_from(scope.byte_offset()).ok().and_then(prologue) == Some(value)
}

fn prologue(start: usize) -> Option<DesignExtrudePrologue> {
    fixed_prologue(
        start,
        FieldOffsets {
            operation: layout::OPERATION,
            direction: layout::DIRECTION,
            face_extend: layout::FACE_EXTEND,
            direction_reversed: layout::DIRECTION_REVERSED,
            geometry_kind: layout::GEOMETRY_KIND,
            start_support: layout::START_SUPPORT,
        },
        [layout::DIRECTION_VALUE, layout::FACE_EXTEND_VALUE],
        [layout::FIRST_SIDE_EXTENT, layout::SECOND_SIDE_EXTENT],
        [
            layout::FIRST_SIDE_EXTENT_VALUE,
            layout::SECOND_SIDE_EXTENT_VALUE,
        ],
    )
}

#[cfg(test)]
mod tests;
