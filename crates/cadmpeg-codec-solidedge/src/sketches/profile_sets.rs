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
/// grouping never merges conflicting sets.
pub(super) fn index(cluster: &Cluster<'_>, types: &TypeTable) -> BTreeMap<u32, ProfileSet> {
    let mut by_profile = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    for object in cluster.objects() {
        if types.class_name(object.form, object.flags) != Some(PROFILE_SET_CLASS) {
            continue;
        }
        let Some(profiles) = parse(cluster, types, &object) else {
            continue;
        };
        let set = ProfileSet {
            id: object.id,
            profiles: profiles.clone(),
        };
        for profile in profiles {
            if ambiguous.contains(&profile) {
                continue;
            }
            if by_profile.insert(profile, set.clone()).is_some() {
                by_profile.remove(&profile);
                ambiguous.insert(profile);
            }
        }
    }
    by_profile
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
