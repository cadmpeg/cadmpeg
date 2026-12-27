// SPDX-License-Identifier: Apache-2.0
//! The extended prologue of an `UnStitch` scope (f3d.md §3.1).

use super::shared_frames::located_flag;
use super::shared_frames::marked_record_reference;
use crate::design::decode::text::fixed_relaxed_guid_text;
use crate::layout::{unstitch_group_tail as tail, unstitch_prologue_extended as head};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::located_references;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::unstitch::DesignUnstitchOperation;
use cadmpeg_f3d_native::records::identity::Located;

const NULL_LINK_GUID: &str = "00000000-0000-0000-0000-000000000000";

pub(super) fn decode(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<DesignUnstitchOperation> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.reference_count_offset()).ok()?;
    let bytes = bytes.get(..end)?;
    let at = |offset: usize| start.checked_add(offset);
    if !zeros_in(bytes, at(head::ZERO_RUN)?..at(head::MARKER)?)
        || View::u32_le_at(bytes, at(head::MARKER)?)? != head::MARKER_VALUE
        || *bytes.get(at(head::ZERO_FLAG)?)? != head::ZERO_FLAG_VALUE
        || View::u32_le_at(bytes, at(head::ZERO_WORD)?)? != head::ZERO_WORD_VALUE
    {
        return None;
    }
    let chain_selection = located_flag(bytes, at(head::SELECTION_FLAG)?)?;
    let mut view = View::over_retained(bytes);
    view.seek(at(head::IDENTITY_COUNT)?)?;
    let separated_bodies = located_references(&mut view, false)?;
    let consumed_bodies = located_references(&mut view, false)?;
    let cursor = view.position();
    if separated_bodies.is_empty() {
        return None;
    }
    let face_group = reference(bytes, cursor.checked_add(tail::FACE_GROUP)?)?;
    let (link, link_end) =
        fixed_relaxed_guid_text(bytes, cursor.checked_add(tail::LINK_GUID)?).ok()??;
    if View::u32_le_at(bytes, cursor.checked_add(tail::ONE_WORD)?)? != tail::ONE_WORD_VALUE
        || link.as_str() != NULL_LINK_GUID
        || link_end != cursor.checked_add(tail::ZERO_TAIL)?
        || cursor.checked_add(tail::LEN)? != end
        || !zeros_in(bytes, cursor.checked_add(tail::ZERO_TAIL)?..end)
        || scope.reference_members().values().next() != Some(&face_group.value)
    {
        return None;
    }
    Some(DesignUnstitchOperation {
        chain_selection,
        separated_bodies,
        consumed_bodies,
        face_group,
    })
}

fn reference(bytes: &[u8], at: usize) -> Option<Located<u32>> {
    Some(Located {
        value: marked_record_reference(bytes, at)?,
        offset: u64_from_index(at.checked_add(1)?),
    })
}
