// SPDX-License-Identifier: Apache-2.0
//! The groups of a predecessor chain that name no carrier
//! (`docs/formats/solidedge.md` §4.2): pattern groups that list the parts
//! they hold, and mirror groups that list the parts they created.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;

use super::{counted_names, group_carrier, GROUP_CLASS};
use crate::layout::{feature_predecessor, group_member_slots, group_mirror_slots};
use crate::patterns::PLANE_CLASS;
use crate::psm::{Cluster, Object, TypeTable};

/// The function name that a pattern group stores in its own object.
const PATTERN_FUNCTION: &[u8] = b"JMUserDefinedPatternFunction";
/// The function name that a mirror group stores in its own object.
const MIRROR_FUNCTION: &[u8] = b"JMMirrorCopyFunction";
/// The bytes from one identifier of a member or seed list to the next.
const REFERENCE_STRIDE: usize = 20;
/// The bytes from the last member identifier to the predecessor identifier.
const PREVIOUS_AFTER_LAST_MEMBER: usize = 28;
/// The two forms of a result list: the bytes from the count to the first
/// identifier, and from one identifier to the next.
const RESULT_LISTS: [(usize, usize); 2] = [(5, 13), (16, 16)];

/// The groups that have a place in a chain.
#[derive(Debug, Default)]
pub(super) struct Placed {
    /// The members of each pattern group, a run of the chain.
    pub(super) folders: BTreeMap<u32, Vec<u32>>,
    /// The created parts of each mirror group, a run of the chain.
    pub(super) mirrors: BTreeMap<u32, Vec<u32>>,
}

impl Placed {
    /// The chain `order` with each mirror group in place of the parts that it
    /// created.
    pub(super) fn replace_copies(&self, order: &[u32]) -> Vec<u32> {
        let heads: BTreeMap<u32, u32> = self
            .mirrors
            .iter()
            .filter_map(|(&group, copies)| Some((*copies.first()?, group)))
            .collect();
        let copies: BTreeSet<u32> = self.mirrors.values().flatten().copied().collect();
        order
            .iter()
            .filter_map(|id| match heads.get(id) {
                Some(&group) => Some(group),
                None => (!copies.contains(id)).then_some(*id),
            })
            .collect()
    }

    /// The objects that the mirror groups stand for: the parts that each one
    /// created, and the group that holds those parts.
    pub(super) fn replaced(&self, cluster: &Cluster<'_>, types: &TypeTable) -> Vec<u32> {
        let holders = self
            .mirrors
            .keys()
            .filter_map(|&id| result_group(cluster, types, &cluster.object(id)?));
        self.mirrors
            .values()
            .flatten()
            .copied()
            .chain(holders)
            .collect()
    }

    /// The listed feature that a rollback position at `id` names: the last
    /// member of a pattern group, or the mirror group that created a part.
    pub(super) fn last_feature(&self, id: u32) -> u32 {
        if let Some(&member) = self.folders.get(&id).and_then(|members| members.last()) {
            return member;
        }
        self.mirrors
            .iter()
            .find(|(_, copies)| copies.contains(&id))
            .map_or(id, |(&group, _)| group)
    }
}

/// The parts that a pattern group lists and the item that precedes the group,
/// or 0 where the group does not state it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PartGroup {
    members: Vec<u32>,
    previous: u32,
}

/// What a mirror group states after its function name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MirrorGroup {
    /// The part before the first created part.
    previous: u32,
    pub(crate) plane: u32,
    /// The mirrored parts and groups, in stored order.
    pub(crate) seeds: Vec<u32>,
}

/// The offset after the only counted function name of a group, when that name
/// is `function`.
fn function_end(bytes: &[u8], function: &[u8]) -> Option<usize> {
    let mut names = counted_names(bytes);
    let (name, end) = names.next()?;
    (name == function && names.next().is_none()).then_some(end)
}

/// The `count` identifiers from `first`, `stride` bytes apart. `None` for no
/// identifier, and at the first one that does not read or does not pass
/// `known`.
fn identifiers(
    bytes: &[u8],
    first: usize,
    stride: usize,
    count: u32,
    known: impl Fn(u32) -> bool,
) -> Option<Vec<u32>> {
    let count = usize::try_from(count).ok()?;
    if count == 0 || stride == 0 {
        return None;
    }
    let last_offset = count.checked_sub(1)?.checked_mul(stride)?;
    let end = first.checked_add(last_offset)?.checked_add(4)?;
    if end > bytes.len() {
        return None;
    }
    let mut found = Vec::with_capacity(count);
    let mut at = first;
    for _ in 0..count {
        found.push(View::u32_le_at(bytes, at).filter(|&id| known(id))?);
        at = at.checked_add(stride)?;
    }
    Some(found)
}

/// Read the member list and the predecessor of a pattern group.
fn part_group(bytes: &[u8]) -> Option<PartGroup> {
    use group_member_slots as slots;
    let end = function_end(bytes, PATTERN_FUNCTION)?;
    let word = |offset: usize| View::u32_le_at(bytes, end.checked_add(offset)?);
    if word(slots::TAG)? != slots::TAG_VALUE || word(slots::MARK)? != slots::MARK_VALUE {
        return None;
    }
    let first = end.checked_add(slots::FIRST_MEMBER)?;
    let count = word(slots::COUNT)?;
    let members = identifiers(bytes, first, REFERENCE_STRIDE, count, |_| true)?;
    let last = members
        .len()
        .checked_sub(1)?
        .checked_mul(REFERENCE_STRIDE)?;
    let previous = View::u32_le_at(
        bytes,
        first
            .checked_add(last)?
            .checked_add(PREVIOUS_AFTER_LAST_MEMBER)?,
    )?;
    Some(PartGroup { members, previous })
}

/// Read the predecessor, plane and seeds of a mirror group.
pub(crate) fn mirror_group(bytes: &[u8]) -> Option<MirrorGroup> {
    use group_mirror_slots as slots;
    let end = function_end(bytes, MIRROR_FUNCTION)?;
    let word = |offset: usize| View::u32_le_at(bytes, end.checked_add(offset)?);
    if word(slots::TAG)? != slots::TAG_VALUE || word(slots::MARK)? != slots::MARK_VALUE {
        return None;
    }
    Some(MirrorGroup {
        previous: word(feature_predecessor::PREVIOUS)?,
        plane: word(slots::PLANE)?,
        seeds: identifiers(
            bytes,
            end.checked_add(slots::FIRST_SEED)?,
            REFERENCE_STRIDE,
            word(slots::COUNT)?,
            |_| true,
        )?,
    })
}

/// Each reading of `bytes` as a result list whose identifiers all pass
/// `known`.
fn result_lists<'a>(
    bytes: &'a [u8],
    known: impl Fn(u32) -> bool + 'a,
) -> impl Iterator<Item = Vec<u32>> + 'a {
    (0..bytes.len())
        .flat_map(|at| RESULT_LISTS.map(|form| (at, form)))
        .filter_map(move |(at, (first, stride))| {
            let count = View::u32_le_at(bytes, at)?;
            let first = at.checked_add(first)?;
            identifiers(bytes, first, stride, count, &known)
        })
}

/// The run of `chain` after the part `previous` that holds exactly the parts
/// that the mirror group `object` lists, directly or in one result group.
fn created_parts(
    cluster: &Cluster<'_>,
    unnamed: &BTreeSet<u32>,
    object: &Object<'_>,
    previous: u32,
    chain: &Chain<'_>,
) -> Option<Vec<u32>> {
    let start = chain.positions.get(&previous)?.checked_add(1)?;
    let run_of = |list: &[u32]| {
        let run = chain
            .order
            .get(start..start.checked_add(list.len())?)?
            .to_vec();
        let same = run.iter().collect::<BTreeSet<_>>() == list.iter().collect::<BTreeSet<_>>();
        same.then_some(run)
    };
    let is_part = |id: u32| chain.positions.contains_key(&id);
    let runs: BTreeSet<Vec<u32>> =
        result_lists(object.bytes, |id| is_part(id) || unnamed.contains(&id))
            .flat_map(|list| {
                let nested = match list.as_slice() {
                    [group] if unnamed.contains(group) => cluster.object(*group),
                    _ => None,
                };
                match nested {
                    Some(group) => result_lists(group.bytes, is_part)
                        .filter_map(|list| run_of(&list))
                        .collect::<Vec<_>>(),
                    None => run_of(&list).into_iter().collect(),
                }
            })
            .collect();
    let mut runs = runs.into_iter();
    let run = runs.next()?;
    runs.next().is_none().then_some(run)
}

/// The group that holds the created parts of the mirror group `mirror`, when
/// the mirror group lists a group and not one part.
pub(super) fn result_group(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    mirror: &Object<'_>,
) -> Option<u32> {
    let is_result = |id: u32| {
        cluster.object(id).is_some_and(|object| {
            types.class_name(object.form, object.flags) == Some(GROUP_CLASS)
                && counted_names(object.bytes).next().is_none()
                && group_carrier(cluster, types, &object).is_none()
        })
    };
    let found: BTreeSet<u32> = result_lists(mirror.bytes, is_result)
        .filter_map(|list| match list.as_slice() {
            [group] => Some(*group),
            _ => None,
        })
        .collect();
    let mut found = found.into_iter();
    let group = found.next()?;
    found.next().is_none().then_some(group)
}

/// A part order and the position of each part in it.
struct Chain<'a> {
    order: &'a [u32],
    positions: BTreeMap<u32, usize>,
}

/// Remove each list of `lists` that shares a part with another one.
fn drop_shared(lists: &mut BTreeMap<u32, Vec<u32>>) {
    let mut uses: BTreeMap<u32, usize> = BTreeMap::new();
    for part in lists.values().flatten() {
        *uses.entry(*part).or_default() += 1;
    }
    lists.retain(|_, parts| parts.iter().all(|part| uses.get(part) == Some(&1)));
}

/// The groups without a carrier that have a place in `order`.
///
/// The members of a pattern group are consecutive in `order`, and the group
/// and its first member have one predecessor. The created parts of a mirror
/// group are consecutive after the predecessor that the group states, and its
/// plane and seeds read. Groups that share a part have no place.
pub(super) fn placed(cluster: &Cluster<'_>, types: &TypeTable, order: &[u32]) -> Placed {
    let chain = Chain {
        order,
        positions: order.iter().enumerate().map(|(at, &id)| (id, at)).collect(),
    };
    let free: Vec<Object<'_>> = cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(GROUP_CLASS))
        .filter(|object| group_carrier(cluster, types, object).is_none())
        .collect();
    let patterns: BTreeMap<u32, PartGroup> = free
        .iter()
        .filter_map(|object| Some((object.id, part_group(object.bytes)?)))
        .collect();
    let mut folders: BTreeMap<u32, Vec<u32>> = patterns
        .iter()
        .map(|(&id, group)| (id, group.members.clone()))
        .collect();
    drop_shared(&mut folders);
    folders.retain(|id, members| {
        let Some(&first) = members
            .first()
            .and_then(|member| chain.positions.get(member))
        else {
            return false;
        };
        let run = first
            .checked_add(members.len())
            .and_then(|end| order.get(first..end));
        let before = first.checked_sub(1).and_then(|at| order.get(at)).copied();
        let stated = patterns.get(id).map_or(0, |group| {
            patterns
                .get(&group.previous)
                .and_then(|previous| previous.members.last().copied())
                .unwrap_or(group.previous)
        });
        run == Some(members.as_slice()) && (stated == 0 || Some(stated) == before)
    });
    if !types.has_legacy_feature_storage() {
        return Placed {
            folders,
            mirrors: BTreeMap::new(),
        };
    }

    let unnamed: BTreeSet<u32> = free
        .iter()
        .filter(|object| counted_names(object.bytes).next().is_none())
        .map(|object| object.id)
        .collect();
    let mut mirrors = BTreeMap::new();
    let mut seeds = BTreeMap::new();
    for object in &free {
        let Some(mirror) = mirror_group(object.bytes) else {
            continue;
        };
        let plane_reads = cluster.object(mirror.plane).is_some_and(|plane| {
            types.class_name(plane.form, plane.flags) == Some(PLANE_CLASS)
                && crate::reference_planes::plane(&plane).is_ok()
        });
        if !plane_reads {
            continue;
        }
        if let Some(run) = created_parts(cluster, &unnamed, object, mirror.previous, &chain) {
            mirrors.insert(object.id, run);
            seeds.insert(object.id, mirror.seeds);
        }
    }
    drop_shared(&mut mirrors);
    loop {
        let created: BTreeSet<u32> = mirrors.values().flatten().copied().collect();
        let position = |id: u32| {
            let part = folders
                .get(&id)
                .or_else(|| mirrors.get(&id))
                .and_then(|parts| parts.last().copied())
                .unwrap_or(id);
            chain.positions.get(&part).copied()
        };
        let refused: Vec<u32> = mirrors
            .iter()
            .filter(|&(group, copies)| {
                let start = copies.first().and_then(|copy| chain.positions.get(copy));
                !seeds.get(group).is_some_and(|seeds: &Vec<u32>| {
                    seeds.iter().all(|seed| {
                        !created.contains(seed)
                            && position(*seed).is_some_and(|at| Some(&at) < start)
                    })
                })
            })
            .map(|(&group, _)| group)
            .collect();
        if refused.is_empty() {
            break;
        }
        for group in refused {
            mirrors.remove(&group);
        }
    }
    let created: BTreeSet<u32> = mirrors.values().flatten().copied().collect();
    folders.retain(|_, members| members.iter().all(|member| !created.contains(member)));
    Placed { folders, mirrors }
}

#[cfg(test)]
mod tests;
