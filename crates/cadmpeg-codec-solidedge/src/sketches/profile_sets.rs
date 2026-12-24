// SPDX-License-Identifier: Apache-2.0
//! Profile sets (`CLSID_JProfileSet`, `docs/formats/solidedge.md` §5.1):
//! groups of `CLSID_JProfile` objects that share one sketch frame and hold
//! cross-profile constraints in one sketch.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_ir::design::construction::FrameValue;

use super::current_members::TRAILING_LIST_MARKER;
use super::{PROFILE_CLASS, WORD};
use crate::layout::profile_set;
use crate::psm::{Cluster, Object, TypeTable};

/// The class name of a profile set object (§5.1).
pub(super) const PROFILE_SET_CLASS: &str = "CLSID_JProfileSet";

/// One parsed profile set: its object identifier and its member profiles in
/// stored order (first list, then second list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProfileSet {
    pub(super) id: u32,
    pub(super) profiles: Vec<u32>,
}

/// Index mapping each `CLSID_JProfile` identifier to its single owning
/// [`ProfileSet`], storing each set once so indexing uses linear memory.
#[derive(Debug, Default)]
pub(super) struct ProfileSets {
    sets: Vec<ProfileSet>,
    by_profile: BTreeMap<u32, usize>,
    pub(super) skipped: Vec<(u32, &'static str)>,
}

impl ProfileSets {
    pub(super) fn get(&self, profile: u32) -> Option<&ProfileSet> {
        self.by_profile
            .get(&profile)
            .and_then(|&i| self.sets.get(i))
    }
}

/// Read one counted list of `u32` profile identifiers at `count_at`, returning
/// the identifiers and the offset immediately after the list.
fn read_id_list(bytes: &[u8], count_at: usize) -> Option<(Vec<u32>, usize)> {
    let raw_count = View::u32_le_at(bytes, count_at)?;
    let first = count_at.checked_add(WORD)?;
    let remaining = bytes.len().checked_sub(first)?;
    let count = bounded_len(u64::from(raw_count), WORD, remaining)?;
    let mut ids = Vec::with_capacity(count);
    for index in 0..count {
        let at = first.checked_add(index.checked_mul(WORD)?)?;
        ids.push(View::u32_le_at(bytes, at)?);
    }
    let end = first.checked_add(count.checked_mul(WORD)?)?;
    Some((ids, end))
}

/// Parse a `CLSID_JProfileSet` object into its ordered unique `CLSID_JProfile`
/// member identifiers. `None` when the header, lists, or trailer do not match
/// §5.1, when an entry is repeated, or when an entry does not name a profile.
pub(super) fn parse(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
) -> Option<Vec<u32>> {
    let bytes = object.bytes;
    let class = bytes.get(profile_set::CLASS..profile_set::FIRST_COUNT)?;
    if bytes.get(profile_set::MARKER).copied() != Some(profile_set::MARKER_VALUE)
        || class != profile_set::CLASS_VALUE
    {
        return None;
    }
    let (mut profiles, after_first) = read_id_list(bytes, profile_set::FIRST_COUNT)?;
    let (second, after_second) = read_id_list(bytes, after_first)?;
    profiles.extend(second);
    let after = bytes.get(after_second..)?;
    let trailer = if after.get(..WORD) == Some(&[0, 0, 0, 0]) {
        after.get(WORD..)?
    } else {
        after
    };
    if trailer.get(..TRAILING_LIST_MARKER.len()) != Some(&TRAILING_LIST_MARKER[..]) {
        return None;
    }
    let mut seen = BTreeSet::new();
    for &id in &profiles {
        if !seen.insert(id) {
            return None;
        }
        if let Some(target) = cluster.object(id) {
            if types.class_name(target.form, target.flags) != Some(PROFILE_CLASS) {
                return None;
            }
        }
    }
    (!profiles.is_empty()).then_some(profiles)
}

/// Map each `CLSID_JProfile` object identifier to its owning [`ProfileSet`].
/// A profile listed by more than one parsed profile set is left unmapped so
/// grouping never merges conflicting sets. Malformed and conflicting sets are
/// recorded in [`ProfileSets::skipped`].
pub(super) fn index(cluster: &Cluster<'_>, types: &TypeTable) -> ProfileSets {
    let mut out = ProfileSets::default();
    let mut owner_of_profile = BTreeMap::<u32, usize>::new();
    let mut conflicted_sets = BTreeSet::<usize>::new();
    for object in cluster.objects() {
        if types.class_name(object.form, object.flags) != Some(PROFILE_SET_CLASS) {
            continue;
        }
        let Some(profiles) = parse(cluster, types, &object) else {
            out.skipped
                .push((object.id, "profile set record does not match layout"));
            continue;
        };
        let set_index = out.sets.len();
        out.sets.push(ProfileSet {
            id: object.id,
            profiles,
        });
        for &profile in &out.sets[set_index].profiles {
            if let Some(&prev) = owner_of_profile.get(&profile) {
                conflicted_sets.insert(prev);
                conflicted_sets.insert(set_index);
            } else {
                owner_of_profile.insert(profile, set_index);
            }
        }
    }
    for &set_index in &conflicted_sets {
        out.skipped.push((
            out.sets[set_index].id,
            "profile listed by more than one profile set; kept ungrouped",
        ));
    }
    out.by_profile = owner_of_profile
        .into_iter()
        .filter(|(_, set_index)| !conflicted_sets.contains(set_index))
        .collect();
    out
}

/// Whether all frames in `frames` are equal to the first frame.
pub(super) fn all_frames_equal(frames: &[&FrameValue]) -> bool {
    let Some((&first, rest)) = frames.split_first() else {
        return false;
    };
    rest.iter().all(|&frame| frame == first)
}

#[cfg(test)]
mod tests;
