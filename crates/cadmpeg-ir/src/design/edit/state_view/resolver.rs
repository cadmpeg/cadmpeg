// SPDX-License-Identifier: Apache-2.0
//! Document-borrowing evaluation-state resolver session with indexed lookup,
//! memoized chain validation, structural sharing, and bounded state caching.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use cadmpeg_core::decode::{u64_from_index, ResourceLimits};

use super::super::states::{apply_map, reach_counted, record_ref_id, State};
use super::super::EditError;
use super::{ResolvedState, StateResolutionError};
use crate::design::evaluation::{StateBase, StateDelta};
use crate::design::ids::EvaluationId;
use crate::design::names::NameEntry;
use crate::design::refs::{EntityRef, Position};
use crate::design::selection::OccurrencePath;
use crate::document::Topology;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::index::identities::FastBuildHasher;
use crate::products::ProductDefinition;
use crate::schema::ArenaRecord;
use crate::topology_arenas;
use crate::transform::Transform;
use crate::CadIr;

/// Default maximum number of resolved topology snapshots (including the active
/// working cursor) retained by [`EvaluationResolver`].
const DEFAULT_MAX_CACHED_STATES: usize = 64;

/// Maximum record count in an arena for which a single-record upsert uses a
/// linear scan instead of building a hash index.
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

fn drop_contains(
    id: &str,
    drop_ids: &[&str],
    drop_set: Option<&HashSet<&str, FastBuildHasher>>,
    hashed: &mut usize,
) -> bool {
    if let Some(set) = drop_set {
        *hashed += 1;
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
            *hashed += 1;
            if let Some(slot) = idx_map.remove(drop_ids[0]) {
                Arc::make_mut(&mut arena.0).remove(slot);
                for index_slot in idx_map.values_mut() {
                    if *index_slot > slot {
                        *index_slot -= 1;
                    }
                }
            }
            return;
        }
        let mut any_match = false;
        for &id in drop_ids {
            *hashed += 1;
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
                *hashed += 1;
                idx_map.insert(Arc::from(record.record_identity()), 0);
            }
            return;
        }
        let mut vec = Vec::with_capacity(incoming.len());
        let mut at = HashMap::with_capacity_and_hasher(incoming.len(), FastBuildHasher::default());
        for record in incoming {
            let id = record.record_identity();
            *hashed += 1;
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
        let mut map = HashMap::with_capacity_and_hasher(
            arena.0.len() + incoming.len(),
            FastBuildHasher::default(),
        );
        for (slot, existing) in arena.0.iter().enumerate() {
            *hashed += 1;
            map.insert(Arc::from(existing.record_identity()), slot);
        }
        map
    });
    for record in incoming {
        let id = record.record_identity();
        *hashed += 1;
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

            fn select_where(topology: &Topology, mut keep: impl FnMut(&str) -> bool) -> Self {
                let mut selected = Self::default();
                $(
                    let filtered: Vec<_> = topology.$field
                        .iter()
                        .filter(|record| keep(record.record_identity()))
                        .cloned()
                        .collect();
                    selected.$field = SharedArena::from_vec(filtered);
                )*
                selected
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
                    *logical_records += self.$field.0.len();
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
        stats.applied_deltas += 1;
        if !delta.removed.is_empty() {
            let drop_ids: Vec<&str> = delta.removed.iter().map(record_ref_id).collect();
            let drop_set = (drop_ids.len() > 2).then(|| {
                let mut set =
                    HashSet::with_capacity_and_hasher(drop_ids.len(), FastBuildHasher::default());
                for &id in &drop_ids {
                    stats.hashed_identities += 1;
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

/// `state` with `deltas` applied in order. The arenas keep their identity
/// indexes from one delta to the next.
pub(in crate::design::edit) fn apply_chain<'d>(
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
        self.tick += 1;
        self.tick
    }

    fn budgets(&self) -> (usize, usize) {
        let Some(snapshot_budget) = self.max_states.checked_sub(1) else {
            return (0, 0);
        };
        if snapshot_budget == 0 {
            return (0, 0);
        }
        let recent_window = (snapshot_budget / 2).max(1);
        let ckpt_budget = snapshot_budget - recent_window;
        (recent_window, ckpt_budget)
    }

    fn len(&self) -> usize {
        usize::from(self.cursor.is_some()) + self.recent.len() + self.ckpts.len()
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

#[derive(Debug, Clone, PartialEq)]
enum ChainRoot {
    Empty,
    Current {
        scope_idx: usize,
        current_idx: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum ChainOutcome {
    Ready {
        depth: u64,
        root: ChainRoot,
        parent: Option<usize>,
    },
    MissingEvaluation {
        depth: u64,
        missing: EvaluationId,
    },
    MissingContent {
        depth: u64,
        missing: EvaluationId,
    },
    MissingCurrentState {
        depth: u64,
        scope: ProductDefinitionId,
        at: Position,
    },
    Cycle {
        depth: u64,
        cycle: EvaluationId,
    },
}

#[derive(Debug, Clone)]
enum MetaSlot {
    Unvisited,
    Visiting(usize),
    Done(ChainOutcome),
}

enum TailError {
    Evaluation(EvaluationId),
    Content(EvaluationId),
    CurrentState {
        scope: ProductDefinitionId,
        at: Position,
    },
}

enum Propagate {
    Root(ChainRoot),
    TailError(TailError),
    Cycle(usize),
    FromDone(ChainOutcome),
}

enum StartSource<'b> {
    Cursor(Box<WorkingState>),
    Snapshot(Box<SharedState>),
    ParentHint(&'b ResolvedState),
    Root(ChainRoot),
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
    eval_by_id: HashMap<&'a str, usize, FastBuildHasher>,
    scope_by_id: HashMap<&'a str, usize, FastBuildHasher>,
    meta: Vec<MetaSlot>,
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
        let mut eval_by_id = HashMap::with_capacity_and_hasher(
            ir.design.evaluations.len(),
            FastBuildHasher::default(),
        );
        let mut hashed = 0_usize;
        for (index, evaluation) in ir.design.evaluations.iter().enumerate() {
            hashed += 1;
            eval_by_id.entry(evaluation.id.as_str()).or_insert(index);
        }
        let mut scope_by_id =
            HashMap::with_capacity_and_hasher(ir.design.scopes.len(), FastBuildHasher::default());
        for (index, scope) in ir.design.scopes.iter().enumerate() {
            hashed += 1;
            scope_by_id
                .entry(scope.definition.as_str())
                .or_insert(index);
        }
        let meta = (0..ir.design.evaluations.len())
            .map(|_| MetaSlot::Unvisited)
            .collect();
        Self {
            ir,
            eval_by_id,
            scope_by_id,
            meta,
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
        let Some(&idx) = self.eval_by_id.get(id.as_str()) else {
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
                self.stats.cache_hits += 1;
                cursor.working.shared.to_state()
            } else if let Some((shared, _)) = self.cache.take_snapshot(key) {
                self.stats.cache_hits += 1;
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
        self.stats.evaluation_lookups += 1;
        self.stats.hashed_identities += 1;
        let Some(&target_idx) = self.eval_by_id.get(id.as_str()) else {
            return Err(StateResolutionError::MissingEvaluation(id.clone()));
        };
        self.ensure_meta(target_idx);
        let limit = limits.max_state_chain_depth;
        let (target_depth, root) = match &self.meta[target_idx] {
            MetaSlot::Done(ChainOutcome::Ready { depth, root, .. }) => {
                if *depth > limit {
                    return Err(StateResolutionError::ChainDepthExceeded { limit });
                }
                (*depth, root.clone())
            }
            MetaSlot::Done(ChainOutcome::MissingEvaluation { depth, missing }) => {
                return Err(if *depth > limit {
                    StateResolutionError::ChainDepthExceeded { limit }
                } else {
                    StateResolutionError::MissingEvaluation(missing.clone())
                });
            }
            MetaSlot::Done(ChainOutcome::MissingContent { depth, missing }) => {
                return Err(if *depth > limit {
                    StateResolutionError::ChainDepthExceeded { limit }
                } else {
                    StateResolutionError::MissingContent(missing.clone())
                });
            }
            MetaSlot::Done(ChainOutcome::MissingCurrentState { depth, scope, at }) => {
                return Err(if *depth > limit {
                    StateResolutionError::ChainDepthExceeded { limit }
                } else {
                    StateResolutionError::MissingCurrentState {
                        scope: scope.clone(),
                        at: at.clone(),
                    }
                });
            }
            MetaSlot::Done(ChainOutcome::Cycle { depth, cycle }) => {
                return Err(if *depth > limit {
                    StateResolutionError::ChainDepthExceeded { limit }
                } else {
                    StateResolutionError::Cycle(cycle.clone())
                });
            }
            MetaSlot::Unvisited | MetaSlot::Visiting(_) => {
                return Err(StateResolutionError::MissingEvaluation(id.clone()));
            }
        };

        let target_key = StateKey::Evaluation(target_idx);
        if let Some(cursor) = self
            .cache
            .cursor
            .as_ref()
            .filter(|entry| entry.key == target_key)
        {
            self.stats.cache_hits += 1;
            let state = cursor.working.shared.to_state();
            let scope = &self.ir.design.evaluations[target_idx].scope;
            return Ok(self.finish_resolved_state(scope, state));
        }
        if let Some((shared, depth)) = self.cache.take_snapshot(target_key) {
            self.stats.cache_hits += 1;
            let state = shared.to_state();
            self.cache
                .set_cursor(target_key, depth, WorkingState::from_shared(shared));
            let scope = &self.ir.design.evaluations[target_idx].scope;
            return Ok(self.finish_resolved_state(scope, state));
        }

        let parent_hint_match = parent_hint.and_then(|(pid, parent_state)| {
            self.stats.evaluation_lookups += 1;
            self.stats.hashed_identities += 1;
            self.eval_by_id
                .get(pid.as_str())
                .copied()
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
            let (depth, parent) = match &self.meta[idx] {
                MetaSlot::Done(ChainOutcome::Ready { depth, parent, .. }) => (*depth, *parent),
                _ => return Err(StateResolutionError::MissingEvaluation(id.clone())),
            };
            suffix.push((idx, depth));
            if parent.is_some() {
                self.stats.traversed_links += 1;
            }
            cur = parent;
        };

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
            StartSource::Root(ChainRoot::Empty) => {
                self.cache.flush_cursor();
                WorkingState::default()
            }
            StartSource::Root(ChainRoot::Current {
                scope_idx,
                current_idx,
            }) => {
                let current_key = StateKey::Current {
                    scope_idx,
                    current_idx,
                };
                if self.cache.has_cursor(&current_key) {
                    if let Some(working) = self.cache.take_cursor_and_snapshot_parent() {
                        self.stats.cache_hits += 1;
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
                    self.stats.cache_hits += 1;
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
        let recent_start = if total > 1 + recent_window {
            let uncovered = total - 1 - recent_window;
            if ckpt_budget > 0 {
                while (uncovered >> shift) > ckpt_budget && shift < 63 {
                    shift += 1;
                }
            }
            uncovered
        } else {
            0
        };

        for (step_idx, &(eval_idx, eval_depth)) in suffix.iter().rev().enumerate() {
            let evaluation = &self.ir.design.evaluations[eval_idx];
            let Some(content) = &evaluation.content else {
                return Err(StateResolutionError::MissingContent(evaluation.id.clone()));
            };
            working.apply(&content.delta, &mut self.stats);
            if step_idx + 1 < total && self.cache.max_states >= 2 {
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
        let scope = &self.ir.design.evaluations[target_idx].scope;
        Ok(self.finish_resolved_state(scope, state))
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

    fn ensure_meta(&mut self, start_idx: usize) {
        if matches!(self.meta[start_idx], MetaSlot::Done(_)) {
            return;
        }
        let mut path: Vec<usize> = Vec::new();
        let mut cur = start_idx;
        let outcome = loop {
            match &self.meta[cur] {
                MetaSlot::Done(done) => break Propagate::FromDone(done.clone()),
                MetaSlot::Visiting(cycle_pos) => break Propagate::Cycle(*cycle_pos),
                MetaSlot::Unvisited => {}
            }
            if cur != start_idx {
                self.stats.evaluation_lookups += 1;
            }
            let evaluation = &self.ir.design.evaluations[cur];
            let Some(content) = &evaluation.content else {
                let missing = evaluation.id.clone();
                self.meta[cur] = MetaSlot::Done(ChainOutcome::MissingContent {
                    depth: 0,
                    missing: missing.clone(),
                });
                break Propagate::TailError(TailError::Content(missing));
            };
            let pos = path.len();
            self.meta[cur] = MetaSlot::Visiting(pos);
            path.push(cur);
            match &content.base {
                StateBase::Empty => break Propagate::Root(ChainRoot::Empty),
                StateBase::Current(at) => {
                    if let Some((scope_idx, current_idx)) =
                        self.find_current_state(&evaluation.scope, at)
                    {
                        break Propagate::Root(ChainRoot::Current {
                            scope_idx,
                            current_idx,
                        });
                    }
                    break Propagate::TailError(TailError::CurrentState {
                        scope: evaluation.scope.clone(),
                        at: at.clone(),
                    });
                }
                StateBase::Evaluation(base) => {
                    self.stats.traversed_links += 1;
                    self.stats.evaluation_lookups += 1;
                    self.stats.hashed_identities += 1;
                    if let Some(&base_idx) = self.eval_by_id.get(base.as_str()) {
                        cur = base_idx;
                    } else {
                        break Propagate::TailError(TailError::Evaluation(base.clone()));
                    }
                }
            }
        };

        let n = path.len();
        match outcome {
            Propagate::Root(root) => {
                for (i, &idx) in path.iter().enumerate() {
                    let depth = u64_from_index(n - i);
                    let parent = path.get(i + 1).copied();
                    self.meta[idx] = MetaSlot::Done(ChainOutcome::Ready {
                        depth,
                        root: root.clone(),
                        parent,
                    });
                }
            }
            Propagate::TailError(err) => {
                for (i, &idx) in path.iter().enumerate() {
                    let depth = u64_from_index(n - i);
                    self.meta[idx] = MetaSlot::Done(match &err {
                        TailError::Evaluation(missing) => ChainOutcome::MissingEvaluation {
                            depth,
                            missing: missing.clone(),
                        },
                        TailError::Content(missing) => ChainOutcome::MissingContent {
                            depth,
                            missing: missing.clone(),
                        },
                        TailError::CurrentState { scope, at } => {
                            ChainOutcome::MissingCurrentState {
                                depth,
                                scope: scope.clone(),
                                at: at.clone(),
                            }
                        }
                    });
                }
            }
            Propagate::Cycle(cycle_pos) => {
                let cycle_len = u64_from_index(n - cycle_pos);
                for &idx in &path[cycle_pos..n] {
                    let cycle = self.ir.design.evaluations[idx].id.clone();
                    self.meta[idx] = MetaSlot::Done(ChainOutcome::Cycle {
                        depth: cycle_len,
                        cycle,
                    });
                }
                let entry_id = self.ir.design.evaluations[path[cycle_pos]].id.clone();
                for (i, &idx) in path[..cycle_pos].iter().enumerate() {
                    let depth = u64_from_index(cycle_pos - i) + cycle_len;
                    self.meta[idx] = MetaSlot::Done(ChainOutcome::Cycle {
                        depth,
                        cycle: entry_id.clone(),
                    });
                }
            }
            Propagate::FromDone(done) => {
                for (i, &idx) in path.iter().enumerate() {
                    let dist = u64_from_index(n - i);
                    self.meta[idx] = MetaSlot::Done(match &done {
                        ChainOutcome::Ready { depth, root, .. } => ChainOutcome::Ready {
                            depth: dist + *depth,
                            root: root.clone(),
                            parent: Some(path.get(i + 1).copied().unwrap_or(cur)),
                        },
                        ChainOutcome::MissingEvaluation { depth, missing } => {
                            ChainOutcome::MissingEvaluation {
                                depth: dist + *depth,
                                missing: missing.clone(),
                            }
                        }
                        ChainOutcome::MissingContent { depth, missing } => {
                            ChainOutcome::MissingContent {
                                depth: dist + *depth,
                                missing: missing.clone(),
                            }
                        }
                        ChainOutcome::MissingCurrentState { depth, scope, at } => {
                            ChainOutcome::MissingCurrentState {
                                depth: dist + *depth,
                                scope: scope.clone(),
                                at: at.clone(),
                            }
                        }
                        ChainOutcome::Cycle { depth, cycle } => ChainOutcome::Cycle {
                            depth: dist + *depth,
                            cycle: cycle.clone(),
                        },
                    });
                }
            }
        }
    }

    fn load_current_extent(
        &mut self,
        scope_idx: usize,
        current_idx: usize,
    ) -> Result<SharedState, StateResolutionError> {
        if let Some(err) = self.extent_errors.get(&(scope_idx, current_idx)) {
            return Err(StateResolutionError::Composition(err.clone()));
        }
        self.stats.extent_computations += 1;
        let scope = &self.ir.design.scopes[scope_idx].definition;
        let current = &self.ir.design.scopes[scope_idx].current[current_idx];
        if current.bodies.is_empty() {
            return Ok(SharedState {
                poses: Arc::new(current.poses.clone()),
                ..SharedState::default()
            });
        }
        let (reached, hashed) = match reach_counted(&self.ir.geometry, &current.bodies) {
            Ok(res) => res,
            Err(err) => {
                self.extent_errors
                    .insert((scope_idx, current_idx), err.clone());
                return Err(StateResolutionError::Composition(err));
            }
        };
        self.stats.hashed_identities += hashed;
        let records = SharedTopology::select_where(&self.ir.geometry, |id| {
            self.stats.hashed_identities += 1;
            reached.contains(id)
        });
        let names: BTreeMap<EntityRef, NameEntry> = self
            .ir
            .design
            .names
            .entries()
            .iter()
            .filter(|(entity, _)| {
                self.stats.hashed_identities += 1;
                reached.contains(entity.id())
            })
            .map(|(entity, entry)| (entity.clone(), entry.clone()))
            .collect();
        let mut owners = BTreeMap::new();
        if !current.bodies.is_empty() {
            let mut hashed_owner_lookups = 0_usize;
            {
                let body_owners = self.ensure_body_owners();
                for body in &current.bodies {
                    hashed_owner_lookups += 1;
                    if let Some(&owner) = body_owners.get(body) {
                        if owner != scope {
                            owners.insert(body.clone(), owner.clone());
                        }
                    }
                }
            }
            self.stats.hashed_identities += hashed_owner_lookups;
        }
        let bodies: BTreeSet<&BodyId> = current.bodies.iter().collect();
        self.ensure_spanned_for(scope);
        let spanned = &self.spanned_defs[scope.as_str()];
        let instance_bodies: BTreeMap<OccurrencePath, Vec<BodyId>> = self
            .ir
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
        Ok(SharedState {
            records,
            names: Arc::new(names),
            owners: Arc::new(owners),
            members: Arc::default(),
            instance_bodies: Arc::new(instance_bodies),
            poses: Arc::new(current.poses.clone()),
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
                    hashed_body_lookups.set(hashed_body_lookups.get() + 1);
                    map.get(body).copied()
                })
            },
            |occurrence| {
                occurrence_owners.and_then(|map| {
                    hashed_occ_lookups.set(hashed_occ_lookups.get() + 1);
                    map.get(occurrence).copied()
                })
            },
        );
        self.stats.hashed_identities += hashed_body_lookups.get() + hashed_occ_lookups.get();
        resolved
    }
}

#[cfg(test)]
mod tests;

/// Maps each member to the first definition that lists it, and counts the
/// memberships that were hashed.
fn first_owners<'a, K: Eq + std::hash::Hash>(
    ir: &'a CadIr,
    hashed: &mut usize,
    members: impl Fn(&'a ProductDefinition) -> &'a [K],
) -> HashMap<&'a K, &'a ProductDefinitionId, FastBuildHasher> {
    let mut owners = HashMap::with_hasher(FastBuildHasher::default());
    for definition in &ir.model.product_definitions {
        for member in members(definition) {
            *hashed += 1;
            owners.entry(member).or_insert(&definition.id);
        }
    }
    owners
}
