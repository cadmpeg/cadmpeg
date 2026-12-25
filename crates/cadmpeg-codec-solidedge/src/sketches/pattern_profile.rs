// SPDX-License-Identifier: Apache-2.0
//! Pattern profiles with an inline member list
//! (`docs/formats/solidedge.md` §5.4).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_ir::design::construction::FrameValue;

use super::{
    current_members, frame_at, member_ids, profile_list, PATTERN_PROFILE_CLASS, PROFILE_CLASS, WORD,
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

/// Index mapping each curve member identifier to the profiles whose current
/// member list (§5.1) contains it.
pub(super) fn build_source_index(
    cluster: &Cluster<'_>,
    types: &TypeTable,
) -> BTreeMap<u32, Vec<u32>> {
    let mut index = BTreeMap::<u32, BTreeSet<u32>>::new();
    for object in cluster.objects() {
        if types.class_name(object.form, object.flags) != Some(PROFILE_CLASS) {
            continue;
        }
        let Some(tables) = profile_list(cluster, types, &object)
            .ok()
            .and_then(|(list, _, _)| {
                let first = member_ids(&list)?;
                Some(current_members::read_tables(&list, first))
            })
        else {
            continue;
        };
        for member in tables.members {
            if tables.fallback && current_members::is_sentinel(member) {
                continue;
            }
            index.entry(member).or_default().insert(object.id);
        }
    }
    index
        .into_iter()
        .map(|(member, profiles)| (member, profiles.into_iter().collect()))
        .collect()
}

/// The profiles whose current member list (§5.1) contains an identifier of
/// `members`.
pub(super) fn source_profiles(index: &BTreeMap<u32, Vec<u32>>, members: &[u32]) -> Vec<u32> {
    let mut found = BTreeSet::new();
    for member in members {
        if let Some(profiles) = index.get(member) {
            found.extend(profiles.iter().copied());
        }
    }
    found.into_iter().collect()
}

#[cfg(test)]
mod tests;
