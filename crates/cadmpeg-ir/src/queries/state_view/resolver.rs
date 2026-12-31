// SPDX-License-Identifier: Apache-2.0
//! Document-borrowing evaluation-state resolver session with indexed lookup,
//! memoized chain validation, structural sharing, and bounded state caching.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use cadmpeg_core::decode::{ResourceLimit, ResourceLimits};

use super::super::EditError;
use super::chains::StateChains;
use super::{ResolvedState, StateResolutionError};
use crate::brep::Topology;
use crate::design::evaluation::{Evaluation, EvaluationStatus, StateDelta};
use crate::design::ids::{ConfigurationId, EvaluationId};
use crate::design::names::NameEntry;
use crate::design::refs::{EntityRef, Evaluated, Position, RecordRef};
use crate::design::selection::OccurrencePath;
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::ProductDefinition;
use crate::queries::entities::{apply_map, State};
use crate::schema::ArenaRecord;
use crate::topology_arenas;
use crate::transform::Transform;
use crate::CadIr;

const DEFAULT_MAX_CACHED_STATES: usize = 64;

const LINEAR_UPSERT_LIMIT: usize = 32;

/// Algorithmic counters recorded by an [`EvaluationResolver`] session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResolverStats {
    /// Evaluation lookups performed against the session index or chain walk.
    pub evaluation_lookups: usize,
    /// Evaluation-to-evaluation base links traversed.
    pub traversed_links: usize,
    /// State deltas applied to a working state.
    pub applied_deltas: usize,
    /// Current-state `extent` / `reach` computations executed.
    pub extent_computations: usize,
    /// Record and entity identities hashed by session indexes, reach, or deltas.
    pub hashed_identities: usize,
    /// Requests satisfied from the active cursor or snapshot cache.
    pub cache_hits: usize,
}

/// Retained topology memory metrics for an [`EvaluationResolver`] cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RetainedTopologyStats {
    /// Cached state snapshots currently held (including the active cursor).
    pub cached_states: usize,
    /// Sum of logical topology records referenced across all cached states.
    pub logical_records: usize,
    /// Distinct heap-allocated topology record instances (`Arc<T>`) retained.
    pub unique_records: usize,
    /// Distinct heap-allocated arena vectors (`Arc<Vec<Arc<T>>>`) retained.
    pub unique_arenas: usize,
}

#[derive(Debug)]
struct SharedArena<T>(Arc<Vec<Arc<T>>>);

impl<T> Clone for SharedArena<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for SharedArena<T> {
    fn default() -> Self {
        Self(Arc::new(Vec::new()))
    }
}

impl<T: Clone> SharedArena<T> {
    fn from_slice(records: &[T]) -> Self {
        if records.is_empty() {
            return Self::default();
        }
        Self(Arc::new(
            records
                .iter()
                .map(|record| Arc::new(record.clone()))
                .collect(),
        ))
    }

    fn from_vec(records: Vec<T>) -> Self {
        if records.is_empty() {
            return Self::default();
        }
        Self(Arc::new(records.into_iter().map(Arc::new).collect()))
    }

    fn to_vec(&self) -> Vec<T> {
        self.0.iter().map(|record| (**record).clone()).collect()
    }

    fn into_vec(self) -> Vec<T> {
        match Arc::try_unwrap(self.0) {
            Ok(vec) => vec
                .into_iter()
                .map(|arc| Arc::try_unwrap(arc).unwrap_or_else(|shared| (*shared).clone()))
                .collect(),
            Err(shared) => shared.iter().map(|arc| (**arc).clone()).collect(),
        }
    }
}

type ArenaIndex = Option<HashMap<Arc<str>, usize, FastBuildHasher>>;

fn bump_count(counter: &mut usize, delta: usize) {
    if let Some(next) = counter.checked_add(delta) {
        *counter = next;
    }
}

fn bump_cell(cell: &std::cell::Cell<usize>) {
    if let Some(next) = cell.get().checked_add(1_usize) {
        cell.set(next);
    }
}

fn drop_contains(
    id: &str,
    drop_ids: &[&str],
    drop_set: Option<&HashSet<&str, FastBuildHasher>>,
    hashed: &mut usize,
) -> bool {
    if let Some(set) = drop_set {
        bump_count(hashed, 1_usize);
        set.contains(id)
    } else {
        drop_ids.contains(&id)
    }
}

fn remove_from_arena<T: ArenaRecord + Clone>(
    arena: &mut SharedArena<T>,
    index: &mut ArenaIndex,
    drop_ids: &[&str],
    drop_set: Option<&HashSet<&str, FastBuildHasher>>,
    hashed: &mut usize,
) {
    if arena.0.is_empty() {
        return;
    }
    if let Some(idx_map) = index.as_mut() {
        if drop_ids.len() == 1 && idx_map.len() == arena.0.len() {
            bump_count(hashed, 1_usize);
            if let Some(slot) = idx_map.remove(drop_ids[0]) {
                Arc::make_mut(&mut arena.0).remove(slot);
                for index_slot in idx_map.values_mut() {
                    if *index_slot > slot {
                        if let Some(prev) = index_slot.checked_sub(1_usize) {
                            *index_slot = prev;
                        }
                    }
                }
            }
            return;
        }
        let mut any_match = false;
        for &id in drop_ids {
            bump_count(hashed, 1_usize);
            if idx_map.contains_key(id) {
                any_match = true;
                break;
            }
        }
        if !any_match {
            return;
        }
        Arc::make_mut(&mut arena.0)
            .retain(|record| !drop_contains(record.record_identity(), drop_ids, drop_set, hashed));
        *index = None;
        return;
    }
    let any_match = arena
        .0
        .iter()
        .any(|record| drop_contains(record.record_identity(), drop_ids, drop_set, hashed));
    if any_match {
        Arc::make_mut(&mut arena.0)
            .retain(|record| !drop_contains(record.record_identity(), drop_ids, drop_set, hashed));
    }
}

fn upsert_arena<T: ArenaRecord + PartialEq + Clone>(
    arena: &mut SharedArena<T>,
    index: &mut ArenaIndex,
    incoming: &[T],
    hashed: &mut usize,
) {
    if incoming.is_empty() {
        return;
    }
    if arena.0.is_empty() {
        if incoming.len() == 1 {
            let record = &incoming[0];
            arena.0 = Arc::new(vec![Arc::new(record.clone())]);
            if let Some(idx_map) = index.as_mut() {
                bump_count(hashed, 1_usize);
                idx_map.insert(Arc::from(record.record_identity()), 0);
            }
            return;
        }
        let mut vec = Vec::with_capacity(incoming.len());
        let mut at = HashMap::with_capacity_and_hasher(incoming.len(), FastBuildHasher::default());
        for record in incoming {
            let id = record.record_identity();
            bump_count(hashed, 1_usize);
            if let Some(&slot) = at.get(id) {
                vec[slot] = Arc::new(record.clone());
            } else {
                let slot = vec.len();
                at.insert(Arc::from(id), slot);
                vec.push(Arc::new(record.clone()));
            }
        }
        arena.0 = Arc::new(vec);
        *index = Some(at);
        return;
    }
    if index.is_none() && incoming.len() == 1 && arena.0.len() <= LINEAR_UPSERT_LIMIT {
        let record = &incoming[0];
        let id = record.record_identity();
        if let Some(slot) = arena
            .0
            .iter()
            .rposition(|existing| existing.record_identity() == id)
        {
            if *arena.0[slot] != *record {
                Arc::make_mut(&mut arena.0)[slot] = Arc::new(record.clone());
            }
        } else {
            Arc::make_mut(&mut arena.0).push(Arc::new(record.clone()));
        }
        return;
    }
    let at = index.get_or_insert_with(|| {
        let mut cap = arena.0.len();
        if let Some(sum) = cap.checked_add(incoming.len()) {
            cap = sum;
        }
        let mut map = HashMap::with_capacity_and_hasher(cap, FastBuildHasher::default());
        for (slot, existing) in arena.0.iter().enumerate() {
            bump_count(hashed, 1_usize);
            map.insert(Arc::from(existing.record_identity()), slot);
        }
        map
    });
    for record in incoming {
        let id = record.record_identity();
        bump_count(hashed, 1_usize);
        if let Some(&slot) = at.get(id) {
            if *arena.0[slot] != *record {
                Arc::make_mut(&mut arena.0)[slot] = Arc::new(record.clone());
            }
        } else {
            let slot = arena.0.len();
            at.insert(Arc::from(id), slot);
            Arc::make_mut(&mut arena.0).push(Arc::new(record.clone()));
        }
    }
}

/// `base` without the records `removed` names and with `incoming` in place of the records of
/// the same identity, new ones last: what [`remove_from_arena`] and [`upsert_arena`] make of it,
/// in one pass over borrowed records.
fn composed_arena<T: ArenaRecord + PartialEq + Clone>(
    base: &[T],
    removed: &HashSet<&str, FastBuildHasher>,
    incoming: &[T],
    hashed: &mut usize,
) -> Vec<T> {
    let mut slots: HashMap<&str, Option<usize>, FastBuildHasher> = incoming
        .iter()
        .map(|record| (record.record_identity(), None))
        .collect();
    bump_count(hashed, incoming.len());
    let mut out = Vec::with_capacity(base.len().saturating_add(incoming.len()));
    for record in base {
        let id = record.record_identity();
        if !removed.is_empty() {
            bump_count(hashed, 1_usize);
            if removed.contains(id) {
                continue;
            }
        }
        if !slots.is_empty() {
            bump_count(hashed, 1_usize);
            // Of several records under one identity the last one is replaced.
            if let Some(slot) = slots.get_mut(id) {
                *slot = Some(out.len());
            }
        }
        out.push(record.clone());
    }
    let nothing_held = out.is_empty();
    for record in incoming {
        let Some(slot) = slots.get_mut(record.record_identity()) else {
            continue;
        };
        if let Some(held) = slot.and_then(|slot| out.get_mut(slot)) {
            // As in `upsert_arena`, a held record that compares equal stays, and of several
            // records for an empty arena the last one holds: equal is not identical where a zero
            // has a sign.
            if nothing_held || *held != *record {
                *held = record.clone();
            }
        } else {
            *slot = Some(out.len());
            out.push(record.clone());
        }
    }
    out
}

macro_rules! shared_topology_impl {
    ($($field:ident $arm:ident),*) => {
        #[derive(Debug, Clone, Default)]
        struct SharedTopology {
            bodies: SharedArena<crate::topology::Body>,
            regions: SharedArena<crate::topology::Region>,
            shells: SharedArena<crate::topology::Shell>,
            faces: SharedArena<crate::topology::Face>,
            loops: SharedArena<crate::topology::Loop>,
            coedges: SharedArena<crate::topology::Coedge>,
            edges: SharedArena<crate::topology::Edge>,
            vertices: SharedArena<crate::topology::Vertex>,
            points: SharedArena<crate::topology::Point>,
            surfaces: SharedArena<crate::geometry::Surface>,
            curves: SharedArena<crate::geometry::Curve>,
            subds: SharedArena<crate::subd::SubdSurface>,
            pcurves: SharedArena<crate::geometry::pcurve::Pcurve>,
            procedural_surfaces: SharedArena<crate::geometry::ProceduralSurface>,
            procedural_curves: SharedArena<crate::geometry::ProceduralCurve>,
        }

        #[derive(Debug, Default)]
        struct ArenaIndexes {
            $($field: ArenaIndex,)*
        }

        /// The records of `base` with `delta` applied, without sharing any of them.
        fn composed_topology(base: &Topology, delta: &StateDelta, hashed: &mut usize) -> Topology {
            let removed: HashSet<&str, FastBuildHasher> =
                delta.removed.iter().map(RecordRef::id).collect();
            bump_count(hashed, delta.removed.len());
            Topology {
                $($field: composed_arena(
                    &base.$field,
                    &removed,
                    &delta.records.$field,
                    hashed,
                ),)*
            }
        }

        impl SharedTopology {
            fn from_topology_ref(topology: &Topology) -> Self {
                Self {
                    $($field: SharedArena::from_slice(&topology.$field),)*
                }
            }

            fn from_topology(topology: Topology) -> Self {
                Self {
                    $($field: SharedArena::from_vec(topology.$field),)*
                }
            }

            fn to_topology(&self) -> Topology {
                Topology {
                    $($field: self.$field.to_vec(),)*
                }
            }

            fn into_topology(self) -> Topology {
                Topology {
                    $($field: self.$field.into_vec(),)*
                }
            }

            fn remove(
                &mut self,
                indexes: &mut ArenaIndexes,
                drop_ids: &[&str],
                drop_set: Option<&HashSet<&str, FastBuildHasher>>,
                hashed: &mut usize,
            ) {
                $(remove_from_arena(&mut self.$field, &mut indexes.$field, drop_ids, drop_set, hashed);)*
            }

            fn upsert(
                &mut self,
                indexes: &mut ArenaIndexes,
                records: &Topology,
                hashed: &mut usize,
            ) {
                $(upsert_arena(&mut self.$field, &mut indexes.$field, &records.$field, hashed);)*
            }

            fn collect_retained_stats(
                &self,
                logical_records: &mut usize,
                record_ptrs: &mut HashSet<*const ()>,
                arena_ptrs: &mut HashSet<*const ()>,
            ) {
                $(
                    bump_count(logical_records, self.$field.0.len());
                    if !self.$field.0.is_empty() {
                        arena_ptrs.insert(Arc::as_ptr(&self.$field.0).cast::<()>());
                        for record in self.$field.0.iter() {
                            record_ptrs.insert(Arc::as_ptr(record).cast::<()>());
                        }
                    }
                )*
            }
        }
    };
}

topology_arenas!(shared_topology_impl);

#[derive(Debug, Clone, Default)]
struct SharedState {
    records: SharedTopology,
    names: Arc<BTreeMap<EntityRef, NameEntry>>,
    owners: Arc<BTreeMap<BodyId, ProductDefinitionId>>,
    members: Arc<BTreeMap<OccurrenceId, ProductDefinitionId>>,
    instance_bodies: Arc<BTreeMap<OccurrencePath, Vec<BodyId>>>,
    poses: Arc<BTreeMap<OccurrencePath, Transform>>,
}

impl SharedState {
    fn from_state_ref(resolved: &ResolvedState) -> Self {
        Self {
            records: SharedTopology::from_topology_ref(resolved.records()),
            names: Arc::new(resolved.state.names.clone()),
            owners: Arc::new(resolved.state.owners.clone()),
            members: Arc::new(resolved.state.members.clone()),
            instance_bodies: Arc::new(resolved.state.instance_bodies.clone()),
            poses: Arc::new(resolved.state.poses.clone()),
        }
    }

    fn from_state(state: State) -> Self {
        Self {
            records: SharedTopology::from_topology(state.records),
            names: Arc::new(state.names),
            owners: Arc::new(state.owners),
            members: Arc::new(state.members),
            instance_bodies: Arc::new(state.instance_bodies),
            poses: Arc::new(state.poses),
        }
    }

    fn to_state(&self) -> State {
        State {
            records: self.records.to_topology(),
            names: (*self.names).clone(),
            owners: (*self.owners).clone(),
            members: (*self.members).clone(),
            instance_bodies: (*self.instance_bodies).clone(),
            poses: (*self.poses).clone(),
        }
    }

    fn into_state(self) -> State {
        State {
            records: self.records.into_topology(),
            names: Arc::try_unwrap(self.names).unwrap_or_else(|shared| (*shared).clone()),
            owners: Arc::try_unwrap(self.owners).unwrap_or_else(|shared| (*shared).clone()),
            members: Arc::try_unwrap(self.members).unwrap_or_else(|shared| (*shared).clone()),
            instance_bodies: Arc::try_unwrap(self.instance_bodies)
                .unwrap_or_else(|shared| (*shared).clone()),
            poses: Arc::try_unwrap(self.poses).unwrap_or_else(|shared| (*shared).clone()),
        }
    }
}

/// `parent` with `delta` applied, for a session that keeps no state: with nobody to share the
/// records with, each is copied once and no index of the whole state is built.
fn composed_state(parent: &ResolvedState, delta: &StateDelta, stats: &mut ResolverStats) -> State {
    fn mapped<K: Ord + Clone, V: Clone>(
        base: &BTreeMap<K, V>,
        delta: &BTreeMap<K, Option<V>>,
    ) -> BTreeMap<K, V> {
        let mut out = base.clone();
        apply_map(&mut out, delta);
        out
    }
    bump_count(&mut stats.applied_deltas, 1_usize);
    State {
        records: composed_topology(parent.records(), delta, &mut stats.hashed_identities),
        names: mapped(&parent.state.names, &delta.names),
        owners: mapped(&parent.state.owners, &delta.owners),
        members: mapped(&parent.state.members, &delta.members),
        instance_bodies: mapped(&parent.state.instance_bodies, &delta.instance_bodies),
        poses: mapped(&parent.state.poses, &delta.poses),
    }
}

#[derive(Debug, Default)]
struct WorkingState {
    shared: SharedState,
    indexes: ArenaIndexes,
}

impl WorkingState {
    fn from_shared(shared: SharedState) -> Self {
        Self {
            shared,
            indexes: ArenaIndexes::default(),
        }
    }

    fn apply(&mut self, delta: &StateDelta, stats: &mut ResolverStats) {
        bump_count(&mut stats.applied_deltas, 1_usize);
        if !delta.removed.is_empty() {
            let drop_ids: Vec<&str> = delta.removed.iter().map(RecordRef::id).collect();
            let drop_set = (drop_ids.len() > 2).then(|| {
                let mut set =
                    HashSet::with_capacity_and_hasher(drop_ids.len(), FastBuildHasher::default());
                for &id in &drop_ids {
                    bump_count(&mut stats.hashed_identities, 1_usize);
                    set.insert(id);
                }
                set
            });
            self.shared.records.remove(
                &mut self.indexes,
                &drop_ids,
                drop_set.as_ref(),
                &mut stats.hashed_identities,
            );
        }
        self.shared.records.upsert(
            &mut self.indexes,
            &delta.records,
            &mut stats.hashed_identities,
        );
        if !delta.names.is_empty() {
            apply_map(Arc::make_mut(&mut self.shared.names), &delta.names);
        }
        if !delta.owners.is_empty() {
            apply_map(Arc::make_mut(&mut self.shared.owners), &delta.owners);
        }
        if !delta.members.is_empty() {
            apply_map(Arc::make_mut(&mut self.shared.members), &delta.members);
        }
        if !delta.instance_bodies.is_empty() {
            apply_map(
                Arc::make_mut(&mut self.shared.instance_bodies),
                &delta.instance_bodies,
            );
        }
        if !delta.poses.is_empty() {
            apply_map(Arc::make_mut(&mut self.shared.poses), &delta.poses);
        }
    }
}

pub(in crate::queries) fn apply_chain<'d>(
    state: State,
    deltas: impl Iterator<Item = &'d StateDelta>,
) -> State {
    let mut working = WorkingState::from_shared(SharedState::from_state(state));
    let mut stats = ResolverStats::default();
    for delta in deltas {
        working.apply(delta, &mut stats);
    }
    working.shared.into_state()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum StateKey {
    Current {
        scope_idx: usize,
        current_idx: usize,
    },
    Evaluation(usize),
}

#[derive(Debug)]
struct CursorEntry {
    key: StateKey,
    depth: u64,
    working: WorkingState,
}

#[derive(Debug)]
struct SnapshotEntry {
    state: SharedState,
    depth: u64,
    last_used: u64,
}

fn checkpoint_priority(key: StateKey, depth: u64) -> u32 {
    match key {
        StateKey::Current { .. } => 64,
        StateKey::Evaluation(_) => depth.trailing_zeros(),
    }
}

#[derive(Debug)]
struct StateCache {
    max_states: usize,
    tick: u64,
    cursor: Option<CursorEntry>,
    recent: HashMap<StateKey, SnapshotEntry, FastBuildHasher>,
    recent_order: BTreeSet<(u64, StateKey)>,
    ckpts: HashMap<StateKey, SnapshotEntry, FastBuildHasher>,
    ckpt_order: BTreeSet<(u32, u64, StateKey)>,
}

impl StateCache {
    fn new(max_states: usize) -> Self {
        Self {
            max_states,
            tick: 0,
            cursor: None,
            recent: HashMap::with_hasher(FastBuildHasher::default()),
            recent_order: BTreeSet::new(),
            ckpts: HashMap::with_hasher(FastBuildHasher::default()),
            ckpt_order: BTreeSet::new(),
        }
    }

    fn next_tick(&mut self) -> u64 {
        if let Some(next) = self.tick.checked_add(1_u64) {
            self.tick = next;
        }
        self.tick
    }

    fn budgets(&self) -> (usize, usize) {
        let Some(snapshot_budget) = self.max_states.checked_sub(1_usize) else {
            return (0, 0);
        };
        if snapshot_budget == 0 {
            return (0, 0);
        }
        let recent_window = (snapshot_budget / 2).max(1);
        let mut ckpt_budget = 0_usize;
        if let Some(diff) = snapshot_budget.checked_sub(recent_window) {
            ckpt_budget = diff;
        }
        (recent_window, ckpt_budget)
    }

    fn len(&self) -> usize {
        let mut count = usize::from(self.cursor.is_some());
        bump_count(&mut count, self.recent.len());
        bump_count(&mut count, self.ckpts.len());
        count
    }

    fn clear(&mut self) {
        self.cursor = None;
        self.recent.clear();
        self.recent_order.clear();
        self.ckpts.clear();
        self.ckpt_order.clear();
    }

    fn set_max_states(&mut self, max_states: usize) {
        self.max_states = max_states;
        if max_states == 0 {
            self.clear();
            return;
        }
        self.enforce_budgets();
    }

    fn has_cursor(&self, key: &StateKey) -> bool {
        self.cursor.as_ref().is_some_and(|entry| &entry.key == key)
    }

    fn enforce_budgets(&mut self) {
        let (recent_window, ckpt_budget) = self.budgets();
        while self.recent.len() > recent_window {
            let Some((old_tick, old_key)) = self.recent_order.pop_first() else {
                break;
            };
            if let Some(entry) = self.recent.remove(&old_key) {
                let prio = checkpoint_priority(old_key, entry.depth);
                self.ckpt_order.insert((prio, old_tick, old_key));
                self.ckpts.insert(old_key, entry);
            }
        }
        while self.ckpts.len() > ckpt_budget {
            let Some((_, _, victim_key)) = self.ckpt_order.pop_first() else {
                break;
            };
            self.ckpts.remove(&victim_key);
        }
    }

    fn insert_snapshot(&mut self, key: StateKey, state: SharedState, depth: u64) {
        let (recent_window, _) = self.budgets();
        if recent_window == 0 {
            return;
        }
        let tick = self.next_tick();
        if let Some(entry) = self.recent.get_mut(&key) {
            self.recent_order.remove(&(entry.last_used, key));
            entry.state = state;
            entry.depth = depth;
            entry.last_used = tick;
            self.recent_order.insert((tick, key));
            return;
        }
        if let Some(entry) = self.ckpts.remove(&key) {
            let prio = checkpoint_priority(key, entry.depth);
            self.ckpt_order.remove(&(prio, entry.last_used, key));
        }
        self.recent.insert(
            key,
            SnapshotEntry {
                state,
                depth,
                last_used: tick,
            },
        );
        self.recent_order.insert((tick, key));
        self.enforce_budgets();
    }

    fn take_snapshot(&mut self, key: StateKey) -> Option<(SharedState, u64)> {
        if let Some(entry) = self.recent.remove(&key) {
            self.recent_order.remove(&(entry.last_used, key));
            return Some((entry.state, entry.depth));
        }
        if let Some(entry) = self.ckpts.remove(&key) {
            let prio = checkpoint_priority(key, entry.depth);
            self.ckpt_order.remove(&(prio, entry.last_used, key));
            return Some((entry.state, entry.depth));
        }
        None
    }

    fn touch_and_clone_snapshot(&mut self, key: StateKey) -> Option<SharedState> {
        let (state, depth) = self.take_snapshot(key)?;
        self.insert_snapshot(key, state.clone(), depth);
        Some(state)
    }

    fn flush_cursor(&mut self) {
        if let Some(old) = self.cursor.take() {
            self.insert_snapshot(old.key, old.working.shared, old.depth);
        }
    }

    fn take_cursor_and_snapshot_parent(&mut self) -> Option<WorkingState> {
        let old = self.cursor.take()?;
        let snapshot = old.working.shared.clone();
        self.insert_snapshot(old.key, snapshot, old.depth);
        Some(old.working)
    }

    fn set_cursor(&mut self, key: StateKey, depth: u64, working: WorkingState) {
        if self.max_states == 0 {
            return;
        }
        self.flush_cursor();
        self.cursor = Some(CursorEntry {
            key,
            depth,
            working,
        });
    }

    fn evict(&mut self, key: StateKey) -> bool {
        if self.has_cursor(&key) {
            self.cursor = None;
            return true;
        }
        self.take_snapshot(key).is_some()
    }

    fn retained_stats(&self) -> RetainedTopologyStats {
        let mut logical_records = 0_usize;
        let mut record_ptrs = HashSet::new();
        let mut arena_ptrs = HashSet::new();
        if let Some(cursor) = &self.cursor {
            cursor.working.shared.records.collect_retained_stats(
                &mut logical_records,
                &mut record_ptrs,
                &mut arena_ptrs,
            );
        }
        for entry in self.recent.values().chain(self.ckpts.values()) {
            entry.state.records.collect_retained_stats(
                &mut logical_records,
                &mut record_ptrs,
                &mut arena_ptrs,
            );
        }
        RetainedTopologyStats {
            cached_states: self.len(),
            logical_records,
            unique_records: record_ptrs.len(),
            unique_arenas: arena_ptrs.len(),
        }
    }
}

type CurrentIndex = (usize, usize);

enum StartSource<'b> {
    Cursor(Box<WorkingState>),
    Snapshot(Box<SharedState>),
    ParentHint(&'b ResolvedState),
    Root(Option<CurrentIndex>),
}

/// A document-borrowing session for resolving stored evaluation states
/// (§5.4, §5.5).
///
/// Built by [`CadIr::evaluation_resolver`], a session indexes
/// `CadIr.design.evaluations` once (preserving first-match semantics for
/// duplicate ids), caches checked ancestry and errors, shares structural
/// topology arenas across cached snapshots, and bounds retained topology state
/// count.
#[derive(Debug)]
pub struct EvaluationResolver<'a> {
    ir: &'a CadIr,
    chains: StateChains<'a, CurrentIndex>,
    scope_by_id: HashMap<&'a str, usize, FastBuildHasher>,
    cache: StateCache,
    extent_errors: HashMap<(usize, usize), EditError, FastBuildHasher>,
    body_owners: Option<HashMap<&'a BodyId, &'a ProductDefinitionId, FastBuildHasher>>,
    occurrence_owners: Option<HashMap<&'a OccurrenceId, &'a ProductDefinitionId, FastBuildHasher>>,
    spanned_defs: HashMap<&'a str, BTreeSet<&'a str>, FastBuildHasher>,
    spanned_occurrences: HashMap<&'a str, Vec<&'a OccurrenceId>, FastBuildHasher>,
    stats: ResolverStats,
}

impl<'a> EvaluationResolver<'a> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        let mut hashed = ir.design.evaluations.len();
        bump_count(&mut hashed, ir.design.scopes.len());
        let mut scope_by_id =
            HashMap::with_capacity_and_hasher(ir.design.scopes.len(), FastBuildHasher::default());
        for (index, scope) in ir.design.scopes.iter().enumerate() {
            scope_by_id
                .entry(scope.definition.as_str())
                .or_insert(index);
        }
        let current = ir
            .design
            .scopes
            .iter()
            .enumerate()
            .filter(|(index, scope)| scope_by_id[scope.definition.as_str()] == *index)
            .flat_map(|(scope_idx, scope)| {
                scope
                    .current
                    .iter()
                    .enumerate()
                    .map(move |(current_idx, current)| {
                        (&scope.definition, &current.at, (scope_idx, current_idx))
                    })
            });
        Self {
            ir,
            chains: StateChains::new(&ir.design.evaluations, current),
            scope_by_id,
            cache: StateCache::new(DEFAULT_MAX_CACHED_STATES),
            extent_errors: HashMap::with_hasher(FastBuildHasher::default()),
            body_owners: None,
            occurrence_owners: None,
            spanned_defs: HashMap::with_hasher(FastBuildHasher::default()),
            spanned_occurrences: HashMap::with_hasher(FastBuildHasher::default()),
            stats: ResolverStats {
                hashed_identities: hashed,
                ..ResolverStats::default()
            },
        }
    }

    /// Sets the maximum number of resolved topology snapshots retained in the
    /// session cache (`0` disables intermediate state retention).
    #[must_use]
    pub fn with_max_cached_states(mut self, max_cached_states: usize) -> Self {
        self.set_max_cached_states(max_cached_states);
        self
    }

    /// Updates the maximum number of resolved topology snapshots retained in
    /// the session cache, evicting excess entries immediately.
    pub fn set_max_cached_states(&mut self, max_cached_states: usize) {
        self.cache.set_max_states(max_cached_states);
    }

    /// Maximum number of resolved topology snapshots the session retains.
    #[must_use]
    pub const fn max_cached_states(&self) -> usize {
        self.cache.max_states
    }

    /// Number of resolved topology snapshots currently retained by the session.
    #[must_use]
    pub fn cached_state_count(&self) -> usize {
        self.cache.len()
    }

    /// Drops all retained topology snapshots while preserving the evaluation
    /// lookup index and verified chain metadata.
    pub fn clear_state_cache(&mut self) {
        self.cache.clear();
    }

    /// Evicts the cached state snapshot for `id`, returning whether one was
    /// retained.
    pub fn evict_state(&mut self, id: &EvaluationId) -> bool {
        let Some(idx) = self.chains.index(id.as_str()) else {
            return false;
        };
        self.cache.evict(StateKey::Evaluation(idx))
    }

    /// Returns algorithmic counters accumulated by this session.
    #[must_use]
    pub const fn stats(&self) -> &ResolverStats {
        &self.stats
    }

    /// Resets the session's algorithmic counters to zero without clearing
    /// caches.
    pub fn reset_stats(&mut self) {
        self.stats = ResolverStats::default();
    }

    /// Returns retained topology memory metrics for the session cache.
    #[must_use]
    pub fn retained_topology_stats(&self) -> RetainedTopologyStats {
        self.cache.retained_stats()
    }

    /// Resolves the extent of `scope`'s current state at `at` (§5.5), reusing
    /// session caches.
    ///
    /// # Errors
    ///
    /// Returns [`StateResolutionError`] when the current state is absent or the
    /// compositor cannot read a record.
    pub fn resolve_current(
        &mut self,
        scope: &ProductDefinitionId,
        at: &Position,
    ) -> Result<ResolvedState, StateResolutionError> {
        let Some((scope_idx, current_idx)) = self.find_current_state(scope, at) else {
            return Err(StateResolutionError::MissingCurrentState {
                scope: scope.clone(),
                at: at.clone(),
            });
        };
        let key = StateKey::Current {
            scope_idx,
            current_idx,
        };
        let state =
            if let Some(cursor) = self.cache.cursor.as_ref().filter(|entry| entry.key == key) {
                bump_count(&mut self.stats.cache_hits, 1_usize);
                cursor.working.shared.to_state()
            } else if let Some((shared, _)) = self.cache.take_snapshot(key) {
                bump_count(&mut self.stats.cache_hits, 1_usize);
                let state = shared.to_state();
                self.cache
                    .set_cursor(key, 0, WorkingState::from_shared(shared));
                state
            } else {
                let shared = self.load_current_extent(scope_idx, current_idx)?;
                if self.cache.max_states >= 1 {
                    let state = shared.to_state();
                    self.cache
                        .set_cursor(key, 0, WorkingState::from_shared(shared));
                    state
                } else {
                    shared.into_state()
                }
            };
        let canonical_scope = &self.ir.design.scopes[scope_idx].definition;
        Ok(self.finish_resolved_state(canonical_scope, state))
    }

    /// Resolves an evaluation's stored state under
    /// [`ResourceLimits::max_state_chain_depth`] (§5.4).
    ///
    /// # Errors
    ///
    /// Returns [`StateResolutionError`] for an absent evaluation or current
    /// base, content absent from any link, a cycle, a chain past the ceiling, or
    /// a record the compositor cannot read.
    pub fn resolve(
        &mut self,
        id: &EvaluationId,
        limits: &ResourceLimits,
    ) -> Result<ResolvedState, StateResolutionError> {
        self.resolve_internal(id, None, limits)
    }

    /// The state that [`CadIr::usable_state_at`] gives, reusing session caches.
    ///
    /// # Errors
    ///
    /// As [`CadIr::usable_state_at`].
    pub fn usable_state_at<'p>(
        &mut self,
        scope: &ProductDefinitionId,
        configuration: Option<&ConfigurationId>,
        positions: impl IntoIterator<Item = &'p Position>,
        limits: &ResourceLimits,
    ) -> Result<Option<(&'a Evaluation, ResolvedState)>, ResourceLimit> {
        let refused = |error: StateResolutionError| error.resource_limit().map_or(Ok(()), Err);
        let design = &self.ir.design;
        let holds = |evaluation: &Evaluation| {
            evaluation.scope == *scope
                && evaluation.configuration.as_ref() == configuration
                && evaluation.status == EvaluationStatus::Current
        };
        for position in positions {
            let Some(index) = design.evaluations.iter().position(|evaluation| {
                matches!(&evaluation.of, Evaluated::State(at) if at == position)
                    && holds(evaluation)
            }) else {
                continue;
            };
            let chain = match self.chains.chain(index, limits) {
                Ok(chain) => chain,
                Err(error) => {
                    refused(error)?;
                    continue;
                }
            };
            let current = chain.root.is_none_or(|(scope_idx, current_idx)| {
                design.scopes[scope_idx].current[current_idx].status == EvaluationStatus::Current
                    && design.scopes.iter().any(|held| {
                        held.definition == *scope
                            && held.active_configuration.as_ref() == configuration
                    })
            });
            if !current || !chain.evaluations.iter().copied().all(holds) {
                continue;
            }
            let evaluation = &design.evaluations[index];
            match self.resolve(&evaluation.id, limits) {
                Ok(state) => return Ok(Some((evaluation, state))),
                Err(error) => refused(error)?,
            }
        }
        Ok(None)
    }

    /// Resolves each evaluation for which `wanted` holds, once and after its
    /// base, and gives each result to `visit` with the evaluation's place in
    /// `design.evaluations`.
    ///
    /// A state resolved after its base costs its own delta. In another order
    /// a chain longer than the session cache is replayed.
    pub fn resolve_each(
        &mut self,
        limits: &ResourceLimits,
        wanted: impl Fn(&Evaluation) -> bool,
        mut visit: impl FnMut(usize, Result<ResolvedState, StateResolutionError>),
    ) {
        let ir = self.ir;
        let evaluations = &ir.design.evaluations;
        let mut reached = vec![false; evaluations.len()];
        let mut chain = Vec::new();
        for (start, evaluation) in evaluations.iter().enumerate() {
            let mut next = wanted(evaluation).then_some(start);
            while let Some(index) = next.filter(|&index| !reached[index]) {
                reached[index] = true;
                chain.push(index);
                next = self.chains.walk(index).base;
            }
            while let Some(index) = chain.pop() {
                if wanted(&evaluations[index]) {
                    visit(index, self.resolve(&evaluations[index].id, limits));
                }
            }
        }
    }

    pub(in crate::queries) fn state(
        &mut self,
        id: &EvaluationId,
        limits: &ResourceLimits,
    ) -> Result<State, StateResolutionError> {
        Ok(self.stored_state(id, None, limits)?.1)
    }

    /// Resolves `id` under `limits`, reusing `parent` (previously resolved for
    /// `parent_id`) when `parent_id` lies on `id`'s checked ancestry chain and
    /// no closer state is already cached.
    ///
    /// # Errors
    ///
    /// Same as [`EvaluationResolver::resolve`].
    pub fn resolve_with_parent(
        &mut self,
        parent_id: &EvaluationId,
        parent: &ResolvedState,
        id: &EvaluationId,
        limits: &ResourceLimits,
    ) -> Result<ResolvedState, StateResolutionError> {
        self.resolve_internal(id, Some((parent_id, parent)), limits)
    }

    fn resolve_internal(
        &mut self,
        id: &EvaluationId,
        parent_hint: Option<(&EvaluationId, &ResolvedState)>,
        limits: &ResourceLimits,
    ) -> Result<ResolvedState, StateResolutionError> {
        let (index, state) = self.stored_state(id, parent_hint, limits)?;
        let scope = &self.ir.design.evaluations[index].scope;
        Ok(self.finish_resolved_state(scope, state))
    }

    fn stored_state(
        &mut self,
        id: &EvaluationId,
        parent_hint: Option<(&EvaluationId, &ResolvedState)>,
        limits: &ResourceLimits,
    ) -> Result<(usize, State), StateResolutionError> {
        bump_count(&mut self.stats.evaluation_lookups, 1_usize);
        bump_count(&mut self.stats.hashed_identities, 1_usize);
        let Some(target_idx) = self.chains.index(id.as_str()) else {
            return Err(StateResolutionError::MissingEvaluation(id.clone()));
        };
        let chain = self.chains.root(target_idx, limits);
        let followed = self.chains.take_followed();
        bump_count(&mut self.stats.traversed_links, followed);
        bump_count(&mut self.stats.evaluation_lookups, followed);
        bump_count(&mut self.stats.hashed_identities, followed);
        let (target_depth, root) = chain?;

        let target_key = StateKey::Evaluation(target_idx);
        if let Some(cursor) = self
            .cache
            .cursor
            .as_ref()
            .filter(|entry| entry.key == target_key)
        {
            bump_count(&mut self.stats.cache_hits, 1_usize);
            return Ok((target_idx, cursor.working.shared.to_state()));
        }
        if let Some((shared, depth)) = self.cache.take_snapshot(target_key) {
            bump_count(&mut self.stats.cache_hits, 1_usize);
            let state = shared.to_state();
            self.cache
                .set_cursor(target_key, depth, WorkingState::from_shared(shared));
            return Ok((target_idx, state));
        }

        let parent_hint_match = parent_hint.and_then(|(pid, parent_state)| {
            bump_count(&mut self.stats.evaluation_lookups, 1_usize);
            bump_count(&mut self.stats.hashed_identities, 1_usize);
            self.chains
                .index(pid.as_str())
                .map(|idx| (idx, parent_state))
        });

        let mut suffix: Vec<(usize, u64)> = Vec::new();
        let mut cur = Some(target_idx);
        let source = loop {
            let Some(idx) = cur else {
                break StartSource::Root(root);
            };
            if let Some((hint_idx, parent_state)) = parent_hint_match {
                if hint_idx == idx {
                    break StartSource::ParentHint(parent_state);
                }
            }
            let key = StateKey::Evaluation(idx);
            if self.cache.has_cursor(&key) {
                if let Some(working) = self.cache.take_cursor_and_snapshot_parent() {
                    break StartSource::Cursor(Box::new(working));
                }
            }
            if let Some(shared) = self.cache.touch_and_clone_snapshot(key) {
                break StartSource::Snapshot(Box::new(shared));
            }
            let chain = self.chains.walk(idx);
            suffix.push((idx, chain.depth));
            if chain.base.is_some() {
                bump_count(&mut self.stats.traversed_links, 1_usize);
            }
            cur = chain.base;
        };

        if let (StartSource::ParentHint(parent), [(eval_idx, _)], 0) =
            (&source, suffix.as_slice(), self.cache.max_states)
        {
            let evaluation = &self.ir.design.evaluations[*eval_idx];
            let Some(content) = &evaluation.content else {
                return Err(StateResolutionError::MissingContent(evaluation.id.clone()));
            };
            let state = composed_state(parent, &content.delta, &mut self.stats);
            return Ok((target_idx, state));
        }

        let mut working = match source {
            StartSource::Cursor(working) => *working,
            StartSource::Snapshot(shared) => {
                self.cache.flush_cursor();
                WorkingState::from_shared(*shared)
            }
            StartSource::ParentHint(parent_state) => {
                self.cache.flush_cursor();
                WorkingState::from_shared(SharedState::from_state_ref(parent_state))
            }
            StartSource::Root(None) => {
                self.cache.flush_cursor();
                WorkingState::default()
            }
            StartSource::Root(Some((scope_idx, current_idx))) => {
                let current_key = StateKey::Current {
                    scope_idx,
                    current_idx,
                };
                if self.cache.has_cursor(&current_key) {
                    if let Some(working) = self.cache.take_cursor_and_snapshot_parent() {
                        bump_count(&mut self.stats.cache_hits, 1_usize);
                        working
                    } else {
                        self.cache.flush_cursor();
                        let shared = self.load_current_extent(scope_idx, current_idx)?;
                        if self.cache.max_states >= 2 {
                            self.cache.insert_snapshot(current_key, shared.clone(), 0);
                        }
                        WorkingState::from_shared(shared)
                    }
                } else if let Some(shared) = self.cache.touch_and_clone_snapshot(current_key) {
                    bump_count(&mut self.stats.cache_hits, 1_usize);
                    self.cache.flush_cursor();
                    WorkingState::from_shared(shared)
                } else {
                    self.cache.flush_cursor();
                    let shared = self.load_current_extent(scope_idx, current_idx)?;
                    if self.cache.max_states >= 2 {
                        self.cache.insert_snapshot(current_key, shared.clone(), 0);
                    }
                    WorkingState::from_shared(shared)
                }
            }
        };

        let total = suffix.len();
        let (recent_window, ckpt_budget) = self.cache.budgets();
        let mut shift = 0_u32;
        let mut recent_start = 0_usize;
        if let Some(uncovered) = total
            .checked_sub(1_usize)
            .and_then(|n| n.checked_sub(recent_window))
            .filter(|&u| u > 0)
        {
            if ckpt_budget > 0 {
                while (uncovered >> shift) > ckpt_budget && shift < 63 {
                    if let Some(next_shift) = shift.checked_add(1_u32) {
                        shift = next_shift;
                    }
                }
            }
            recent_start = uncovered;
        }

        for (step_idx, &(eval_idx, eval_depth)) in suffix.iter().rev().enumerate() {
            let evaluation = &self.ir.design.evaluations[eval_idx];
            let Some(content) = &evaluation.content else {
                return Err(StateResolutionError::MissingContent(evaluation.id.clone()));
            };
            working.apply(&content.delta, &mut self.stats);
            if step_idx
                .checked_add(1_usize)
                .is_some_and(|next| next < total)
                && self.cache.max_states >= 2
            {
                let keep_recent = step_idx >= recent_start;
                let keep_ckpt = ckpt_budget > 0 && eval_depth.trailing_zeros() >= shift;
                if keep_recent || keep_ckpt {
                    self.cache.insert_snapshot(
                        StateKey::Evaluation(eval_idx),
                        working.shared.clone(),
                        eval_depth,
                    );
                }
            }
        }

        let state = if self.cache.max_states >= 1 {
            let returned = working.shared.to_state();
            self.cache.set_cursor(target_key, target_depth, working);
            returned
        } else {
            working.shared.into_state()
        };
        Ok((target_idx, state))
    }

    fn find_current_state(
        &self,
        scope: &ProductDefinitionId,
        at: &Position,
    ) -> Option<(usize, usize)> {
        let &scope_idx = self.scope_by_id.get(scope.as_str())?;
        let current_idx = self.ir.design.scopes[scope_idx]
            .current
            .iter()
            .position(|current| &current.at == at)?;
        Some((scope_idx, current_idx))
    }

    fn load_current_extent(
        &mut self,
        scope_idx: usize,
        current_idx: usize,
    ) -> Result<SharedState, StateResolutionError> {
        if let Some(err) = self.extent_errors.get(&(scope_idx, current_idx)) {
            return Err(StateResolutionError::Composition(err.clone()));
        }
        bump_count(&mut self.stats.extent_computations, 1_usize);
        let scope = &self.ir.design.scopes[scope_idx].definition;
        let current = &self.ir.design.scopes[scope_idx].current[current_idx];
        if current.bodies.is_empty() {
            return Ok(SharedState {
                poses: Arc::new(current.poses.clone()),
                ..SharedState::default()
            });
        }
        self.ensure_body_owners();
        self.ensure_spanned_for(scope);
        let body_owners = self.body_owners.as_ref();
        let extent =
            self.ir
                .extent_with(scope, current, &self.spanned_defs[scope.as_str()], |body| {
                    body_owners?.get(body).copied()
                });
        let extent = extent.map_err(|error| {
            self.extent_errors
                .insert((scope_idx, current_idx), error.clone());
            StateResolutionError::Composition(error)
        })?;
        bump_count(&mut self.stats.hashed_identities, extent.hashed);
        Ok(SharedState {
            records: match extent.records {
                Cow::Borrowed(records) => SharedTopology::from_topology_ref(records),
                Cow::Owned(records) => SharedTopology::from_topology(records),
            },
            ..SharedState::from_state(extent.state)
        })
    }

    fn ensure_body_owners(
        &mut self,
    ) -> &HashMap<&'a BodyId, &'a ProductDefinitionId, FastBuildHasher> {
        let ir = self.ir;
        let hashed = &mut self.stats.hashed_identities;
        self.body_owners
            .get_or_insert_with(|| first_owners(ir, hashed, |definition| &definition.bodies))
    }

    fn ensure_occurrence_owners(
        &mut self,
    ) -> &HashMap<&'a OccurrenceId, &'a ProductDefinitionId, FastBuildHasher> {
        let ir = self.ir;
        let hashed = &mut self.stats.hashed_identities;
        self.occurrence_owners
            .get_or_insert_with(|| first_owners(ir, hashed, |definition| &definition.occurrences))
    }

    fn ensure_spanned_for(&mut self, scope: &'a ProductDefinitionId) {
        let key = scope.as_str();
        if self.spanned_defs.contains_key(key) {
            return;
        }
        let spanned = self.ir.spanned_definitions(scope);
        let occurrences = self
            .ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| spanned.contains(definition.id.as_str()))
            .flat_map(|definition| definition.occurrences.iter())
            .collect();
        self.spanned_defs.insert(key, spanned);
        self.spanned_occurrences.insert(key, occurrences);
    }

    fn finish_resolved_state(
        &mut self,
        scope: &'a ProductDefinitionId,
        mut state: State,
    ) -> ResolvedState {
        let records = std::mem::take(&mut state.records);
        if !records.bodies.is_empty() {
            self.ensure_body_owners();
        }
        self.ensure_spanned_for(scope);
        let has_spanned_occurrences = !self.spanned_occurrences[scope.as_str()].is_empty();
        if has_spanned_occurrences || !state.members.is_empty() {
            self.ensure_occurrence_owners();
        }
        let spanned_occurrences = &self.spanned_occurrences[scope.as_str()];
        let body_owners = self.body_owners.as_ref();
        let occurrence_owners = self.occurrence_owners.as_ref();
        let hashed_body_lookups = std::cell::Cell::new(0_usize);
        let hashed_occ_lookups = std::cell::Cell::new(0_usize);
        let resolved = ResolvedState::new_with(
            Cow::Owned(records),
            state,
            scope,
            spanned_occurrences,
            |body| {
                body_owners.and_then(|map| {
                    bump_cell(&hashed_body_lookups);
                    map.get(body).copied()
                })
            },
            |occurrence| {
                occurrence_owners.and_then(|map| {
                    bump_cell(&hashed_occ_lookups);
                    map.get(occurrence).copied()
                })
            },
        );
        bump_count(&mut self.stats.hashed_identities, hashed_body_lookups.get());
        bump_count(&mut self.stats.hashed_identities, hashed_occ_lookups.get());
        resolved
    }
}

#[cfg(test)]
mod tests;

fn first_owners<'a, K: Eq + std::hash::Hash>(
    ir: &'a CadIr,
    hashed: &mut usize,
    members: impl Fn(&'a ProductDefinition) -> &'a [K],
) -> HashMap<&'a K, &'a ProductDefinitionId, FastBuildHasher> {
    let mut owners = HashMap::with_hasher(FastBuildHasher::default());
    for definition in &ir.model.product_definitions {
        for member in members(definition) {
            bump_count(hashed, 1_usize);
            owners.entry(member).or_insert(&definition.id);
        }
    }
    owners
}
