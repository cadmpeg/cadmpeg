// SPDX-License-Identifier: Apache-2.0
//! The reference graph of every `Topology` a walk of resolved states reads.
//! Each record's references are read once, before the walk, and each id the
//! records hold or reference gets a dense index: the record ids first, in id
//! order, then the other ids. A state then holds a slot per index, and the
//! records that reference an id are those of the graph's referrers of the id
//! that the state holds.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;

use super::super::{records, Located};
use crate::document::Topology;
use crate::index::identities::IdentitySet;
use crate::index::{FastBuildHasher, ModelIndex};

/// The records whose references one fork reads.
const BLOCK: usize = 4096;

pub(in crate::validate::design::resolved) struct RefGraph<'a> {
    /// The record ids, in id order.
    records: Vec<&'a str>,
    /// The ids that records reference and no record holds.
    others: Vec<Box<str>>,
    index: HashMap<&'a str, u32, FastBuildHasher>,
    /// The first slot of each `Topology`, by its address.
    starts: HashMap<usize, u32, FastBuildHasher>,
    /// The record of each slot, and the index of its id.
    located: Vec<Located<'a>>,
    own: Vec<u32>,
    /// The ids each slot references, in the order the record names them:
    /// `targets[ends[slot - 1]..ends[slot]]`.
    ends: Vec<u32>,
    targets: Vec<u32>,
    /// The slots that reference each id, once per reference, in slot order:
    /// `referrers[referrer_ends[id - 1]..referrer_ends[id]]`.
    referrer_ends: Vec<u32>,
    referrers: Vec<u32>,
    /// Whether a reference to each id leaves a state that does not hold it:
    /// the id is a record of a `Topology` of the document or no record of
    /// it. Empty without the document's identities.
    leaves: Vec<bool>,
}

/// The references one fork read, with the ids that no record holds by their
/// order of first reference in the block, numbered from the record count.
struct Block {
    ends: Vec<u32>,
    targets: Vec<u32>,
    others: Vec<String>,
}

fn index_u32(value: usize) -> Result<u32, CodecError> {
    u32::try_from(value)
        .map_err(|_| CodecError::malformed("resolved states hold too many records to index"))
}

impl<'a> RefGraph<'a> {
    /// The graph of the records of `topologies`. With `ids`, a reference to
    /// an id leaves a state that does not hold it where the id is a record
    /// of `topologies` or no identity of `ids`.
    pub(in crate::validate::design::resolved) fn new(
        ctx: &DecodeContext<'_>,
        topologies: impl IntoIterator<Item = &'a Topology>,
        ids: Option<&ModelIndex<'_>>,
    ) -> Result<Self, CodecError> {
        let mut starts = HashMap::default();
        let mut located = Vec::new();
        let mut names = Vec::new();
        for topology in topologies {
            let address = std::ptr::from_ref(topology).addr();
            if starts.contains_key(&address) {
                continue;
            }
            starts.insert(address, index_u32(located.len())?);
            let arena_records = records(topology);
            located.reserve(arena_records.len());
            names.reserve(arena_records.len());
            for (arena, id, index) in arena_records {
                let slot = index_u32(located.len())?;
                located.push(Located {
                    arena,
                    topology,
                    index,
                    slot,
                });
                names.push(id);
            }
        }
        index_u32(located.len())?.checked_add(1).ok_or_else(|| {
            CodecError::malformed("resolved states hold too many records to index")
        })?;
        let mut records = names.clone();
        records.sort_unstable();
        records.dedup();
        let mut index =
            HashMap::with_capacity_and_hasher(records.len(), FastBuildHasher::default());
        for (at, &id) in (0_u32..).zip(&records) {
            index.insert(id, at);
        }
        let own = names.iter().map(|id| index[id]).collect::<Vec<_>>();
        let blocks = (0..located.len())
            .step_by(BLOCK)
            .map(|start| start..located.len().min(start + BLOCK))
            .collect::<Vec<_>>();
        let read = |ctx: &DecodeContext<'_>, block: &Range<usize>| -> Result<Block, CodecError> {
            let mut read = Block {
                ends: Vec::with_capacity(block.len()),
                targets: Vec::with_capacity(block.len() * 2),
                others: Vec::new(),
            };
            let mut others: HashMap<String, u32, FastBuildHasher> = HashMap::default();
            for slot in block.clone() {
                located[slot].visit_references(ctx, &mut |target| {
                    let target = match index.get(target) {
                        Some(&target) => target,
                        None => match others.get(target) {
                            Some(&other) => other,
                            None => {
                                let other = index_u32(records.len() + read.others.len())?;
                                others.insert(target.to_owned(), other);
                                read.others.push(target.to_owned());
                                other
                            }
                        },
                    };
                    read.targets.push(target);
                    Ok(())
                })?;
                read.ends.push(index_u32(read.targets.len())?);
            }
            Ok(read)
        };
        let workers = cadmpeg_core::parallelism().min(8);
        let mut read_blocks = if workers > 1 && blocks.len() > 1 {
            ctx.fork_prefix(workers, &blocks, |ctx, block| read(ctx, block).ok())
        } else {
            Vec::new()
        };
        for block in &blocks[read_blocks.len()..] {
            read_blocks.push(read(ctx, block)?);
        }
        let total_targets: usize = read_blocks.iter().map(|b| b.targets.len()).sum();
        let total_others: usize = read_blocks.iter().map(|b| b.others.len()).sum();
        let mut others: Vec<Box<str>> = Vec::with_capacity(total_others);
        let mut other_index: HashMap<String, u32, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(total_others, FastBuildHasher::default());
        let mut ends = Vec::with_capacity(located.len());
        let mut targets = Vec::with_capacity(total_targets);
        for block in read_blocks {
            let numbered = block
                .others
                .into_iter()
                .map(|other| {
                    if let Some(&at) = other_index.get(&other) {
                        return Ok(at);
                    }
                    let at = index_u32(records.len() + others.len())?;
                    others.push(other.clone().into_boxed_str());
                    other_index.insert(other, at);
                    Ok(at)
                })
                .collect::<Result<Vec<_>, CodecError>>()?;
            let offset = index_u32(targets.len())?;
            ends.extend(block.ends.iter().map(|&end| end + offset));
            targets.extend(block.targets.iter().map(|&target| {
                match index_from_u32(target).checked_sub(records.len()) {
                    Some(other) => numbered[other],
                    None => target,
                }
            }));
        }
        index_u32(targets.len())?;
        let mut referrer_ends = vec![0_u32; records.len()];
        referrer_ends.extend(others.iter().map(|_| 0));
        for &target in &targets {
            referrer_ends[index_from_u32(target)] += 1;
        }
        let mut total = 0;
        for end in &mut referrer_ends {
            total += *end;
            *end = total;
        }
        let mut referrers = vec![0_u32; targets.len()];
        let mut fill = referrer_ends.clone();
        for (slot, at) in (0..located.len()).zip(0..index_u32(located.len())?).rev() {
            let start = if slot == 0 { 0 } else { ends[slot - 1] };
            for &target in targets[index_from_u32(start)..index_from_u32(ends[slot])]
                .iter()
                .rev()
            {
                let fill = &mut fill[index_from_u32(target)];
                *fill -= 1;
                referrers[index_from_u32(*fill)] = at;
            }
        }
        let leaves = match ids {
            Some(ids) => (0..records.len())
                .map(|_| true)
                .chain(
                    others
                        .iter()
                        .map(|other| !IdentitySet::contains(ids, other)),
                )
                .collect(),
            None => Vec::new(),
        };
        Ok(Self {
            records,
            others,
            index,
            starts,
            located,
            own,
            ends,
            targets,
            referrer_ends,
            referrers,
            leaves,
        })
    }

    /// The number of ids.
    pub(in crate::validate::design::resolved) fn len(&self) -> usize {
        self.records.len() + self.others.len()
    }

    /// The index of the record id `id`.
    pub(in crate::validate::design::resolved) fn id(&self, id: &str) -> Option<u32> {
        self.index.get(id).copied()
    }

    /// The id of index `id`.
    pub(in crate::validate::design::resolved) fn name(&self, id: u32) -> &str {
        let at = index_from_u32(id);
        match at.checked_sub(self.records.len()) {
            Some(other) => &self.others[other],
            None => self.records[at],
        }
    }

    /// The record id of index `id`, where `id` indexes a record id.
    pub(in crate::validate::design::resolved) fn record_name(&self, id: u32) -> Option<&'a str> {
        self.records.get(index_from_u32(id)).copied()
    }

    /// The slot of the first record of `topology`.
    pub(in crate::validate::design::resolved) fn first_slot(
        &self,
        topology: &Topology,
    ) -> Option<u32> {
        self.starts
            .get(&std::ptr::from_ref(topology).addr())
            .copied()
    }

    /// The record of `slot`.
    pub(in crate::validate::design::resolved) fn located(&self, slot: u32) -> Located<'a> {
        self.located[index_from_u32(slot)]
    }

    /// The index of the id of the record of `slot`.
    pub(in crate::validate::design::resolved) fn own(&self, slot: u32) -> u32 {
        self.own[index_from_u32(slot)]
    }

    /// The ids that the record of `slot` references, in its order.
    pub(in crate::validate::design::resolved) fn targets(&self, slot: u32) -> &[u32] {
        let at = index_from_u32(slot);
        let start = if at == 0 { 0 } else { self.ends[at - 1] };
        &self.targets[index_from_u32(start)..index_from_u32(self.ends[at])]
    }

    /// The slots that reference `id`, once per reference.
    pub(in crate::validate::design::resolved) fn referrers(&self, id: u32) -> &[u32] {
        let at = index_from_u32(id);
        let start = if at == 0 {
            0
        } else {
            self.referrer_ends[at - 1]
        };
        &self.referrers[index_from_u32(start)..index_from_u32(self.referrer_ends[at])]
    }

    /// Whether a reference to `id` leaves a state that does not hold it.
    pub(in crate::validate::design::resolved) fn leaves(&self, id: u32) -> bool {
        self.leaves
            .get(index_from_u32(id))
            .copied()
            .unwrap_or(false)
    }
}

/// The ids of one page of [`Slots`].
const PAGE: usize = 256;

/// The slot of the record of each id that a state holds. A page of ids is
/// stored only while the state holds a record of one of them.
#[derive(Clone, Default)]
pub(super) struct Slots {
    /// Each id's slot plus one, zero for none.
    pages: Vec<Option<Box<[u32; PAGE]>>>,
}

impl Slots {
    pub(super) fn get(&self, id: u32) -> Option<u32> {
        let at = index_from_u32(id);
        let page = self.pages.get(at / PAGE)?.as_ref()?;
        page[at % PAGE].checked_sub(1)
    }

    /// Makes `slot` the record of `id` and returns the slot it replaces.
    pub(super) fn set(&mut self, id: u32, slot: Option<u32>) -> Option<u32> {
        let at = index_from_u32(id);
        let (page, entry) = (at / PAGE, at % PAGE);
        if page >= self.pages.len() {
            slot?;
            self.pages.resize(page + 1, None);
        }
        let page = match &mut self.pages[page] {
            Some(page) => page,
            empty @ None => {
                slot?;
                empty.insert(Box::new([0; PAGE]))
            }
        };
        let stored = slot.map_or(0, |slot| slot + 1);
        std::mem::replace(&mut page[entry], stored).checked_sub(1)
    }

    /// The ids and slots of the records, in id order.
    pub(super) fn iter(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.pages
            .iter()
            .enumerate()
            .filter_map(|(page, entries)| Some((page, entries.as_ref()?)))
            .flat_map(|(page, entries)| {
                entries
                    .iter()
                    .enumerate()
                    .filter_map(move |(entry, &stored)| {
                        Some((
                            u32::try_from(page * PAGE + entry).ok()?,
                            stored.checked_sub(1)?,
                        ))
                    })
            })
    }
}

thread_local! {
    /// Cleared bit sets that [`Marks`] reuse.
    static SPARE: RefCell<Vec<Vec<u64>>> = const { RefCell::new(Vec::new()) };
}

/// A set of indices below a bound, cleared on drop for reuse.
pub(super) struct Marks {
    words: Vec<u64>,
    touched: Vec<u32>,
}

impl Marks {
    pub(in crate::validate::design::resolved) fn new(len: usize) -> Self {
        let mut words = SPARE
            .with(|spare| spare.borrow_mut().pop())
            .unwrap_or_default();
        words.resize(len.div_ceil(64), 0);
        Self {
            words,
            touched: Vec::new(),
        }
    }

    /// Adds `id`; whether it was absent.
    pub(in crate::validate::design::resolved) fn insert(&mut self, id: u32) -> bool {
        let (word, bit) = (index_from_u32(id / 64), 1_u64 << (id % 64));
        let Some(slot) = self.words.get_mut(word) else {
            return false;
        };
        if *slot & bit != 0 {
            return false;
        }
        if *slot == 0 {
            self.touched.push(id / 64);
        }
        *slot |= bit;
        true
    }

    /// The indices of the set, in increasing order.
    pub(in crate::validate::design::resolved) fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        let mut touched = self.touched.clone();
        touched.sort_unstable();
        touched.into_iter().flat_map(move |word| {
            let bits = self.words[index_from_u32(word)];
            (0..64)
                .filter(move |bit| bits & (1 << bit) != 0)
                .map(move |bit| word * 64 + bit)
        })
    }
}

impl Drop for Marks {
    fn drop(&mut self) {
        for &word in &self.touched {
            self.words[index_from_u32(word)] = 0;
        }
        let words = std::mem::take(&mut self.words);
        SPARE.with(|spare| {
            let mut spare = spare.borrow_mut();
            if spare.len() < 8 {
                spare.push(words);
            }
        });
    }
}
