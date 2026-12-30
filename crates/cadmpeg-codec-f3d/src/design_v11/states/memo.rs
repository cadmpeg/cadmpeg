// SPDX-License-Identifier: Apache-2.0
//! Two-level history walk memoization, `WalkArena` ownership, deferred scope
//! projections, and pre-captured `ReplayReceipt` spilling for owning scopes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use cadmpeg_asm::history::{MemoryLedger, MemoryReservation};
use cadmpeg_core::decode::{u64_from_index, DecodeCheckpoint, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::{ConfigurationId, EvaluationId, FeatureId};
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated};
use cadmpeg_ir::ids::{BodyId, Identity, ProductDefinitionId, UnknownId};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology_arenas;

use super::consumed::RankedWant;
use super::steps::{
    Change, CompactChange, CompactChangeDelta, CompactSteps, CompactTopologyEdits, RowEdit, Source,
    Target,
};
use super::{
    attach_bound, rewrite_unknown_references, sort, PoseGap, PreparedScope,
    PreparedScopeProjection, ScopeCurrentIndex, Walk,
};
use crate::design_v11::output_states;
use crate::design_v11::stored::consumed as stored_consumed;
use crate::geometry_admission::Note;
use crate::history::stored_states;
use crate::loss::F3dLossCode;

// resource-cap: MAX_MEMO_BYTES = N
pub(crate) const MAX_MEMO_BYTES: usize = 512 << 20;

// resource-cap: MAX_MANDATORY_CANDIDATE_BYTES = N
pub(crate) const MAX_MANDATORY_CANDIDATE_BYTES: usize = 768 << 20;

/// Headroom reserved under `ExecutionAuthority::GlobalCoordinator` before
/// speculative multi-history waves so a normal serial replay avoids evicting
/// uncommitted sibling forks.
pub(crate) const COMMIT_REPLAY_HEADROOM: u64 = 16 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WalkId(pub(crate) u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ChangeRef {
    pub(crate) walk: WalkId,
    pub(crate) change: usize,
}

/// Owned value-key capturing every field of `stored_states::HeadBodies`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct HeadBodiesKey {
    pub(crate) prefix: String,
    pub(crate) current: BTreeSet<BodyId>,
    pub(crate) keys: BTreeSet<u64>,
    pub(crate) unnamed: bool,
    pub(crate) unconsumed: BTreeSet<u64>,
    pub(crate) ordinal_keys: bool,
    pub(crate) null_keys: bool,
}

impl HeadBodiesKey {
    pub(crate) fn from_head_bodies(bodies: &stored_states::HeadBodies<'_>) -> Self {
        Self {
            prefix: bodies.prefix.to_owned(),
            current: bodies.current.clone(),
            keys: bodies.keys.clone(),
            unnamed: bodies.unnamed,
            unconsumed: bodies.unconsumed.clone(),
            ordinal_keys: bodies.ordinal_keys,
            null_keys: bodies.null_keys,
        }
    }
}

/// Complete memoization key for one history walk.
///
/// Deliberately omits `items: Vec<usize>` so Pass 2 inserting an owned item at
/// `planned[0]` (shifting unchanged histories' `items` `[0, 1, ...]` -> `[1, 2, ...]`)
/// still hits Pass 1's memoized walk and recomputes `stop` from `stops_at` and
/// `live_items`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct HistoryWalkKey {
    pub(crate) history_index: usize,
    pub(crate) physical_wanted: Vec<RankedWant>,
    pub(crate) effective_targets: Vec<Option<RankedWant>>,
    pub(crate) early_skip: bool,
    pub(crate) head_bodies: HeadBodiesKey,
    pub(crate) unlisted_scope: bool,
}

/// Lossless stored equivalent of `steps::Source`.
#[derive(Clone, Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct StoredSourceMeta {
    pub(crate) projected_ends: usize,
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) notes: Vec<Note>,
    pub(crate) helix_axes_assumed: usize,
}

impl StoredSourceMeta {
    pub(crate) fn from_source(source: Source) -> Self {
        Self {
            projected_ends: source.projected_ends,
            unknowns: source.unknowns,
            notes: source.notes,
            helix_axes_assumed: source.helix_axes_assumed,
        }
    }

    pub(crate) fn into_source(self) -> Source {
        Source {
            projected_ends: self.projected_ends,
            unknowns: self.unknowns,
            notes: self.notes,
            helix_axes_assumed: self.helix_axes_assumed,
        }
    }
}

/// Lossless stored equivalent of `steps::Target`, preserving exact `Option<StoredSourceMeta>`
/// (`None` is distinct from an empty `Some(...)`).
#[derive(Clone, Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct StoredTargetMeta {
    pub(crate) bodies: Vec<BodyId>,
    pub(crate) named: Arc<FastSet<Arc<str>>>,
    pub(crate) source: Option<StoredSourceMeta>,
}

impl StoredTargetMeta {
    pub(crate) fn from_target(target: Target) -> Self {
        Self {
            bodies: target.bodies,
            named: target.named,
            source: target.source.map(StoredSourceMeta::from_source),
        }
    }

    pub(crate) fn into_target(self) -> Target {
        Target {
            bodies: self.bodies,
            named: self.named,
            source: self.source.map(StoredSourceMeta::into_source),
        }
    }
}

pub(crate) enum StoredChange {
    Stepped {
        delta: Option<Arc<CompactChangeDelta>>,
        target: StoredTargetMeta,
    },
    Failed(String),
}

/// Lossless representation of one history walk stored in [`WalkArena`],
/// carrying compact [`RowEdit::Historical`] / [`RowEdit::Current`] deltas.
pub(crate) struct StoredWalkSteps {
    pub(crate) read: stored_states::Read,
    pub(crate) first: StoredTargetMeta,
    pub(crate) unnamed: bool,
    pub(crate) changes: Vec<StoredChange>,
    pub(crate) stops_at: Option<usize>,
    pub(crate) stops_chain: bool,
}

impl StoredWalkSteps {
    pub(super) fn from_compact_walk(read: stored_states::Read, steps: CompactSteps) -> Self {
        let changes = steps
            .changes
            .into_iter()
            .map(|change| match change {
                CompactChange::Stepped(delta, target) => StoredChange::Stepped {
                    delta: (!delta.is_empty()).then(|| Arc::new(*delta)),
                    target: StoredTargetMeta::from_target(target),
                },
                CompactChange::Failed(reason) => StoredChange::Failed(reason),
            })
            .collect();
        Self {
            read,
            first: StoredTargetMeta::from_target(steps.first),
            unnamed: steps.unnamed,
            changes,
            stops_at: steps.stops_at,
            stops_chain: steps.stops_chain,
        }
    }

    #[cfg(test)]
    pub(super) fn from_walk(walk: Walk) -> Self {
        let changes = walk
            .steps
            .changes
            .into_iter()
            .map(|change| match change {
                Change::Stepped(delta, target) => StoredChange::Stepped {
                    delta: (!state_delta_is_empty(&delta))
                        .then(|| Arc::new(CompactChangeDelta::from_state_delta(*delta))),
                    target: StoredTargetMeta::from_target(target),
                },
                Change::Failed(reason) => StoredChange::Failed(reason),
            })
            .collect();
        Self {
            read: walk.read,
            first: StoredTargetMeta::from_target(walk.steps.first),
            unnamed: walk.steps.unnamed,
            changes,
            stops_at: walk.steps.stops_at,
            stops_chain: walk.steps.stops_chain,
        }
    }

    pub(super) fn into_walk(self, global_geometry: &Topology) -> Walk {
        let changes = self
            .changes
            .into_iter()
            .map(|change| match change {
                StoredChange::Stepped { delta, target } => {
                    let delta = delta
                        .map(|arc| match Arc::try_unwrap(arc) {
                            Ok(owned) => owned.into_state_delta(global_geometry),
                            Err(shared) => {
                                let mut out = StateDelta::default();
                                shared.as_ref().clone_into_delta(global_geometry, &mut out);
                                out
                            }
                        })
                        .unwrap_or_default();
                    Change::Stepped(Box::new(delta), target.into_target())
                }
                StoredChange::Failed(reason) => Change::Failed(reason),
            })
            .collect();
        Walk {
            read: self.read,
            steps: super::steps::Steps {
                first: self.first.into_target(),
                changes,
                unnamed: self.unnamed,
                stops_at: self.stops_at,
                #[cfg(test)]
                stops_chain: self.stops_chain,
            },
        }
    }
}

pub(crate) struct StoredWalk {
    pub(crate) outcome: Result<StoredWalkSteps, String>,
    pub(crate) state_work_used: usize,
    pub(crate) rev_work_used: usize,
    pub(crate) trace: DecodeTrace,
    pub(crate) reservation: MemoryReservation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkAccounting {
    AlreadyDebited { state: usize, revision: usize },
    PendingDebit { state: usize, revision: usize },
}

#[cfg(test)]
impl WorkAccounting {
    pub(crate) const fn state_work(self) -> usize {
        match self {
            Self::AlreadyDebited { state, .. } | Self::PendingDebit { state, .. } => state,
        }
    }

    pub(crate) const fn rev_work(self) -> usize {
        match self {
            Self::AlreadyDebited { revision, .. } | Self::PendingDebit { revision, .. } => revision,
        }
    }
}

/// Completed speculative history walk payload.
pub(crate) struct CompletedSpeculativeWalk {
    pub(crate) walk: Result<StoredWalkSteps, String>,
    pub(crate) items: Vec<usize>,
    pub(crate) stop: usize,
    pub(crate) state_work: usize,
    pub(crate) rev_work: usize,
    pub(crate) cancelled: bool,
    pub(crate) reservation: MemoryReservation,
}

/// Returned inside `Some(...)` from history `fork_each_with` closures.
/// `None` is reserved strictly for real resource refusals and exhausted budgets.
pub(crate) enum SpeculativeOutcome {
    Complete(Box<CompletedSpeculativeWalk>),
    ReservationDenied,
}

/// Returned inside `Some(...)` from `.f3z` outer member `fork_each_with` closures.
/// `None` is reserved strictly for real resource refusals.
pub(crate) enum MemberOutcome {
    Complete(Result<Box<PendingScope>, String>),
    ReservationDenied,
}

/// Owns all live [`StoredWalk`] payloads and their [`MemoryReservation`]s.
pub(crate) struct WalkArena {
    slots: Vec<Option<StoredWalk>>,
    mandatory_bytes: usize,
    memo_bytes: usize,
}

impl Default for WalkArena {
    fn default() -> Self {
        Self::new()
    }
}

impl WalkArena {
    pub(crate) fn new() -> Self {
        Self {
            slots: Vec::new(),
            mandatory_bytes: 0,
            memo_bytes: 0,
        }
    }

    pub(crate) fn insert(&mut self, walk: StoredWalk) -> Result<WalkId, CodecError> {
        let idx = self
            .slots
            .iter()
            .position(Option::is_none)
            .unwrap_or(self.slots.len());
        let id = WalkId(u32::try_from(idx).map_err(|_| {
            CodecError::malformed("F3D walk arena exceeded supported WalkId range")
        })?);
        if idx == self.slots.len() {
            self.slots.push(Some(walk));
        } else {
            self.slots[idx] = Some(walk);
        }
        Ok(id)
    }

    pub(crate) fn get(&self, id: WalkId) -> Option<&StoredWalk> {
        let idx = usize::try_from(id.0).ok()?;
        self.slots.get(idx)?.as_ref()
    }

    pub(crate) fn get_mut(&mut self, id: WalkId) -> Option<&mut StoredWalk> {
        let idx = usize::try_from(id.0).ok()?;
        self.slots.get_mut(idx)?.as_mut()
    }

    /// Trims any unused change suffix strictly past `stops_at` and shrinks the
    /// walk's [`MemoryReservation`] accordingly.
    pub(crate) fn trim_past_stops_at(&mut self, id: WalkId) -> bool {
        let Some(keep) = self
            .get(id)
            .and_then(|slot| slot.outcome.as_ref().ok())
            .and_then(|steps| steps.stops_at)
            .and_then(|stop| stop.checked_add(1))
        else {
            return false;
        };
        self.trim_suffix(id, keep)
    }

    /// Trims any unused change suffix strictly past `keep_len` (for scope-level
    /// `BaseChain` stops) and shrinks the walk's [`MemoryReservation`].
    /// Returns `true` if changes were removed.
    pub(crate) fn trim_suffix(&mut self, id: WalkId, keep_len: usize) -> bool {
        let Some(slot) = self.get_mut(id) else {
            return false;
        };
        let Ok(steps) = &mut slot.outcome else {
            return false;
        };
        if steps.changes.len() <= keep_len {
            return false;
        }
        steps.changes.truncate(keep_len);
        steps.changes.shrink_to_fit();
        let new_bytes = estimate_walk_bytes(&slot.outcome, &slot.trace);
        slot.reservation.shrink(new_bytes);
        true
    }

    /// Drops every [`WalkId`] not contained in `rooted` and recomputes
    /// `mandatory_bytes` / `memo_bytes`.
    pub(crate) fn sweep(
        &mut self,
        mandatory_roots: &FastSet<WalkId>,
        memo_roots: &FastSet<WalkId>,
    ) -> usize {
        let mut swept = 0_usize;
        let mut mandatory = 0_usize;
        let mut memo = 0_usize;
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            let Ok(raw) = u32::try_from(idx) else {
                continue;
            };
            let id = WalkId(raw);
            let is_mandatory = mandatory_roots.contains(&id);
            let is_memo = memo_roots.contains(&id);
            if !is_mandatory && !is_memo {
                if slot.take().is_some() {
                    if let Some(next) = swept.checked_add(1) {
                        swept = next;
                    }
                }
                continue;
            }
            if let Some(walk) = slot.as_ref() {
                let bytes = match usize::try_from(walk.reservation.bytes()) {
                    Ok(bytes) => bytes,
                    Err(_) => usize::MAX,
                };
                if is_mandatory {
                    mandatory = match mandatory.checked_add(bytes) {
                        Some(sum) => sum,
                        None => usize::MAX,
                    };
                } else if is_memo {
                    memo = match memo.checked_add(bytes) {
                        Some(sum) => sum,
                        None => usize::MAX,
                    };
                }
            }
        }
        self.mandatory_bytes = mandatory;
        self.memo_bytes = memo;
        swept
    }

    pub(crate) fn clear(&mut self) {
        self.slots.clear();
        self.mandatory_bytes = 0;
        self.memo_bytes = 0;
    }

    pub(crate) fn mandatory_bytes(&self) -> usize {
        self.mandatory_bytes
    }

    #[cfg(test)]
    pub(crate) fn memo_bytes(&self) -> usize {
        self.memo_bytes
    }

    #[cfg(test)]
    pub(crate) fn live_count(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_some()).count()
    }

    pub(crate) fn delta_ref(&self, change: ChangeRef) -> Option<&Arc<CompactChangeDelta>> {
        let walk = self.get(change.walk)?;
        let Ok(steps) = &walk.outcome else {
            return None;
        };
        match steps.changes.get(change.change)? {
            StoredChange::Stepped { delta, .. } => delta.as_ref(),
            StoredChange::Failed(_) => None,
        }
    }

    pub(crate) fn take_walk(&mut self, id: WalkId) -> Option<StoredWalk> {
        let idx = usize::try_from(id.0).ok()?;
        self.slots.get_mut(idx)?.take()
    }

    /// Extracts and removes the `Arc<CompactChangeDelta>` at `change` so
    /// [`DeferredScopeProjection::materialize`] can resolve and sort items in
    /// parallel while keeping unique `Arc::try_unwrap` moves zero-clone.
    pub(crate) fn take_change_delta(
        &mut self,
        change: ChangeRef,
    ) -> Option<Arc<CompactChangeDelta>> {
        let walk = self.get_mut(change.walk)?;
        let Ok(steps) = &mut walk.outcome else {
            return None;
        };
        if let Some(StoredChange::Stepped { delta, .. }) = steps.changes.get_mut(change.change) {
            delta.take()
        } else {
            None
        }
    }
}

#[inline]
fn sub_floor_zero(total: &mut usize, delta: usize) {
    if delta >= *total {
        *total = 0;
        return;
    }
    if let Some(left) = total.checked_sub(delta) {
        *total = left;
    }
}

/// Bounded memo mapping [`HistoryWalkKey`] -> [`WalkId`] in [`WalkArena`].
pub(crate) struct HistoryWalkMemo {
    entries: FastMap<HistoryWalkKey, WalkId>,
    order: VecDeque<HistoryWalkKey>,
    cap_bytes: usize,
    memo_bytes: usize,
    hits: usize,
    misses: usize,
    evictions: usize,
}

impl Default for HistoryWalkMemo {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryWalkMemo {
    pub(crate) fn new() -> Self {
        Self::with_cap(MAX_MEMO_BYTES)
    }

    pub(crate) fn with_cap(cap_bytes: usize) -> Self {
        Self {
            entries: FastMap::default(),
            order: VecDeque::new(),
            cap_bytes,
            memo_bytes: 0,
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    pub(crate) fn contains_key(&self, key: &HistoryWalkKey) -> bool {
        self.entries.contains_key(key)
    }

    pub(crate) fn get(&self, key: &HistoryWalkKey) -> Option<WalkId> {
        self.entries.get(key).copied()
    }

    pub(crate) fn record_hit(&mut self) {
        if let Some(next) = self.hits.checked_add(1) {
            self.hits = next;
        }
    }

    pub(crate) fn record_miss(&mut self) {
        if let Some(next) = self.misses.checked_add(1) {
            self.misses = next;
        }
    }

    #[cfg(test)]
    pub(crate) fn hits(&self) -> usize {
        self.hits
    }

    #[cfg(test)]
    pub(crate) fn evictions(&self) -> usize {
        self.evictions
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn rooted_walks(&self) -> FastSet<WalkId> {
        self.entries.values().copied().collect()
    }

    /// Inserts `key -> walk_id` when `entry_bytes <= cap_bytes`, evicting oldest
    /// entries first to stay within `cap_bytes`. Returns `true` if indexed.
    pub(crate) fn insert(
        &mut self,
        key: HistoryWalkKey,
        walk_id: WalkId,
        arena: &WalkArena,
    ) -> bool {
        let Some(entry_bytes) = arena
            .get(walk_id)
            .and_then(|walk| usize::try_from(walk.reservation.bytes()).ok())
        else {
            return false;
        };
        if entry_bytes > self.cap_bytes {
            return false;
        }
        if self.entries.get(&key) == Some(&walk_id) {
            return true;
        }
        if let Some(existing) = self.entries.remove(&key) {
            let old_bytes = arena
                .get(existing)
                .and_then(|walk| usize::try_from(walk.reservation.bytes()).ok())
                .unwrap_or(0);
            sub_floor_zero(&mut self.memo_bytes, old_bytes);
            self.order.retain(|queued| queued != &key);
        }
        while self
            .memo_bytes
            .checked_add(entry_bytes)
            .is_none_or(|sum| sum > self.cap_bytes)
        {
            let Some(evicted_key) = self.order.pop_front() else {
                break;
            };
            if let Some(evicted_id) = self.entries.remove(&evicted_key) {
                let evicted_bytes = arena
                    .get(evicted_id)
                    .and_then(|walk| usize::try_from(walk.reservation.bytes()).ok())
                    .unwrap_or(0);
                sub_floor_zero(&mut self.memo_bytes, evicted_bytes);
                if let Some(next) = self.evictions.checked_add(1) {
                    self.evictions = next;
                }
            }
        }
        let Some(next_bytes) = self.memo_bytes.checked_add(entry_bytes) else {
            return false;
        };
        if next_bytes > self.cap_bytes {
            return false;
        }
        self.entries.insert(key.clone(), walk_id);
        self.order.push_back(key);
        self.memo_bytes = next_bytes;
        true
    }

    /// Removes any memo entries pointing to `walk_id` (used when trimming a
    /// walk's change suffix past a scope-level `BaseChain` stop).
    pub(crate) fn remove_walk(&mut self, walk_id: WalkId, arena: &WalkArena) -> bool {
        let mut removed = false;
        let walk_bytes = arena
            .get(walk_id)
            .and_then(|walk| usize::try_from(walk.reservation.bytes()).ok())
            .unwrap_or(0);
        self.entries.retain(|_, id| {
            if *id == walk_id {
                removed = true;
                sub_floor_zero(&mut self.memo_bytes, walk_bytes);
                false
            } else {
                true
            }
        });
        if removed {
            self.order.retain(|key| self.entries.contains_key(key));
        }
        removed
    }

    /// Removes all memo entries for the specified `history_index`es (used after
    /// failed `owned.settle` retries for newly unread histories).
    pub(crate) fn evict_histories(&mut self, histories: &FastSet<usize>, arena: &WalkArena) {
        if histories.is_empty() {
            return;
        }
        self.entries.retain(|key, walk_id| {
            if histories.contains(&key.history_index) {
                let walk_bytes = arena
                    .get(*walk_id)
                    .and_then(|walk| usize::try_from(walk.reservation.bytes()).ok())
                    .unwrap_or(0);
                sub_floor_zero(&mut self.memo_bytes, walk_bytes);
                if let Some(next) = self.evictions.checked_add(1) {
                    self.evictions = next;
                }
                false
            } else {
                true
            }
        });
        self.order.retain(|key| self.entries.contains_key(key));
    }

    /// Evicts oldest memo entries not in `protected_roots` until `needed` bytes
    /// are freed or no unrooted memo entries remain.
    pub(crate) fn evict_unrooted(
        &mut self,
        protected_roots: &FastSet<WalkId>,
        arena: &mut WalkArena,
    ) -> usize {
        let mut evicted = 0_usize;
        let mut kept_order = VecDeque::with_capacity(self.order.len());
        while let Some(key) = self.order.pop_front() {
            let Some(&walk_id) = self.entries.get(&key) else {
                continue;
            };
            if protected_roots.contains(&walk_id) {
                kept_order.push_back(key);
                continue;
            }
            self.entries.remove(&key);
            let walk_bytes = arena
                .get(walk_id)
                .and_then(|walk| usize::try_from(walk.reservation.bytes()).ok())
                .unwrap_or(0);
            sub_floor_zero(&mut self.memo_bytes, walk_bytes);
            if let Some(next) = self.evictions.checked_add(1) {
                self.evictions = next;
            }
            if let Some(next) = evicted.checked_add(1) {
                evicted = next;
            }
        }
        self.order = kept_order;
        if evicted > 0 {
            let memo_roots = self.rooted_walks();
            arena.sweep(protected_roots, &memo_roots);
        }
        evicted
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.memo_bytes = 0;
    }
}

/// Evaluation metadata for one deferred emission entry.
#[derive(Clone)]
pub(crate) struct EvaluationHeader {
    pub(crate) id: EvaluationId,
    pub(crate) scope: ProductDefinitionId,
    pub(crate) configuration: Option<ConfigurationId>,
    pub(crate) of: Evaluated,
    pub(crate) base: StateBase,
    pub(crate) native_ref: Option<Identity>,
}

/// One net history change inside [`DeferredDelta`]: an uncopied arena slot in
/// the usual single-step case, or a per-history folded delta when sibling
/// failures caused a history to skip intermediate steps.
#[derive(Clone)]
pub(crate) enum DeferredChange {
    Arena(ChangeRef),
    Folded(Arc<CompactChangeDelta>),
}

impl DeferredChange {
    pub(crate) fn delta_ref<'a>(
        &'a self,
        arena: &'a WalkArena,
    ) -> Option<&'a Arc<CompactChangeDelta>> {
        match self {
            Self::Arena(change_ref) => arena.delta_ref(*change_ref),
            Self::Folded(delta) => Some(delta),
        }
    }
}

/// Deferred delta referencing [`WalkArena`] changes instead of cloning `Topology`.
pub(crate) struct DeferredDelta {
    pub(crate) changes: Vec<DeferredChange>,
    pub(crate) owners: BTreeMap<BodyId, Option<ProductDefinitionId>>,
    pub(crate) names: BTreeMap<EntityRef, Option<NameEntry>>,
    pub(crate) unknown_rewrites: FastMap<String, UnknownId>,
}

/// One planned timeline evaluation (plus any forwarded inert evaluations).
pub(crate) struct DeferredStep {
    /// First inert forward, else the real timeline entry (owns `delta`).
    pub(crate) first: EvaluationHeader,
    /// Remaining forwarded inerts and real entry (each emits an empty delta).
    pub(crate) rest: Vec<EvaluationHeader>,
    pub(crate) delta: DeferredDelta,
}

pub(crate) enum DeferredItem {
    Stepped(DeferredStep),
    Empty(EvaluationHeader),
}

/// Lightweight scope projection referencing [`WalkArena`] payloads.
pub(crate) struct DeferredScopeProjection {
    pub(crate) items: Vec<DeferredItem>,
    pub(crate) stated_bodies: FastSet<BodyId>,
    pub(crate) carried: Vec<UnknownRecord>,
    pub(crate) projected_ends: usize,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) head_consumed: BTreeMap<(String, u64), BodyId>,
    pub(crate) head_working: BTreeSet<BodyId>,
    pub(crate) pose_gap: Option<PoseGap>,
    pub(crate) pairs: stored_consumed::PairBodies,
    pub(in crate::design_v11) unbound: BTreeMap<FeatureId, Vec<output_states::Reported>>,
    pub(crate) inferred: BTreeSet<FeatureId>,
}

impl DeferredScopeProjection {
    pub(crate) fn eval_ids(&self) -> Vec<EvaluationId> {
        let mut ids = Vec::with_capacity(self.items.len());
        for item in &self.items {
            match item {
                DeferredItem::Stepped(step) => {
                    ids.push(step.first.id.clone());
                    for header in &step.rest {
                        ids.push(header.id.clone());
                    }
                }
                DeferredItem::Empty(header) => ids.push(header.id.clone()),
            }
        }
        ids
    }

    pub(crate) fn rooted_walks(&self) -> FastSet<WalkId> {
        let mut roots = FastSet::default();
        for item in &self.items {
            if let DeferredItem::Stepped(step) = item {
                for change in &step.delta.changes {
                    if let DeferredChange::Arena(change) = change {
                        roots.insert(change.walk);
                    }
                }
            }
        }
        roots
    }

    pub(crate) fn max_change_per_walk(&self) -> FastMap<WalkId, usize> {
        let mut max_used = FastMap::<WalkId, usize>::default();
        for item in &self.items {
            if let DeferredItem::Stepped(step) = item {
                for change in &step.delta.changes {
                    if let DeferredChange::Arena(change) = change {
                        let needed = match change.change.checked_add(1) {
                            Some(next) => next,
                            None => usize::MAX,
                        };
                        max_used
                            .entry(change.walk)
                            .and_modify(|cur| *cur = (*cur).max(needed))
                            .or_insert(needed);
                    }
                }
            }
        }
        max_used
    }

    pub(crate) fn owed(&self) -> Option<u64> {
        attach_bound(&self.carried)
    }

    pub(crate) fn estimated_overhead_bytes(&self) -> usize {
        fn add_usize(total: &mut usize, delta: usize) {
            *total = match total.checked_add(delta) {
                Some(sum) => sum,
                None => usize::MAX,
            };
        }
        fn mul_usize(count: usize, per_item: usize) -> usize {
            let mut out = usize::MAX;
            if let Some(product) = count.checked_mul(per_item) {
                out = product;
            }
            out
        }
        let mut total = std::mem::size_of::<Self>();
        add_usize(
            &mut total,
            mul_usize(self.items.len(), std::mem::size_of::<DeferredItem>()),
        );
        add_usize(
            &mut total,
            mul_usize(self.stated_bodies.len(), std::mem::size_of::<BodyId>()),
        );
        for unknown in &self.carried {
            add_usize(&mut total, std::mem::size_of::<UnknownRecord>());
            add_usize(&mut total, unknown.id().as_str().len());
            add_usize(&mut total, unknown.data().map_or(0, <[u8]>::len));
        }
        for item in &self.items {
            if let DeferredItem::Stepped(step) = item {
                for change in &step.delta.changes {
                    if let DeferredChange::Folded(delta) = change {
                        let bytes = match usize::try_from(estimate_delta_bytes(delta)) {
                            Ok(bytes) => bytes,
                            Err(_) => usize::MAX,
                        };
                        add_usize(&mut total, bytes);
                    }
                }
            }
        }
        for loss in &self.losses {
            add_usize(&mut total, std::mem::size_of::<LossNote>());
            add_usize(&mut total, loss.message.len());
        }
        total
    }

    /// Consumes this deferred projection and materializes final `Vec<Evaluation>`
    /// from `arena` and `global_geometry`, moving uniquely owned `Arc<Row>` via
    /// [`Arc::try_unwrap`], resolving [`RowEdit::Current`] handles from
    /// `global_geometry`, and preserving exact post-merge stable lexicographic
    /// `sort(&mut delta.records)`.
    pub(crate) fn materialize(
        self,
        arena: &mut WalkArena,
        global_geometry: &Topology,
    ) -> Result<PreparedScopeProjection, CodecError> {
        enum ExtractedItem {
            Stepped {
                first: EvaluationHeader,
                rest: Vec<EvaluationHeader>,
                deltas: Vec<Arc<CompactChangeDelta>>,
                owners: BTreeMap<BodyId, Option<ProductDefinitionId>>,
                names: BTreeMap<EntityRef, Option<NameEntry>>,
                unknown_rewrites: FastMap<String, UnknownId>,
            },
            Empty(EvaluationHeader),
        }
        enum MaterializedItem {
            One(Box<Evaluation>),
            Many(Vec<Evaluation>),
        }

        let item_count = self.items.len();
        let mut extracted = Vec::with_capacity(item_count);
        for item in self.items {
            match item {
                DeferredItem::Stepped(step) => {
                    let mut deltas = Vec::with_capacity(step.delta.changes.len());
                    for change in step.delta.changes {
                        let arc = match change {
                            DeferredChange::Arena(change_ref) => {
                                arena.take_change_delta(change_ref)
                            }
                            DeferredChange::Folded(delta) => Some(delta),
                        };
                        if let Some(arc) = arc {
                            deltas.push(arc);
                        }
                    }
                    extracted.push(ExtractedItem::Stepped {
                        first: step.first,
                        rest: step.rest,
                        deltas,
                        owners: step.delta.owners,
                        names: step.delta.names,
                        unknown_rewrites: step.delta.unknown_rewrites,
                    });
                }
                DeferredItem::Empty(header) => {
                    extracted.push(ExtractedItem::Empty(header));
                }
            }
        }

        let workers = cadmpeg_core::parallelism::parallelism();
        let results: Vec<Result<MaterializedItem, CodecError>> =
            cadmpeg_core::parallelism::Schedule::at_once(workers)
                .when(item_count >= 2 && workers > 1)
                .map_owned(extracted, |item| match item {
                    ExtractedItem::Stepped {
                        first,
                        rest,
                        deltas,
                        owners,
                        names,
                        unknown_rewrites,
                    } => {
                        let mut delta = StateDelta::default();
                        for arc in deltas {
                            match Arc::try_unwrap(arc) {
                                Ok(owned) => owned.materialize_into(global_geometry, &mut delta),
                                Err(shared) => {
                                    shared
                                        .as_ref()
                                        .clone_into_delta(global_geometry, &mut delta);
                                }
                            }
                        }
                        delta.owners = owners;
                        delta.names = names;
                        if !unknown_rewrites.is_empty() {
                            let lookup: FastMap<&str, UnknownId> = unknown_rewrites
                                .iter()
                                .map(|(k, v)| (k.as_str(), v.clone()))
                                .collect();
                            rewrite_unknown_references(&mut delta.records, &lookup)?;
                        }
                        sort(&mut delta.records);
                        let first_eval = Evaluation {
                            configuration: first.configuration,
                            content: Some(StateContent {
                                base: first.base,
                                delta,
                            }),
                            native_ref: first.native_ref,
                            ..Evaluation::new(
                                first.id,
                                first.scope,
                                first.of,
                                EvaluationStatus::Current,
                            )
                        };
                        if rest.is_empty() {
                            Ok(MaterializedItem::One(Box::new(first_eval)))
                        } else {
                            let group_cap = rest.len().checked_add(1).ok_or_else(|| {
                                CodecError::malformed(
                                    "F3D deferred evaluation group exceeds usize capacity",
                                )
                            })?;
                            let mut group = Vec::with_capacity(group_cap);
                            group.push(first_eval);
                            for header in rest {
                                group.push(Evaluation {
                                    configuration: header.configuration,
                                    content: Some(StateContent {
                                        base: header.base,
                                        delta: StateDelta::default(),
                                    }),
                                    native_ref: header.native_ref,
                                    ..Evaluation::new(
                                        header.id,
                                        header.scope,
                                        header.of,
                                        EvaluationStatus::Current,
                                    )
                                });
                            }
                            Ok(MaterializedItem::Many(group))
                        }
                    }
                    ExtractedItem::Empty(header) => {
                        Ok(MaterializedItem::One(Box::new(Evaluation {
                            configuration: header.configuration,
                            content: Some(StateContent {
                                base: header.base,
                                delta: StateDelta::default(),
                            }),
                            native_ref: header.native_ref,
                            ..Evaluation::new(
                                header.id,
                                header.scope,
                                header.of,
                                EvaluationStatus::Current,
                            )
                        })))
                    }
                });

        let mut evaluations = Vec::with_capacity(item_count);
        for res in results {
            match res? {
                MaterializedItem::One(eval) => evaluations.push(*eval),
                MaterializedItem::Many(group) => evaluations.extend(group),
            }
        }
        Ok(PreparedScopeProjection {
            evaluations,
            carried: self.carried,
            projected_ends: self.projected_ends,
            losses: self.losses,
            head_consumed: self.head_consumed,
            head_working: self.head_working,
            pose_gap: self.pose_gap,
            pairs: self.pairs,
            unbound: self.unbound,
            inferred: self.inferred,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemberScanMode {
    Standalone,
    MemberHistoryScan,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ScopeReplayKey {
    pub(crate) definition: ProductDefinitionId,
    pub(crate) member_path: Option<String>,
}

/// Pre-accept Pass-1 replay receipt retained alongside every spillable candidate.
#[derive(Clone)]
pub(crate) struct ReplayReceipt {
    pub(crate) pre_checkpoint: DecodeCheckpoint,
    pub(crate) scan_mode: MemberScanMode,
    pub(crate) scope_key: ScopeReplayKey,
    pub(crate) eval_ids: Vec<EvaluationId>,
    pub(crate) owed: Option<u64>,
    #[cfg(any(test, debug_assertions))]
    pub(crate) loss_digest: u64,
    #[cfg(any(test, debug_assertions))]
    pub(crate) carried_count: usize,
}

impl ReplayReceipt {
    pub(crate) fn from_projection(
        pre_checkpoint: DecodeCheckpoint,
        scan_mode: MemberScanMode,
        scope_key: ScopeReplayKey,
        projection: &DeferredScopeProjection,
    ) -> Self {
        Self {
            pre_checkpoint,
            scan_mode,
            scope_key,
            eval_ids: projection.eval_ids(),
            owed: projection.owed(),
            #[cfg(any(test, debug_assertions))]
            loss_digest: digest_losses(&projection.losses),
            #[cfg(any(test, debug_assertions))]
            carried_count: projection.carried.len(),
        }
    }

    #[cfg(any(test, debug_assertions))]
    pub(crate) fn matches_materialized(&self, projection: &PreparedScopeProjection) -> bool {
        let eval_ids: Vec<&str> = projection
            .evaluations
            .iter()
            .map(|eval| eval.id.as_str())
            .collect();
        let expected_ids: Vec<&str> = self.eval_ids.iter().map(EvaluationId::as_str).collect();
        eval_ids == expected_ids
            && attach_bound(&projection.carried) == self.owed
            && digest_losses(&projection.losses) == self.loss_digest
            && projection.carried.len() == self.carried_count
    }
}

/// State of a pending Pass-1 (or settled Pass-2) scope candidate.
pub(crate) enum PendingOutcome {
    Resident {
        projection: Box<DeferredScopeProjection>,
        receipt: ReplayReceipt,
    },
    Spilled(ReplayReceipt),
    Unread(LossNote),
}

/// Owning-scope container unifying deferred Pass-1 residency, Pass-2 walk
/// memoization, and single final ownership conversion.
pub(crate) struct PendingScope {
    pub(crate) outcome: PendingOutcome,
    pub(crate) arena: WalkArena,
    pub(crate) memo: HistoryWalkMemo,
    pub(crate) scope_index: Option<Arc<ScopeCurrentIndex>>,
    pub(crate) ledger: MemoryLedger,
}

impl PendingScope {
    pub(crate) fn new(
        outcome: PendingOutcome,
        arena: WalkArena,
        memo: HistoryWalkMemo,
        scope_index: Option<Arc<ScopeCurrentIndex>>,
        ledger: MemoryLedger,
    ) -> Self {
        Self {
            outcome,
            arena,
            memo,
            scope_index,
            ledger,
        }
    }

    fn receipt(&self) -> Option<&ReplayReceipt> {
        match &self.outcome {
            PendingOutcome::Resident { receipt, .. } | PendingOutcome::Spilled(receipt) => {
                Some(receipt)
            }
            PendingOutcome::Unread(_) => None,
        }
    }

    pub(crate) fn owed(&self) -> Option<u64> {
        self.receipt().map_or(Some(0), |receipt| receipt.owed)
    }

    #[cfg(test)]
    pub(crate) fn is_resident(&self) -> bool {
        matches!(self.outcome, PendingOutcome::Resident { .. })
    }

    #[cfg(test)]
    pub(crate) fn is_spilled(&self) -> bool {
        matches!(self.outcome, PendingOutcome::Spilled(_))
    }

    #[cfg(test)]
    pub(crate) fn is_unread(&self) -> bool {
        matches!(self.outcome, PendingOutcome::Unread(_))
    }

    pub(crate) fn mandatory_bytes(&self) -> usize {
        match &self.outcome {
            PendingOutcome::Resident { projection, .. } => match self
                .arena
                .mandatory_bytes()
                .checked_add(projection.estimated_overhead_bytes())
            {
                Some(sum) => sum,
                None => usize::MAX,
            },
            PendingOutcome::Spilled(_) | PendingOutcome::Unread(_) => 0,
        }
    }

    /// Updates `pre_checkpoint` when a speculative member fork is committed to
    /// the global coordinator context in order.
    pub(crate) fn set_pre_checkpoint(&mut self, checkpoint: DecodeCheckpoint) {
        match &mut self.outcome {
            PendingOutcome::Resident { receipt, .. } | PendingOutcome::Spilled(receipt) => {
                receipt.pre_checkpoint = checkpoint;
            }
            PendingOutcome::Unread(_) => {}
        }
    }

    /// Pure consuming transition `Resident { projection, receipt } -> Spilled(receipt)`.
    /// Drops Pass-1's deferred projection and sweeps Pass-1-only walks from
    /// [`WalkArena`] while keeping `receipt` (including pre-accept `pre_checkpoint`
    /// and `scan_mode`) intact.
    pub(crate) fn spill(&mut self, drop_memo: bool) -> bool {
        let placeholder =
            PendingOutcome::Unread(F3dLossCode::HistoryStatesUnread.note(String::new()));
        let current = std::mem::replace(&mut self.outcome, placeholder);
        match current {
            PendingOutcome::Resident {
                projection,
                receipt,
            } => {
                drop(projection);
                if drop_memo {
                    self.memo.clear();
                }
                let empty_mandatory = FastSet::default();
                let memo_roots = self.memo.rooted_walks();
                self.arena.sweep(&empty_mandatory, &memo_roots);
                self.outcome = PendingOutcome::Spilled(receipt);
                true
            }
            other => {
                self.outcome = other;
                false
            }
        }
    }

    pub(crate) fn eval_ids(&self) -> Option<&[EvaluationId]> {
        self.receipt().map(|receipt| receipt.eval_ids.as_slice())
    }

    pub(crate) fn keeps_eval_ids(&self, candidate: &[EvaluationId]) -> bool {
        let Some(existing) = self.eval_ids() else {
            return true;
        };
        let stated: FastSet<&str> = candidate.iter().map(EvaluationId::as_str).collect();
        existing
            .iter()
            .all(|evaluation| stated.contains(evaluation.as_str()))
    }

    /// Single final ownership conversion into a materialized [`PreparedScope`].
    /// Drops losing roots and memos FIRST before moving uniquely owned
    /// `RowEdit::Historical(Arc<Row>)` via [`Arc::try_unwrap`] and cloning
    /// `RowEdit::Current(GlobalRowHandle)` from `global_geometry`.
    pub(crate) fn materialize<F>(
        mut self,
        global_geometry: &Topology,
        replay_spilled: F,
    ) -> Result<PreparedScope, CodecError>
    where
        F: FnOnce(
            &ReplayReceipt,
            &mut Option<Arc<ScopeCurrentIndex>>,
        ) -> Result<PreparedScope, CodecError>,
    {
        self.memo.clear();
        match self.outcome {
            PendingOutcome::Unread(loss) => {
                self.arena.clear();
                Ok(PreparedScope::unread(loss, self.scope_index))
            }
            PendingOutcome::Spilled(receipt) => {
                self.arena.clear();
                replay_spilled(&receipt, &mut self.scope_index)
            }
            PendingOutcome::Resident { projection, .. } => {
                let roots = projection.rooted_walks();
                let no_memo = FastSet::default();
                self.arena.sweep(&roots, &no_memo);
                let materialized = projection.materialize(&mut self.arena, global_geometry)?;
                self.arena.clear();
                Ok(PreparedScope::projected(materialized, self.scope_index))
            }
        }
    }
}

#[cfg(any(test, debug_assertions))]
pub(crate) fn digest_losses(losses: &[LossNote]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mix = |hash: &mut u64, bytes: &[u8]| {
        for &byte in bytes {
            *hash ^= u64::from(byte);
            // wrapping-exception: FNV-1a 64-bit hash multiplies modulo 2^64 by definition.
            *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for loss in losses {
        mix(&mut hash, loss.code.namespace().as_bytes());
        mix(&mut hash, b"/");
        mix(&mut hash, loss.code.local_code().as_bytes());
        mix(&mut hash, &[0xff]);
        mix(&mut hash, loss.message.as_bytes());
        mix(&mut hash, &[0x00]);
    }
    hash
}

#[cfg(test)]
pub(crate) fn state_delta_is_empty(delta: &StateDelta) -> bool {
    let mut empty = delta.removed.is_empty() && delta.owners.is_empty() && delta.names.is_empty();
    macro_rules! check {
        ($($field:ident $arm:ident),*) => {
            $(empty &= delta.records.$field.is_empty();)*
        };
    }
    topology_arenas!(check);
    empty
}

#[inline]
fn add_bytes(total: &mut u64, delta: u64) {
    if let Some(sum) = total.checked_add(delta) {
        *total = sum;
    } else {
        *total = u64::MAX;
    }
}

#[inline]
fn mul_bytes(count: u64, per_item: u64) -> u64 {
    let Some(product) = count.checked_mul(per_item) else {
        return u64::MAX;
    };
    product
}

pub(crate) fn estimate_compact_edits_bytes(edits: &CompactTopologyEdits) -> u64 {
    let mut total = 0_u64;
    let mut historical_records = 0_u64;
    macro_rules! add {
        ($($field:ident $arm:ident),*) => {
            $(
                add_bytes(
                    &mut total,
                    u64_from_index(std::mem::size_of_val(edits.$field.as_slice())),
                );
                for edit in &edits.$field {
                    if let RowEdit::Historical(arc) = edit {
                        add_bytes(&mut total, u64_from_index(std::mem::size_of_val(&**arc)));
                        add_bytes(&mut historical_records, 1);
                    }
                }
            )*
        };
    }
    topology_arenas!(add);
    add_bytes(&mut total, mul_bytes(historical_records, 64));
    total
}

pub(crate) fn estimate_delta_bytes(delta: &CompactChangeDelta) -> u64 {
    let mut total = u64_from_index(std::mem::size_of::<CompactChangeDelta>());
    add_bytes(&mut total, estimate_compact_edits_bytes(&delta.records));
    let mut per_removed =
        u64_from_index(std::mem::size_of::<cadmpeg_ir::design::refs::RecordRef>());
    add_bytes(&mut per_removed, 32);
    add_bytes(
        &mut total,
        mul_bytes(u64_from_index(delta.removed.len()), per_removed),
    );
    if let Some(referenced) = &delta.referenced {
        for id in referenced {
            add_bytes(&mut total, u64_from_index(id.len()));
            add_bytes(&mut total, 24);
        }
    }
    total
}

pub(crate) fn estimate_target_bytes(target: &StoredTargetMeta) -> u64 {
    let mut total = u64_from_index(std::mem::size_of::<StoredTargetMeta>());
    let mut per_body = u64_from_index(std::mem::size_of::<BodyId>());
    add_bytes(&mut per_body, 32);
    add_bytes(
        &mut total,
        mul_bytes(u64_from_index(target.bodies.len()), per_body),
    );
    for name in target.named.iter() {
        add_bytes(&mut total, u64_from_index(name.len()));
        add_bytes(&mut total, 24);
    }
    if let Some(source) = &target.source {
        add_bytes(
            &mut total,
            u64_from_index(std::mem::size_of::<StoredSourceMeta>()),
        );
        for unknown in &source.unknowns {
            add_bytes(
                &mut total,
                u64_from_index(std::mem::size_of::<UnknownRecord>()),
            );
            add_bytes(&mut total, u64_from_index(unknown.id().as_str().len()));
            add_bytes(
                &mut total,
                u64_from_index(unknown.data().map_or(0, <[u8]>::len)),
            );
        }
        let mut per_note = u64_from_index(std::mem::size_of::<Note>());
        add_bytes(&mut per_note, 32);
        add_bytes(
            &mut total,
            mul_bytes(u64_from_index(source.notes.len()), per_note),
        );
    }
    total
}

pub(crate) fn estimate_walk_bytes_with_trace_estimate(
    outcome: &Result<StoredWalkSteps, String>,
    trace_bytes: u64,
) -> u64 {
    let mut total = u64_from_index(std::mem::size_of::<StoredWalk>());
    add_bytes(&mut total, trace_bytes);
    match outcome {
        Err(reason) => {
            add_bytes(&mut total, u64_from_index(reason.len()));
            total
        }
        Ok(steps) => {
            add_bytes(
                &mut total,
                u64_from_index(std::mem::size_of::<StoredWalkSteps>()),
            );
            let mut head_entries = 0_u64;
            add_bytes(
                &mut head_entries,
                u64_from_index(steps.read.head_consumed.len()),
            );
            add_bytes(
                &mut head_entries,
                u64_from_index(steps.read.head_unnamed.len()),
            );
            add_bytes(
                &mut head_entries,
                u64_from_index(steps.read.head_working.len()),
            );
            add_bytes(
                &mut head_entries,
                u64_from_index(steps.read.head_key_lost.len()),
            );
            add_bytes(&mut total, mul_bytes(head_entries, 64));
            if let Some(unread) = &steps.read.head_unread {
                add_bytes(&mut total, u64_from_index(unread.len()));
            }
            add_bytes(&mut total, estimate_target_bytes(&steps.first));
            for change in &steps.changes {
                add_bytes(
                    &mut total,
                    u64_from_index(std::mem::size_of::<StoredChange>()),
                );
                match change {
                    StoredChange::Stepped { delta, target } => {
                        if let Some(delta) = delta {
                            add_bytes(&mut total, estimate_delta_bytes(delta));
                        }
                        add_bytes(&mut total, estimate_target_bytes(target));
                    }
                    StoredChange::Failed(reason) => {
                        add_bytes(&mut total, u64_from_index(reason.len()));
                    }
                }
            }
            total
        }
    }
}

pub(crate) fn estimate_walk_bytes(
    outcome: &Result<StoredWalkSteps, String>,
    trace: &DecodeTrace,
) -> u64 {
    estimate_walk_bytes_with_trace_estimate(outcome, trace.retained_bytes_estimate())
}
