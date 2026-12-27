// SPDX-License-Identifier: Apache-2.0
//! The groups of a predecessor chain that name no carrier
//! (`docs/formats/solidedge.md` §4.2): pattern groups that list the parts
//! they hold, and mirror groups that list the parts they created.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;

use crate::feature_list::PLANE_CLASS;
use crate::feature_list::{counted_names, group_carrier, GROUP_CLASS};
use crate::layout::{feature_predecessor, group_member_slots, group_mirror_slots};
use crate::psm::{Cluster, Object, TypeTable};

const PATTERN_FUNCTION: &[u8] = b"JMUserDefinedPatternFunction";
const MIRROR_FUNCTION: &[u8] = b"JMMirrorCopyFunction";
const REFERENCE_STRIDE: usize = 20;
const PREVIOUS_AFTER_LAST_MEMBER: usize = 28;
const RESULT_LISTS: [(usize, usize); 2] = [(5, 13), (16, 16)];

#[derive(Debug, Default)]
pub(super) struct Placed {
    pub(super) folders: BTreeMap<u32, Vec<u32>>,
    pub(super) mirrors: BTreeMap<u32, Vec<u32>>,
}

impl Placed {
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct PartGroup {
    members: Vec<u32>,
    previous: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MirrorGroup {
    previous: u32,
    pub(crate) plane: u32,
    pub(crate) seeds: Vec<u32>,
}

fn function_end(bytes: &[u8], function: &[u8]) -> Option<usize> {
    let mut names = counted_names(bytes);
    let (name, end) = names.next()?;
    (name == function && names.next().is_none()).then_some(end)
}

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

fn result_lists<'a>(
    cluster: &'a Cluster<'a>,
    bytes: &'a [u8],
    known: impl Fn(u32) -> bool + 'a,
) -> impl Iterator<Item = Vec<u32>> + 'a {
    (0..bytes.len())
        .flat_map(|at| RESULT_LISTS.map(|form| (at, form)))
        .take_while(move |_| cluster.charge_reads(1))
        .filter_map(move |(at, (first, stride))| {
            let count = View::u32_le_at(bytes, at)?;
            let first = at.checked_add(first)?;
            identifiers(bytes, first, stride, count, |id| {
                cluster.charge_reads(1) && known(id)
            })
        })
}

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
    let mut runs = BTreeSet::new();
    let mut nested = BTreeSet::new();
    for list in result_lists(cluster, object.bytes, |id| {
        is_part(id) || unnamed.contains(&id)
    }) {
        match list.as_slice() {
            [group] if unnamed.contains(group) => {
                nested.insert(*group);
            }
            _ => runs.extend(run_of(&list)),
        }
    }
    for id in nested {
        let Some(group) = cluster.object(id) else {
            continue;
        };
        runs.extend(result_lists(cluster, group.bytes, is_part).filter_map(|list| run_of(&list)));
    }
    if cluster.reads_exhausted() {
        return None;
    }
    let mut runs = runs.into_iter();
    let run = runs.next()?;
    runs.next().is_none().then_some(run)
}

pub(super) fn result_group(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    mirror: &Object<'_>,
) -> Option<u32> {
    let read = RefCell::new(BTreeMap::new());
    let is_result = |id: u32| {
        *read.borrow_mut().entry(id).or_insert_with(|| {
            cluster
                .object_of_class(types, id, GROUP_CLASS)
                .is_some_and(|object| {
                    cluster.charge_scan(&object).is_ok()
                        && counted_names(object.bytes).next().is_none()
                        && group_carrier(cluster, types, &object).is_none()
                })
        })
    };
    let found: BTreeSet<u32> = result_lists(cluster, mirror.bytes, is_result)
        .filter_map(|list| match list.as_slice() {
            [group] => Some(*group),
            _ => None,
        })
        .collect();
    if cluster.reads_exhausted() {
        return None;
    }
    let mut found = found.into_iter();
    let group = found.next()?;
    found.next().is_none().then_some(group)
}

struct Chain<'a> {
    order: &'a [u32],
    positions: BTreeMap<u32, usize>,
}

fn drop_shared(lists: &mut BTreeMap<u32, Vec<u32>>) {
    let unique = cadmpeg_core::decode::unique_keys(lists.values().flatten().copied());
    lists.retain(|_, parts| parts.iter().all(|part| unique.contains(part)));
}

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
        if cluster.charge_scan(object).is_err() {
            break;
        }
        let Some(mirror) = mirror_group(object.bytes) else {
            continue;
        };
        let plane_reads = cluster
            .object_of_class(types, mirror.plane, PLANE_CLASS)
            .is_some_and(|plane| crate::reference_planes::plane(&plane).is_ok());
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

#[cfg(test)]
mod scan_tests {
    use super::*;
    use crate::loss::SolidEdgeLossCode;
    use crate::psm::SpaceMap;
    use crate::test_support::{cluster_and_map, type_table, Object as StoredObject};

    #[test]
    fn a_result_scan_requires_enough_work_to_finish() {
        let mut references = vec![0; 9];
        references[..4].copy_from_slice(&1_u32.to_le_bytes());
        references[5..9].copy_from_slice(&17_u32.to_le_bytes());
        let (bytes, map) = cluster_and_map(&[
            StoredObject {
                id: 17,
                form: 0,
                flags: 0,
                body: vec![0; 16],
            },
            StoredObject {
                id: 18,
                form: 0,
                flags: 0,
                body: references,
            },
        ]);
        let maps = [(0, SpaceMap::parse(&map).unwrap())];
        let types = TypeTable::parse(&type_table(&[GROUP_CLASS], &[])).unwrap();
        let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
        assert_eq!(
            result_group(&cluster, &types, &cluster.object(18).unwrap()),
            Some(17)
        );
        let cluster = Cluster::parse_with_work(&bytes, &maps, 1).unwrap();
        assert_eq!(
            result_group(&cluster, &types, &cluster.object(18).unwrap()),
            None
        );
        let mut losses = Vec::new();
        cluster.state_losses(&mut losses);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            SolidEdgeLossCode::ObjectReadsCapped.note("").code
        );
        assert_eq!(cluster.object(17).unwrap().bytes.len(), 24);
    }
}
