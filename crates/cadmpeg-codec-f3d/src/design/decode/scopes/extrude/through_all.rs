// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{u64_from_index, View};

use crate::bytes::lp_utf16_bounded;
use crate::design::decode::scopes::prologue_fields::{unit_normal_at, FieldOffsets, Fields};
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::layout::class_349_two_sided_through_all_extrude_frame as layout;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
};
use crate::records::feature::scope::DesignParameterScope;

/// The fixed content of one two-sided through-all frame, as frame offsets with
/// the value that each holds.
pub(super) struct FixedFrame<'a> {
    pub(super) words: &'a [(usize, u32)],
    pub(super) flags: &'a [(usize, u8)],
    pub(super) runs: &'a [(usize, &'a [u8])],
    /// Each marked reference with the ordinal of the member that it names.
    pub(super) references: &'a [(usize, usize)],
    pub(super) profile_normal: usize,
}

impl FixedFrame<'_> {
    pub(super) fn admit(&self, bytes: &[u8], start: usize, references: &[u32]) -> Option<()> {
        for &(offset, expected) in self.words {
            if View::u32_le_at(bytes, start.checked_add(offset)?)? != expected {
                return None;
            }
        }
        for &(offset, expected) in self.flags {
            if bytes.get(start.checked_add(offset)?).copied()? != expected {
                return None;
            }
        }
        for &(offset, expected) in self.runs {
            let at = start.checked_add(offset)?;
            if bytes.get(at..at.checked_add(expected.len())?)? != expected {
                return None;
            }
        }
        for &(offset, ordinal) in self.references {
            if marked_record_reference(bytes, start.checked_add(offset)?)?
                != *references.get(ordinal)?
            {
                return None;
            }
        }
        unit_normal_at(bytes, start.checked_add(self.profile_normal)?)
    }
}

/// The prologue that an admitted through-all frame states: a solid Cut from the
/// profile plane whose direction is not reversed.
pub(super) fn fixed_prologue(
    start: usize,
    offsets: FieldOffsets,
    direction_face_extend_values: [u32; 2],
    [first_side_extent, second_side_extent]: [usize; 2],
    side_extent_discriminators: [u32; 2],
) -> Option<DesignExtrudePrologue> {
    let fields = Fields {
        operation_offset: start.checked_add(offsets.operation)?,
        operation: DesignExtrudeOperation::Cut,
        direction_face_extend_offsets: [
            start.checked_add(offsets.direction)?,
            start.checked_add(offsets.face_extend)?,
        ],
        direction_face_extend_values,
        direction_reversed_offset: start.checked_add(offsets.direction_reversed)?,
        direction_reversed: false,
        solid_operation_offset: start.checked_add(offsets.geometry_kind)?,
        solid_operation: true,
        start_offset: start.checked_add(offsets.start_support)?,
        start: DesignExtrudeStart::ProfilePlane,
    };
    Some(fields.legacy_shifted(
        [
            start.checked_add(first_side_extent)?,
            start.checked_add(second_side_extent)?,
        ],
        side_extent_discriminators,
        DesignExtrudeExtent::TwoSidedThroughAll,
    ))
}

/// Whether `scope` holds a through-all prologue with its operation at
/// `operation` in a frame that `matches_frame` admits.
pub(super) fn states_fixed_prologue(
    scope: &DesignParameterScope,
    operation: usize,
    matches_frame: fn(u64, u64, usize) -> bool,
) -> bool {
    if !matches!(scope.extrude_prologue(), Some(DesignExtrudePrologue::LegacyShifted {
        operation_prefix_marker_offset: None, operation_offset,
        extent: Some(DesignExtrudeExtent::TwoSidedThroughAll), ..
    }) if scope.byte_offset().checked_add(u64_from_index(operation)) == Some(operation_offset))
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

pub(crate) fn matches_frame(
    length: u64,
    reference_count_offset: u64,
    reference_count: usize,
) -> bool {
    length == u64_from_index(layout::LEN)
        && reference_count_offset == u64_from_index(layout::REFERENCE_COUNT)
        && u32::try_from(reference_count) == Ok(layout::REFERENCE_COUNT_VALUE)
}

pub(crate) fn matches_scope(scope: &DesignParameterScope) -> bool {
    if super::compact_through_all::matches_scope(scope) {
        return true;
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
            (
                layout::PROFILE_GROUP_COUNT,
                layout::PROFILE_GROUP_COUNT_VALUE,
            ),
            (layout::BODY_GROUP_COUNT, layout::BODY_GROUP_COUNT_VALUE),
            (layout::REFERENCE_COUNT, layout::REFERENCE_COUNT_VALUE),
        ],
        flags: &[
            (layout::DIRECTION_REVERSED, layout::DIRECTION_REVERSED_VALUE),
            (layout::GEOMETRY_KIND, layout::GEOMETRY_KIND_VALUE),
            (layout::START_SUPPORT, layout::START_SUPPORT_VALUE),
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
            (
                layout::PROFILE_GROUP_PADDING,
                layout::PROFILE_GROUP_PADDING_VALUE.as_slice(),
            ),
            (
                layout::BODY_GROUP_PADDING,
                layout::BODY_GROUP_PADDING_VALUE.as_slice(),
            ),
            (
                layout::REFERENCE_COUNT_PADDING,
                layout::REFERENCE_COUNT_PADDING_VALUE.as_slice(),
            ),
        ],
        references: &[
            (layout::TRAILING_REFERENCE, 10),
            (layout::SECOND_BODY_GROUP_REFERENCE, 7),
            (layout::FIRST_TAPER_REFERENCE, 6),
            (layout::FIRST_BODY_GROUP_REFERENCE, 4),
            (layout::SECOND_TAPER_REFERENCE, 9),
            (layout::PROFILE_GROUP_REFERENCE, 2),
            (layout::BODY_GROUP_REFERENCE, 0),
        ],
        profile_normal: layout::PROFILE_NORMAL,
    }
    .admit(bytes, start, references)?;
    let (guid, guid_end) = lp_utf16_bounded(bytes, start.checked_add(layout::NULL_GUID)?, 36..=36)?;
    if guid != "00000000-0000-0000-0000-000000000000"
        || guid_end != start.checked_add(layout::REFERENCE_COUNT_PADDING)?
    {
        return None;
    }
    prologue(start)
}

pub(crate) fn valid_prologue(scope: &DesignParameterScope, value: DesignExtrudePrologue) -> bool {
    if super::compact_through_all::matches_scope(scope) {
        return super::compact_through_all::valid_prologue(scope, value);
    }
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

pub(crate) fn taper_parameters_match<'a>(
    scope: &DesignParameterScope,
    parameters: impl IntoIterator<Item = &'a crate::records::parameters::DesignParameter>,
) -> bool {
    let compact = super::compact_through_all::matches_scope(scope);
    let mut seen = [false; 2];
    for parameter in parameters {
        let (side, ordinal) = match parameter.source_kind().as_str() {
            "TaperAngle" => (0, if compact { 4 } else { 6 }),
            "Side2TaperAngle" => (1, if compact { 7 } else { 9 }),
            _ => return false,
        };
        let owner = scope.reference_members().values().nth(ordinal).copied();
        if seen[side] || owner.is_none() || parameter.owner_record_index() != owner {
            return false;
        }
        seen[side] = true;
    }
    seen == [true, true]
}

#[cfg(test)]
mod tests;
