// SPDX-License-Identifier: Apache-2.0
//! States as records: the extent of a current state, an evaluation's state
//! resolved through its chain of bases, and a delta composed with its base's
//! (§5.4, §5.5).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimits};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;

use super::state_view::StateResolutionError;
use super::{malformed, EditError};
use crate::brep::Topology;
use crate::design::evaluation::{CurrentState, StateBase, StateDelta};
use crate::design::ids::EvaluationId;
use crate::design::names::NameEntry;
use crate::design::refs::{EntityRef, Position, RecordRef};
use crate::design::selection::OccurrencePath;
use crate::design::state_chain::ArenaChains;
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::index::identities::FlatStrMap;
use crate::process::state::ProcessBase;
use crate::queries::body_reach::select_where;
use crate::schema::{ArenaRecord, EntitySchema};
use crate::transform::Transform;
use crate::CadIr;

/// Calls `$apply!` with every arena of `Topology` and its `RecordRef` arm.
#[macro_export]
macro_rules! topology_arenas {
    ($apply:ident) => {
        $apply! {
            bodies Body, regions Region, shells Shell, faces Face, loops Loop,
            coedges Coedge, edges Edge, vertices Vertex, points Point,
            surfaces Surface, curves Curve, subds Subd, pcurves Pcurve,
            procedural_surfaces ProceduralSurface, procedural_curves ProceduralCurve
        }
    };
}

pub(crate) fn record_refs(topology: &Topology) -> Vec<RecordRef> {
    let mut found = Vec::new();
    macro_rules! refer {
        ($($field:ident $arm:ident),*) => {
            $(found.extend(topology.$field.iter().map(|record| RecordRef::$arm(record.id.clone())));)*
        };
    }
    topology_arenas!(refer);
    found
}

pub fn ids(topology: &Topology) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    macro_rules! collect {
        ($($field:ident $arm:ident),*) => {
            $(found.extend(topology.$field.iter().map(|record| record.record_identity().to_owned()));)*
        };
    }
    topology_arenas!(collect);
    found
}

pub(crate) fn select(topology: &Topology, keep: &BTreeSet<String>) -> Topology {
    select_where(topology, |id| keep.contains(id))
}

impl StateDelta {
    /// The topology delta that turns `base` into `state`, including the
    /// procedural carriers and constructions needed to write changed records.
    #[must_use]
    pub fn between_topologies(state: &Topology, base: &Topology) -> Self {
        let (records, removed) = difference(state, base);
        Self {
            records,
            removed,
            ..Self::default()
        }
    }
}

/// The records of `state` that `base` does not hold with equal content, and a
/// reference to each record of `base` whose id `state` does not hold, each in
/// arena order. A changed procedural construction also needs its carrier
/// (§3.3). A changed carrier that writes a solved cache also needs its
/// construction.
pub(crate) fn difference(state: &Topology, base: &Topology) -> (Topology, Vec<RecordRef>) {
    let mut records = Topology::default();
    let mut removed = Vec::new();
    macro_rules! differ {
        ($($field:ident $arm:ident),*) => {
            $(records.$field = differ_arena(&state.$field, &base.$field, &mut removed, |record| {
                RecordRef::$arm(record.id.clone())
            });)*
        };
    }
    topology_arenas!(differ);

    macro_rules! carry_procedural_pairs {
        ($carriers:ident, $constructions:ident) => {
            if !state.$constructions.is_empty()
                && (!records.$carriers.is_empty() || !records.$constructions.is_empty())
            {
                let carriers: BTreeSet<_> = records.$carriers.iter().map(|row| &row.id).collect();
                let constructions: BTreeSet<_> =
                    records.$constructions.iter().map(|row| &row.id).collect();
                let mut missing_carriers = Vec::new();
                let mut needed_constructions = BTreeSet::new();
                for carrier in &state.$carriers {
                    let Some(construction) = carrier.geometry.procedural_construction() else {
                        continue;
                    };
                    if carriers.contains(&carrier.id) {
                        if carrier.geometry.solved_cache().is_some()
                            && !constructions.contains(construction)
                        {
                            needed_constructions.insert(construction);
                        }
                    } else if constructions.contains(construction) {
                        missing_carriers.push(carrier.clone());
                    }
                }
                if !missing_carriers.is_empty() {
                    records.$carriers.extend(missing_carriers);
                    records.$carriers.sort_unstable_by(|a, b| a.id.cmp(&b.id));
                }
                if !needed_constructions.is_empty() {
                    records.$constructions.extend(
                        state
                            .$constructions
                            .iter()
                            .filter(|row| needed_constructions.contains(&row.id))
                            .cloned(),
                    );
                    records
                        .$constructions
                        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
                }
            }
        };
    }
    carry_procedural_pairs!(curves, procedural_curves);
    carry_procedural_pairs!(surfaces, procedural_surfaces);
    (records, removed)
}

fn differ_arena<T: ArenaRecord + PartialEq + Clone>(
    state: &[T],
    base: &[T],
    removed: &mut Vec<RecordRef>,
    refer: impl Fn(&T) -> RecordRef,
) -> Vec<T> {
    let ascending = |records: &[T]| {
        records
            .windows(2)
            .all(|pair| pair[0].record_identity() < pair[1].record_identity())
    };
    if ascending(state) && ascending(base) {
        let mut records = Vec::new();
        let mut held = base.iter().peekable();
        for record in state {
            let id = record.record_identity();
            while let Some(old) = held.next_if(|old| old.record_identity() < id) {
                removed.push(refer(old));
            }
            match held.next_if(|old| old.record_identity() == id) {
                Some(old) if old == record => {}
                _ => records.push(record.clone()),
            }
        }
        removed.extend(held.map(refer));
        return records;
    }
    let held: BTreeMap<&str, &T> = base
        .iter()
        .map(|record| (record.record_identity(), record))
        .collect();
    let kept: BTreeSet<&str> = state.iter().map(ArenaRecord::record_identity).collect();
    removed.extend(
        base.iter()
            .filter(|record| !kept.contains(record.record_identity()))
            .map(refer),
    );
    state
        .iter()
        .filter(|record| held.get(record.record_identity()) != Some(record))
        .cloned()
        .collect()
}

pub(crate) fn upsert(topology: &mut Topology, records: Topology) {
    macro_rules! merge {
        ($($field:ident $arm:ident),*) => {
            $(
                if !records.$field.is_empty() {
                    let mut at: BTreeMap<String, usize> = topology.$field.iter().enumerate()
                        .map(|(index, record)| (record.record_identity().to_owned(), index))
                        .collect();
                    for record in records.$field {
                        match at.get(record.record_identity()) {
                            Some(&index) => topology.$field[index] = record,
                            None => {
                                at.insert(record.record_identity().to_owned(), topology.$field.len());
                                topology.$field.push(record);
                            }
                        }
                    }
                }
            )*
        };
    }
    topology_arenas!(merge);
}

pub(crate) fn reached(
    topology: &Topology,
    bodies: &[BodyId],
) -> Result<BTreeSet<String>, EditError> {
    Ok(reach(topology, bodies)?
        .held_ids()
        .into_iter()
        .map(str::to_owned)
        .collect())
}

/// A topology record as the reach walk reads it: the ids its typed
/// reference fields name, other than its own, and its parent pointer.
trait Reaching {
    fn names(
        &self,
        ctx: &DecodeContext<'_>,
        visit: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError>;

    fn parent(&self) -> Option<&str> {
        None
    }
}

macro_rules! reaching {
    ($($type:ty $(=> $parent:ident)?),* $(,)?) => {$(
        impl Reaching for $type {
            fn names(
                &self,
                ctx: &DecodeContext<'_>,
                visit: &mut dyn FnMut(&str) -> Result<(), CodecError>,
            ) -> Result<(), CodecError> {
                EntitySchema::visit_references(self, ctx, visit)
            }
            $(fn parent(&self) -> Option<&str> {
                Some(self.$parent.as_str())
            })?
        }
    )*};
}

reaching!(
    crate::topology::Body,
    crate::topology::Region => body,
    crate::topology::Shell => region,
    crate::topology::Face => shell,
    crate::topology::Loop => face,
    crate::topology::Coedge => owner_loop,
    crate::topology::Edge,
    crate::topology::Vertex,
    crate::topology::Point,
    crate::geometry::Surface,
    crate::geometry::Curve,
    crate::subd::SubdSurface,
    crate::geometry::pcurve::Pcurve,
    crate::geometry::ProceduralSurface,
    crate::geometry::ProceduralCurve,
);

const INDEX_SHARDS: usize = 16;

#[inline]
fn index_shard(hash: u64) -> usize {
    usize::try_from((hash >> 48) & 15).unwrap_or(0)
}

struct ReachSlots<'t>([FlatStrMap<'t, u32>; INDEX_SHARDS]);

impl<'t> ReachSlots<'t> {
    fn new() -> Self {
        Self(std::array::from_fn(|_| FlatStrMap::new()))
    }

    #[inline]
    fn get(&self, key: &str) -> Option<&u32> {
        let hash = crate::index::identities::hash_str(key);
        self.0[index_shard(hash)].get_with_hash(key, hash)
    }

    #[inline]
    fn entry_or_insert_with_hash(
        &mut self,
        key: &'t str,
        hash: u64,
        make: impl FnOnce() -> u32,
    ) -> &mut u32 {
        self.0[index_shard(hash)].entry_or_insert_with_hash(key, hash, make)
    }
}

struct Indexed<'t> {
    record: &'t (dyn Reaching + Sync),
    parent: Option<&'t str>,
}

struct ReachGraph<'t> {
    slots: ReachSlots<'t>,
    indexed: Vec<Indexed<'t>>,
    ids: Vec<&'t str>,
    record_slots: Vec<u32>,
    replaced: HashSet<(u32, u32), FastBuildHasher>,
    head: Vec<u32>,
    next: Vec<u32>,
    child_slots: Vec<u32>,
    hashed: usize,
}

/// An index of one topology that selects the records each of many body lists
/// reaches, hashing the topology's identities once rather than once per list.
pub struct ExtentIndex<'t> {
    topology: &'t Topology,
    graph: ReachGraph<'t>,
}

impl<'t> ExtentIndex<'t> {
    /// Indexes `topology`.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] where the topology holds more records than the
    /// index addresses.
    pub fn new(topology: &'t Topology) -> Result<Self, EditError> {
        Ok(Self {
            topology,
            graph: ReachGraph::new(topology)?,
        })
    }

    /// The records that `bodies` reach, in arena order: the records of a
    /// current state of those bodies.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] where the references of a reached record cannot
    /// be read.
    pub fn records(&self, bodies: &[BodyId]) -> Result<Topology, EditError> {
        if bodies.is_empty() || self.graph.ids.is_empty() {
            return Ok(Topology::default());
        }
        let walked = self.graph.walk(bodies)?;
        if walked.reached.len() == self.graph.indexed.len() {
            return Ok(self.topology.clone());
        }
        Ok(select_records(
            self.topology,
            &self.graph.record_slots,
            &walked.visited,
        ))
    }

    /// The id of each record that `bodies` reach, once, in no stated order.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] where the references of a reached record cannot
    /// be read.
    pub fn ids<'b>(
        &self,
        bodies: impl IntoIterator<Item = &'b BodyId>,
    ) -> Result<Vec<&'t str>, EditError> {
        self.graph
            .walk(bodies)?
            .reached
            .into_iter()
            .map(|slot| {
                let slot =
                    usize::try_from(slot).map_err(|_| malformed("dense index out of range"))?;
                Ok(self.graph.ids[slot])
            })
            .collect()
    }
}

impl Topology {
    /// [`ExtentIndex::records`] of `bodies`, moved out of the topology.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] where the topology cannot be indexed, or the
    /// references of a reached record cannot be read.
    pub fn into_extent(self, bodies: &[BodyId]) -> Result<Self, EditError> {
        let (record_slots, visited) = {
            let graph = ReachGraph::new(&self)?;
            let walked = graph.walk(bodies)?;
            (graph.record_slots, walked.visited)
        };
        let mut slots = record_slots.into_iter();
        let mut extent = Self::default();
        macro_rules! take {
            ($($field:ident $arm:ident),*) => {
                $(extent.$field = self.$field
                    .into_iter()
                    .zip(slots.by_ref())
                    .filter_map(|(record, slot)| slot_visited(&visited, slot).then_some(record))
                    .collect();)*
            };
        }
        topology_arenas!(take);
        Ok(extent)
    }
}

pub(super) struct ReachWalk {
    pub(super) visited: Vec<u64>,
    pub(super) reached: Vec<u32>,
}

pub(super) fn walk_reach<E>(
    count: usize,
    base: u32,
    seeds: impl IntoIterator<Item = u32>,
    mut visit: impl FnMut(u32, &mut dyn FnMut(u32)) -> Result<(), E>,
) -> Result<ReachWalk, E> {
    let mut visited: Vec<u64> = std::iter::repeat_n(0_u64, count.div_ceil(64)).collect();
    let mut stack = Vec::new();
    let mark_and_push = |slot: u32, visited: &mut [u64], stack: &mut Vec<u32>| {
        let Some(delta) = slot.checked_sub(base) else {
            return;
        };
        let local = cadmpeg_core::decode::index_from_u32(delta);
        let word = local >> 6;
        let mask = 1_u64 << (local & 63);
        if (visited[word] & mask) == 0 {
            visited[word] |= mask;
            stack.push(slot);
        }
    };
    for seed in seeds {
        mark_and_push(seed, &mut visited, &mut stack);
    }
    let mut reached = Vec::new();
    while let Some(slot) = stack.pop() {
        reached.push(slot);
        let mut push = |next: u32| mark_and_push(next, &mut visited, &mut stack);
        visit(slot, &mut push)?;
    }
    Ok(ReachWalk { visited, reached })
}

struct Walked {
    visited: Vec<u64>,
    /// Each slot of `visited`, once.
    reached: Vec<u32>,
    hashed: usize,
}

fn reach<'t>(topology: &'t Topology, bodies: &[BodyId]) -> Result<Reach<'t>, EditError> {
    reach_in_blocks(topology, bodies, REACH_BLOCK)
}

type ReachIndexParts<'t> = (
    ReachSlots<'t>,
    Vec<Indexed<'t>>,
    Vec<&'t str>,
    Vec<u32>,
    Vec<(u32, &'t str)>,
    usize,
);

type ReachHashedEntry<'t> = (u32, &'t str, u64);

struct ReachShardOut<'t> {
    shard: usize,
    uniques: Vec<(u32, &'t str, u64, u32)>,
    slot_pairs: Vec<(u32, u32)>,
    replaced: Vec<(u32, u32)>,
}

fn build_reach_index<'t>(
    topology: &'t Topology,
    count: usize,
    workers: usize,
) -> Result<ReachIndexParts<'t>, EditError> {
    if workers < 2 || count < 16_384 {
        let mut slots = ReachSlots::new();
        let mut indexed: Vec<Indexed<'t>> = Vec::with_capacity(count);
        let mut ids: Vec<&'t str> = Vec::with_capacity(count);
        let mut record_slots: Vec<u32> = Vec::with_capacity(count);
        let mut replaced_raw: Vec<(u32, &'t str)> = Vec::new();
        let mut hashed = 0_usize;
        let mut index = |id: &'t str, record: &'t (dyn Reaching + Sync)| -> Result<(), EditError> {
            hashed = hashed
                .checked_add(1_usize)
                .ok_or_else(|| malformed("topology hash count overflow"))?;
            let entry = Indexed {
                record,
                parent: record.parent(),
            };
            let next_slot = u32::try_from(indexed.len())
                .map_err(|_| malformed("topology exceeds dense index capacity"))?;
            let hash = crate::index::identities::hash_str(id);
            let mut inserted = false;
            let slot = *slots.entry_or_insert_with_hash(id, hash, || {
                inserted = true;
                next_slot
            });
            if inserted {
                ids.push(id);
                indexed.push(entry);
            } else {
                let idx =
                    usize::try_from(slot).map_err(|_| malformed("dense index out of range"))?;
                let old = std::mem::replace(&mut indexed[idx], entry);
                if let Some(old_parent) = old.parent {
                    replaced_raw.push((slot, old_parent));
                }
            }
            record_slots.push(slot);
            Ok(())
        };
        macro_rules! index {
            ($($field:ident $arm:ident),*) => {
                $(for record in &topology.$field {
                    index(record.record_identity(), record)?;
                })*
            };
        }
        topology_arenas!(index);
        return Ok((slots, indexed, ids, record_slots, replaced_raw, hashed));
    }

    let mut raw: Vec<(&'t str, &'t (dyn Reaching + Sync))> = Vec::with_capacity(count);
    macro_rules! collect_raw {
        ($($field:ident $arm:ident),*) => {
            $(for record in &topology.$field {
                raw.push((record.record_identity(), record));
            })*
        };
    }
    topology_arenas!(collect_raw);
    let raw_len = raw.len();
    let chunk_count = workers.min(raw_len.div_ceil(4_096)).max(1);
    let chunk_len = if raw_len == 0 {
        1_usize
    } else {
        raw_len
            .checked_sub(1_usize)
            .and_then(|n| n.checked_div(chunk_count))
            .and_then(|n| n.checked_add(1_usize))
            .ok_or_else(|| malformed("topology chunk size overflow"))?
    };
    let schedule = Schedule::at_once(workers);
    let hashed_chunks = schedule.map(chunk_count, |c| {
        let start = c.checked_mul(chunk_len).unwrap_or(raw_len);
        let end = start
            .checked_add(chunk_len)
            .map_or(raw_len, |end| end.min(raw_len));
        let mut buckets: [Vec<ReachHashedEntry<'t>>; INDEX_SHARDS] =
            std::array::from_fn(|_| Vec::new());
        if start < end {
            for (offset, &(id, _)) in raw[start..end].iter().enumerate() {
                if let Some(rec_idx) = start
                    .checked_add(offset)
                    .and_then(|n| u32::try_from(n).ok())
                {
                    let hash = crate::index::identities::hash_str(id);
                    buckets[index_shard(hash)].push((rec_idx, id, hash));
                }
            }
        }
        buckets
    });
    let mut shard_inputs: [Vec<Vec<ReachHashedEntry<'t>>>; INDEX_SHARDS] =
        std::array::from_fn(|_| Vec::with_capacity(chunk_count));
    for buckets in hashed_chunks {
        for (s, bucket) in buckets.into_iter().enumerate() {
            shard_inputs[s].push(bucket);
        }
    }
    let jobs: Vec<_> = shard_inputs.into_iter().enumerate().collect();
    let shards_out = schedule.map_owned(jobs, |(shard, lists)| {
        let est: usize = lists.iter().map(Vec::len).sum();
        let mut map: FlatStrMap<'t, u32> = FlatStrMap::with_capacity(est);
        let mut uniques: Vec<(u32, &'t str, u64, u32)> = Vec::new();
        let mut slot_pairs: Vec<(u32, u32)> = Vec::with_capacity(est);
        let mut replaced: Vec<(u32, u32)> = Vec::new();
        for list in lists {
            for (rec_idx, id, hash) in list {
                let next = u32::try_from(uniques.len()).unwrap_or(0);
                let mut inserted = false;
                let local_id = *map.entry_or_insert_with_hash(id, hash, || {
                    inserted = true;
                    uniques.push((rec_idx, id, hash, rec_idx));
                    next
                });
                if !inserted {
                    if let Some(entry) =
                        uniques.get_mut(cadmpeg_core::decode::index_from_u32(local_id))
                    {
                        let prev = entry.3;
                        entry.3 = rec_idx;
                        replaced.push((entry.0, prev));
                    }
                }
                slot_pairs.push((rec_idx, local_id));
            }
        }
        drop(map);
        ReachShardOut {
            shard,
            uniques,
            slot_pairs,
            replaced,
        }
    });
    let total_unique: usize = shards_out.iter().map(|s| s.uniques.len()).sum();
    let mut order: Vec<(u32, usize, u32)> = Vec::with_capacity(total_unique);
    for s in &shards_out {
        for (local_id, &(first_rec, _, _, _)) in s.uniques.iter().enumerate() {
            let local_u32 = u32::try_from(local_id)
                .map_err(|_| malformed("topology exceeds dense index capacity"))?;
            order.push((first_rec, s.shard, local_u32));
        }
    }
    order.sort_unstable_by_key(|&(first_rec, _, _)| first_rec);
    let mut ids: Vec<&'t str> = Vec::with_capacity(total_unique);
    let mut indexed: Vec<Indexed<'t>> = Vec::with_capacity(total_unique);
    let mut remap: [Vec<u32>; INDEX_SHARDS] = std::array::from_fn(|_| Vec::new());
    for s in &shards_out {
        remap[s.shard].resize(s.uniques.len(), 0);
    }
    for (global_idx, &(_, shard, local_id)) in order.iter().enumerate() {
        let global_id = u32::try_from(global_idx)
            .map_err(|_| malformed("topology exceeds dense index capacity"))?;
        let local_idx = cadmpeg_core::decode::index_from_u32(local_id);
        remap[shard][local_idx] = global_id;
        let (_, id, _, final_rec) = shards_out[shard].uniques[local_idx];
        let record = raw[cadmpeg_core::decode::index_from_u32(final_rec)].1;
        ids.push(id);
        indexed.push(Indexed {
            record,
            parent: record.parent(),
        });
    }
    drop(order);
    let mut record_slots: Vec<u32> = std::iter::repeat_n(0_u32, raw_len).collect();
    let mut replaced_raw: Vec<(u32, &'t str)> = Vec::new();
    for s in &shards_out {
        let table = &remap[s.shard];
        for &(rec_idx, local_id) in &s.slot_pairs {
            record_slots[cadmpeg_core::decode::index_from_u32(rec_idx)] =
                table[cadmpeg_core::decode::index_from_u32(local_id)];
        }
        for &(first_rec, prev_rec) in &s.replaced {
            let first_idx = cadmpeg_core::decode::index_from_u32(first_rec);
            let prev_idx = cadmpeg_core::decode::index_from_u32(prev_rec);
            if let Some(old_parent) = raw[prev_idx].1.parent() {
                replaced_raw.push((record_slots[first_idx], old_parent));
            }
        }
    }
    let remapped = schedule.map_owned(
        shards_out.into_iter().zip(remap).collect::<Vec<_>>(),
        |(s, table)| {
            let mut map: FlatStrMap<'t, u32> = FlatStrMap::with_capacity(s.uniques.len());
            for (local_id, (_, id, hash, _)) in s.uniques.into_iter().enumerate() {
                map.insert_with_hash(id, hash, table[local_id]);
            }
            map
        },
    );
    let mut iter = remapped.into_iter();
    let slots = ReachSlots(std::array::from_fn(|_| iter.next().unwrap_or_default()));
    Ok((slots, indexed, ids, record_slots, replaced_raw, raw_len))
}

impl<'t> ReachGraph<'t> {
    fn new(topology: &'t Topology) -> Result<Self, EditError> {
        let mut count = 0_usize;
        macro_rules! count {
            ($($field:ident $arm:ident),*) => {
                $(count = count
                    .checked_add(topology.$field.len())
                    .ok_or_else(|| malformed("topology exceeds dense index capacity"))?;)*
            };
        }
        topology_arenas!(count);
        if !matches!(u32::try_from(count), Ok(n) if n < u32::MAX) {
            return Err(malformed("topology exceeds dense index capacity"));
        }
        let workers = cadmpeg_core::parallelism();
        let (slots, indexed, ids, record_slots, replaced_raw, mut hashed) =
            build_reach_index(topology, count, workers)?;
        let num_slots = indexed.len();
        let mut replaced: HashSet<(u32, u32), FastBuildHasher> = HashSet::default();
        if !replaced_raw.is_empty() {
            replaced.reserve(replaced_raw.len());
            for (slot, old_parent) in replaced_raw {
                if let Some(&parent_slot) = slots.get(old_parent) {
                    replaced.insert((slot, parent_slot));
                }
            }
        }

        let child_total = topology
            .regions
            .len()
            .checked_add(topology.shells.len())
            .and_then(|n| n.checked_add(topology.faces.len()))
            .and_then(|n| n.checked_add(topology.loops.len()))
            .and_then(|n| n.checked_add(topology.coedges.len()))
            .ok_or_else(|| malformed("topology child count overflow"))?;
        let mut head: Vec<u32> = std::iter::repeat_n(u32::MAX, num_slots).collect();
        let mut next = Vec::with_capacity(child_total);
        let mut child_slots = Vec::with_capacity(child_total);
        let regions_start = topology.bodies.len();
        let shells_start = regions_start
            .checked_add(topology.regions.len())
            .ok_or_else(|| malformed("topology shell offset overflow"))?;
        let faces_start = shells_start
            .checked_add(topology.shells.len())
            .ok_or_else(|| malformed("topology face offset overflow"))?;
        let loops_start = faces_start
            .checked_add(topology.faces.len())
            .ok_or_else(|| malformed("topology loop offset overflow"))?;
        let coedges_start = loops_start
            .checked_add(topology.loops.len())
            .ok_or_else(|| malformed("topology coedge offset overflow"))?;
        macro_rules! adopt {
            ($arena:ident, $parent:ident, $start:expr) => {
                let len = topology.$arena.len();
                let start = $start;
                hashed = hashed
                    .checked_add(len)
                    .ok_or_else(|| malformed("topology hash count overflow"))?;
                if workers >= 2 && len >= 8_192 {
                    let chunk_len = len
                        .checked_sub(1_usize)
                        .and_then(|last| last.checked_div(workers))
                        .and_then(|q| q.checked_add(1_usize))
                        .ok_or_else(|| malformed("topology chunk length overflow"))?;
                    let pairs = Schedule::at_once(workers).map(workers, |w| {
                        let c_start = w.checked_mul(chunk_len).map_or(len, |s| s);
                        let c_end = c_start
                            .checked_add(chunk_len)
                            .map_or(len, |end| end.min(len));
                        let mut local = Vec::new();
                        if let Some(cap) = c_end.checked_sub(c_start).filter(|&cap| cap > 0) {
                            local.reserve(cap);
                            for (offset, record) in
                                topology.$arena[c_start..c_end].iter().enumerate()
                            {
                                if let Some(&p_slot) = slots.get(record.$parent.as_str()) {
                                    if let Some(slot_idx) = start
                                        .checked_add(c_start)
                                        .and_then(|base| base.checked_add(offset))
                                    {
                                        local.push((record_slots[slot_idx], p_slot));
                                    }
                                }
                            }
                        }
                        local
                    });
                    for local in pairs {
                        for (c_slot, p_slot) in local {
                            let p_idx = usize::try_from(p_slot)
                                .map_err(|_| malformed("dense index out of range"))?;
                            let edge_idx = u32::try_from(child_slots.len())
                                .map_err(|_| malformed("topology exceeds dense index capacity"))?;
                            child_slots.push(c_slot);
                            next.push(head[p_idx]);
                            head[p_idx] = edge_idx;
                        }
                    }
                } else {
                    for (offset, record) in topology.$arena.iter().enumerate() {
                        let slot_idx = start
                            .checked_add(offset)
                            .ok_or_else(|| malformed("topology slot offset overflow"))?;
                        let c_slot = record_slots[slot_idx];
                        if let Some(&p_slot) = slots.get(record.$parent.as_str()) {
                            let p_idx = usize::try_from(p_slot)
                                .map_err(|_| malformed("dense index out of range"))?;
                            let edge_idx = u32::try_from(child_slots.len())
                                .map_err(|_| malformed("topology exceeds dense index capacity"))?;
                            child_slots.push(c_slot);
                            next.push(head[p_idx]);
                            head[p_idx] = edge_idx;
                        }
                    }
                }
            };
        }
        adopt!(regions, body, regions_start);
        adopt!(shells, region, shells_start);
        adopt!(faces, shell, faces_start);
        adopt!(loops, face, loops_start);
        adopt!(coedges, owner_loop, coedges_start);
        Ok(Self {
            slots,
            indexed,
            ids,
            record_slots,
            replaced,
            head,
            next,
            child_slots,
            hashed,
        })
    }

    fn walk<'b>(&self, bodies: impl IntoIterator<Item = &'b BodyId>) -> Result<Walked, EditError> {
        use std::sync::atomic::{AtomicU64, Ordering};
        let Self {
            slots,
            indexed,
            replaced,
            head,
            next,
            child_slots,
            ..
        } = self;
        let workers = cadmpeg_core::parallelism();
        if workers >= 2 && indexed.len() >= 65_536 {
            let mut hashed = 0_usize;
            let visited: Vec<AtomicU64> = (0..indexed.len().div_ceil(64))
                .map(|_| AtomicU64::new(0))
                .collect();
            let mut frontier: Vec<u32> = Vec::new();
            let mut reached: Vec<u32> = Vec::new();
            for body in bodies {
                hashed = hashed
                    .checked_add(1_usize)
                    .ok_or_else(|| malformed("topology hash count overflow"))?;
                if let Some(&slot) = slots.get(body.as_str()) {
                    let idx =
                        usize::try_from(slot).map_err(|_| malformed("dense index out of range"))?;
                    let mask = 1_u64 << (idx & 63);
                    if (visited[idx >> 6].fetch_or(mask, Ordering::Relaxed) & mask) == 0 {
                        frontier.push(slot);
                        reached.push(slot);
                    }
                }
            }
            let try_visit = |target: u32, out: &mut Vec<u32>| {
                if let Ok(t_idx) = usize::try_from(target) {
                    let mask = 1_u64 << (t_idx & 63);
                    if (visited[t_idx >> 6].fetch_or(mask, Ordering::Relaxed) & mask) == 0 {
                        out.push(target);
                    }
                }
            };
            while !frontier.is_empty() {
                if frontier.len() < 1_024 {
                    let arena = cadmpeg_core::decode::DecodeArena::new();
                    let policy = cadmpeg_core::decode::DecodePolicy::default();
                    let (ctx, _) =
                        DecodeContext::from_root_bytes(&[], &arena, &policy).map_err(malformed)?;
                    let mut next_frontier = Vec::new();
                    for slot in frontier.drain(..) {
                        let idx = usize::try_from(slot)
                            .map_err(|_| malformed("dense index out of range"))?;
                        let mut edge = head[idx];
                        while edge != u32::MAX {
                            let e_idx = usize::try_from(edge)
                                .map_err(|_| malformed("dense index out of range"))?;
                            try_visit(child_slots[e_idx], &mut next_frontier);
                            edge = next[e_idx];
                        }
                        let Indexed { record, parent } = indexed[idx];
                        record
                            .names(&ctx, &mut |text| {
                                if parent == Some(text) {
                                    return Ok(());
                                }
                                if let Some(&named_slot) = slots.get(text) {
                                    if replaced.is_empty()
                                        || !replaced.contains(&(slot, named_slot))
                                    {
                                        try_visit(named_slot, &mut next_frontier);
                                    }
                                }
                                Ok(())
                            })
                            .map_err(malformed)?;
                    }
                    reached.extend_from_slice(&next_frontier);
                    frontier = next_frontier;
                } else {
                    let chunk_len = frontier
                        .len()
                        .checked_sub(1_usize)
                        .and_then(|last| last.checked_div(workers))
                        .and_then(|q| q.checked_add(1_usize))
                        .ok_or_else(|| malformed("frontier chunk length overflow"))?;
                    let active_workers = frontier
                        .len()
                        .checked_sub(1_usize)
                        .and_then(|last| last.checked_div(chunk_len))
                        .and_then(|q| q.checked_add(1_usize))
                        .ok_or_else(|| malformed("active worker count overflow"))?;
                    let chunks: Vec<Result<Vec<u32>, EditError>> =
                        Schedule::at_once(workers).map(active_workers, |w| {
                            let start = w
                                .checked_mul(chunk_len)
                                .ok_or_else(|| malformed("frontier chunk start overflow"))?;
                            let end = start
                                .checked_add(chunk_len)
                                .map_or(frontier.len(), |end| end.min(frontier.len()));
                            let arena = cadmpeg_core::decode::DecodeArena::new();
                            let policy = cadmpeg_core::decode::DecodePolicy::default();
                            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)
                                .map_err(malformed)?;
                            let mut local = Vec::new();
                            for &slot in &frontier[start..end] {
                                let idx = usize::try_from(slot)
                                    .map_err(|_| malformed("dense index out of range"))?;
                                let mut edge = head[idx];
                                while edge != u32::MAX {
                                    let e_idx = usize::try_from(edge)
                                        .map_err(|_| malformed("dense index out of range"))?;
                                    try_visit(child_slots[e_idx], &mut local);
                                    edge = next[e_idx];
                                }
                                let Indexed { record, parent } = indexed[idx];
                                record
                                    .names(&ctx, &mut |text| {
                                        if parent == Some(text) {
                                            return Ok(());
                                        }
                                        if let Some(&named_slot) = slots.get(text) {
                                            if replaced.is_empty()
                                                || !replaced.contains(&(slot, named_slot))
                                            {
                                                try_visit(named_slot, &mut local);
                                            }
                                        }
                                        Ok(())
                                    })
                                    .map_err(malformed)?;
                            }
                            Ok(local)
                        });
                    let mut collected = Vec::with_capacity(chunks.len());
                    let mut total = 0_usize;
                    for chunk in chunks {
                        let chunk = chunk?;
                        total = total
                            .checked_add(chunk.len())
                            .ok_or_else(|| malformed("reach frontier overflow"))?;
                        collected.push(chunk);
                    }
                    frontier.clear();
                    frontier.reserve(total);
                    reached.reserve(total);
                    for chunk in collected {
                        reached.extend_from_slice(&chunk);
                        frontier.extend(chunk);
                    }
                }
            }
            let visited = visited.into_iter().map(AtomicU64::into_inner).collect();
            return Ok(Walked {
                visited,
                reached,
                hashed,
            });
        }
        let mut hashed = 0_usize;
        let mut seeds = Vec::new();
        for body in bodies {
            hashed = hashed
                .checked_add(1_usize)
                .ok_or_else(|| malformed("topology hash count overflow"))?;
            if let Some(&slot) = slots.get(body.as_str()) {
                seeds.push(slot);
            }
        }
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).map_err(malformed)?;
        let walked = walk_reach(indexed.len(), 0, seeds, |slot, push| {
            let idx = usize::try_from(slot).map_err(|_| malformed("dense index out of range"))?;
            let mut edge = head[idx];
            while edge != u32::MAX {
                let e_idx =
                    usize::try_from(edge).map_err(|_| malformed("dense index out of range"))?;
                push(child_slots[e_idx]);
                edge = next[e_idx];
            }
            let Indexed { record, parent } = indexed[idx];
            record
                .names(&ctx, &mut |text| {
                    if parent == Some(text) {
                        return Ok(());
                    }
                    if let Some(&named_slot) = slots.get(text) {
                        if replaced.is_empty() || !replaced.contains(&(slot, named_slot)) {
                            push(named_slot);
                        }
                    }
                    Ok(())
                })
                .map_err(malformed)
        })?;
        Ok(Walked {
            visited: walked.visited,
            reached: walked.reached,
            hashed,
        })
    }
}

fn reach_in_blocks<'t>(
    topology: &'t Topology,
    bodies: &[BodyId],
    block: usize,
) -> Result<Reach<'t>, EditError> {
    if bodies.is_empty() {
        let mut count = 0_usize;
        macro_rules! count {
            ($($field:ident $arm:ident),*) => {
                $(count = count
                    .checked_add(topology.$field.len())
                    .ok_or_else(|| malformed("topology exceeds dense index capacity"))?;)*
            };
        }
        topology_arenas!(count);
        return Ok(Reach::empty(count == 0));
    }
    let graph = ReachGraph::new(topology)?;
    let num_slots = graph.indexed.len();
    if bodies
        .len()
        .checked_mul(4)
        .is_some_and(|q| q < topology.bodies.len())
    {
        let walked = graph.walk(bodies)?;
        return Ok(Reach {
            whole: walked.reached.len() == num_slots,
            visited: walked.visited,
            hashed: graph
                .hashed
                .checked_add(walked.hashed)
                .ok_or_else(|| malformed("topology hash count overflow"))?,
            slots: graph.slots,
            ids: graph.ids,
            record_slots: graph.record_slots,
        });
    }

    let ReachGraph {
        slots,
        indexed,
        ids,
        record_slots,
        replaced,
        head,
        next,
        child_slots,
        mut hashed,
    } = graph;
    let count = record_slots.len();
    let mut visited: Vec<u64> = std::iter::repeat_n(0_u64, num_slots.div_ceil(64)).collect();
    let mut stack: Vec<u32> = Vec::with_capacity(bodies.len());
    for body in bodies {
        hashed = hashed
            .checked_add(1_usize)
            .ok_or_else(|| malformed("topology hash count overflow"))?;
        if let Some(&slot) = slots.get(body.as_str()) {
            stack.push(slot);
        }
    }
    let mut reached_count = 0_usize;

    let blocks = indexed
        .chunks(block)
        .enumerate()
        .map(|(chunk_idx, slice)| {
            chunk_idx
                .checked_mul(block)
                .map(|start| (start, slice))
                .ok_or_else(|| malformed("block start offset overflow"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let named = |(block_start, slice): (usize, &[Indexed<'t>])| -> Named {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let session = || DecodeContext::from_root_bytes(&[], &arena, &policy).map(|(ctx, _)| ctx);
        let mut ctx = session()?;
        let mut ends = Vec::with_capacity(slice.len());
        let mut names = Vec::new();
        let mut failed = Vec::new();
        for (at, Indexed { record, parent }) in slice.iter().enumerate() {
            let slot_index = block_start
                .checked_add(at)
                .ok_or_else(|| CodecError::malformed("dense index exceeds u32"))?;
            let my_slot = cadmpeg_core::decode::id_from_index(slot_index)
                .ok_or_else(|| CodecError::malformed("dense index exceeds u32"))?;
            let visited = record.names(&ctx, &mut |text| {
                if *parent == Some(text) {
                    return Ok(());
                }
                if let Some(&named_slot) = slots.get(text) {
                    if replaced.is_empty() || !replaced.contains(&(my_slot, named_slot)) {
                        names.push(named_slot);
                    }
                }
                Ok(())
            });
            if let Err(error) = visited {
                failed.push((at, error));
                ctx = session()?;
            }
            ends.push(names.len());
        }
        Ok(NamedBlock {
            ends,
            names,
            failed,
        })
    };
    let schedule = if count >= 4096 {
        Schedule::at_once(cadmpeg_core::parallelism())
    } else {
        Schedule::default()
    };
    let named = schedule
        .map(blocks.len(), |at| named(blocks[at]))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(malformed)?;

    while let Some(slot) = stack.pop() {
        let idx = usize::try_from(slot).map_err(|_| malformed("dense index out of range"))?;
        let word = idx >> 6;
        let mask = 1_u64 << (idx & 63);
        if (visited[word] & mask) != 0 {
            continue;
        }
        visited[word] |= mask;
        reached_count = reached_count
            .checked_add(1_usize)
            .ok_or_else(|| malformed("reached record count overflow"))?;
        let blk_idx = idx
            .checked_div(block)
            .ok_or_else(|| malformed("dense block size is zero"))?;
        let at = idx
            .checked_rem(block)
            .ok_or_else(|| malformed("dense block size is zero"))?;
        let blk = &named[blk_idx];
        if !blk.failed.is_empty() {
            if let Some((_, error)) = blk.failed.iter().find(|(failed, _)| *failed == at) {
                return Err(malformed(error));
            }
        }
        let mut edge = head[idx];
        while edge != u32::MAX {
            let e_idx = usize::try_from(edge).map_err(|_| malformed("dense index out of range"))?;
            stack.push(child_slots[e_idx]);
            edge = next[e_idx];
        }
        let start = at.checked_sub(1).map_or(0, |before| blk.ends[before]);
        stack.extend_from_slice(&blk.names[start..blk.ends[at]]);
    }
    Ok(Reach {
        slots,
        ids,
        record_slots,
        visited,
        whole: reached_count == num_slots,
        hashed,
    })
}

const REACH_BLOCK: usize = 512;

struct NamedBlock {
    ends: Vec<usize>,
    names: Vec<u32>,
    failed: Vec<(usize, CodecError)>,
}

type Named = Result<NamedBlock, CodecError>;

fn select_records(topology: &Topology, record_slots: &[u32], visited: &[u64]) -> Topology {
    let mut selected = Topology::default();
    let mut offset = 0_usize;
    macro_rules! copy {
        ($($field:ident $arm:ident),*) => {
            $(
                let len = topology.$field.len();
                let Some(end) = offset.checked_add(len) else {
                    return selected;
                };
                let Some(arena_slots) = record_slots.get(offset..end) else {
                    return selected;
                };
                offset = end;
                selected.$field = topology.$field
                    .iter()
                    .zip(arena_slots)
                    .filter_map(|(record, &slot)| slot_visited(visited, slot).then(|| record.clone()))
                    .collect();
            )*
        };
    }
    topology_arenas!(copy);
    if offset != record_slots.len() {
        return selected;
    }
    selected
}

/// Which arena of [`Topology`] a [`GlobalRowHandle`] addresses, in canonical
/// [`topology_arenas!`] order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, cadmpeg_derive::WireCode)]
#[repr(u8)]
#[wire(repr = usize, method = index)]
pub enum TopologyArena {
    /// `Topology::bodies`
    Bodies = 0,
    /// `Topology::regions`
    Regions = 1,
    /// `Topology::shells`
    Shells = 2,
    /// `Topology::faces`
    Faces = 3,
    /// `Topology::loops`
    Loops = 4,
    /// `Topology::coedges`
    Coedges = 5,
    /// `Topology::edges`
    Edges = 6,
    /// `Topology::vertices`
    Vertices = 7,
    /// `Topology::points`
    Points = 8,
    /// `Topology::surfaces`
    Surfaces = 9,
    /// `Topology::curves`
    Curves = 10,
    /// `Topology::subds`
    Subds = 11,
    /// `Topology::pcurves`
    Pcurves = 12,
    /// `Topology::procedural_surfaces`
    ProceduralSurfaces = 13,
    /// `Topology::procedural_curves`
    ProceduralCurves = 14,
}

impl TopologyArena {
    /// Number of topology arenas.
    pub const COUNT: usize = 15;

    /// Every topology arena in canonical [`topology_arenas!`] order.
    pub const ALL: [Self; Self::COUNT] = [
        Self::Bodies,
        Self::Regions,
        Self::Shells,
        Self::Faces,
        Self::Loops,
        Self::Coedges,
        Self::Edges,
        Self::Vertices,
        Self::Points,
        Self::Surfaces,
        Self::Curves,
        Self::Subds,
        Self::Pcurves,
        Self::ProceduralSurfaces,
        Self::ProceduralCurves,
    ];

    /// Number of records held by `topology` in this arena.
    #[must_use]
    pub const fn arena_len(self, topology: &Topology) -> usize {
        match self {
            Self::Bodies => topology.bodies.len(),
            Self::Regions => topology.regions.len(),
            Self::Shells => topology.shells.len(),
            Self::Faces => topology.faces.len(),
            Self::Loops => topology.loops.len(),
            Self::Coedges => topology.coedges.len(),
            Self::Edges => topology.edges.len(),
            Self::Vertices => topology.vertices.len(),
            Self::Points => topology.points.len(),
            Self::Surfaces => topology.surfaces.len(),
            Self::Curves => topology.curves.len(),
            Self::Subds => topology.subds.len(),
            Self::Pcurves => topology.pcurves.len(),
            Self::ProceduralSurfaces => topology.procedural_surfaces.len(),
            Self::ProceduralCurves => topology.procedural_curves.len(),
        }
    }
}

/// Global row address inside a document's [`Topology`] (`&CadIr::geometry`),
/// valid even after the originating [`super::state_view::ResolvedStateView`]
/// drops and regardless of whether that view held a whole or partial extent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GlobalRowHandle {
    arena: TopologyArena,
    global_index: usize,
}

impl GlobalRowHandle {
    /// Constructs a handle addressing `global_index` inside `arena`.
    #[must_use]
    pub const fn new(arena: TopologyArena, global_index: usize) -> Self {
        Self {
            arena,
            global_index,
        }
    }

    /// The [`Topology`] arena addressed by this handle.
    #[must_use]
    pub const fn arena(self) -> TopologyArena {
        self.arena
    }

    /// The zero-based index inside `&CadIr::geometry.<arena>`.
    #[must_use]
    pub const fn global_index(self) -> usize {
        self.global_index
    }

    /// Resolves this handle's record identity inside `topology`, if in bounds.
    #[must_use]
    pub fn record_identity(self, topology: &Topology) -> Option<&str> {
        match self.arena {
            TopologyArena::Bodies => topology
                .bodies
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Regions => topology
                .regions
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Shells => topology
                .shells
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Faces => topology
                .faces
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Loops => topology
                .loops
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Coedges => topology
                .coedges
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Edges => topology
                .edges
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Vertices => topology
                .vertices
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Points => topology
                .points
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Surfaces => topology
                .surfaces
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Curves => topology
                .curves
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Subds => topology
                .subds
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::Pcurves => topology
                .pcurves
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::ProceduralSurfaces => topology
                .procedural_surfaces
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
            TopologyArena::ProceduralCurves => topology
                .procedural_curves
                .get(self.global_index)
                .map(ArenaRecord::record_identity),
        }
    }
}

/// Mapping from a [`super::state_view::ResolvedStateView`]'s local per-arena
/// record indices back to `&CadIr::geometry`.
#[derive(Debug, Clone, Default)]
pub(super) enum ExtentLocalToGlobal {
    /// Not a direct projection of `&CadIr::geometry` (e.g. a resolved evaluation state).
    #[default]
    Unavailable,
    /// The extent holds the entire `&CadIr::geometry` (`local_index == global_index`).
    Whole,
    /// The extent selected a subset of `&CadIr::geometry`; each entry stores the
    /// global index in `&CadIr::geometry` for each local row in that arena.
    Partial(Box<[Vec<usize>; TopologyArena::COUNT]>),
}

impl ExtentLocalToGlobal {
    pub(super) fn project(
        &self,
        records: &Topology,
        arena: TopologyArena,
        local_index: usize,
    ) -> Option<GlobalRowHandle> {
        match self {
            Self::Unavailable => None,
            Self::Whole => (local_index < arena.arena_len(records))
                .then_some(GlobalRowHandle::new(arena, local_index)),
            Self::Partial(arenas) => arenas[arena.index()]
                .get(local_index)
                .copied()
                .map(|global_index| GlobalRowHandle::new(arena, global_index)),
        }
    }

    pub(super) fn is_whole(&self) -> bool {
        matches!(self, Self::Whole)
    }
}

fn empty_local_to_global() -> Box<[Vec<usize>; TopologyArena::COUNT]> {
    Box::new(std::array::from_fn(|_| Vec::new()))
}

fn select_records_with_map(
    topology: &Topology,
    record_slots: &[u32],
    visited: &[u64],
) -> (Topology, Box<[Vec<usize>; TopologyArena::COUNT]>) {
    let mut selected = Topology::default();
    let mut map = empty_local_to_global();
    let mut offset = 0_usize;
    let mut arena_idx = 0_usize;
    macro_rules! copy {
        ($($field:ident $arm:ident),*) => {
            $(
                let len = topology.$field.len();
                let Some(end) = offset.checked_add(len) else {
                    return (selected, map);
                };
                let Some(arena_slots) = record_slots.get(offset..end) else {
                    return (selected, map);
                };
                offset = end;
                let arena_map = &mut map[arena_idx];
                let Some(next_arena_idx) = arena_idx.checked_add(1_usize) else {
                    return (selected, map);
                };
                arena_idx = next_arena_idx;
                selected.$field = topology.$field
                    .iter()
                    .enumerate()
                    .zip(arena_slots)
                    .filter_map(|((global_index, record), &slot)| {
                        slot_visited(visited, slot).then(|| {
                            arena_map.push(global_index);
                            record.clone()
                        })
                    })
                    .collect();
            )*
        };
    }
    topology_arenas!(copy);
    debug_assert_eq!(arena_idx, TopologyArena::COUNT);
    if offset != record_slots.len() {
        return (selected, map);
    }
    (selected, map)
}

fn slot_visited(visited: &[u64], slot: u32) -> bool {
    let Ok(idx) = usize::try_from(slot) else {
        return false;
    };
    visited
        .get(idx >> 6)
        .is_some_and(|bits| ((bits >> (idx & 63)) & 1) != 0)
}

struct Reach<'t> {
    slots: ReachSlots<'t>,
    ids: Vec<&'t str>,
    record_slots: Vec<u32>,
    visited: Vec<u64>,
    whole: bool,
    hashed: usize,
}

impl<'t> Reach<'t> {
    fn empty(whole: bool) -> Self {
        Self {
            slots: ReachSlots::new(),
            ids: Vec::new(),
            record_slots: Vec::new(),
            visited: Vec::new(),
            whole,
            hashed: 0,
        }
    }

    fn is_slot_reached(&self, slot: u32) -> bool {
        slot_visited(&self.visited, slot)
    }

    fn contains(&self, id: &str) -> bool {
        if self.ids.is_empty() {
            return false;
        }
        if self.whole {
            return self.slots.get(id).is_some();
        }
        self.slots
            .get(id)
            .is_some_and(|&slot| self.is_slot_reached(slot))
    }

    fn select_topology_with_map(
        &self,
        topology: &Topology,
    ) -> (Topology, Box<[Vec<usize>; TopologyArena::COUNT]>) {
        if self.ids.is_empty() {
            return (Topology::default(), empty_local_to_global());
        }
        if self.whole {
            let map = Box::new(std::array::from_fn(|idx| {
                (0..TopologyArena::ALL[idx].arena_len(topology)).collect()
            }));
            return (topology.clone(), map);
        }
        select_records_with_map(topology, &self.record_slots, &self.visited)
    }

    fn held_ids(&self) -> Vec<&'t str> {
        if self.ids.is_empty() {
            return Vec::new();
        }
        if self.whole {
            return self.ids.clone();
        }
        let mut out = Vec::new();
        self.each_visited_id(|id| out.push(id));
        out
    }

    fn each_visited_id(&self, mut visit: impl FnMut(&'t str)) {
        for (word_idx, &word) in self.visited.iter().enumerate() {
            let mut bits = word;
            while bits != 0 {
                let Ok(tz) = usize::try_from(bits.trailing_zeros()) else {
                    break;
                };
                let Some(idx) = word_idx
                    .checked_shl(6_u32)
                    .and_then(|base| base.checked_add(tz))
                else {
                    break;
                };
                if let Some(&id) = self.ids.get(idx) {
                    visit(id);
                }
                let Some(next_bits) = bits.checked_sub(1_u64) else {
                    break;
                };
                bits &= next_bits;
            }
        }
    }
}

pub(super) struct Extent<'a> {
    pub(super) records: Cow<'a, Topology>,
    pub(super) local_to_global: ExtentLocalToGlobal,
    pub(super) state: State,
    pub(super) hashed: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub records: Topology,
    pub(crate) names: BTreeMap<EntityRef, NameEntry>,
    pub(crate) owners: BTreeMap<BodyId, ProductDefinitionId>,
    pub(crate) members: BTreeMap<OccurrenceId, ProductDefinitionId>,
    pub(crate) instance_bodies: BTreeMap<OccurrencePath, Vec<BodyId>>,
    pub(super) poses: BTreeMap<OccurrencePath, Transform>,
}

pub(super) fn apply_map<K: Ord + Clone, V: Clone>(
    target: &mut BTreeMap<K, V>,
    delta: &BTreeMap<K, Option<V>>,
) {
    for (key, value) in delta {
        match value {
            Some(value) => {
                target.insert(key.clone(), value.clone());
            }
            None => {
                target.remove(key);
            }
        }
    }
}

fn set_all<K: Ord + Clone, V: Clone>(map: &BTreeMap<K, V>) -> BTreeMap<K, Option<V>> {
    map.iter()
        .map(|(key, value)| (key.clone(), Some(value.clone())))
        .collect()
}

impl State {
    pub(crate) fn delta(&self) -> StateDelta {
        StateDelta {
            names: set_all(&self.names),
            owners: set_all(&self.owners),
            members: set_all(&self.members),
            instance_bodies: set_all(&self.instance_bodies),
            poses: set_all(&self.poses),
            ..StateDelta::new(self.records.clone())
        }
    }

    fn apply_all<'d>(&mut self, deltas: impl Iterator<Item = &'d StateDelta>) {
        let mut deltas = deltas.peekable();
        if deltas.peek().is_some() {
            *self = super::state_view::apply_chain(std::mem::take(self), deltas);
        }
    }
}

pub(crate) fn compose(
    first: &StateDelta,
    second: &StateDelta,
    base_ids: &BTreeSet<String>,
) -> StateDelta {
    let mut records = first.records.clone();
    let second_removed: BTreeSet<String> = second
        .removed
        .iter()
        .map(|record| record.id().to_owned())
        .collect();
    if !second_removed.is_empty() {
        records.retain_records(&|id| !second_removed.contains(id));
    }
    upsert(&mut records, second.records.clone());
    let inserted = ids(&records);
    let mut removed = Vec::new();
    let mut seen = BTreeSet::new();
    for record in first.removed.iter().chain(&second.removed) {
        let id = record.id();
        if base_ids.contains(id) && !inserted.contains(id) && seen.insert(id.to_owned()) {
            removed.push(record.clone());
        }
    }
    let mut composed = StateDelta {
        records,
        removed,
        ..first.clone()
    };
    composed.names.extend(second.names.clone());
    composed.owners.extend(second.owners.clone());
    composed.members.extend(second.members.clone());
    composed
        .instance_bodies
        .extend(second.instance_bodies.clone());
    composed.poses.extend(second.poses.clone());
    composed
}

impl CadIr {
    /// The ids that the records of `state` reference and that keep `state`
    /// from closing as the state of an evaluation of this document (§5.4):
    /// each id that `state` does not hold and that is a `Topology` record of
    /// the document, no record of it, or one of `own`, the records the state
    /// holds outside its topology, which the caller compares with the
    /// document's records of those ids.
    ///
    /// # Errors
    ///
    /// Returns a codec error where `ctx` refuses the work.
    pub fn open_references(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        state: &Topology,
        own: &BTreeSet<&str>,
    ) -> Result<BTreeSet<String>, cadmpeg_core::CodecError> {
        use crate::schema::rewrite::typed::RewriteIdentities;

        let mut held: HashSet<&str, FastBuildHasher> = HashSet::default();
        let mut topology = BTreeSet::new();
        let deltas = self
            .design
            .evaluations
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref())
            .map(|content| &content.delta.records);
        macro_rules! ids {
            ($($field:ident $arm:ident),*) => {$(
                held.extend(state.$field.iter().map(ArenaRecord::record_identity));
                topology.extend(self.geometry.$field.iter().map(ArenaRecord::record_identity));
            )*};
        }
        topology_arenas!(ids);
        for records in deltas {
            macro_rules! delta_ids {
                ($($field:ident $arm:ident),*) => {$(
                    topology.extend(records.$field.iter().map(ArenaRecord::record_identity));
                )*};
            }
            topology_arenas!(delta_ids);
        }
        let index = crate::index::ModelIndex::build(self);
        let mut seen_open: HashSet<String, FastBuildHasher> = HashSet::default();
        macro_rules! scan {
            ($($field:ident $arm:ident),*) => {$(
                for record in &state.$field {
                    record.visit_identity_references(ctx, &mut |target| {
                        let inside = held.contains(target);
                        if ((!inside && own.contains(target))
                            || crate::queries::states::leaves_state(
                                inside, target, &topology, &index,
                            ))
                            && !seen_open.contains(target)
                        {
                            seen_open.insert(target.to_owned());
                        }
                        Ok(())
                    })?;
                }
            )*};
        }
        topology_arenas!(scan);
        Ok(seen_open.into_iter().collect())
    }

    pub(super) fn body_owner(&self, body: &BodyId) -> Option<&ProductDefinitionId> {
        self.model
            .product_definitions
            .iter()
            .find(|definition| definition.bodies.contains(body))
            .map(|definition| &definition.id)
    }

    pub(crate) fn extent(
        &self,
        scope: &ProductDefinitionId,
        current: &CurrentState,
    ) -> Result<State, EditError> {
        let (records, state) = self.extent_parts(scope, current)?;
        Ok(State {
            records: records.into_owned(),
            ..state
        })
    }

    pub(crate) fn extent_parts(
        &self,
        scope: &ProductDefinitionId,
        current: &CurrentState,
    ) -> Result<(Cow<'_, Topology>, State), EditError> {
        let extent = self.extent_parts_projected(scope, current)?;
        Ok((extent.records, extent.state))
    }

    pub(super) fn extent_parts_projected(
        &self,
        scope: &ProductDefinitionId,
        current: &CurrentState,
    ) -> Result<Extent<'_>, EditError> {
        let spanned = self.spanned_definitions(scope);
        self.extent_with(scope, current, &spanned, |body| self.body_owner(body))
    }

    pub(super) fn extent_with<'a>(
        &'a self,
        scope: &ProductDefinitionId,
        current: &CurrentState,
        spanned: &BTreeSet<&str>,
        owner: impl Fn(&BodyId) -> Option<&'a ProductDefinitionId>,
    ) -> Result<Extent<'a>, EditError> {
        let reached = reach(&self.geometry, &current.bodies)?;
        let (records, local_to_global) = if reached.whole {
            (Cow::Borrowed(&self.geometry), ExtentLocalToGlobal::Whole)
        } else {
            let (selected, map) = reached.select_topology_with_map(&self.geometry);
            (Cow::Owned(selected), ExtentLocalToGlobal::Partial(map))
        };
        let entries = self.design.names.entries();
        let names = entries
            .iter()
            .filter(|(entity, _)| reached.contains(entity.id()))
            .map(|(entity, entry)| (entity.clone(), entry.clone()))
            .collect();
        let owners = current
            .bodies
            .iter()
            .filter_map(|body| Some((body.clone(), owner(body)?.clone())))
            .filter(|(_, owner)| owner != scope)
            .collect();
        let bodies: BTreeSet<&BodyId> = current.bodies.iter().collect();
        let instance_bodies = self
            .model
            .product_definitions
            .iter()
            .filter(|definition| spanned.contains(definition.id.as_str()))
            .flat_map(|definition| &definition.instance_bodies)
            .filter_map(|entry| {
                let kept: Vec<BodyId> = entry
                    .bodies
                    .iter()
                    .filter(|body| bodies.contains(body))
                    .cloned()
                    .collect();
                (!kept.is_empty()).then(|| (entry.occurrence.clone(), kept))
            })
            .collect();
        let members = self
            .model
            .product_definitions
            .iter()
            .filter(|definition| spanned.contains(definition.id.as_str()))
            .flat_map(|definition| {
                definition
                    .occurrences
                    .iter()
                    .map(|occurrence| (occurrence.clone(), definition.id.clone()))
            })
            .collect();
        Ok(Extent {
            records,
            local_to_global,
            state: State {
                names,
                owners,
                members,
                instance_bodies,
                poses: current.poses.clone(),
                ..State::default()
            },
            hashed: reached
                .hashed
                .checked_add(entries.len())
                .and_then(|n| n.checked_add(current.bodies.len()))
                .ok_or_else(|| malformed("extent hash count overflow"))?,
        })
    }

    pub(crate) fn current_state(
        &self,
        scope: &ProductDefinitionId,
        at: &Position,
    ) -> Option<&CurrentState> {
        self.design
            .design_scope(scope)?
            .current
            .iter()
            .find(|current| &current.at == at)
    }

    pub(crate) fn base_state(
        &self,
        scope: &ProductDefinitionId,
        base: &StateBase,
    ) -> Result<State, EditError> {
        match base {
            StateBase::Empty => Ok(State::default()),
            StateBase::Current(at) => match self.current_state(scope, at) {
                Some(current) => self.extent(scope, current),
                None => Err(StateResolutionError::MissingCurrentState {
                    scope: scope.clone(),
                    at: at.clone(),
                }
                .into()),
            },
            StateBase::Evaluation(id) => self.resolved(id),
        }
    }

    pub(crate) fn evaluation_base_records(&self, id: &str) -> Option<Topology> {
        let evaluation = self
            .design
            .evaluations
            .iter()
            .find(|evaluation| evaluation.id.as_str() == id)?;
        let content = evaluation.content.as_ref()?;
        let base = self.base_state(&evaluation.scope, &content.base).ok()?;
        Some(base.records)
    }

    pub(crate) fn process_base_records(&self, id: &str) -> Option<Topology> {
        let states = &self.process.states;
        let chains = ArenaChains::of_process_states(states, &ArenaChains::of_evaluations(&[]));
        let contents = chains
            .path(chains.place(id)?)?
            .into_iter()
            .map(|at| states[at].content.as_ref())
            .collect::<Option<Vec<_>>>()?;
        let ProcessBase::Design(base) = &contents.last()?.base else {
            return None;
        };
        let mut state = match base {
            StateBase::Current(at) => {
                let mut holders = self.design.scopes.iter().filter_map(|scope| {
                    let current = scope.current.iter().find(|current| &current.at == at)?;
                    Some((scope, current))
                });
                let (scope, current) = holders.next()?;
                if holders.next().is_some() {
                    return None;
                }
                self.extent(&scope.definition, current).ok()?
            }
            StateBase::Empty => State::default(),
            StateBase::Evaluation(evaluation) => self.resolved(evaluation).ok()?,
        };
        let deltas = contents.iter().skip(1).map(|content| &content.delta);
        state.apply_all(deltas.rev());
        Some(state.records)
    }

    #[doc(hidden)]
    pub fn resolved(&self, id: &EvaluationId) -> Result<State, EditError> {
        Ok(self
            .evaluation_resolver()
            .with_max_cached_states(0)
            .state(id, &ADMITTED_CHAINS)?)
    }
}

pub(crate) const ADMITTED_CHAINS: ResourceLimits = ResourceLimits {
    max_state_chain_depth: u64::MAX,
    ..ResourceLimits::desktop()
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod reach_shard_tests {
    use super::ExtentIndex;
    use crate::brep::Topology;
    use crate::ids::{BodyId, PointId, RegionId};
    use crate::math::Point3;
    use crate::scalar::FinitePoint3;
    use crate::topology::{Body, BodyKind, Point, Region};

    #[test]
    fn reach_graph_parallel_shards_match_serial_with_duplicates() {
        let mut topo = Topology::default();
        let body_id = BodyId::mint("test:model:body#0").unwrap();
        topo.bodies
            .push(Body::new(body_id.clone(), BodyKind::Solid));
        let other_body = BodyId::mint("test:model:body#1").unwrap();
        topo.bodies.push(Body::new(other_body, BodyKind::Solid));
        // Exceed 16_384 records so the 16-shard parallel path runs.
        for i in 0..17_000_usize {
            let pid = PointId::mint(format!("test:model:point#{i:05}")).unwrap();
            let pos =
                FinitePoint3::new(Point3::new(f64::from(u32::try_from(i).unwrap()), 0.0, 0.0))
                    .unwrap();
            topo.points.push(Point::new(pid, pos, None));
        }
        // Duplicate region id where the later entry reparents from body#1 to body#0.
        let dup_region = RegionId::mint("test:model:region#dup").unwrap();
        topo.regions.push(Region::new(
            dup_region.clone(),
            BodyId::mint("test:model:body#1").unwrap(),
            Vec::new(),
        ));
        topo.regions
            .push(Region::new(dup_region, body_id.clone(), Vec::new()));

        let run = || {
            let idx = ExtentIndex::new(&topo).unwrap();
            let mut ids = idx.ids(std::slice::from_ref(&body_id)).unwrap();
            ids.sort_unstable();
            let ids: Vec<String> = ids.into_iter().map(str::to_owned).collect();
            let records = idx.records(std::slice::from_ref(&body_id)).unwrap();
            (ids, records)
        };
        let serial = cadmpeg_core::parallelism::serially(run);
        let parallel = run();
        assert_eq!(serial, parallel);
        assert!(serial.0.iter().any(|id| id == "test:model:region#dup"));
    }
}
