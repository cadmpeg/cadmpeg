// SPDX-License-Identifier: Apache-2.0
//! Pattern profiles with an inline member list
//! (`docs/formats/solidedge.md` §5.4).

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_ir::design::construction::FrameValue;

use super::{
    current_members, frame_at, member_ids, profile_list, read_profile, PATTERN_PROFILE_CLASS,
    PROFILE_CLASS, WORD,
};
use crate::layout::pattern_profile;
use crate::psm::{Cluster, Object, TypeTable};

/// Bytes between the repeated member count and the first curve entry.
const ENTRY_PREFIX: usize = 2;

/// The bytes of the curve entry with tag `tag`, tag included.
fn entry_size(tag: u8) -> Option<usize> {
    match tag {
        b'g' => Some(49),
        b't' => Some(58),
        b's' => Some(42),
        _ => None,
    }
}

/// The inline member identifiers of pattern profile `object`. `None` for an
/// object of another class and for a pattern profile without the repeated
/// member count of the inline form.
pub(super) fn members(types: &TypeTable, object: &Object<'_>) -> Option<Vec<u32>> {
    if types.class_name(object.form, object.flags) != Some(PATTERN_PROFILE_CLASS) {
        return None;
    }
    let bytes = object.bytes;
    let stored = View::u32_le_at(bytes, pattern_profile::MEMBER_COUNT)?;
    let remaining = bytes.len().checked_sub(pattern_profile::FIRST_MEMBER)?;
    let count = bounded_len(u64::from(stored), WORD, remaining)?;
    if count == 0 {
        return None;
    }
    let repeat = WORD
        .checked_mul(count)?
        .checked_add(pattern_profile::FIRST_MEMBER)?;
    if View::u32_le_at(bytes, repeat)? != stored {
        return None;
    }
    (0..count)
        .map(|index| View::u32_le_at(bytes, pattern_profile::FIRST_MEMBER + WORD * index))
        .collect()
}

/// The frame of pattern profile `object` with `members` inline members. It
/// follows one curve entry for each member.
pub(super) fn frame(object: &Object<'_>, members: usize) -> Result<FrameValue, String> {
    let unread = || "its frame does not read".to_owned();
    let mut at = members
        .checked_add(1)
        .and_then(|words| words.checked_mul(WORD))
        .and_then(|span| span.checked_add(pattern_profile::FIRST_MEMBER + ENTRY_PREFIX))
        .ok_or_else(unread)?;
    for _ in 0..members {
        let tag = *object.bytes.get(at).ok_or_else(unread)?;
        let size = entry_size(tag).ok_or_else(|| {
            format!(
                "a curve entry with tag {tag:#04x} has no known size, so its frame does not read"
            )
        })?;
        at = at.checked_add(size).ok_or_else(unread)?;
    }
    frame_at(object.bytes, at).ok_or_else(unread)
}

/// Whether `id` names a profile, or a pattern profile with inline members.
pub(super) fn names_profile(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> bool {
    cluster.object(id).is_some_and(|target| {
        types.class_name(target.form, target.flags) == Some(PROFILE_CLASS)
            || members(types, &target).is_some()
    })
}

/// The profiles with an identifier of `members` in their member list, or with a
/// curve of `members` that they take from the second member table (§5.1).
pub(super) fn source_profiles(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    members: &[u32],
) -> Vec<u32> {
    cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(PROFILE_CLASS))
        .filter(|object| {
            profile_list(cluster, types, object)
                .ok()
                .and_then(|(list, _)| member_ids(&list).map(|listed| (list, listed)))
                .is_some_and(|(list, listed)| {
                    members.iter().any(|id| listed.contains(id))
                        || (current_members::replacements(cluster, types, &list, &listed)
                            .values()
                            .any(|id| members.contains(id))
                            && states_current(cluster, types, object.id, members))
                })
        })
        .map(|object| object.id)
        .collect()
}

/// Whether profile `id` states a curve of `members` that only its second member
/// table names.
fn states_current(cluster: &Cluster<'_>, types: &TypeTable, id: u32, members: &[u32]) -> bool {
    read_profile(cluster, types, id).is_ok_and(|profile| {
        members
            .iter()
            .any(|member| profile.current.contains(member))
    })
}

#[cfg(test)]
mod tests;
