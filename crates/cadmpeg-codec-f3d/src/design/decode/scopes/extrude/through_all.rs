// SPDX-License-Identifier: Apache-2.0
//! The two frames of a solid cut that goes through all on both sides.

use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::Utf16Controls;

use super::frame_layouts::{
    is_solid_cut, stream_offsets, FixedLayout, ScopeFrame, CLASS_323_THROUGH_ALL,
    CLASS_349_THROUGH_ALL,
};
use super::shifted_prefix_holds;
use crate::design::decode::scopes::prologue_fields::{nullable_slots, u32_pair_at, unit_normal_at};
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::design::decode::scopes::shared_frames::zeros_in;
use crate::layout::class_349_two_sided_through_all_extrude_frame as full;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded_view;
use cadmpeg_f3d_native::records::feature::derived_context::ZERO_GUID;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudePrologue;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

const FIRST_TAPER_SLOT: usize = 5;
const SECOND_TAPER: usize = full::SECOND_TAPER_REFERENCE - full::SECOND_SIDE_EXTENT;

/// One frame, with the places in the reference table that its slots and its
/// second taper reference name.
pub(super) struct ThroughAll {
    layout: &'static FixedLayout,
    slots: [Option<usize>; 7],
    second_taper: usize,
    groups: bool,
}

static FULL: ThroughAll = ThroughAll {
    layout: &CLASS_349_THROUGH_ALL,
    slots: [None, None, None, Some(10), Some(7), Some(6), Some(4)],
    second_taper: 9,
    groups: true,
};

static COMPACT: ThroughAll = ThroughAll {
    layout: &CLASS_323_THROUGH_ALL,
    slots: [None, None, None, Some(8), Some(5), Some(4), None],
    second_taper: 7,
    groups: false,
};

impl ThroughAll {
    pub(super) fn of(frame: ScopeFrame<'_>) -> Option<&'static Self> {
        [&COMPACT, &FULL]
            .into_iter()
            .find(|form| form.layout.matches(frame))
    }

    /// Whether one of two sides goes through all and the other has no extent
    /// that another layout reads at this place.
    pub(super) fn states_through_all(&self, bytes: &[u8], start: usize) -> Option<bool> {
        let direction = View::u32_le_at(bytes, start.checked_add(full::DIRECTION)?)?;
        let codes = u32_pair_at(bytes, stream_offsets(start, self.layout.side_extents)?)?;
        Some(
            direction == full::DIRECTION_VALUE
                && codes.contains(&full::FIRST_SIDE_EXTENT_VALUE)
                && !codes.iter().any(|code| matches!(code, 1..=3)),
        )
    }

    pub(super) fn read(
        &self,
        bytes: &[u8],
        start: usize,
        references: &[u32],
    ) -> Option<DesignExtrudePrologue> {
        let at = |offset: usize| start.checked_add(offset);
        let member = |ordinal: usize| references.get(ordinal).copied();
        let [first, second] = stream_offsets(start, self.layout.side_extents)?;
        let second_taper = second.checked_add(SECOND_TAPER)?;
        let slots = nullable_slots(bytes, at(full::ABSENT_SLOTS)?, false)?;
        if !zeros_in(bytes, at(full::ZERO_RUN_9)?..at(full::PREFIX_CONSTANT)?)
            || !shifted_prefix_holds(bytes, start, full::OPERATION)?
            || !zeros_in(bytes, at(full::NORMAL_PADDING)?..at(full::PROFILE_NORMAL)?)
            || slots != (self.slots.map(|slot| slot.and_then(member)), first)
            || !zeros_in(bytes, first.checked_add(4)?..second)
            || !zeros_in(bytes, second.checked_add(4)?..second_taper)
            || marked_record_reference(bytes, second_taper)? != member(self.second_taper)?
            || (self.groups && !groups_hold(bytes, start, references)?)
        {
            return None;
        }
        unit_normal_at(bytes, at(full::PROFILE_NORMAL)?)?;
        self.layout
            .read(bytes, start)
            .filter(|prologue| is_solid_cut(*prologue) && !prologue.direction_reversed())
    }
}

fn groups_hold(bytes: &[u8], start: usize, references: &[u32]) -> Option<bool> {
    let at = |offset: usize| start.checked_add(offset);
    let word = |offset: usize| View::u32_le_at(bytes, at(offset)?);
    let reference = |offset: usize| marked_record_reference(bytes, at(offset)?);
    let (guid, guid_end) =
        lp_utf16_bounded_view(bytes, at(full::NULL_GUID)?, 36..=36, Utf16Controls::Allow)?;
    Some(
        zeros_in(
            bytes,
            at(full::PROFILE_GROUP_PADDING)?..at(full::PROFILE_GROUP_COUNT)?,
        ) && word(full::PROFILE_GROUP_COUNT)? == full::PROFILE_GROUP_COUNT_VALUE
            && reference(full::PROFILE_GROUP_REFERENCE)? == *references.get(2)?
            && zeros_in(
                bytes,
                at(full::BODY_GROUP_PADDING)?..at(full::BODY_GROUP_COUNT)?,
            )
            && word(full::BODY_GROUP_COUNT)? == full::BODY_GROUP_COUNT_VALUE
            && reference(full::BODY_GROUP_REFERENCE)? == *references.first()?
            && guid.chars().eq(ZERO_GUID.chars())
            && guid_end == at(full::REFERENCE_COUNT_PADDING)?
            && zeros_in(bytes, guid_end..at(full::REFERENCE_COUNT)?)
            && word(full::REFERENCE_COUNT)? == full::REFERENCE_COUNT_VALUE,
    )
}

pub(crate) fn taper_parameters_match<'a>(
    scope: &DesignParameterScope,
    parameters: impl IntoIterator<Item = &'a cadmpeg_f3d_native::records::parameters::DesignParameter>,
) -> bool {
    let form = ScopeFrame::of(scope)
        .and_then(ThroughAll::of)
        .unwrap_or(&FULL);
    let mut seen = [false; 2];
    for parameter in parameters {
        let (side, ordinal) = match parameter.source_kind().as_str() {
            "TaperAngle" => (0, form.slots[FIRST_TAPER_SLOT]),
            "Side2TaperAngle" => (1, Some(form.second_taper)),
            _ => return false,
        };
        let owner = ordinal.and_then(|ordinal| scope.reference_members().values().nth(ordinal));
        if seen[side] || owner.is_none() || parameter.owner_record_index().as_ref() != owner {
            return false;
        }
        seen[side] = true;
    }
    seen == [true, true]
}
