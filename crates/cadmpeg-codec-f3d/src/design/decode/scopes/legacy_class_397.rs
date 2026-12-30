// SPDX-License-Identifier: Apache-2.0
//! Parse the legacy class-397 symmetric-distance Extrude grammar.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::extrude::frame_layouts::{ScopeFrame, CLASS_397_SYMMETRIC};
use super::prologue_fields::{reference_slots_end, unit_normal_at};
use crate::design::decode::text::fixed_guid_end;
use crate::layout::legacy_class_397_symmetric_extrude_frame as symmetric;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudePrologue;

pub(super) fn exact_symmetric_extrude_prologue(
    bytes: &[u8],
    start: usize,
    frame: ScopeFrame<'_>,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    if !CLASS_397_SYMMETRIC.matches(frame) {
        return None;
    }
    let at = |offset: usize| start.checked_add(offset);
    let reference_count = at(symmetric::REFERENCE_COUNT)?;
    if View::u32_le_at(bytes, at(symmetric::PREFIX_CONSTANT)?)? != symmetric::PREFIX_CONSTANT_VALUE
        || !zeros_in(
            bytes,
            at(const { symmetric::PREFIX_CONSTANT + 4 })?..at(symmetric::OPERATION)?,
        )
        || !zeros_in(
            bytes,
            at(const { symmetric::FIRST_SIDE_EXTENT + 4 })?..at(symmetric::SECOND_SIDE_EXTENT)?,
        )
        || View::u32_le_at(bytes, reference_count)? != symmetric::REFERENCE_COUNT_VALUE
    {
        return None;
    }
    unit_normal_at(bytes, at(symmetric::PROFILE_NORMAL)?)?;
    let slot_end = reference_slots_end(
        bytes,
        at(symmetric::REFERENCE_SLOTS)?,
        [true, true, true, true, false, true, false],
        reference_members,
    )?;
    let guid_end = fixed_guid_end(bytes, at(symmetric::GUID)?)?;
    (slot_end == at(symmetric::FIRST_SIDE_EXTENT)? && zeros_in(bytes, guid_end..reference_count))
        .then(|| CLASS_397_SYMMETRIC.read(bytes, start))
        .flatten()
}
