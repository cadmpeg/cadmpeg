// SPDX-License-Identifier: Apache-2.0
//! States as records: the extent of a current state, an evaluation's state
//! resolved through its chain of bases, and a delta composed with its base's
//! (§5.4, §5.5).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{malformed, EditError};
use crate::design::evaluation::{CurrentState, Evaluation, StateBase, StateContent, StateDelta};
use crate::design::ids::EvaluationId;
use crate::design::names::NameEntry;
use crate::design::refs::{EntityRef, Position, RecordRef};
use crate::design::selection::OccurrencePath;
use crate::document::Topology;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::index::identities::FastBuildHasher;
use crate::schema::{ArenaRecord, EntitySchema};
use crate::transform::Transform;
use crate::CadIr;

#[cfg(test)]
mod strings;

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

/// A reference to each record of a topology.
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

/// Every record id of a topology.
pub(crate) fn ids(topology: &Topology) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    macro_rules! collect {
        ($($field:ident $arm:ident),*) => {
            $(found.extend(topology.$field.iter().map(|record| record.record_identity().to_owned()));)*
        };
    }
    topology_arenas!(collect);
    found
}

/// The records of a topology whose ids `keep` holds.
pub(crate) fn select(topology: &Topology, keep: &BTreeSet<String>) -> Topology {
    select_where(topology, |id| keep.contains(id))
}

/// The records of a topology whose ids `keep` accepts.
fn select_where(topology: &Topology, keep: impl Fn(&str) -> bool) -> Topology {
    let mut selected = Topology::default();
    macro_rules! copy {
        ($($field:ident $arm:ident),*) => {
            $(selected.$field = topology.$field.iter()
                .filter(|record| keep(record.record_identity()))
                .cloned()
                .collect();)*
        };
    }
    topology_arenas!(copy);
    selected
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

/// The records of `state` that `base` does not hold with equal content, in
/// `state`'s order; appends to `removed` a reference to each record of `base`
/// whose id `state` does not hold, in `base`'s order. Arenas whose ids
/// strictly ascend, as a held state's do, are walked together; others are
/// looked up by id, where the last record of an id in `base` is the one held.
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

/// Removes the records whose ids `drop` holds.
pub(super) fn remove(topology: &mut Topology, drop: &BTreeSet<String>) {
    if drop.is_empty() {
        return;
    }
    macro_rules! retain {
        ($($field:ident $arm:ident),*) => {
            $(topology.$field.retain(|record| !drop.contains(record.record_identity()));)*
        };
    }
    topology_arenas!(retain);
}

/// Inserts each record of `records`, or replaces the record of the same id.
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

/// The ids of the records the bodies reach: each body, the records whose
/// parent pointer names a reached record (a region's body, a shell's region,
/// a face's shell, a loop's face, a coedge's loop), and every record a
/// reached record names in any other field.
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

/// One record of the reach graph.
struct Indexed<'t> {
    record: &'t (dyn Reaching + Sync),
    parent: Option<&'t str>,
}

/// The identities of one topology and the children of each record: what every
/// reach walk of that topology reads, whichever bodies it starts from.
struct ReachGraph<'t> {
    slots: HashMap<&'t str, u32, FastBuildHasher>,
    indexed: Vec<Indexed<'t>>,
    ids: Vec<&'t str>,
    record_slots: Vec<u32>,
    /// The (record, named record) pairs that a replaced parent pointer names.
    replaced: HashSet<(u32, u32), FastBuildHasher>,
    head: Vec<u32>,
    next: Vec<u32>,
    child_slots: Vec<u32>,
    /// Number of identity hashes performed while indexing.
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
        if bodies.is_empty() || self.graph.slots.is_empty() {
            return Ok(Topology::default());
        }
        let walked = self.graph.walk(bodies)?;
        if walked.reached_count == self.graph.indexed.len() {
            return Ok(self.topology.clone());
        }
        Ok(select_records(
            self.topology,
            &self.graph.record_slots,
            &walked.visited,
        ))
    }

    /// The ids of the records that `bodies` reach.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] where the references of a reached record cannot
    /// be read.
    pub fn ids(&self, bodies: &[BodyId]) -> Result<Vec<&'t str>, EditError> {
        let walked = self.graph.walk(bodies)?;
        Ok((0_u32..)
            .zip(&self.graph.ids)
            .filter(|(slot, _)| slot_visited(&walked.visited, *slot))
            .map(|(_, id)| *id)
            .collect())
    }
}

/// The records one walk of a [`ReachGraph`] reached.
struct Walked {
    visited: Vec<u64>,
    reached_count: usize,
    /// Number of identity hashes the walk performed.
    hashed: usize,
}

/// [`reached`], borrowing the ids from `topology`. A record names each id
/// its typed reference fields hold other than its own; of several records
/// of one id, the last in arena order names for it.
fn reach<'t>(topology: &'t Topology, bodies: &[BodyId]) -> Result<Reach<'t>, EditError> {
    reach_in_blocks(topology, bodies, REACH_BLOCK)
}

/// [`reach`], also returning the number of identity hashes performed.
pub(super) fn reach_counted<'t>(
    topology: &'t Topology,
    bodies: &[BodyId],
) -> Result<(HashSet<&'t str, FastBuildHasher>, usize), EditError> {
    if bodies.is_empty() {
        return Ok((HashSet::default(), 0));
    }
    let reached = reach(topology, bodies)?;
    let hashed = reached.hashed;
    Ok((reached.into_held(), hashed))
}

impl<'t> ReachGraph<'t> {
    fn new(topology: &'t Topology) -> Result<Self, EditError> {
        let mut count = 0usize;
        macro_rules! count {
            ($($field:ident $arm:ident),*) => {
                $(count += topology.$field.len();)*
            };
        }
        topology_arenas!(count);
        if !matches!(u32::try_from(count), Ok(n) if n < u32::MAX) {
            return Err(malformed("topology exceeds dense index capacity"));
        }
        let mut hashed = 0_usize;
        let mut slots: HashMap<&'t str, u32, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(count, FastBuildHasher::default());
        let mut indexed: Vec<Indexed<'t>> = Vec::with_capacity(count);
        let mut ids: Vec<&'t str> = Vec::with_capacity(count);
        let mut record_slots: Vec<u32> = Vec::with_capacity(count);
        // The parent pointers of records that a later record of the same id
        // replaced in `slots`.
        let mut replaced_raw: Vec<(u32, &'t str)> = Vec::new();
        let mut index = |id: &'t str, record: &'t (dyn Reaching + Sync)| -> Result<(), EditError> {
            hashed += 1;
            let entry = Indexed {
                record,
                parent: record.parent(),
            };
            let slot = match slots.entry(id) {
                std::collections::hash_map::Entry::Occupied(existing) => {
                    let slot = *existing.get();
                    let idx =
                        usize::try_from(slot).map_err(|_| malformed("dense index out of range"))?;
                    let old = std::mem::replace(&mut indexed[idx], entry);
                    if let Some(old_parent) = old.parent {
                        replaced_raw.push((slot, old_parent));
                    }
                    slot
                }
                std::collections::hash_map::Entry::Vacant(vacant) => {
                    let slot = u32::try_from(indexed.len())
                        .map_err(|_| malformed("topology exceeds dense index capacity"))?;
                    vacant.insert(slot);
                    ids.push(id);
                    indexed.push(entry);
                    slot
                }
            };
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

        let child_total = topology.regions.len()
            + topology.shells.len()
            + topology.faces.len()
            + topology.loops.len()
            + topology.coedges.len();
        let mut head: Vec<u32> = std::iter::repeat_n(u32::MAX, num_slots).collect();
        let mut next = Vec::with_capacity(child_total);
        let mut child_slots = Vec::with_capacity(child_total);
        let mut record_cursor = topology.bodies.len();
        macro_rules! adopt {
            ($arena:ident, $parent:ident) => {
                for record in &topology.$arena {
                    let c_slot = record_slots[record_cursor];
                    record_cursor += 1;
                    hashed += 1;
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
            };
        }
        adopt!(regions, body);
        adopt!(shells, region);
        adopt!(faces, shell);
        adopt!(loops, face);
        adopt!(coedges, owner_loop);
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

    /// Walks from `bodies`, reading the names of reached records only.
    fn walk(&self, bodies: &[BodyId]) -> Result<Walked, EditError> {
        let Self {
            slots,
            indexed,
            replaced,
            head,
            next,
            child_slots,
            ..
        } = self;
        let mut hashed = 0_usize;
        let mut visited: Vec<u64> =
            std::iter::repeat_n(0_u64, indexed.len().div_ceil(64)).collect();
        let mut stack: Vec<u32> = Vec::with_capacity(bodies.len());
        for body in bodies {
            hashed += 1;
            if let Some(&slot) = slots.get(body.as_str()) {
                stack.push(slot);
            }
        }
        let mut reached_count = 0_usize;
        // Demand-driven BFS: read `record.names()` only for visited slots
        // instead of pre-scanning unvisited records across the full document.
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).map_err(malformed)?;
        while let Some(slot) = stack.pop() {
            let idx = usize::try_from(slot).map_err(|_| malformed("dense index out of range"))?;
            let word = idx >> 6;
            let mask = 1_u64 << (idx & 63);
            if (visited[word] & mask) != 0 {
                continue;
            }
            visited[word] |= mask;
            reached_count += 1;
            let mut edge = head[idx];
            while edge != u32::MAX {
                let e_idx =
                    usize::try_from(edge).map_err(|_| malformed("dense index out of range"))?;
                stack.push(child_slots[e_idx]);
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
                            stack.push(named_slot);
                        }
                    }
                    Ok(())
                })
                .map_err(malformed)?;
        }
        Ok(Walked {
            visited,
            reached_count,
            hashed,
        })
    }
}

/// [`reach`], reading the names of `block` records in each task.
fn reach_in_blocks<'t>(
    topology: &'t Topology,
    bodies: &[BodyId],
    block: usize,
) -> Result<Reach<'t>, EditError> {
    if bodies.is_empty() {
        let mut count = 0usize;
        macro_rules! count {
            ($($field:ident $arm:ident),*) => {
                $(count += topology.$field.len();)*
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
        // Demand-driven BFS: read `record.names()` only for visited slots
        // instead of pre-scanning unvisited records across the full document.
        let walked = graph.walk(bodies)?;
        return Ok(Reach {
            whole: walked.reached_count == num_slots,
            visited: walked.visited,
            hashed: graph.hashed + walked.hashed,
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
        hashed += 1;
        if let Some(&slot) = slots.get(body.as_str()) {
            stack.push(slot);
        }
    }
    let mut reached_count = 0_usize;

    let blocks = indexed
        .chunks(block)
        .enumerate()
        .map(|(chunk_idx, slice)| (chunk_idx * block, slice))
        .collect::<Vec<_>>();
    let named = |(block_start, slice): (usize, &[Indexed<'t>])| -> Named {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let session = || DecodeContext::from_root_bytes(&[], &arena, &policy).map(|(ctx, _)| ctx);
        let mut ctx = session()?;
        let mut ends = Vec::with_capacity(slice.len());
        let mut names = Vec::new();
        let mut failed = Vec::new();
        for (at, Indexed { record, parent }) in slice.iter().enumerate() {
            let my_slot = cadmpeg_core::decode::id_from_index(block_start + at)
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
                // A refusal fuses the session; the next record reads in a new one.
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
        cadmpeg_core::parallelism::Schedule {
            serial_span: std::time::Duration::ZERO,
            ..cadmpeg_core::parallelism::Schedule::default()
        }
    } else {
        cadmpeg_core::parallelism::Schedule::default()
    };
    let ordered = schedule.ordered(
        blocks.len(),
        |at| named(blocks[at]),
        || Some(()),
        |(), at| named(blocks[at]),
    );
    let named = ordered
        .serial
        .into_iter()
        .chain(ordered.parallel)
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
        reached_count += 1;
        let blk = &named[idx / block];
        let at = idx % block;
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

/// Records of the reach index whose names one task reads.
const REACH_BLOCK: usize = 512;

/// The ids each record of one block of the reach index names, in record
/// order: the names of record `at` end at `ends[at]`. `failed` holds the
/// records whose names could not be read.
struct NamedBlock {
    ends: Vec<usize>,
    names: Vec<u32>,
    failed: Vec<(usize, CodecError)>,
}

type Named = Result<NamedBlock, CodecError>;

/// The records of `topology` whose slots `visited` holds, `record_slots`
/// naming the slot of each record in arena order.
fn select_records(topology: &Topology, record_slots: &[u32], visited: &[u64]) -> Topology {
    let mut selected = Topology::default();
    let mut offset = 0usize;
    macro_rules! copy {
        ($($field:ident $arm:ident),*) => {
            $(
                let len = topology.$field.len();
                let Some(arena_slots) = record_slots.get(offset..offset + len) else {
                    return selected;
                };
                offset += len;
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

fn slot_visited(visited: &[u64], slot: u32) -> bool {
    let Ok(idx) = usize::try_from(slot) else {
        return false;
    };
    visited
        .get(idx >> 6)
        .is_some_and(|bits| ((bits >> (idx & 63)) & 1) != 0)
}

/// The ids some bodies reach.
struct Reach<'t> {
    slots: HashMap<&'t str, u32, FastBuildHasher>,
    ids: Vec<&'t str>,
    record_slots: Vec<u32>,
    visited: Vec<u64>,
    /// Whether every id of the topology is reached.
    whole: bool,
    /// Number of identity hashes performed during the walk.
    hashed: usize,
}

impl<'t> Reach<'t> {
    fn empty(whole: bool) -> Self {
        Self {
            slots: HashMap::default(),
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
        if self.slots.is_empty() {
            return false;
        }
        if self.whole {
            return self.slots.contains_key(id);
        }
        self.slots
            .get(id)
            .is_some_and(|&slot| self.is_slot_reached(slot))
    }

    fn select_topology(&self, topology: &Topology) -> Topology {
        if self.slots.is_empty() {
            return Topology::default();
        }
        if self.whole {
            return topology.clone();
        }
        select_records(topology, &self.record_slots, &self.visited)
    }

    fn held_ids(&self) -> Vec<&'t str> {
        if self.slots.is_empty() {
            return Vec::new();
        }
        if self.whole {
            return self.ids.clone();
        }
        let mut out = Vec::new();
        self.each_visited_id(|id| out.push(id));
        out
    }

    fn into_held(self) -> HashSet<&'t str, FastBuildHasher> {
        if self.slots.is_empty() {
            return HashSet::default();
        }
        let mut held =
            HashSet::with_capacity_and_hasher(self.ids.len(), FastBuildHasher::default());
        if self.whole {
            for id in self.ids {
                held.insert(id);
            }
            return held;
        }
        self.each_visited_id(|id| {
            held.insert(id);
        });
        held
    }

    /// Visits the id of each visited slot, in slot order.
    fn each_visited_id(&self, mut visit: impl FnMut(&'t str)) {
        for (word_idx, &word) in self.visited.iter().enumerate() {
            let mut bits = word;
            while bits != 0 {
                let tz = usize::try_from(bits.trailing_zeros()).unwrap_or(0);
                let idx = (word_idx << 6) + tz;
                if let Some(&id) = self.ids.get(idx) {
                    visit(id);
                }
                bits &= bits - 1;
            }
        }
    }
}

/// A state as records and maps.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct State {
    pub(super) records: Topology,
    pub(super) names: BTreeMap<EntityRef, NameEntry>,
    pub(super) owners: BTreeMap<BodyId, ProductDefinitionId>,
    pub(super) members: BTreeMap<OccurrenceId, ProductDefinitionId>,
    pub(super) instance_bodies: BTreeMap<OccurrencePath, Vec<BodyId>>,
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
    /// The state as a delta over `Empty`.
    pub(super) fn delta(&self) -> StateDelta {
        StateDelta {
            records: self.records.clone(),
            removed: Vec::new(),
            names: set_all(&self.names),
            owners: set_all(&self.owners),
            members: set_all(&self.members),
            instance_bodies: set_all(&self.instance_bodies),
            poses: set_all(&self.poses),
        }
    }

    /// Applies `deltas` in order.
    fn apply_all<'d>(&mut self, deltas: impl Iterator<Item = &'d StateDelta>) {
        let mut deltas = deltas.peekable();
        if deltas.peek().is_some() {
            *self = super::state_view::apply_chain(std::mem::take(self), deltas);
        }
    }
}

/// `second` applied after `first`, as one delta over `first`'s base, whose
/// records are `base_ids`.
pub(super) fn compose(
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
    remove(&mut records, &second_removed);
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

        let mut held = BTreeSet::new();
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
        let mut open = BTreeSet::new();
        macro_rules! scan {
            ($($field:ident $arm:ident),*) => {$(
                for record in &state.$field {
                    record.visit_identity_references(ctx, &mut |target| {
                        let inside = held.contains(target);
                        if (!inside && own.contains(target))
                            || crate::validate::design::resolved::leaves_state(
                                inside, target, &topology, &index,
                            )
                        {
                            open.insert(target.to_owned());
                        }
                        Ok(())
                    })?;
                }
            )*};
        }
        topology_arenas!(scan);
        Ok(open)
    }

    /// The definition that lists a body among its bodies.
    pub(super) fn body_owner(&self, body: &BodyId) -> Option<&ProductDefinitionId> {
        self.model
            .product_definitions
            .iter()
            .find(|definition| definition.bodies.contains(body))
            .map(|definition| &definition.id)
    }

    /// The extent of a current state of `scope`: its bodies and the records
    /// they reach, their names, the owner of each body that another
    /// definition than the scope's owns, and its poses.
    pub(super) fn extent(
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

    /// [`Self::extent`] with its records apart, borrowing the current
    /// geometry where the bodies reach all of it.
    pub(super) fn extent_parts(
        &self,
        scope: &ProductDefinitionId,
        current: &CurrentState,
    ) -> Result<(Cow<'_, Topology>, State), EditError> {
        let reached = reach(&self.geometry, &current.bodies)?;
        let records = if reached.whole {
            Cow::Borrowed(&self.geometry)
        } else {
            Cow::Owned(reached.select_topology(&self.geometry))
        };
        let names = self
            .design
            .names
            .entries()
            .iter()
            .filter(|(entity, _)| reached.contains(entity.id()))
            .map(|(entity, entry)| (entity.clone(), entry.clone()))
            .collect();
        let owners = current
            .bodies
            .iter()
            .filter_map(|body| Some((body.clone(), self.body_owner(body)?.clone())))
            .filter(|(_, owner)| owner != scope)
            .collect();
        let bodies: std::collections::BTreeSet<&BodyId> = current.bodies.iter().collect();
        let spanned = self.spanned_definitions(scope);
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
        Ok((
            records,
            State {
                names,
                owners,
                instance_bodies,
                poses: current.poses.clone(),
                ..State::default()
            },
        ))
    }

    /// The current state of a scope at a position.
    pub(super) fn current_state(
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

    fn evaluation(&self, id: &EvaluationId) -> Option<&Evaluation> {
        self.design
            .evaluations
            .iter()
            .find(|evaluation| &evaluation.id == id)
    }

    /// The state an evaluation's base holds.
    pub(super) fn base_state(
        &self,
        scope: &ProductDefinitionId,
        base: &StateBase,
    ) -> Result<State, EditError> {
        match base {
            StateBase::Empty => Ok(State::default()),
            StateBase::Current(at) => match self.current_state(scope, at) {
                Some(current) => self.extent(scope, current),
                None => Ok(State::default()),
            },
            StateBase::Evaluation(id) => self.resolved(id),
        }
    }

    /// The records of the state the delta of the evaluation `id` applies to,
    /// or `None` where the evaluation stores no state or its base does not
    /// resolve.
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

    /// The records of the state the delta of the process state `id` applies
    /// to: its chain of process bases with each delta applied over the
    /// design state the chain starts from. `None` where a state of the chain
    /// stores no content, a base does not resolve, or the chain is a cycle.
    /// A current design state is the one of the scope whose current states
    /// hold its position.
    pub(crate) fn process_base_records(&self, id: &str) -> Option<Topology> {
        use crate::process::state::ProcessBase;
        let mut states = HashMap::with_capacity(self.process.states.len());
        for state in &self.process.states {
            states
                .entry(state.id.as_str())
                .or_insert(state.content.as_ref());
        }
        let content = |id: &str| states.get(id).copied().flatten();
        let mut deltas = Vec::new();
        let mut base = &content(id)?.base;
        let mut state = loop {
            match base {
                ProcessBase::State(parent) => {
                    if deltas.len() >= self.process.states.len() {
                        return None;
                    }
                    let parent = content(parent.as_str())?;
                    deltas.push(&parent.delta);
                    base = &parent.base;
                }
                ProcessBase::Design(StateBase::Current(at)) => {
                    let mut holders = self.design.scopes.iter().filter_map(|scope| {
                        let current = scope.current.iter().find(|current| &current.at == at)?;
                        Some((scope, current))
                    });
                    let (scope, current) = holders.next()?;
                    if holders.next().is_some() {
                        return None;
                    }
                    break self.extent(&scope.definition, current).ok()?;
                }
                ProcessBase::Design(StateBase::Empty) => break State::default(),
                ProcessBase::Design(StateBase::Evaluation(evaluation)) => {
                    break self.resolved(evaluation).ok()?;
                }
            }
        };
        state.apply_all(deltas.into_iter().rev());
        Some(state.records)
    }

    /// An evaluation's state: its chain of bases with each delta applied.
    pub(super) fn resolved(&self, id: &EvaluationId) -> Result<State, EditError> {
        let mut chain: Vec<&Evaluation> = Vec::new();
        let mut seen = HashSet::new();
        let mut by_id: Option<HashMap<&EvaluationId, &Evaluation>> = None;
        let mut next = self.evaluation(id);
        let mut root = State::default();
        while let Some(evaluation) = next {
            if !seen.insert(&evaluation.id) {
                return Err(malformed(format!(
                    "evaluation {} is its own ancestor",
                    evaluation.id
                )));
            }
            chain.push(evaluation);
            next = match &evaluation.content {
                Some(StateContent {
                    base: StateBase::Evaluation(base),
                    ..
                }) => {
                    let found = by_id
                        .get_or_insert_with(|| {
                            let mut by_id = HashMap::new();
                            for evaluation in &self.design.evaluations {
                                by_id.entry(&evaluation.id).or_insert(evaluation);
                            }
                            by_id
                        })
                        .get(base)
                        .copied();
                    if found.is_none() {
                        root = State::default();
                    }
                    found
                }
                Some(StateContent { base, .. }) => {
                    root = self.base_state(&evaluation.scope, base)?;
                    None
                }
                None => None,
            };
        }
        root.apply_all(
            chain
                .into_iter()
                .rev()
                .filter_map(|evaluation| Some(&evaluation.content.as_ref()?.delta)),
        );
        Ok(root)
    }
}

#[cfg(test)]
mod tests;
