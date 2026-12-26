// SPDX-License-Identifier: Apache-2.0
//! The reference graph of every `Topology` a walk of resolved states reads.
//! Each record's references are read once, before the walk, and each id the
//! records hold or reference gets a dense index: the record ids first, in
//! deterministic first-seen arena order, then the other ids. A state then holds
//! a slot per index, and the records that reference an id are those of the
//! graph's referrers of the id that the state holds.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;

use super::super::{records, Located};
use crate::document::Topology;
use crate::index::identities::{FlatStrMap, IdentitySet};
use crate::index::{FastBuildHasher, ModelIndex};

const BLOCK: usize = 4096;

pub(in crate::validate::design::resolved) struct RefGraph<'a> {
    records: Vec<&'a str>,
    others: Vec<Box<str>>,
    index: FlatStrMap<'a, u32>,
    starts: HashMap<usize, u32, FastBuildHasher>,
    located: Vec<Located<'a>>,
    own: Vec<u32>,
    ends: Vec<u32>,
    targets: Vec<u32>,
    referrer_ends: Vec<u32>,
    referrers: Vec<u32>,
    leaves: Vec<bool>,
}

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
        let mut records = Vec::with_capacity(names.len());
        let mut index = FlatStrMap::with_capacity(names.len());
        let mut own = Vec::with_capacity(names.len());
        for &id in &names {
            let next = index_u32(records.len())?;
            let at = *index.entry_or_insert_with(id, || {
                records.push(id);
                next
            });
            own.push(at);
        }
        drop(names);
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
        let read_blocks = ctx.try_map_ordered_with(Schedule::at_once(workers), &blocks, read)?;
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

    pub(in crate::validate::design::resolved) fn record_count(&self) -> usize {
        self.records.len()
    }

    pub(in crate::validate::design::resolved) fn len(&self) -> usize {
        self.records.len() + self.others.len()
    }

    pub(in crate::validate::design::resolved) fn id(&self, id: &str) -> Option<u32> {
        self.index.get(id).copied()
    }

    pub(in crate::validate::design::resolved) fn name(&self, id: u32) -> &str {
        let at = index_from_u32(id);
        match at.checked_sub(self.records.len()) {
            Some(other) => &self.others[other],
            None => self.records[at],
        }
    }

    pub(in crate::validate::design::resolved) fn record_name(&self, id: u32) -> Option<&'a str> {
        self.records.get(index_from_u32(id)).copied()
    }

    pub(in crate::validate::design::resolved) fn first_slot(
        &self,
        topology: &Topology,
    ) -> Option<u32> {
        self.starts
            .get(&std::ptr::from_ref(topology).addr())
            .copied()
    }

    pub(in crate::validate::design::resolved) fn located(&self, slot: u32) -> Located<'a> {
        self.located[index_from_u32(slot)]
    }

    pub(in crate::validate::design::resolved) fn own(&self, slot: u32) -> u32 {
        self.own[index_from_u32(slot)]
    }

    pub(in crate::validate::design::resolved) fn targets(&self, slot: u32) -> &[u32] {
        let at = index_from_u32(slot);
        let start = if at == 0 { 0 } else { self.ends[at - 1] };
        &self.targets[index_from_u32(start)..index_from_u32(self.ends[at])]
    }

    pub(in crate::validate::design::resolved) fn referrers(&self, id: u32) -> &[u32] {
        let at = index_from_u32(id);
        let start = if at == 0 {
            0
        } else {
            self.referrer_ends[at - 1]
        };
        &self.referrers[index_from_u32(start)..index_from_u32(self.referrer_ends[at])]
    }

    pub(in crate::validate::design::resolved) fn leaves(&self, id: u32) -> bool {
        self.leaves
            .get(index_from_u32(id))
            .copied()
            .unwrap_or(false)
    }
}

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
    let schedule = Schedule::at_once(workers);
    let chunk_edges = schedule.map(chunk_count, |c| {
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
        local
    });
    let mut bucket_chunks: Vec<Vec<Vec<(u32, u32)>>> = (0..buckets)
        .map(|_| Vec::with_capacity(chunk_count))
        .collect();
    for chunk in chunk_edges {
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
    schedule.map_owned(
        jobs,
        |(b_start, b_base, b_chunks, ends_slice, refs_slice)| {
            if ends_slice.is_empty() {
                return;
            }
            let mut counts = vec![0_u32; ends_slice.len()];
            for edges in &b_chunks {
                for &(_, target) in edges {
                    counts[index_from_u32(target) - b_start] += 1;
                }
            }
            let Ok(base_u32) = u32::try_from(b_base) else {
                return;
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
        },
    );
    Ok((referrer_ends, referrers))
}

const PAGE: usize = 256;

#[derive(Clone, Default)]
pub(super) struct Slots {
    pages: Vec<Option<Box<[u32; PAGE]>>>,
}

impl Slots {
    pub(super) fn get(&self, id: u32) -> Option<u32> {
        let at = index_from_u32(id);
        let page = self.pages.get(at / PAGE)?.as_ref()?;
        page[at % PAGE].checked_sub(1)
    }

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
    static SPARE: RefCell<Vec<Vec<u64>>> = const { RefCell::new(Vec::new()) };
}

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

#[cfg(test)]
mod tests {
    use super::RefGraph;
    use crate::document::Topology;
    use crate::ids::PointId;
    use crate::math::Point3;
    use crate::topology::Point;
    use crate::units::FinitePoint3;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    fn make_point(id: &str, x: f64) -> Point {
        Point::new(
            PointId::mint(id).unwrap(),
            FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap(),
            None,
        )
    }

    #[test]
    fn ref_graph_sort_free_dedup_is_deterministic_across_parallelism_and_duplicates() {
        let mut first = Topology::default();
        let mut second = Topology::default();
        for idx in (0..64).rev() {
            let id = format!("test:brep/shared_prefix/brep:point#{idx:04}");
            first.points.push(make_point(&id, f64::from(idx)));
            if idx % 3 == 0 {
                second.points.push(make_point(&id, f64::from(idx) + 0.5));
            }
        }
        second.points.push(make_point(
            "test:brep/shared_prefix/brep:point#9999",
            9999.0,
        ));

        let build = || {
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
            let graph = RefGraph::new(&ctx, [&first, &second], None).unwrap();
            let names: Vec<String> = (0..u32::try_from(graph.record_count()).unwrap())
                .map(|id| graph.name(id).to_owned())
                .collect();
            let own: Vec<u32> = (0..u32::try_from(first.points.len() + second.points.len())
                .unwrap())
                .map(|slot| graph.own(slot))
                .collect();
            (names, own)
        };

        let serial = cadmpeg_core::parallelism::serially(build);
        let parallel = build();
        assert_eq!(serial, parallel);
        // 64 unique from first + 1 unique from second = 65 unique records, preserving first-seen order.
        assert_eq!(serial.0.len(), 65);
        assert_eq!(serial.0[0], "test:brep/shared_prefix/brep:point#0063");
        assert_eq!(serial.0[64], "test:brep/shared_prefix/brep:point#9999");
        // Duplicate entries in second map to the exact same dense id as in first.
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
        let graph = RefGraph::new(&ctx, [&first, &second], None).unwrap();
        for (i, pt) in second.points.iter().enumerate() {
            let slot = u32::try_from(first.points.len() + i).unwrap();
            let id = graph.id(pt.id.as_str()).unwrap();
            assert_eq!(graph.own(slot), id);
            assert_eq!(graph.record_name(id), Some(pt.id.as_str()));
        }
    }
}
