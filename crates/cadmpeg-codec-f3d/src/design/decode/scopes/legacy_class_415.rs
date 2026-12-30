// SPDX-License-Identifier: Apache-2.0
//! Parse the legacy class-415 Extrude grammar variants.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::extrude::frame_layouts::{ScopeFrame, CLASS_415_DISTANCE, CLASS_415_TO_FACE};
use super::prologue_fields::unit_normal_at;
use super::shared_frames::marked_record_reference;
use crate::layout::legacy_class_415_one_sided_to_face_extrude_prefix as to_face;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::marked_references;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudePrologue};

pub(super) fn exact_one_sided_extrude_prologue(
    bytes: &[u8],
    start: usize,
    frame: ScopeFrame<'_>,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    let layout = [&CLASS_415_TO_FACE, &CLASS_415_DISTANCE]
        .into_iter()
        .find(|layout| layout.matches(frame))?;
    let at = |offset: usize| start.checked_add(offset);
    let marker = at(to_face::OPERATION_PREFIX_MARKER)?;
    if View::u32_le_at(bytes, at(to_face::PREFIX_CONSTANT)?)? != to_face::PREFIX_CONSTANT_VALUE
        || !zeros_in(bytes, at(to_face::ZERO_RUN_3)?..marker)
        || bytes.get(marker) != Some(&to_face::OPERATION_PREFIX_MARKER_VALUE)
        || !zeros_in(
            bytes,
            at(to_face::ZERO_RUN_3_AFTER_START)?..at(to_face::PROFILE_NORMAL)?,
        )
        || usize::try_from(View::u32_le_at(bytes, reference_count_at)?) != Ok(frame.references)
    {
        return None;
    }
    unit_normal_at(bytes, at(to_face::PROFILE_NORMAL)?)?;
    let prologue = layout.read(bytes, start)?;
    if prologue.extent() == Some(DesignExtrudeExtent::OneSidedToFace) {
        let reference = marked_record_reference(bytes, at(to_face::FIRST_SIDE_OFFSET_REFERENCE)?)?;
        if !reference_members.contains(&reference) {
            return None;
        }
    }
    let mut view = View::over_retained(bytes);
    view.seek(reference_count_at)?;
    if marked_references(&mut view)? != reference_members {
        return None;
    }
    Some(prologue)
}
