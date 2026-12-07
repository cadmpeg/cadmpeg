// SPDX-License-Identifier: Apache-2.0
//! The extended prologue of an `UnStitch` scope (f3d.md §3.1).

use super::shared_frames::marked_record_reference;
use crate::design::decode::text::fixed_relaxed_guid_text;
use crate::layout::{unstitch_group_tail as tail, unstitch_prologue_extended as head};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::unstitch::DesignUnstitchOperation;
use crate::records::identity::Located;
use cadmpeg_core::decode::{u64_from_index, View};

const MARKED_REFERENCE_LEN: usize = 11;
const COUNT_LEN: usize = 4;
const NULL_LINK_GUID: &str = "00000000-0000-0000-0000-000000000000";
const ADMITTED_CONSUMED_BODIES: usize = 1;

/// The extended prologue of an `UnStitch` scope whose every stored field
/// matches the layout and whose face group heads the ordered-reference table,
/// else `None`.
pub(super) fn decode(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<DesignUnstitchOperation> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.reference_count_offset()).ok()?;
    let bytes = bytes.get(..end)?;
    let at = |offset: usize| start.checked_add(offset);
    if bytes
        .get(at(head::ZERO_RUN)?..at(head::MARKER)?)?
        .iter()
        .any(|byte| *byte != 0)
        || View::u32_le_at(bytes, at(head::MARKER)?)? != head::MARKER_VALUE
        || *bytes.get(at(head::ZERO_FLAG)?)? != head::ZERO_FLAG_VALUE
        || View::u32_le_at(bytes, at(head::ZERO_WORD)?)? != head::ZERO_WORD_VALUE
    {
        return None;
    }
    let chain_selection = flag(bytes, at(head::SELECTION_FLAG)?)?;
    let mut cursor = at(head::IDENTITY_COUNT)?;
    let separated_bodies = references(bytes, &mut cursor)?;
    let consumed = references(bytes, &mut cursor)?;
    if separated_bodies.is_empty() || consumed.len() > ADMITTED_CONSUMED_BODIES {
        return None;
    }
    let face_group = reference(bytes, cursor.checked_add(tail::FACE_GROUP)?)?;
    let (link, link_end) =
        fixed_relaxed_guid_text(bytes, cursor.checked_add(tail::LINK_GUID)?).ok()??;
    if View::u32_le_at(bytes, cursor.checked_add(tail::ONE_WORD)?)? != tail::ONE_WORD_VALUE
        || link.as_str() != NULL_LINK_GUID
        || link_end != cursor.checked_add(tail::ZERO_TAIL)?
        || cursor.checked_add(tail::LEN)? != end
        || bytes
            .get(cursor.checked_add(tail::ZERO_TAIL)?..end)?
            .iter()
            .any(|byte| *byte != 0)
        || scope.reference_members().values().next() != Some(&face_group.value)
    {
        return None;
    }
    Some(DesignUnstitchOperation {
        chain_selection,
        separated_bodies,
        consumed_body: consumed.into_iter().next(),
        face_group,
    })
}

/// The counted run of marked references at `cursor`, which moves past it.
fn references(bytes: &[u8], cursor: &mut usize) -> Option<Vec<Located<u32>>> {
    let count = usize::try_from(View::u32_le_at(bytes, *cursor)?).ok()?;
    let mut at = cursor.checked_add(COUNT_LEN)?;
    if count.checked_mul(MARKED_REFERENCE_LEN)? > bytes.len().checked_sub(at)? {
        return None;
    }
    let mut run = Vec::new();
    for _ in 0..count {
        run.push(reference(bytes, at)?);
        at = at.checked_add(MARKED_REFERENCE_LEN)?;
    }
    *cursor = at;
    Some(run)
}

fn reference(bytes: &[u8], at: usize) -> Option<Located<u32>> {
    Some(Located {
        value: marked_record_reference(bytes, at)?,
        offset: u64_from_index(at.checked_add(1)?),
    })
}

/// The byte at `at` read as `0` or `1`.
fn flag(bytes: &[u8], at: usize) -> Option<Located<bool>> {
    let value = match *bytes.get(at)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    Some(Located {
        value,
        offset: u64_from_index(at),
    })
}

#[cfg(test)]
mod tests;
