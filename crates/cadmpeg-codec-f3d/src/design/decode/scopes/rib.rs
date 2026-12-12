// SPDX-License-Identifier: Apache-2.0
//! The prefix of a `Rib` or `Web` scope (f3d.md §3.1).

use super::shared_frames::marked_record_reference;
use crate::design::decode::text::fixed_relaxed_guid_text;
use crate::layout::{
    rib_scope_head as rib_head, rib_scope_head_no_block as rib_no_block_head,
    rib_scope_tail as tail, rib_wall_controls as wall, web_scope_head as web_head,
    web_scope_head_no_block as web_no_block_head,
};
use crate::records::feature::rib::DesignRibOperation;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;
use cadmpeg_core::decode::{u64_from_index, View};
use std::collections::HashMap;

pub(super) const RIB_TYPE_GUID: &str = "3ADC8F37-EE17-4A94-AFC6-36188081F201";
pub(super) const WEB_TYPE_GUID: &str = "0D9CECE3-B155-4796-8422-2F1F29C072AC";
const RIB_TYPE_VERSION: u32 = 5;
const WEB_TYPE_VERSION: u32 = 2;
const MARKED_REFERENCE_LEN: usize = 11;
const NULL_REFERENCE: u8 = 0;
const NULL_LINK_GUID: &str = "00000000-0000-0000-0000-000000000000";
const EXTENT_TO_NEXT: u32 = 0;
const EXTENT_BY_DEPTH: u32 = 1;

/// The head offsets of one scope form.
struct Head {
    property_presence: u8,
    zero_word: Option<usize>,
    extended: Option<usize>,
    one_word: usize,
    first_curve: usize,
    group_marker: usize,
    group_count: usize,
    len: usize,
}

const RIB_HEAD: Head = Head {
    property_presence: rib_head::PROPERTY_PRESENCE_VALUE,
    zero_word: Some(rib_head::ZERO_WORD),
    extended: None,
    one_word: rib_head::ONE_WORD,
    first_curve: rib_head::FIRST_CURVE,
    group_marker: rib_head::GROUP_MARKER,
    group_count: rib_head::GROUP_COUNT,
    len: rib_head::LEN,
};

const RIB_NO_BLOCK_HEAD: Head = Head {
    property_presence: rib_no_block_head::PROPERTY_PRESENCE_VALUE,
    zero_word: None,
    extended: None,
    one_word: rib_no_block_head::ONE_WORD,
    first_curve: rib_no_block_head::FIRST_CURVE,
    group_marker: rib_no_block_head::GROUP_MARKER,
    group_count: rib_no_block_head::GROUP_COUNT,
    len: rib_no_block_head::LEN,
};

const WEB_HEAD: Head = Head {
    property_presence: web_head::PROPERTY_PRESENCE_VALUE,
    zero_word: Some(web_head::ZERO_WORD),
    extended: Some(web_head::EXTENDED),
    one_word: web_head::ONE_WORD,
    first_curve: web_head::FIRST_CURVE,
    group_marker: web_head::GROUP_MARKER,
    group_count: web_head::GROUP_COUNT,
    len: web_head::LEN,
};

const WEB_NO_BLOCK_HEAD: Head = Head {
    property_presence: web_no_block_head::PROPERTY_PRESENCE_VALUE,
    zero_word: None,
    extended: Some(web_no_block_head::EXTENDED),
    one_word: web_no_block_head::ONE_WORD,
    first_curve: web_no_block_head::FIRST_CURVE,
    group_marker: web_no_block_head::GROUP_MARKER,
    group_count: web_no_block_head::GROUP_COUNT,
    len: web_no_block_head::LEN,
};

/// The prefix of a `Rib` or `Web` scope whose type registration and every
/// stored field match the layout, else `None`.
pub(super) fn decode(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &HashMap<u64, (&str, u32)>,
) -> Option<DesignRibOperation> {
    let (guid, version, heads) = match scope.kind() {
        DesignFeatureKind::Rib => (
            RIB_TYPE_GUID,
            RIB_TYPE_VERSION,
            [RIB_HEAD, RIB_NO_BLOCK_HEAD],
        ),
        DesignFeatureKind::Web => (
            WEB_TYPE_GUID,
            WEB_TYPE_VERSION,
            [WEB_HEAD, WEB_NO_BLOCK_HEAD],
        ),
        _ => return None,
    };
    let (stored_guid, stored_version) = types.get(&u64::from(scope.record_index))?;
    if !stored_guid.eq_ignore_ascii_case(guid) || *stored_version != version {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.reference_count_offset()).ok()?;
    let bytes = bytes.get(..end)?;
    let at = |offset: usize| start.checked_add(offset);
    let members = scope.reference_members();
    let named = |record: u32| members.values().any(|member| *member == record);
    let reference = |at: usize| {
        marked_record_reference(bytes, at)
            .filter(|record| named(*record))
            .map(|record| Located {
                value: record,
                offset: u64_from_index(at + 1),
            })
    };

    let presence = *bytes.get(at(rib_head::PROPERTY_PRESENCE)?)?;
    let head = heads
        .into_iter()
        .find(|head| head.property_presence == presence)?;
    let empty_block = match head.zero_word {
        Some(offset) => View::u32_le_at(bytes, at(offset)?)? == rib_head::ZERO_WORD_VALUE,
        None => true,
    };
    if bytes.get(at(rib_head::ZERO_RUN)?..at(rib_head::PROPERTY_PRESENCE)?)?
        != [0; rib_head::PROPERTY_PRESENCE - rib_head::ZERO_RUN]
        || !empty_block
        || View::u32_le_at(bytes, at(head.one_word)?)? != rib_head::ONE_WORD_VALUE
        || *bytes.get(at(head.group_marker)?)? != rib_head::GROUP_MARKER_VALUE
    {
        return None;
    }
    let extended = match head.extended {
        Some(offset) => Some(flag(bytes, at(offset)?)?),
        None => None,
    };
    let first_curve = Located {
        value: View::u64_le_at(bytes, at(head.first_curve)?)?,
        offset: u64_from_index(at(head.first_curve)?),
    };
    let mut cursor = at(head.len)?;
    let count = usize::try_from(View::u32_le_at(bytes, at(head.group_count)?)?).ok()?;
    if count == 0 || count.checked_mul(MARKED_REFERENCE_LEN)? > end.checked_sub(cursor)? {
        return None;
    }
    let mut profile_groups = Vec::new();
    for _ in 0..count {
        profile_groups.push(reference(cursor)?);
        cursor = cursor.checked_add(MARKED_REFERENCE_LEN)?;
    }

    let controls = bytes.get(cursor..cursor.checked_add(wall::LEN)?)?;
    if controls[wall::ZERO_FIRST] != wall::ZERO_FIRST_VALUE
        || controls[wall::ZERO_SECOND] != wall::ZERO_SECOND_VALUE
        || controls[wall::ZERO_THIRD] != wall::ZERO_THIRD_VALUE
    {
        return None;
    }
    let flipped = flag(bytes, cursor + wall::FLIPPED)?;
    let symmetric = flag(bytes, cursor + wall::SYMMETRIC)?;
    cursor += wall::LEN;

    let depth_owner = if *bytes.get(cursor)? == NULL_REFERENCE {
        cursor += 1;
        None
    } else {
        let depth = reference(cursor)?;
        cursor = cursor.checked_add(MARKED_REFERENCE_LEN)?;
        Some(depth)
    };
    let mut owner = || {
        let owner = reference(cursor)?;
        cursor = cursor.checked_add(MARKED_REFERENCE_LEN)?;
        Some(owner)
    };
    let draft_owner = owner()?;
    let fillet_owner = owner()?;
    let thickness_owner = owner()?;

    let extent = View::u32_le_at(bytes, cursor.checked_add(tail::EXTENT)?)?;
    let expected = if depth_owner.is_some() {
        EXTENT_BY_DEPTH
    } else {
        EXTENT_TO_NEXT
    };
    let body_group = reference(cursor.checked_add(tail::BODY_GROUP)?)?;
    let (link, link_end) =
        fixed_relaxed_guid_text(bytes, cursor.checked_add(tail::LINK_GUID)?).ok()??;
    if extent != expected
        || View::u32_le_at(bytes, cursor.checked_add(tail::ONE_WORD)?)? != tail::ONE_WORD_VALUE
        || link.as_str() != NULL_LINK_GUID
        || link_end != cursor.checked_add(tail::ZERO_TAIL)?
        || cursor.checked_add(tail::LEN)? != end
        || bytes
            .get(cursor.checked_add(tail::ZERO_TAIL)?..end)?
            .iter()
            .any(|byte| *byte != 0)
    {
        return None;
    }
    Some(DesignRibOperation {
        first_curve,
        profile_groups,
        flipped,
        symmetric,
        extended,
        depth_owner,
        draft_owner,
        fillet_owner,
        thickness_owner,
        body_group,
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
