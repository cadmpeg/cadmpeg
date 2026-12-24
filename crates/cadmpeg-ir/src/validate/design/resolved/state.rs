// SPDX-License-Identifier: Apache-2.0
//! One resolved state, changed in place. A walk applies a record's delta to
//! the state of its base, checks the record, and undoes the delta on the way
//! back, so a record's checks read its state without a copy of the base. The
//! state keeps the records that reference each id and, for each record that
//! references an id it does not hold, the first such id, so that the checks
//! of a delta read what the delta changes and the records that reach it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_core::CodecError;

use super::{records, reserve_arenas, Arena, Located};
use crate::design::evaluation::StateDelta;
use crate::design::names::NameEntry;
use crate::design::refs::EntityRef;
use crate::design::selection::OccurrencePath;
use crate::document::Topology;
use crate::ids::{BodyId, ProductDefinitionId};
use crate::index::FastBuildHasher;
use crate::report::check::Finding;
use crate::transform::Transform;

mod compared;
#[cfg(test)]
pub(super) mod graph;
#[cfg(not(test))]
mod graph;

pub(super) use graph::RefGraph;
use graph::Slots;

/// Reusable sparse bitset scratch storage reset in `O(|touched|)`.
#[derive(Default)]
struct ScratchMarks {
    words: Vec<u64>,
    touched: Vec<u32>,
}

impl ScratchMarks {
    fn reset(&mut self, len: usize) {
        for word in self.touched.drain(..) {
            self.words[index_from_u32(word)] = 0;
        }
        let needed = len.div_ceil(64);
        if self.words.len() < needed {
            self.words.resize(needed, 0);
        }
    }

    #[inline]
    fn insert(&mut self, id: u32) -> bool {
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

    fn collect_sorted(&self, out: &mut Vec<u32>) {
        let mut touched = self.touched.clone();
        touched.sort_unstable();
        for word in touched {
            let mut bits = self.words[index_from_u32(word)];
            let base = word * 64;
            while bits != 0 {
                let tz = bits.trailing_zeros();
                out.push(base + tz);
                bits &= bits - 1;
            }
        }
    }
}

#[derive(Default)]
struct StateScratch {
    primary: ScratchMarks,
    secondary: ScratchMarks,
}

impl Clone for StateScratch {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// One change to a state, holding the value it replaced: the slot of the
/// record of an id, or none.
#[derive(Clone)]
enum Change<'a> {
    Record(u32, Option<u32>),
    Entry(Entry<'a>),
}

/// A change to a state's tables other than its records.
#[derive(Clone)]
enum Entry<'a> {
    Name(&'a EntityRef, Option<&'a NameEntry>),
    Owner(&'a BodyId, Option<&'a ProductDefinitionId>),
    Member(&'a str, Option<&'a ProductDefinitionId>),
    InstanceBodies(&'a OccurrencePath, Option<&'a [BodyId]>),
    Pose(&'a OccurrencePath, Option<&'a Transform>),
    Open(&'a str, Option<String>),
    Unheld(&'a EntityRef, bool),
}

/// What applying one delta changed, read before the delta was applied.
pub(super) struct Applied {
    /// The ids whose record the delta replaces or removes, in id order, with
    /// the slot of the base's record of each.
    base: Vec<(u32, Option<u32>)>,
    /// The ids that the base's records of `base` reference and the records of
    /// the base that reference them; empty in a walk without checks.
    seeds: Vec<u32>,
}

impl Applied {
    /// Whether the delta replaces or removes no record.
    pub(super) fn is_empty(&self) -> bool {
        self.base.is_empty()
    }

    /// The slot of the base's record of `id`: `now` where the delta neither
    /// replaces nor removes it.
    fn base_slot(&self, id: u32, now: Option<u32>) -> Option<u32> {
        match self.base.binary_search_by_key(&id, |&(changed, _)| changed) {
            Ok(at) => self.base[at].1,
            Err(_) => now,
        }
    }
}

#[derive(Clone)]
pub(super) struct State<'a> {
    graph: &'a RefGraph<'a>,
    held: Slots,
    count: usize,
    vertices: usize,
    pub(super) names: BTreeMap<&'a EntityRef, &'a NameEntry>,
    names_by_id: HashMap<&'a str, Vec<&'a EntityRef>, FastBuildHasher>,
    pub(super) owners: BTreeMap<&'a BodyId, &'a ProductDefinitionId>,
    pub(super) members: BTreeMap<&'a str, &'a ProductDefinitionId>,
    pub(super) instance_bodies: BTreeMap<&'a OccurrencePath, &'a [BodyId]>,
    pub(super) poses: BTreeMap<&'a OccurrencePath, &'a Transform>,
    /// Each record that references an id the state does not hold, with the
    /// first such id; empty in a walk without checks.
    pub(super) open: BTreeMap<&'a str, String>,
    /// The name entries that name no record of the state in their arena.
    pub(super) unheld: BTreeSet<&'a EntityRef>,
    undo: Vec<Change<'a>>,
    scratch: StateScratch,
}

impl<'a> State<'a> {
    /// The state that holds nothing.
    pub(super) fn empty(graph: &'a RefGraph<'a>) -> Self {
        Self {
            graph,
            held: Slots::default(),
            count: 0,
            vertices: 0,
            names: BTreeMap::new(),
            names_by_id: HashMap::default(),
            owners: BTreeMap::new(),
            members: BTreeMap::new(),
            instance_bodies: BTreeMap::new(),
            poses: BTreeMap::new(),
            open: BTreeMap::new(),
            unheld: BTreeSet::new(),
            undo: Vec::new(),
            scratch: StateScratch::default(),
        }
    }

    /// The state that holds nothing, with the reference graph of this one.
    pub(super) fn emptied(&self) -> Self {
        Self::empty(self.graph)
    }

    /// The state of `slots` (dense `RefGraph` slots), their name entries
    /// `names`, and `poses`. With `checks`, the state keeps what the checks of
    /// resolved states read: each record's outside reference
    /// ([`State::open`]).
    pub(super) fn bottom_slots(
        checks: bool,
        graph: &'a RefGraph<'a>,
        slots: &[u32],
        names: BTreeMap<&'a EntityRef, &'a NameEntry>,
        poses: BTreeMap<&'a OccurrencePath, &'a Transform>,
    ) -> Self {
        let mut state = Self {
            poses,
            ..Self::empty(graph)
        };
        for &slot in slots {
            let located = graph.located(slot);
            state.vertices += usize::from(located.arena == Arena::Vertex);
            state.put(graph.own(slot), Some(slot));
        }
        if checks {
            for &slot in slots {
                if let Some(target) = state.outside(slot) {
                    state.open.insert(graph.name(graph.own(slot)), target);
                }
            }
        }
        for (entity, entry) in names {
            state.index_name(entity, true);
            if !state.holds_entity(entity) {
                state.unheld.insert(entity);
            }
            state.names.insert(entity, entry);
        }
        state
    }

    /// Whether the state holds no record.
    pub(super) const fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The number of records the state holds.
    pub(super) const fn len(&self) -> usize {
        self.count
    }

    /// The slot of the record of `id` that the state holds.
    fn slot(&self, id: u32) -> Option<u32> {
        self.held.get(id)
    }

    /// The record of `id` that the state holds.
    pub(super) fn get(&self, id: &str) -> Option<Located<'a>> {
        let slot = self.slot(self.graph.id(id)?)?;
        Some(self.graph.located(slot))
    }

    pub(super) fn holds(&self, arena: Arena, id: &str) -> bool {
        self.get(id).is_some_and(|located| located.arena == arena)
    }

    fn holds_entity(&self, entity: &EntityRef) -> bool {
        let (arena, id) = Arena::of_entity(entity);
        self.holds(arena, id)
    }

    /// The records of the state that reference `id`, by id, once per
    /// reference.
    fn referrers(&self, id: u32) -> impl Iterator<Item = u32> + '_ {
        self.graph.referrers(id).iter().filter_map(|&slot| {
            let own = self.graph.own(slot);
            (self.slot(own) == Some(slot)).then_some(own)
        })
    }

    /// The first id that the record in `slot` references and that the state
    /// does not hold, where the id is a topology record of the document or
    /// no record of it.
    fn outside(&self, slot: u32) -> Option<String> {
        let graph = self.graph;
        graph
            .targets(slot)
            .iter()
            .find(|&&target| self.slot(target).is_none() && graph.leaves(target))
            .map(|&target| graph.name(target).to_owned())
    }

    /// The length of the undo log, which [`Self::undo`] returns to.
    pub(super) fn mark(&self) -> usize {
        self.undo.len()
    }

    /// Applies `delta`. With `report`, a record of the delta whose identity
    /// another record of the delta holds, or a base record of another arena
    /// holds, is reported against the named record. Without `checks`, the
    /// state keeps only its records: no record's outside reference
    /// ([`State::open`]) and no seeds of the region of the delta.
    pub(super) fn apply(
        &mut self,
        checks: bool,
        delta: &'a StateDelta,
        mut report: Option<(&str, &mut Vec<Finding>)>,
    ) -> Result<Applied, CodecError> {
        let graph = self.graph;
        let first = graph.first_slot(&delta.records).ok_or_else(|| {
            CodecError::malformed("a delta of a resolved state is outside its reference graph")
        })?;
        let inserted = records(&delta.records);
        let mut changed: Vec<u32> = Vec::with_capacity(delta.removed.len() + inserted.len());
        let mut removed = Vec::new();
        for record in &delta.removed {
            let (arena, id) = Arena::of_record(record);
            if let Some(id_idx) = graph.id(id) {
                if self
                    .slot(id_idx)
                    .is_some_and(|slot| graph.located(slot).arena == arena)
                {
                    changed.push(id_idx);
                    removed.push(id_idx);
                }
            }
        }
        let slots = (first..).take(inserted.len());
        changed.extend(slots.clone().map(|slot| graph.own(slot)));
        let mut base = Vec::with_capacity(changed.len());
        let mut seeds = Vec::new();
        {
            let marks = &mut self.scratch.primary;
            marks.reset(graph.len());
            for &id in &changed {
                if !marks.insert(id) {
                    continue;
                }
                let slot = self.held.get(id);
                base.push((id, slot));
                if !checks {
                    continue;
                }
                seeds.push(id);
                if let Some(slot) = slot {
                    seeds.extend_from_slice(graph.targets(slot));
                }
                seeds.extend(graph.referrers(id).iter().filter_map(|&referrer_slot| {
                    let own = graph.own(referrer_slot);
                    (self.held.get(own) == Some(referrer_slot)).then_some(own)
                }));
            }
        }
        base.sort_unstable_by_key(|&(id, _)| id);
        for id in removed {
            if self.slot(id).is_some() {
                self.set_record(id, None);
            }
        }
        if report.is_some() {
            self.scratch.primary.reset(graph.len());
        }
        for ((arena, id, _), slot) in inserted.into_iter().zip(slots) {
            let own = graph.own(slot);
            let previous = self.set_record(own, Some(slot));
            let repeated = report.is_some() && !self.scratch.primary.insert(own);
            let clash = previous
                .map(|previous| graph.located(previous))
                .filter(|previous| repeated || previous.arena != arena);
            if let (Some(previous), Some((evaluation, findings))) = (clash, report.as_mut()) {
                super::super::error(
                    findings,
                    evaluation,
                    crate::rule!("design.two-records-resolved-state-share-id",
                        "two records of the resolved state share id {id}: a {} record and a {arena} record",
                        previous.arena
                    ),
                );
            }
        }
        if !checks {
            return Ok(Applied { base, seeds });
        }
        for (entity, entry) in &delta.names {
            self.change(Entry::Name(entity, entry.as_ref()));
        }
        for (body, owner) in &delta.owners {
            self.change(Entry::Owner(body, owner.as_ref()));
        }
        for (occurrence, owner) in &delta.members {
            self.change(Entry::Member(occurrence.as_str(), owner.as_ref()));
        }
        for (path, bodies) in &delta.instance_bodies {
            self.change(Entry::InstanceBodies(path, bodies.as_deref()));
        }
        for (path, pose) in &delta.poses {
            self.change(Entry::Pose(path, pose.as_ref()));
        }
        self.reopen(base.iter().map(|&(id, _)| id));
        let mut names: BTreeSet<&'a EntityRef> = delta.names.keys().collect();
        for &(id, _) in &base {
            names.extend(
                self.names_by_id
                    .get(graph.name(id))
                    .into_iter()
                    .flatten()
                    .copied(),
            );
        }
        for entity in names {
            let unheld = self.names.contains_key(entity) && !self.holds_entity(entity);
            if unheld != self.unheld.contains(entity) {
                self.change(Entry::Unheld(entity, unheld));
            }
        }
        Ok(Applied { base, seeds })
    }

    /// Recomputes the first outside reference of each record in `changed`
    /// and of each record that references one of them.
    fn reopen(&mut self, changed: impl Iterator<Item = u32>) {
        let graph = self.graph;
        let mut affected = Vec::new();
        {
            let marks = &mut self.scratch.primary;
            marks.reset(graph.len());
            for id in changed {
                if marks.insert(id) {
                    affected.push(id);
                }
                affected.extend(
                    graph
                        .referrers(id)
                        .iter()
                        .filter_map(|&slot| {
                            let own = graph.own(slot);
                            (self.held.get(own) == Some(slot)).then_some(own)
                        })
                        .filter(|&referrer| marks.insert(referrer)),
                );
            }
        }
        for id in affected {
            let outside = self.slot(id).and_then(|slot| self.outside(slot));
            let name = graph.name(id);
            if self.open.get(name) != outside.as_ref() {
                self.change(Entry::Open(name, outside));
            }
        }
    }

    /// Undoes every change made since `mark`.
    pub(super) fn undo(&mut self, mark: usize) {
        while self.undo.len() > mark {
            let Some(change) = self.undo.pop() else {
                break;
            };
            match change {
                Change::Record(id, slot) => {
                    self.put(id, slot);
                }
                Change::Entry(entry) => self.set_entry(entry),
            }
        }
    }

    /// Makes `slot` the record of `id`, logs the slot it replaces, and
    /// returns that slot.
    fn set_record(&mut self, id: u32, slot: Option<u32>) -> Option<u32> {
        let previous = self.put(id, slot);
        self.undo.push(Change::Record(id, previous));
        previous
    }

    /// Makes `slot` the record of `id` and returns the slot it replaces.
    fn put(&mut self, id: u32, slot: Option<u32>) -> Option<u32> {
        let previous = self.held.set(id, slot);
        let is_vertex = |slot: Option<u32>| {
            slot.is_some_and(|slot| self.graph.located(slot).arena == Arena::Vertex)
        };
        self.vertices =
            self.vertices + usize::from(is_vertex(slot)) - usize::from(is_vertex(previous));
        self.count = self.count + usize::from(slot.is_some()) - usize::from(previous.is_some());
        previous
    }

    /// Makes `entry` and logs the value it replaces.
    fn change(&mut self, entry: Entry<'a>) {
        let previous = match &entry {
            Entry::Name(entity, _) => Entry::Name(entity, self.names.get(entity).copied()),
            Entry::Owner(body, _) => Entry::Owner(body, self.owners.get(body).copied()),
            Entry::Member(occurrence, _) => {
                Entry::Member(occurrence, self.members.get(occurrence).copied())
            }
            Entry::InstanceBodies(path, _) => {
                Entry::InstanceBodies(path, self.instance_bodies.get(path).copied())
            }
            Entry::Pose(path, _) => Entry::Pose(path, self.poses.get(path).copied()),
            Entry::Open(id, _) => Entry::Open(id, self.open.get(id).cloned()),
            Entry::Unheld(entity, _) => Entry::Unheld(entity, self.unheld.contains(entity)),
        };
        self.set_entry(entry);
        self.undo.push(Change::Entry(previous));
    }

    fn set_entry(&mut self, entry: Entry<'a>) {
        fn put<K: Ord, V>(map: &mut BTreeMap<K, V>, key: K, value: Option<V>) {
            match value {
                Some(value) => map.insert(key, value),
                None => map.remove(&key),
            };
        }
        match entry {
            Entry::Name(entity, entry) => {
                let held = self.names.contains_key(entity);
                if held != entry.is_some() {
                    self.index_name(entity, entry.is_some());
                }
                put(&mut self.names, entity, entry);
            }
            Entry::Owner(body, owner) => put(&mut self.owners, body, owner),
            Entry::Member(occurrence, owner) => put(&mut self.members, occurrence, owner),
            Entry::InstanceBodies(path, bodies) => put(&mut self.instance_bodies, path, bodies),
            Entry::Pose(path, pose) => put(&mut self.poses, path, pose),
            Entry::Open(id, target) => put(&mut self.open, id, target),
            Entry::Unheld(entity, unheld) => {
                if unheld {
                    self.unheld.insert(entity);
                } else {
                    self.unheld.remove(entity);
                }
            }
        }
    }

    fn index_name(&mut self, entity: &'a EntityRef, add: bool) {
        let list = self.names_by_id.entry(entity.id()).or_default();
        if add {
            list.push(entity);
        } else if let Some(at) = list.iter().position(|named| *named == entity) {
            list.swap_remove(at);
        }
    }

    /// The ids of the component of the changed records in the union of the
    /// base's and this state's reference graphs, in id order: the records of
    /// the state it holds, and the base's records that the state removes.
    /// Every other record has the same record and the same neighbours in
    /// both states.
    fn region(&mut self, applied: &Applied) -> Vec<u32> {
        let graph = self.graph;
        let StateScratch { primary, secondary } = &mut self.scratch;
        primary.reset(graph.len());
        let mut pending = applied.seeds.clone();
        while let Some(at) = pending.pop() {
            if !primary.insert(at) {
                continue;
            }
            if let Some(slot) = self.held.get(at) {
                pending.extend_from_slice(graph.targets(slot));
            }
            pending.extend(graph.referrers(at).iter().filter_map(|&slot| {
                let own = graph.own(slot);
                (self.held.get(own) == Some(slot)).then_some(own)
            }));
        }
        let mut seen = Vec::new();
        primary.collect_sorted(&mut seen);
        secondary.reset(graph.len());
        for id in seen {
            if self.held.get(id).is_some() {
                secondary.insert(id);
            }
        }
        for &(id, slot) in &applied.base {
            if slot.is_some() {
                secondary.insert(id);
            }
        }
        let mut out = Vec::new();
        secondary.collect_sorted(&mut out);
        out
    }

    /// The records of the region of the changed records in the base and in
    /// this state, each in id order.
    pub(super) fn region_records(&mut self, applied: &Applied) -> RegionRecords<'a> {
        let graph = self.graph;
        let region = self.region(applied);
        let base = region
            .iter()
            .filter_map(|&id| applied.base_slot(id, self.slot(id)))
            .map(|slot| graph.located(slot))
            .collect();
        let state = region
            .iter()
            .filter_map(|&id| self.slot(id))
            .map(|slot| graph.located(slot))
            .collect();
        RegionRecords { base, state }
    }

    /// The base and this state, each as a `Topology` with its records in id
    /// order.
    pub(super) fn whole_topologies(&self, applied: &Applied) -> (Topology, Topology) {
        let graph = self.graph;
        let mut base = self.held.clone();
        for &(id, slot) in &applied.base {
            base.set(id, slot);
        }
        (
            topology(base.iter().map(|(_, slot)| graph.located(slot))),
            self.topology(),
        )
    }

    /// The state as a `Topology` with its records in id order.
    pub(super) fn topology(&self) -> Topology {
        topology(self.records())
    }

    /// The records of the state, in id order.
    fn records(&self) -> impl Iterator<Item = Located<'a>> + '_ {
        self.held.iter().map(|(_, slot)| self.graph.located(slot))
    }
}

/// The records of a region of a state and of its base, each in id order.
pub(super) struct RegionRecords<'a> {
    base: Vec<Located<'a>>,
    state: Vec<Located<'a>>,
}

impl RegionRecords<'_> {
    /// The state's records as a `Topology` of their own.
    pub(super) fn state_topology(&self) -> Topology {
        topology_slice(&self.state)
    }

    /// The base's records as a `Topology` of their own.
    pub(super) fn base_topology(&self) -> Topology {
        topology_slice(&self.base)
    }

    /// The base's and the state's records, each as a `Topology` of its own.
    #[cfg(test)]
    pub(super) fn topologies(self) -> (Topology, Topology) {
        (self.base_topology(), self.state_topology())
    }
}

/// `records`, in their order, as a `Topology` with exact arena reservations.
fn topology_slice(records: &[Located<'_>]) -> Topology {
    let mut topology = Topology::default();
    reserve_arenas(&mut topology, records);
    for &located in records {
        located.copy_into(&mut topology);
    }
    topology.finalize();
    topology
}

/// `records`, in their order, as a `Topology` of their own.
fn topology<'a>(records: impl Iterator<Item = Located<'a>>) -> Topology {
    let mut topology = Topology::default();
    for located in records {
        located.copy_into(&mut topology);
    }
    topology.finalize();
    topology
}
