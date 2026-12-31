// SPDX-License-Identifier: Apache-2.0
//! One resolved state, changed in place. A walk applies a record's delta to
//! the state of its base, checks the record, and undoes the delta on the way
//! back, so a record's checks read its state without a copy of the base. The
//! state keeps the records that reference each id and, for each record that
//! references an id it does not hold, the first such id, so that the checks
//! of a delta read what the delta changes and the records that reach it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::CodecError;

use super::{records, reserve_arenas, Arena, Located};
use crate::brep::Topology;
use crate::design::evaluation::StateDelta;
use crate::design::names::NameEntry;
use crate::design::refs::EntityRef;
use crate::design::selection::OccurrencePath;
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, ProductDefinitionId};
use crate::transform::Transform;

mod compared;
#[cfg(test)]
pub(super) mod graph;
#[cfg(not(test))]
mod graph;

pub use graph::RefGraph;
use graph::{Marks, Slots};

#[derive(Default)]
struct StateScratch {
    primary: Marks,
    pending: Vec<u32>,
}

impl Clone for StateScratch {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[derive(Clone)]
enum Change<'a> {
    Record(u32, Option<u32>),
    Entry(Entry<'a>),
}

#[derive(Clone)]
enum Entry<'a> {
    Name(&'a EntityRef, Option<&'a NameEntry>),
    Owner(&'a BodyId, Option<&'a ProductDefinitionId>),
    Member(&'a str, Option<&'a ProductDefinitionId>),
    InstanceBodies(&'a OccurrencePath, Option<&'a [BodyId]>),
    Pose(&'a OccurrencePath, Option<&'a Transform>),
    Open(u32, Option<String>),
    Unheld(&'a EntityRef, bool),
}

/// Receives each id that a record a delta inserts shares with a held record of
/// another arena or with another inserted record, with the arena of the held
/// record and that of the inserted one.
pub(crate) type Clash<'c> = dyn FnMut(&str, Arena, Arena) + 'c;

pub struct Applied {
    base: Vec<(u32, Option<u32>)>,
    seeds: Vec<u32>,
}

impl Applied {
    pub fn is_empty(&self) -> bool {
        self.base.is_empty()
    }
}

#[derive(Clone)]
pub struct State<'a> {
    graph: &'a RefGraph<'a>,
    held: Slots,
    count: usize,
    vertices: usize,
    pub names: BTreeMap<&'a EntityRef, &'a NameEntry>,
    names_by_id: HashMap<u32, Vec<&'a EntityRef>, FastBuildHasher>,
    pub owners: BTreeMap<&'a BodyId, &'a ProductDefinitionId>,
    pub members: BTreeMap<&'a str, &'a ProductDefinitionId>,
    pub instance_bodies: BTreeMap<&'a OccurrencePath, &'a [BodyId]>,
    pub poses: BTreeMap<&'a OccurrencePath, &'a Transform>,
    pub open: BTreeMap<u32, String>,
    pub unheld: BTreeSet<&'a EntityRef>,
    undo: Vec<Change<'a>>,
    scratch: StateScratch,
}

impl<'a> State<'a> {
    pub fn empty(graph: &'a RefGraph<'a>) -> Self {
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

    pub(super) fn emptied(&self) -> Self {
        Self::empty(self.graph)
    }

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
            if located.arena == Arena::Vertex {
                if let Some(next) = state.vertices.checked_add(1_usize) {
                    state.vertices = next;
                }
            }
            state.put(graph.own(slot), Some(slot));
        }
        if checks {
            for &slot in slots {
                if let Some(target) = state.outside(slot) {
                    state.open.insert(graph.own(slot), target);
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

    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub const fn len(&self) -> usize {
        self.count
    }

    fn slot(&self, id: u32) -> Option<u32> {
        self.held.get(id)
    }

    pub(super) fn get(&self, id: &str) -> Option<Located<'a>> {
        let slot = self.slot(self.graph.id(id)?)?;
        Some(self.graph.located(slot))
    }

    pub fn holds(&self, arena: Arena, id: &str) -> bool {
        self.get(id).is_some_and(|located| located.arena == arena)
    }

    pub fn holds_id(&self, arena: Arena, id: u32) -> bool {
        self.slot(id)
            .is_some_and(|slot| self.graph.located(slot).arena == arena)
    }

    pub fn open_name(&self, id: u32) -> &'a str {
        self.graph.record_name(id).unwrap_or("")
    }

    fn holds_entity(&self, entity: &EntityRef) -> bool {
        let (arena, id) = Arena::of_entity(entity);
        self.holds(arena, id)
    }

    fn referrers(&self, id: u32) -> impl Iterator<Item = u32> + '_ {
        self.graph.referrers(id).iter().filter_map(|&slot| {
            let own = self.graph.own(slot);
            (self.slot(own) == Some(slot)).then_some(own)
        })
    }

    fn outside(&self, slot: u32) -> Option<String> {
        let graph = self.graph;
        graph
            .targets(slot)
            .iter()
            .find(|&&target| self.slot(target).is_none() && graph.leaves(target))
            .map(|&target| graph.name(target).to_owned())
    }

    pub fn mark(&self) -> usize {
        self.undo.len()
    }

    pub fn apply(
        &mut self,
        checks: bool,
        delta: &'a StateDelta,
        mut clash: Option<&mut Clash<'_>>,
    ) -> Result<Applied, CodecError> {
        let graph = self.graph;
        let first = graph.first_slot(&delta.records).ok_or_else(|| {
            CodecError::malformed("a delta of a resolved state is outside its reference graph")
        })?;
        let inserted = records(&delta.records);
        let cap = delta
            .removed
            .len()
            .checked_add(inserted.len())
            .ok_or_else(|| CodecError::malformed("delta change capacity overflow"))?;
        let mut changed: Vec<u32> = Vec::with_capacity(cap);
        let mut removed = Vec::new();
        if let Some((rem_ids, rem_arenas)) = graph.removed_entries(delta) {
            for (&id_idx, &arena) in rem_ids.iter().zip(rem_arenas) {
                if self
                    .slot(id_idx)
                    .is_some_and(|slot| graph.located(slot).arena == arena)
                {
                    changed.push(id_idx);
                    removed.push(id_idx);
                }
            }
        } else {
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
        if clash.is_some() {
            self.scratch.primary.reset(graph.len());
        }
        for ((arena, id, _), slot) in inserted.into_iter().zip(slots) {
            let own = graph.own(slot);
            let previous = self.set_record(own, Some(slot));
            let repeated = clash.is_some() && !self.scratch.primary.insert(own);
            let shared = previous
                .map(|previous| graph.located(previous))
                .filter(|previous| repeated || previous.arena != arena);
            if let (Some(previous), Some(clash)) = (shared, clash.as_mut()) {
                clash(id, previous.arena, arena);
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
            names.extend(self.names_by_id.get(&id).into_iter().flatten().copied());
        }
        for entity in names {
            let unheld = self.names.contains_key(entity) && !self.holds_entity(entity);
            if unheld != self.unheld.contains(entity) {
                self.change(Entry::Unheld(entity, unheld));
            }
        }
        Ok(Applied { base, seeds })
    }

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
            if self.open.get(&id) != outside.as_ref() {
                self.change(Entry::Open(id, outside));
            }
        }
    }

    pub fn undo(&mut self, mark: usize) {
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

    fn set_record(&mut self, id: u32, slot: Option<u32>) -> Option<u32> {
        let previous = self.put(id, slot);
        self.undo.push(Change::Record(id, previous));
        previous
    }

    fn put(&mut self, id: u32, slot: Option<u32>) -> Option<u32> {
        let previous = self.held.set(id, slot);
        let is_vertex = |slot: Option<u32>| {
            slot.is_some_and(|slot| self.graph.located(slot).arena == Arena::Vertex)
        };
        match (is_vertex(slot), is_vertex(previous)) {
            (true, false) => {
                if let Some(next) = self.vertices.checked_add(1_usize) {
                    self.vertices = next;
                }
            }
            (false, true) => {
                if let Some(prev) = self.vertices.checked_sub(1_usize) {
                    self.vertices = prev;
                }
            }
            _ => {}
        }
        match (slot.is_some(), previous.is_some()) {
            (true, false) => {
                if let Some(next) = self.count.checked_add(1_usize) {
                    self.count = next;
                }
            }
            (false, true) => {
                if let Some(prev) = self.count.checked_sub(1_usize) {
                    self.count = prev;
                }
            }
            _ => {}
        }
        previous
    }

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
            Entry::Open(id, _) => Entry::Open(*id, self.open.get(id).cloned()),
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
        let Some(id) = self.graph.id(entity.id()) else {
            return;
        };
        let list = self.names_by_id.entry(id).or_default();
        if add {
            list.push(entity);
        } else if let Some(at) = list.iter().position(|named| *named == entity) {
            list.swap_remove(at);
        }
    }

    fn region(&mut self, applied: &Applied) -> Vec<u32> {
        let graph = self.graph;
        let StateScratch { primary, pending } = &mut self.scratch;
        primary.reset(graph.len());
        pending.clear();
        pending.extend_from_slice(&applied.seeds);
        let mut out = Vec::new();
        while let Some(at) = pending.pop() {
            if !primary.insert(at) {
                continue;
            }
            if let Some(slot) = self.held.get(at) {
                out.push(at);
                pending.extend_from_slice(graph.targets(slot));
            }
            pending.extend(graph.referrers(at).iter().filter_map(|&slot| {
                let own = graph.own(slot);
                (self.held.get(own) == Some(slot)).then_some(own)
            }));
        }
        for &(id, slot) in &applied.base {
            if slot.is_some() && self.held.get(id).is_none() {
                out.push(id);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn region_records(&mut self, applied: &Applied) -> RegionRecords<'a> {
        let graph = self.graph;
        let region = self.region(applied);
        let mut base = Vec::with_capacity(region.len());
        let mut state = Vec::with_capacity(region.len());
        let mut base_cursor = 0_usize;
        for id in region {
            let now = self.slot(id);
            while base_cursor < applied.base.len() && applied.base[base_cursor].0 < id {
                if let Some(next) = base_cursor.checked_add(1_usize) {
                    base_cursor = next;
                }
            }
            let base_slot = if base_cursor < applied.base.len() && applied.base[base_cursor].0 == id
            {
                applied.base[base_cursor].1
            } else {
                now
            };
            if let Some(slot) = base_slot {
                base.push(graph.located(slot));
            }
            if let Some(slot) = now {
                state.push(graph.located(slot));
            }
        }
        RegionRecords { base, state }
    }

    pub fn whole_topologies(&self, applied: &Applied) -> (Topology, Topology) {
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

    pub fn topology(&self) -> Topology {
        topology(self.records())
    }

    fn records(&self) -> impl Iterator<Item = Located<'a>> + '_ {
        self.held.iter().map(|(_, slot)| self.graph.located(slot))
    }
}

pub struct RegionRecords<'a> {
    base: Vec<Located<'a>>,
    state: Vec<Located<'a>>,
}

impl RegionRecords<'_> {
    pub fn state_topology(&self) -> Topology {
        topology_slice(&self.state)
    }

    pub fn base_topology(&self) -> Topology {
        topology_slice(&self.base)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn topologies(self) -> (Topology, Topology) {
        (self.base_topology(), self.state_topology())
    }
}

fn topology_slice(records: &[Located<'_>]) -> Topology {
    let mut topology = Topology::default();
    reserve_arenas(&mut topology, records);
    for &located in records {
        located.copy_into(&mut topology);
    }
    topology.finalize();
    topology
}

fn topology<'a>(records: impl Iterator<Item = Located<'a>>) -> Topology {
    let mut topology = Topology::default();
    for located in records {
        located.copy_into(&mut topology);
    }
    topology.finalize();
    topology
}
