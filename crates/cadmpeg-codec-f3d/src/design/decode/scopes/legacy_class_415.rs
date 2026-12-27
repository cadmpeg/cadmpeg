// SPDX-License-Identifier: Apache-2.0
//! Parse the legacy class-415 Extrude grammar variants.

use super::extrude::frame_layouts::{ScopeFrame, CLASS_415_DISTANCE, CLASS_415_TO_FACE};
use super::prologue_fields::unit_normal_at;
use super::shared_frames::marked_record_reference;
use super::shared_frames::zeros_in;
use crate::layout::legacy_class_415_one_sided_to_face_extrude_prefix as to_face;
use crate::layout::legacy_class_415_symmetric_extrude_prefix as symmetric;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudePrologue};

pub(super) fn is_symmetric_distance_layout(frame: ScopeFrame<'_>) -> bool {
    frame.classes == ("415", "265")
        && frame.reference_count == symmetric::REFERENCE_COUNT
        && matches!((frame.length, frame.references), (447, 5) | (469, 7))
}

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
    let first_reference_marker = reference_count_at.checked_add(4)?;
    for (ordinal, record_index) in reference_members.iter().enumerate() {
        let marker = first_reference_marker.checked_add(ordinal.checked_mul(11)?)?;
        if marked_record_reference(bytes, marker)? != *record_index {
            return None;
        }
    }
    Some(prologue)
}
