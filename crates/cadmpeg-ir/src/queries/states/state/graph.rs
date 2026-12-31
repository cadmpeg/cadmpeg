// SPDX-License-Identifier: Apache-2.0
//! The reference graph of every `Topology` a walk of resolved states reads.
//! Each record's references are read once, before the walk, and each id the
//! records hold or reference gets a dense index: the record ids first, in
//! deterministic first-seen arena order, then the other ids. A state then holds
//! a slot per index, and the records that reference an id are those of the
//! graph's referrers of the id that the state holds.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;

use super::super::Located;
use crate::brep::Topology;
use crate::identity_hash::FastBuildHasher;
use crate::index::identities::{hash_str, FlatStrMap, IdentitySet};
use crate::index::ModelIndex;
use crate::schema::EntitySchema;

const BLOCK: usize = 4096;
const INDEX_SHARDS: usize = 16;

#[inline]
fn index_shard(hash: u64) -> usize {
    usize::try_from((hash >> 48) & 15).unwrap_or(0)
}

pub struct RefGraph<'a> {
    records: Vec<&'a str>,
    others: Vec<Box<str>>,
    index: [FlatStrMap<'a, u32>; INDEX_SHARDS],
    starts: HashMap<usize, u32, FastBuildHasher>,
    located: Vec<Located<'a>>,
    own: Vec<u32>,
    ends: Vec<u32>,
    targets: Vec<u32>,
    referrer_ends: Vec<u32>,
    referrers: Vec<u32>,
    leaves: Vec<bool>,
    removed_map: HashMap<usize, (u32, u32), FastBuildHasher>,
    removed_ids: Vec<u32>,
    removed_arenas: Vec<super::super::Arena>,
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

fn ceil_div(n: usize, d: usize) -> Option<usize> {
    n.checked_sub(1_usize)
        .and_then(|last| last.checked_div(d))
        .and_then(|q| q.checked_add(1_usize))
}

impl<'a> RefGraph<'a> {
    pub fn new(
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
            macro_rules! push_arena {
                ($field:ident, $arena:ident) => {
                    for (index, record) in topology.$field.iter().enumerate() {
                        let slot = index_u32(located.len())?;
                        located.push(Located {
                            arena: super::super::Arena::$arena,
                            topology,
                            index,
                            slot,
                        });
                        names.push(EntitySchema::identity(record));
                    }
                };
            }
            push_arena!(bodies, Body);
            push_arena!(regions, Region);
            push_arena!(shells, Shell);
            push_arena!(faces, Face);
            push_arena!(loops, Loop);
            push_arena!(coedges, Coedge);
            push_arena!(edges, Edge);
            push_arena!(vertices, Vertex);
            push_arena!(points, Point);
            push_arena!(surfaces, Surface);
            push_arena!(curves, Curve);
            push_arena!(subds, Subd);
            push_arena!(pcurves, Pcurve);
            push_arena!(procedural_surfaces, ProceduralSurface);
            push_arena!(procedural_curves, ProceduralCurve);
        }
        index_u32(located.len())?.checked_add(1).ok_or_else(|| {
            CodecError::malformed("resolved states hold too many records to index")
        })?;
        let workers = cadmpeg_core::parallelism();
        let (records, index, own) = build_dedup_index(&names, workers)?;
        drop(names);
        let block = if workers > 1 && located.len() >= 1024 {
            workers
                .checked_mul(4_usize)
                .and_then(|divisor| located.len().checked_div(divisor))
                .map_or(BLOCK, |size| size.clamp(256, BLOCK))
        } else {
            BLOCK
        };
        let blocks = (0..located.len())
            .step_by(block)
            .map(|start| {
                let end = start
                    .checked_add(block)
                    .map_or(located.len(), |end| end.min(located.len()));
                start..end
            })
            .collect::<Vec<_>>();
        let read = |ctx: &DecodeContext<'_>, block: &Range<usize>| -> Result<Block, CodecError> {
            let target_cap = block
                .len()
                .checked_mul(2_usize)
                .ok_or_else(|| CodecError::malformed("resolved state block target overflow"))?;
            let mut read = Block {
                ends: Vec::with_capacity(block.len()),
                targets: Vec::with_capacity(target_cap),
                others: Vec::new(),
            };
            let mut others: HashMap<String, u32, FastBuildHasher> = HashMap::default();
            for slot in block.clone() {
                located[slot].visit_references(ctx, &mut |target| {
                    let hash = hash_str(target);
                    let target = match index[index_shard(hash)].get_with_hash(target, hash) {
                        Some(&target) => target,
                        None => match others.get(target) {
                            Some(&other) => other,
                            None => {
                                let total = records
                                    .len()
                                    .checked_add(read.others.len())
                                    .ok_or_else(|| {
                                        CodecError::malformed(
                                            "resolved states hold too many records to index",
                                        )
                                    })?;
                                let other = index_u32(total)?;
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
        let total_targets: usize = read_blocks
            .iter()
            .try_fold(0_usize, |acc, b| acc.checked_add(b.targets.len()))
            .ok_or_else(|| CodecError::malformed("resolved state target count overflow"))?;
        let total_others: usize = read_blocks
            .iter()
            .try_fold(0_usize, |acc, b| acc.checked_add(b.others.len()))
            .ok_or_else(|| CodecError::malformed("resolved state other-id count overflow"))?;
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
                    let total = records.len().checked_add(others.len()).ok_or_else(|| {
                        CodecError::malformed("resolved states hold too many records to index")
                    })?;
                    let at = index_u32(total)?;
                    others.push(other.clone().into_boxed_str());
                    other_index.insert(other, at);
                    Ok(at)
                })
                .collect::<Result<Vec<_>, CodecError>>()?;
            let offset = index_u32(targets.len())?;
            for &end in &block.ends {
                ends.push(end.checked_add(offset).ok_or_else(|| {
                    CodecError::malformed("resolved state target offset overflow")
                })?);
            }
            targets.extend(block.targets.iter().map(|&target| {
                match index_from_u32(target).checked_sub(records.len()) {
                    Some(other) => numbered[other],
                    None => target,
                }
            }));
        }
        index_u32(targets.len())?;
        let num_ids = records
            .len()
            .checked_add(others.len())
            .ok_or_else(|| CodecError::malformed("resolved state record count overflow"))?;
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
            removed_map: HashMap::default(),
            removed_ids: Vec::new(),
            removed_arenas: Vec::new(),
        })
    }

    pub fn pre_resolve_removed(
        &mut self,
        deltas: &[&'a crate::design::evaluation::StateDelta],
    ) -> Result<(), CodecError> {
        use super::super::Arena;
        if deltas.is_empty() {
            self.removed_map.clear();
            self.removed_ids.clear();
            self.removed_arenas.clear();
            return Ok(());
        }
        let workers = cadmpeg_core::parallelism();
        let resolve_chunk = |chunk: &[&'a crate::design::evaluation::StateDelta]| {
            let mut entries = Vec::with_capacity(chunk.len());
            let mut ids = Vec::new();
            let mut arenas = Vec::new();
            for &delta in chunk {
                let start = index_u32(ids.len())?;
                for record in &delta.removed {
                    let (arena, id) = Arena::of_record(record);
                    let hash = hash_str(id);
                    if let Some(&id_idx) = self.index[index_shard(hash)].get_with_hash(id, hash) {
                        ids.push(id_idx);
                        arenas.push(arena);
                    }
                }
                let end = index_u32(ids.len())?;
                entries.push((std::ptr::from_ref(delta).addr(), start, end));
            }
            Ok::<_, CodecError>((entries, ids, arenas))
        };
        let chunks: Vec<_> = if workers > 1 && deltas.len() >= 256 {
            let chunk_count = workers.min(deltas.len().div_ceil(32)).max(1);
            let chunk_len = ceil_div(deltas.len(), chunk_count)
                .ok_or_else(|| CodecError::malformed("removed chunk length overflow"))?;
            let slices: Vec<&[&'a crate::design::evaluation::StateDelta]> =
                deltas.chunks(chunk_len).collect();
            let results = Schedule::at_once(workers).map_owned(slices, resolve_chunk);
            let mut out = Vec::with_capacity(results.len());
            for result in results {
                out.push(result?);
            }
            out
        } else {
            vec![resolve_chunk(deltas)?]
        };
        let total_entries: usize = chunks
            .iter()
            .try_fold(0_usize, |acc, (entries, _, _)| {
                acc.checked_add(entries.len())
            })
            .ok_or_else(|| CodecError::malformed("removed entry count overflow"))?;
        let total_ids: usize = chunks
            .iter()
            .try_fold(0_usize, |acc, (_, ids, _)| acc.checked_add(ids.len()))
            .ok_or_else(|| CodecError::malformed("removed id count overflow"))?;
        let mut removed_map: HashMap<usize, (u32, u32), FastBuildHasher> =
            HashMap::with_capacity_and_hasher(total_entries, FastBuildHasher::default());
        let mut removed_ids = Vec::with_capacity(total_ids);
        let mut removed_arenas = Vec::with_capacity(total_ids);
        for (entries, ids, arenas) in chunks {
            let offset = index_u32(removed_ids.len())?;
            for (addr, start, end) in entries {
                let s = start
                    .checked_add(offset)
                    .ok_or_else(|| CodecError::malformed("removed offset overflow"))?;
                let e = end
                    .checked_add(offset)
                    .ok_or_else(|| CodecError::malformed("removed offset overflow"))?;
                removed_map.entry(addr).or_insert((s, e));
            }
            removed_ids.extend_from_slice(&ids);
            removed_arenas.extend_from_slice(&arenas);
        }
        self.removed_map = removed_map;
        self.removed_ids = removed_ids;
        self.removed_arenas = removed_arenas;
        Ok(())
    }

    pub(in crate::queries::states) fn removed_entries(
        &self,
        delta: &crate::design::evaluation::StateDelta,
    ) -> Option<(&[u32], &[super::super::Arena])> {
        let &(start, end) = self.removed_map.get(&std::ptr::from_ref(delta).addr())?;
        let range = index_from_u32(start)..index_from_u32(end);
        Some((
            &self.removed_ids[range.clone()],
            &self.removed_arenas[range],
        ))
    }

    pub fn record_count(&self) -> usize {
        self.records.len()
    }

    pub(in crate::queries::states) fn len(&self) -> usize {
        let mut total = self.records.len();
        if let Some(sum) = total.checked_add(self.others.len()) {
            total = sum;
        }
        total
    }

    pub fn record_id(&self, id: &str) -> Option<u32> {
        self.id(id)
    }

    pub(in crate::queries::states) fn id(&self, id: &str) -> Option<u32> {
        let hash = hash_str(id);
        self.index[index_shard(hash)]
            .get_with_hash(id, hash)
            .copied()
    }

    pub(in crate::queries::states) fn name(&self, id: u32) -> &str {
        let at = index_from_u32(id);
        match at.checked_sub(self.records.len()) {
            Some(other) => &self.others[other],
            None => self.records[at],
        }
    }

    pub fn record_name(&self, id: u32) -> Option<&'a str> {
        self.records.get(index_from_u32(id)).copied()
    }

    pub fn first_slot(&self, topology: &Topology) -> Option<u32> {
        self.starts
            .get(&std::ptr::from_ref(topology).addr())
            .copied()
    }

    pub fn located(&self, slot: u32) -> Located<'a> {
        self.located[index_from_u32(slot)]
    }

    pub fn own(&self, slot: u32) -> u32 {
        self.own[index_from_u32(slot)]
    }

    pub(in crate::queries::states) fn targets(&self, slot: u32) -> &[u32] {
        let at = index_from_u32(slot);
        let start = at
            .checked_sub(1_usize)
            .map_or(0_u32, |prev| self.ends[prev]);
        &self.targets[index_from_u32(start)..index_from_u32(self.ends[at])]
    }

    pub(in crate::queries::states) fn referrers(&self, id: u32) -> &[u32] {
        let at = index_from_u32(id);
        let start = at
            .checked_sub(1_usize)
            .map_or(0_u32, |prev| self.referrer_ends[prev]);
        &self.referrers[index_from_u32(start)..index_from_u32(self.referrer_ends[at])]
    }

    pub(in crate::queries::states) fn leaves(&self, id: u32) -> bool {
        self.leaves
            .get(index_from_u32(id))
            .copied()
            .unwrap_or(false)
    }
}

type DedupIndex<'a> = (Vec<&'a str>, [FlatStrMap<'a, u32>; INDEX_SHARDS], Vec<u32>);
type HashedEntry<'a> = (u32, &'a str, u64);

struct ShardOut<'a> {
    shard: usize,
    map: FlatStrMap<'a, u32>,
    uniques: Vec<HashedEntry<'a>>,
    slot_pairs: Vec<(u32, u32)>,
}

fn build_dedup_index<'a>(names: &[&'a str], workers: usize) -> Result<DedupIndex<'a>, CodecError> {
    if workers < 2 || names.len() < 16_384 {
        let mut records = Vec::with_capacity(names.len());
        let mut index: [FlatStrMap<'a, u32>; INDEX_SHARDS] =
            std::array::from_fn(|_| FlatStrMap::new());
        let mut own = Vec::with_capacity(names.len());
        for &id in names {
            let hash = hash_str(id);
            let next = index_u32(records.len())?;
            let at = *index[index_shard(hash)].entry_or_insert_with_hash(id, hash, || {
                records.push(id);
                next
            });
            own.push(at);
        }
        return Ok((records, index, own));
    }
    let chunk_count = workers.min(names.len().div_ceil(4_096)).max(1);
    let chunk_len = ceil_div(names.len(), chunk_count)
        .ok_or_else(|| CodecError::malformed("dedup chunk length overflow"))?;
    let schedule = Schedule::at_once(workers);
    let hashed_chunks = schedule.map(chunk_count, |c| {
        let start = c.checked_mul(chunk_len).map_or(names.len(), |s| s);
        let end = start
            .checked_add(chunk_len)
            .map_or(names.len(), |end| end.min(names.len()));
        let mut buckets: [Vec<HashedEntry<'a>>; INDEX_SHARDS] = std::array::from_fn(|_| Vec::new());
        if start < end {
            for (offset, &id) in names[start..end].iter().enumerate() {
                if let Some(slot) = start
                    .checked_add(offset)
                    .and_then(|pos| u32::try_from(pos).ok())
                {
                    let hash = hash_str(id);
                    buckets[index_shard(hash)].push((slot, id, hash));
                }
            }
        }
        buckets
    });
    let mut shard_inputs: [Vec<Vec<HashedEntry<'a>>>; INDEX_SHARDS] =
        std::array::from_fn(|_| Vec::with_capacity(chunk_count));
    for buckets in hashed_chunks {
        for (s, bucket) in buckets.into_iter().enumerate() {
            shard_inputs[s].push(bucket);
        }
    }
    let jobs: Vec<_> = shard_inputs.into_iter().enumerate().collect();
    let shards_out = schedule.map_owned(jobs, |(shard, lists)| {
        let est: usize = lists.iter().map(Vec::len).fold(0_usize, |acc, len| {
            let mut total = acc;
            if let Some(next) = acc.checked_add(len) {
                total = next;
            }
            total
        });
        let mut map: FlatStrMap<'a, u32> = FlatStrMap::with_capacity(est);
        let mut uniques: Vec<HashedEntry<'a>> = Vec::new();
        let mut slot_pairs: Vec<(u32, u32)> = Vec::with_capacity(est);
        for list in lists {
            for (slot, id, hash) in list {
                let next = u32::try_from(uniques.len()).unwrap_or(0);
                let local_id = *map.entry_or_insert_with_hash(id, hash, || {
                    uniques.push((slot, id, hash));
                    next
                });
                slot_pairs.push((slot, local_id));
            }
        }
        ShardOut {
            shard,
            map,
            uniques,
            slot_pairs,
        }
    });
    let total_unique: usize = shards_out
        .iter()
        .try_fold(0_usize, |acc, s| acc.checked_add(s.uniques.len()))
        .ok_or_else(|| CodecError::malformed("dedup unique count overflow"))?;
    let mut order: Vec<(u32, usize, u32)> = Vec::with_capacity(total_unique);
    for s in &shards_out {
        for (local_id, &(first_slot, _, _)) in s.uniques.iter().enumerate() {
            order.push((first_slot, s.shard, index_u32(local_id)?));
        }
    }
    order.sort_unstable_by_key(|&(first_slot, _, _)| first_slot);
    let mut records = Vec::with_capacity(total_unique);
    let mut remap: [Vec<u32>; INDEX_SHARDS] = std::array::from_fn(|_| Vec::new());
    for s in &shards_out {
        remap[s.shard].resize(s.uniques.len(), 0);
    }
    for (global_idx, &(_, shard, local_id)) in order.iter().enumerate() {
        let global_id = index_u32(global_idx)?;
        let local_idx = index_from_u32(local_id);
        remap[shard][local_idx] = global_id;
        records.push(shards_out[shard].uniques[local_idx].1);
    }
    drop(order);
    let mut own = vec![0_u32; names.len()];
    for s in &shards_out {
        let table = &remap[s.shard];
        for &(slot, local_id) in &s.slot_pairs {
            own[index_from_u32(slot)] = table[index_from_u32(local_id)];
        }
    }
    let remapped = schedule.map_owned(
        shards_out.into_iter().zip(remap).collect::<Vec<_>>(),
        |(s, table)| {
            let ShardOut {
                shard: _,
                map: old_map,
                uniques,
                slot_pairs: _,
            } = s;
            drop(old_map);
            let mut map: FlatStrMap<'a, u32> = FlatStrMap::with_capacity(uniques.len());
            for (local_id, (_, id, hash)) in uniques.into_iter().enumerate() {
                map.insert_with_hash(id, hash, table[local_id]);
            }
            map
        },
    );
    let mut iter = remapped.into_iter();
    let index: [FlatStrMap<'a, u32>; INDEX_SHARDS] =
        std::array::from_fn(|_| iter.next().unwrap_or_default());
    Ok((records, index, own))
}

fn build_csr_referrers(
    slot_count: usize,
    num_ids: usize,
    ends: &[u32],
    targets: &[u32],
    workers: usize,
) -> Result<(Vec<u32>, Vec<u32>), CodecError> {
    if targets.len() < 16_384
        || workers <= 1
        || workers.checked_mul(64_usize).is_none_or(|w| num_ids < w)
    {
        let mut referrer_ends: Vec<u32> = std::iter::repeat_n(0_u32, num_ids).collect();
        for &target in targets {
            let slot = &mut referrer_ends[index_from_u32(target)];
            *slot = slot
                .checked_add(1_u32)
                .ok_or_else(|| CodecError::malformed("referrer count overflow"))?;
        }
        let mut total = 0_u32;
        for end in &mut referrer_ends {
            total = total
                .checked_add(*end)
                .ok_or_else(|| CodecError::malformed("referrer offset overflow"))?;
            *end = total;
        }
        let mut referrers = vec![0_u32; targets.len()];
        let mut fill = referrer_ends.clone();
        for (slot, at) in (0..slot_count).zip(0..index_u32(slot_count)?).rev() {
            let start = slot.checked_sub(1_usize).map_or(0_u32, |prev| ends[prev]);
            for &target in targets[index_from_u32(start)..index_from_u32(ends[slot])]
                .iter()
                .rev()
            {
                let fill = &mut fill[index_from_u32(target)];
                *fill = fill
                    .checked_sub(1_u32)
                    .ok_or_else(|| CodecError::malformed("referrer fill underflow"))?;
                referrers[index_from_u32(*fill)] = at;
            }
        }
        return Ok((referrer_ends, referrers));
    }
    index_u32(slot_count)?;
    let buckets = workers;
    let stride = ceil_div(num_ids, buckets)
        .ok_or_else(|| CodecError::malformed("referrer bucket stride overflow"))?;
    let chunk_count = workers.min(slot_count.div_ceil(4096)).max(1);
    let chunk_len = ceil_div(slot_count, chunk_count)
        .ok_or_else(|| CodecError::malformed("referrer chunk length overflow"))?;
    let schedule = Schedule::at_once(workers);
    let chunk_edges = schedule.map(chunk_count, |c| {
        let s_start = c.checked_mul(chunk_len).map_or(slot_count, |s| s);
        let s_end = s_start
            .checked_add(chunk_len)
            .map_or(slot_count, |end| end.min(slot_count));
        let mut local: Vec<Vec<(u32, u32)>> = (0..buckets).map(|_| Vec::new()).collect();
        for slot in s_start..s_end {
            let t_start = slot.checked_sub(1_usize).map_or(0_u32, |prev| ends[prev]);
            let t_end = ends[slot];
            let Ok(slot_u32) = u32::try_from(slot) else {
                break;
            };
            for &target in &targets[index_from_u32(t_start)..index_from_u32(t_end)] {
                if let Some(b) = index_from_u32(target).checked_div(stride) {
                    local[b].push((slot_u32, target));
                }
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
        let size: usize = b_chunks
            .iter()
            .try_fold(0_usize, |acc, v| acc.checked_add(v.len()))
            .ok_or_else(|| CodecError::malformed("referrer bucket size overflow"))?;
        bucket_starts.push(running);
        bucket_sizes.push(size);
        running = running
            .checked_add(size)
            .ok_or_else(|| CodecError::malformed("referrer running offset overflow"))?;
    }
    let mut referrer_ends: Vec<u32> = std::iter::repeat_n(0_u32, num_ids).collect();
    let mut referrers = vec![0_u32; targets.len()];
    let mut jobs = Vec::with_capacity(buckets);
    let mut ends_rest = referrer_ends.as_mut_slice();
    let mut refs_rest = referrers.as_mut_slice();
    for (b, b_chunks) in bucket_chunks.into_iter().enumerate() {
        let b_start = b
            .checked_mul(stride)
            .ok_or_else(|| CodecError::malformed("referrer bucket start overflow"))?;
        let b_len = num_ids
            .checked_sub(b_start)
            .map_or(0_usize, |rem| stride.min(rem));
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
                    if let Some(idx) = index_from_u32(target).checked_sub(b_start) {
                        if let Some(next) = counts[idx].checked_add(1_u32) {
                            counts[idx] = next;
                        }
                    }
                }
            }
            let Ok(base_u32) = u32::try_from(b_base) else {
                return;
            };
            let mut local_total = 0_u32;
            for (cnt, dst) in counts.iter_mut().zip(ends_slice.iter_mut()) {
                let c = *cnt;
                *cnt = local_total;
                let Some(next_total) = local_total.checked_add(c) else {
                    return;
                };
                local_total = next_total;
                let Some(end_val) = base_u32.checked_add(local_total) else {
                    return;
                };
                *dst = end_val;
            }
            for edges in &b_chunks {
                for &(slot, target) in edges {
                    let Some(idx) = index_from_u32(target).checked_sub(b_start) else {
                        continue;
                    };
                    let pos = index_from_u32(counts[idx]);
                    refs_slice[pos] = slot;
                    if let Some(next) = counts[idx].checked_add(1_u32) {
                        counts[idx] = next;
                    }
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
            self.pages.resize(page.checked_add(1_usize)?, None);
        }
        let page = match &mut self.pages[page] {
            Some(page) => page,
            empty @ None => {
                slot?;
                empty.insert(Box::new([0; PAGE]))
            }
        };
        let stored = match slot {
            Some(slot) => slot.checked_add(1_u32)?,
            None => 0_u32,
        };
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
                        let base = page.checked_mul(PAGE)?.checked_add(entry)?;
                        Some((u32::try_from(base).ok()?, stored.checked_sub(1)?))
                    })
            })
    }
}

thread_local! {
    static SPARE: RefCell<Vec<Vec<u64>>> = const { RefCell::new(Vec::new()) };
}

#[derive(Default)]
pub(super) struct Marks {
    words: Vec<u64>,
    touched: Vec<u32>,
}

impl Marks {
    pub(in crate::queries::states) fn new(len: usize) -> Self {
        let mut words = SPARE
            .with(|spare| spare.borrow_mut().pop())
            .unwrap_or_default();
        words.resize(len.div_ceil(64), 0);
        Self {
            words,
            touched: Vec::new(),
        }
    }

    pub(in crate::queries::states) fn reset(&mut self, len: usize) {
        for word in self.touched.drain(..) {
            self.words[index_from_u32(word)] = 0;
        }
        let needed = len.div_ceil(64);
        if self.words.len() < needed {
            self.words.resize(needed, 0);
        }
    }

    #[inline]
    pub(in crate::queries::states) fn insert(&mut self, id: u32) -> bool {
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

    pub(in crate::queries::states) fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        let mut touched = self.touched.clone();
        touched.sort_unstable();
        touched.into_iter().flat_map(move |word| {
            let bits = self.words[index_from_u32(word)];
            (0_u32..64_u32)
                .filter(move |bit| bits & (1_u64 << bit) != 0)
                .filter_map(move |bit| word.checked_mul(64_u32)?.checked_add(bit))
        })
    }
}

impl Drop for Marks {
    fn drop(&mut self) {
        if self.words.is_empty() {
            return;
        }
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
    use crate::brep::Topology;
    use crate::ids::PointId;
    use crate::math::Point3;
    use crate::scalar::FinitePoint3;
    use crate::topology::Point;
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

    #[test]
    fn ref_graph_adaptive_blocks_match_serial_and_parallel() {
        let mut topo = Topology::default();
        for idx in 0..2048_usize {
            let id = format!("test:brep/adaptive/brep:point#{idx:04}");
            topo.points
                .push(make_point(&id, f64::from(u32::try_from(idx).unwrap())));
        }
        let run = || {
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
            let graph = RefGraph::new(&ctx, std::iter::once(&topo), None).unwrap();
            let count = u32::try_from(graph.record_count()).unwrap();
            let targets: Vec<Vec<u32>> = (0..count).map(|s| graph.targets(s).to_vec()).collect();
            let referrers: Vec<Vec<u32>> =
                (0..count).map(|id| graph.referrers(id).to_vec()).collect();
            (count, targets, referrers)
        };
        assert_eq!(cadmpeg_core::parallelism::serially(run), run());
    }

    #[test]
    fn pre_resolve_removed_matches_serial_and_parallel_and_skips_unknown_ids() {
        use crate::design::evaluation::StateDelta;
        use crate::design::refs::RecordRef;
        let mut topo = Topology::default();
        for idx in 0..320_usize {
            let id = format!("test:brep/rem/brep:point#{idx:04}");
            topo.points
                .push(make_point(&id, f64::from(u32::try_from(idx).unwrap())));
        }
        let deltas: Vec<StateDelta> = (0..320_usize)
            .map(|idx| StateDelta {
                removed: vec![
                    RecordRef::Point(
                        PointId::mint(format!("test:brep/rem/brep:point#{idx:04}")).unwrap(),
                    ),
                    RecordRef::Point(
                        PointId::mint(format!("test:brep/rem/brep:point#missing-{idx}")).unwrap(),
                    ),
                ],
                ..StateDelta::default()
            })
            .collect();
        let refs: Vec<&StateDelta> = deltas.iter().collect();
        let run = || {
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
            let mut graph = RefGraph::new(&ctx, std::iter::once(&topo), None).unwrap();
            graph.pre_resolve_removed(&refs).unwrap();
            refs.iter()
                .map(|d| {
                    let (ids, arenas) = graph.removed_entries(d).unwrap();
                    assert_eq!(ids.len(), 1);
                    assert_eq!(arenas.len(), 1);
                    (
                        ids[0],
                        arenas[0],
                        graph.record_name(ids[0]).unwrap().to_owned(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let serial = cadmpeg_core::parallelism::serially(run);
        let parallel = run();
        assert_eq!(serial, parallel);
        assert_eq!(serial[0].2, "test:brep/rem/brep:point#0000");
        assert_eq!(serial[319].2, "test:brep/rem/brep:point#0319");
    }
}
