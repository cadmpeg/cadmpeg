// SPDX-License-Identifier: Apache-2.0
//! The construction order that the operations of a feature-history section link.
//!
//! `siemens_nx.md` §7.1 "**The operation chain.**" states it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{index_from_u32, View};

use super::model_objects::{read_model_ref, read_saves, ModelRef};

/// The start of the first object, from the start of its section.
const OBJECT_BASE: usize = 12;
/// The first bytes of an operation header.
const HEADER_MARKER: [u8; 5] = [0x80, 0xcd, 0x01, 0x04, 0x01];

/// The object starts of a feature-history section, in ascending order.
pub(super) struct ObjectStarts<'a> {
    section: &'a [u8],
    starts: Vec<usize>,
}

impl<'a> ObjectStarts<'a> {
    /// Finds the longest table of ascending object offsets that its count and
    /// that many distinct object ids follow.
    pub(super) fn read(section: &'a [u8]) -> Option<Self> {
        let mut best: Option<(usize, usize, usize)> = None;
        for alignment in 0_usize..4_usize {
            let words: Vec<u32> = section
                .get(alignment..)?
                .chunks_exact(4)
                .filter_map(|word| View::u32_le_at(word, 0))
                .collect();
            let mut first = 0_usize;
            for at in 1..words.len() {
                let prev = at.checked_sub(1_usize)?;
                if words[first] != 0 && words[prev] <= words[at] {
                    continue;
                }
                let run = at.checked_sub(first)?;
                if let Some(ids) = ids_after(&words, at, run) {
                    if best.is_none_or(|(count, ..)| ids > count) {
                        let table_offset = first.checked_mul(4_usize)?.checked_add(alignment)?;
                        best = Some((ids, table_offset, run));
                    }
                }
                first = at;
            }
        }
        let (_, table, run) = best?;
        let starts = (0..run)
            .map(|index| {
                let entry = index.checked_mul(4_usize)?.checked_add(table)?;
                let offset = index_from_u32(View::u32_le_at(section, entry)?);
                OBJECT_BASE
                    .checked_add(offset)
                    .filter(|start| *start <= section.len())
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { section, starts })
    }

    pub(super) fn object(&self, index: usize) -> Option<&'a [u8]> {
        let next = index.checked_add(1_usize)?;
        self.section
            .get(*self.starts.get(index)?..*self.starts.get(next)?)
    }

    pub(super) fn containing(&self, offset: usize) -> Option<usize> {
        self.starts
            .partition_point(|start| *start <= offset)
            .checked_sub(1)
    }
}

/// The count at `at`, where that many distinct ids follow it and the run of
/// offsets before it has an entry for each.
fn ids_after(words: &[u32], at: usize, run: usize) -> Option<usize> {
    let count = index_from_u32(*words.get(at)?);
    if count == 0 || count > run {
        return None;
    }
    let start = at.checked_add(1_usize)?;
    let end = start.checked_add(count)?;
    let ids = words.get(start..end)?;
    let distinct: BTreeSet<_> = ids.iter().collect();
    (distinct.len() == count).then_some(count)
}

/// The link of `object`: null at the end of the chain, or an operation. `None`
/// where it does not read. The two save numbers of the object stand before it.
fn link(object: &[u8], index: usize, operations: &BTreeSet<usize>) -> Option<ModelRef> {
    let mut at = 0;
    read_saves(object, &mut at)?;
    read_model_ref(object, &mut at, index).filter(|link| match link {
        ModelRef::Null => true,
        ModelRef::Index(target) => operations.contains(target),
    })
}

/// The two save numbers at the start of the object of an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ObjectSaves {
    /// The bytes from the start of the object to the place that `headers` names.
    pub(crate) before_header: usize,
    /// The save that made the object.
    pub(crate) introduced: u32,
    /// The last save that changed it.
    pub(crate) modified: u32,
}

/// The save numbers of the object of each operation, for the operations whose
/// headers lie at `headers` in the section. An operation has none where its
/// object is not known: the section has no object table, or the object does not
/// hold the header of exactly this operation.
pub(crate) fn operation_saves(section: &[u8], headers: &[usize]) -> Vec<Option<ObjectSaves>> {
    let Some(objects) = ObjectStarts::read(section) else {
        return vec![None; headers.len()];
    };
    let owners: Vec<_> = headers
        .iter()
        .map(|header| objects.containing(*header))
        .collect();
    let mut operations = BTreeMap::new();
    for owner in owners.iter().flatten() {
        cadmpeg_core::decode::insert_unique(&mut operations, *owner, ());
    }
    headers
        .iter()
        .zip(owners)
        .map(|(header, owner)| {
            let owner = owner?;
            (*operations.get(&owner)?)?;
            let start = *objects.starts.get(owner)?;
            // The table states no end for the last object.
            let end = objects
                .starts
                .get(owner.checked_add(1_usize)?)
                .copied()
                .unwrap_or(section.len());
            let object = section.get(start..end)?;
            find(object, &HEADER_MARKER)?;
            let [introduced, modified] = read_saves(object, &mut 0)?;
            Some(ObjectSaves {
                before_header: header.checked_sub(start)?,
                introduced,
                modified,
            })
        })
        .collect()
}

/// The place of each operation in the chain of `section`, for the operations
/// whose headers lie at `headers` in the section. `None` where the links do not
/// make one chain of all operations but those in `apart`.
pub(crate) fn operation_places(
    section: &[u8],
    headers: &[usize],
    apart: &[usize],
) -> Option<Vec<Option<usize>>> {
    let objects = ObjectStarts::read(section)?;
    let labelled = headers
        .iter()
        .map(|header| objects.containing(*header))
        .collect::<Option<Vec<_>>>()?;
    let operations: BTreeSet<usize> = (0..objects.starts.len())
        .filter(|index| {
            objects
                .object(*index)
                .is_some_and(|object| find(object, &HEADER_MARKER).is_some())
        })
        .collect();
    let apart = apart
        .iter()
        .map(|header| objects.containing(*header))
        .collect::<Option<BTreeSet<_>>>()?;
    let links = operations
        .iter()
        .filter(|index| !apart.contains(index))
        .map(|index| {
            let next = match link(objects.object(*index)?, *index, &operations)? {
                ModelRef::Null => None,
                ModelRef::Index(next) => Some(next),
            };
            Some((*index, next))
        })
        .collect::<Option<BTreeMap<_, _>>>()?;
    let linked: BTreeSet<usize> = links.values().filter_map(|target| *target).collect();
    let first = super::unique_candidate(links.keys().filter(|index| !linked.contains(index)))?;
    let mut places = BTreeMap::new();
    let mut next = Some(*first);
    while let Some(index) = next {
        if places.insert(index, places.len()).is_some() {
            return None;
        }
        next = *links.get(&index)?;
    }
    (places.len() == links.len()).then(|| {
        labelled
            .iter()
            .map(|index| places.get(index).copied())
            .collect()
    })
}

#[cfg(test)]
mod tests;
