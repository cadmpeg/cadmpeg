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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;

use super::super::{records, Located};
use crate::document::Topology;
use crate::index::identities::{FlatStrMap, IdentitySet};
use crate::index::{FastBuildHasher, ModelIndex};

/// The records whose references one fork reads.
const BLOCK: usize = 4096;

pub(in crate::validate::design::resolved) struct RefGraph<'a> {
    /// The record ids, in id order.
    records: Vec<&'a str>,
    /// The ids that records reference and no record holds.
    others: Vec<Box<str>>,
    index: FlatStrMap<'a, u32>,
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
        let workers = cadmpeg_core::parallelism();
        let mut records = names.clone();
        parallel_sort_dedup_strs(&mut records, workers);
        let mut index = FlatStrMap::with_capacity(records.len());
        for (at, &id) in (0_u32..).zip(&records) {
            index.insert(id, at);
        }
        let own = parallel_map_own(&names, &index, workers);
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
        let num_ids = records.len() + others.len();
        let (referrer_ends, referrers) =
            build_csr_referrers(located.len(), num_ids, &ends, &targets, workers)?;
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

    /// The number of distinct record ids.
    pub(in crate::validate::design::resolved) fn record_count(&self) -> usize {
        self.records.len()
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

#[cfg(test)]
pub(in crate::validate::design::resolved) fn test_parallel_sort_dedup_strs(
    records: &mut Vec<&str>,
    workers: usize,
) {
    parallel_sort_dedup_strs(records, workers);
}

#[cfg(test)]
pub(in crate::validate::design::resolved) fn test_parallel_map_own(
    names: &[&str],
    index: &FlatStrMap<'_, u32>,
    workers: usize,
) -> Vec<u32> {
    parallel_map_own(names, index, workers)
}

#[cfg(test)]
pub(in crate::validate::design::resolved) fn test_merge_dedup_strs<'a>(
    left: &[&'a str],
    right: &[&'a str],
) -> Vec<&'a str> {
    merge_dedup_strs(left, right)
}

#[cfg(test)]
pub(in crate::validate::design::resolved) fn test_build_csr_referrers(
    slot_count: usize,
    num_ids: usize,
    ends: &[u32],
    targets: &[u32],
    workers: usize,
) -> Result<(Vec<u32>, Vec<u32>), CodecError> {
    build_csr_referrers(slot_count, num_ids, ends, targets, workers)
}

fn parallel_sort_dedup_strs(records: &mut Vec<&str>, workers: usize) {
    if workers <= 1 || records.len() < 8192 {
        records.sort_unstable();
        records.dedup();
        return;
    }
    let chunk_count = workers.min(records.len() / 2048).max(1);
    let chunk_len = records.len().div_ceil(chunk_count);
    let mut chunks = Vec::with_capacity(chunk_count);
    let mut taken = std::mem::take(records);
    while !taken.is_empty() {
        let split_at = chunk_len.min(taken.len());
        let tail = taken.split_off(split_at);
        chunks.push(taken);
        taken = tail;
    }
    let work = Mutex::new(chunks);
    let sorted = Mutex::new(Vec::new());
    let helper = || loop {
        let maybe_chunk = work
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop();
        let Some(mut chunk) = maybe_chunk else {
            break;
        };
        chunk.sort_unstable();
        chunk.dedup();
        sorted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(chunk);
    };
    let pool_helpers = workers.min(chunk_count) - 1;
    cadmpeg_core::parallelism::join_pool(pool_helpers, &helper, helper);
    let mut runs = sorted
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while runs.len() > 1 {
        let mut pairs = Vec::with_capacity(runs.len() / 2);
        let mut odd = None;
        let mut iter = runs.into_iter();
        while let Some(a) = iter.next() {
            if let Some(b) = iter.next() {
                pairs.push((a, b));
            } else {
                odd = Some(a);
            }
        }
        let pair_count = pairs.len();
        let merge_queue = Mutex::new(pairs);
        let merged = Mutex::new(Vec::with_capacity(pair_count + usize::from(odd.is_some())));
        let merge_worker = || loop {
            let maybe_pair = merge_queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop();
            let Some((a, b)) = maybe_pair else {
                break;
            };
            let out = merge_dedup_strs(&a, &b);
            merged
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(out);
        };
        if pair_count > 1 && workers > 1 {
            cadmpeg_core::parallelism::join_pool(
                workers.min(pair_count) - 1,
                &merge_worker,
                merge_worker,
            );
        } else {
            merge_worker();
        }
        runs = merged
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(leftover) = odd {
            runs.push(leftover);
        }
    }
    *records = runs.pop().unwrap_or_default();
}

fn common_prefix_len(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

fn merge_dedup_strs<'a>(left: &[&'a str], right: &[&'a str]) -> Vec<&'a str> {
    let (Some(&l_first), Some(&l_last)) = (left.first(), left.last()) else {
        return right.to_vec();
    };
    let (Some(&r_first), Some(&r_last)) = (right.first(), right.last()) else {
        return left.to_vec();
    };
    let lcp = common_prefix_len(l_first.as_bytes(), l_last.as_bytes());
    let lcp = common_prefix_len(&l_first.as_bytes()[..lcp], r_first.as_bytes());
    let lcp = common_prefix_len(&l_first.as_bytes()[..lcp], r_last.as_bytes());
    let mut out = Vec::with_capacity(left.len() + right.len());
    let (mut li, mut ri) = (0_usize, 0_usize);
    while li < left.len() && ri < right.len() {
        let next = match left[li].as_bytes()[lcp..].cmp(&right[ri].as_bytes()[lcp..]) {
            std::cmp::Ordering::Less => {
                let val = left[li];
                li += 1;
                val
            }
            std::cmp::Ordering::Greater => {
                let val = right[ri];
                ri += 1;
                val
            }
            std::cmp::Ordering::Equal => {
                let val = left[li];
                li += 1;
                ri += 1;
                val
            }
        };
        debug_assert_ne!(out.last().copied(), Some(next));
        out.push(next);
    }
    out.extend_from_slice(&left[li..]);
    out.extend_from_slice(&right[ri..]);
    out
}

fn parallel_map_own(names: &[&str], index: &FlatStrMap<'_, u32>, workers: usize) -> Vec<u32> {
    if workers <= 1 || names.len() < 8192 {
        return names
            .iter()
            .filter_map(|id| index.get(id).copied())
            .collect();
    }
    let mut own = vec![0_u32; names.len()];
    let chunk_size = names.len().div_ceil(workers);
    let jobs: Mutex<Vec<(usize, &mut [u32])>> = Mutex::new(
        own.chunks_mut(chunk_size)
            .enumerate()
            .map(|(idx, slice)| (idx * chunk_size, slice))
            .collect(),
    );
    let worker = || loop {
        let maybe_job = jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop();
        let Some((start, dst)) = maybe_job else {
            break;
        };
        let end = start + dst.len();
        for (out, &id) in dst.iter_mut().zip(&names[start..end]) {
            if let Some(&at) = index.get(id) {
                *out = at;
            }
        }
    };
    let chunk_count = names.len().div_ceil(chunk_size);
    cadmpeg_core::parallelism::join_pool(workers.min(chunk_count) - 1, &worker, worker);
    own
}

type ChunkBuckets = Vec<Option<Vec<Vec<(u32, u32)>>>>;

/// Build CSR `referrers` in exact ascending `(slot, target_pos)` order.
/// Uses parallel range bucketing + disjoint slice scatter (zero atomics).
fn build_csr_referrers(
    slot_count: usize,
    num_ids: usize,
    ends: &[u32],
    targets: &[u32],
    workers: usize,
) -> Result<(Vec<u32>, Vec<u32>), CodecError> {
    if targets.len() < 16_384 || workers <= 1 || num_ids < workers * 64 {
        let mut referrer_ends: Vec<u32> = std::iter::repeat_n(0_u32, num_ids).collect();
        for &target in targets {
            referrer_ends[index_from_u32(target)] += 1;
        }
        let mut total = 0;
        for end in &mut referrer_ends {
            total += *end;
            *end = total;
        }
        let mut referrers = vec![0_u32; targets.len()];
        let mut fill = referrer_ends.clone();
        for (slot, at) in (0..slot_count).zip(0..index_u32(slot_count)?).rev() {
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
        return Ok((referrer_ends, referrers));
    }
    index_u32(slot_count)?;
    let buckets = workers;
    let stride = num_ids.div_ceil(buckets);
    let chunk_count = workers.min(slot_count.div_ceil(4096)).max(1);
    let chunk_len = slot_count.div_ceil(chunk_count);
    let next_chunk = AtomicUsize::new(0);
    let chunk_results: Mutex<ChunkBuckets> = Mutex::new((0..chunk_count).map(|_| None).collect());
    let scatter_phase1 = || loop {
        let c = next_chunk.fetch_add(1, Ordering::Relaxed);
        if c >= chunk_count {
            break;
        }
        let s_start = c * chunk_len;
        let s_end = (s_start + chunk_len).min(slot_count);
        let mut local: Vec<Vec<(u32, u32)>> = (0..buckets).map(|_| Vec::new()).collect();
        for slot in s_start..s_end {
            let t_start = if slot == 0 { 0 } else { ends[slot - 1] };
            let t_end = ends[slot];
            let Ok(slot_u32) = u32::try_from(slot) else {
                break;
            };
            for &target in &targets[index_from_u32(t_start)..index_from_u32(t_end)] {
                let b = index_from_u32(target) / stride;
                local[b].push((slot_u32, target));
            }
        }
        chunk_results
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)[c] = Some(local);
    };
    cadmpeg_core::parallelism::join_pool(
        workers.min(chunk_count) - 1,
        &scatter_phase1,
        scatter_phase1,
    );
    let chunks_raw = chunk_results
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut bucket_chunks: Vec<Vec<Vec<(u32, u32)>>> = (0..buckets)
        .map(|_| Vec::with_capacity(chunk_count))
        .collect();
    for chunk in chunks_raw.into_iter().flatten() {
        for (b, edges) in chunk.into_iter().enumerate() {
            bucket_chunks[b].push(edges);
        }
    }
    let mut bucket_sizes = Vec::with_capacity(buckets);
    let mut bucket_starts = Vec::with_capacity(buckets);
    let mut running = 0_usize;
    for b_chunks in &bucket_chunks {
        let size: usize = b_chunks.iter().map(Vec::len).sum();
        bucket_starts.push(running);
        bucket_sizes.push(size);
        running += size;
    }
    let mut referrer_ends: Vec<u32> = std::iter::repeat_n(0_u32, num_ids).collect();
    let mut referrers = vec![0_u32; targets.len()];
    let mut jobs = Vec::with_capacity(buckets);
    let mut ends_rest = referrer_ends.as_mut_slice();
    let mut refs_rest = referrers.as_mut_slice();
    for (b, b_chunks) in bucket_chunks.into_iter().enumerate() {
        let b_start = b * stride;
        let b_len = if num_ids > b_start {
            stride.min(num_ids - b_start)
        } else {
            0
        };
        let (ends_slice, e_tail) = ends_rest.split_at_mut(b_len);
        ends_rest = e_tail;
        let (refs_slice, r_tail) = refs_rest.split_at_mut(bucket_sizes[b]);
        refs_rest = r_tail;
        jobs.push((b_start, bucket_starts[b], b_chunks, ends_slice, refs_slice));
    }
    let jobs = Mutex::new(jobs);
    let scatter_phase2 = || loop {
        let maybe_job = jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop();
        let Some((b_start, b_base, b_chunks, ends_slice, refs_slice)) = maybe_job else {
            break;
        };
        if ends_slice.is_empty() {
            continue;
        }
        let mut counts = vec![0_u32; ends_slice.len()];
        for edges in &b_chunks {
            for &(_, target) in edges {
                counts[index_from_u32(target) - b_start] += 1;
            }
        }
        let Ok(base_u32) = u32::try_from(b_base) else {
            continue;
        };
        let mut local_total = 0_u32;
        for (cnt, dst) in counts.iter_mut().zip(ends_slice.iter_mut()) {
            let c = *cnt;
            *cnt = local_total;
            local_total += c;
            *dst = base_u32 + local_total;
        }
        for edges in &b_chunks {
            for &(slot, target) in edges {
                let idx = index_from_u32(target) - b_start;
                let pos = index_from_u32(counts[idx]);
                refs_slice[pos] = slot;
                counts[idx] += 1;
            }
        }
    };
    cadmpeg_core::parallelism::join_pool(workers - 1, &scatter_phase2, scatter_phase2);
    Ok((referrer_ends, referrers))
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
