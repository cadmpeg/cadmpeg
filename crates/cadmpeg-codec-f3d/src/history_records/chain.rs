// SPDX-License-Identifier: Apache-2.0
//! Sorted historical row diffs and lazy chain materialization.
use super::archive::{HistoricalRecordArchive, KEEP_MATERIALIZED_MAX_STATES};
use super::fast_map::FastMap;
use super::tail::{compact, TailRecord};
use super::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalEntityDelta,
    AsmHistoricalEntityTags, AsmHistoricalEnvelopeCache, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalPersistentSubentityTag, AsmHistoricalRelation, AsmHistoricalRow,
    AsmHistoricalRowDelta, AsmHistoricalRowsDelta, AsmHistoricalSlotRepeat, AsmHistoricalTopology,
    AsmHistoricalTopologyDelta, AsmHistoricalTransition, AsmHistory, AsmTopologyScope,
    AsmTransitionError,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_asm::history::StateChain;
use cadmpeg_ir::index::FastBuildHasher;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

mod membership;
use membership::Memberships;

/// Membership in one topology family. Replayed families are in slot order and
/// are searched in place; any other family is hashed.
pub(crate) enum FamilySlots<'a> {
    Sorted(&'a crate::history_records::PagedSlots),
    Hashed(HashSet<i64, cadmpeg_ir::index::FastBuildHasher>),
}

impl<'a> FamilySlots<'a> {
    pub(crate) fn new(family: &'a crate::history_records::PagedSlots) -> Self {
        if family.in_key_order() {
            Self::Sorted(family)
        } else {
            Self::Hashed(family.iter().copied().collect())
        }
    }

    pub(crate) fn contains(&self, slot: i64) -> bool {
        match self {
            Self::Sorted(family) => family.binary_search(&slot).is_ok(),
            Self::Hashed(family) => family.contains(&slot),
        }
    }
}

/// One complete state as the diff reads it.
pub(crate) type SortedStateSnapshot<'a> = (i64, &'a AsmHistoricalTopology, &'a [(i64, i64)]);

#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) struct AsmStateSnapshot<'a> {
    pub(crate) state_id: i64,
    pub(crate) topology: &'a AsmHistoricalTopology,
    pub(crate) versions: &'a BTreeMap<i64, i64>,
}

#[derive(Default)]
pub(crate) struct AsmIdentityMemberships {
    pub(crate) revisions: Vec<(usize, AsmEntityVersion)>,
    pub(crate) entities: Vec<(usize, i64, AsmHistoricalEntityKind)>,
    pub(crate) all_states_available: bool,
}

/// Cached decoded ASM record archive and subtype table reused between
/// historical topology binding and historical body extraction.
pub(crate) struct CachedRecordArchive {
    pub(crate) archive: HistoricalRecordArchive,
    pub(crate) active_count: i64,
    pub(crate) archived_ids: Vec<i64>,
    pub(crate) subtypes: cadmpeg_asm::nurbs::toks::SubtypeTable,
}

type TailRecords = FastMap<i64, TailRecord>;

/// Derived state topologies. Clones start without materializations.
#[derive(Default)]
pub(crate) struct MaterializedTopologies {
    states: Mutex<StateCache>,
    replay_gate: Mutex<()>,
    envelope_replay_gate: Mutex<()>,
    order: OnceLock<Result<Option<Vec<usize>>, AsmTransitionError>>,
    unique_state_ids: OnceLock<bool>,
    validity_and_retained: OnceLock<(Vec<bool>, Vec<bool>)>,
    record_archive: OnceLock<Box<CachedRecordArchive>>,
    tail_records: Option<TailRecords>,
}

impl Clone for MaterializedTopologies {
    fn clone(&self) -> Self {
        Self::default()
    }
}
impl PartialEq for MaterializedTopologies {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl std::fmt::Debug for MaterializedTopologies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MaterializedTopologies")
    }
}

/// Materializations of a long history kept after every caller has dropped
/// them, so that the next request can build on a recent state.
const RECENT_TOPOLOGIES: usize = 8;

/// A long history keeps every state it materializes whose position in the
/// chain, counted from the oldest state, is a multiple of its adaptive spacing,
/// up to [`retained_checkpoints`] checkpoints.
const CHECKPOINT_SPACING: usize = 16;
const RETAINED_CHECKPOINTS: usize = 32;
const CHECKPOINT_RETENTION_LIMIT: usize = 256;
const RETAINED_ENVELOPE_CHECKPOINTS: usize = 8;

/// Adaptive retained checkpoint count for a history of `states_len` states.
/// Scales with chain length up to [`CHECKPOINT_RETENTION_LIMIT`] so histories
/// of at most 8,192 states retain every spaced checkpoint without eviction.
/// Keeps chains of at most 520 states within the baseline 32-checkpoint bound.
pub(crate) fn retained_checkpoints(states_len: usize) -> usize {
    if states_len <= 520 {
        return RETAINED_CHECKPOINTS;
    }
    states_len
        .div_ceil(CHECKPOINT_SPACING)
        .clamp(RETAINED_CHECKPOINTS, CHECKPOINT_RETENTION_LIMIT)
}

pub(crate) fn checkpoint_spacing(states_len: usize) -> usize {
    states_len
        .div_ceil(retained_checkpoints(states_len))
        .clamp(CHECKPOINT_SPACING, 32)
}

/// The materialized member states. A state stays materialized while a caller
/// holds it, while it is among the latest materializations, or while it is a
/// checkpoint of a long history. A history of at most
/// [`KEEP_MATERIALIZED_MAX_STATES`] states keeps every
/// materialization.
#[derive(Default)]
struct StateCache {
    held: Vec<Weak<AsmHistoricalTopology>>,
    failed: Vec<bool>,
    recent: VecDeque<(usize, Arc<AsmHistoricalTopology>)>,
    checkpoints: BTreeMap<usize, Arc<AsmHistoricalTopology>>,
    checkpoint_pos: BTreeMap<usize, usize>,
    envelope_checkpoints: BTreeMap<
        usize,
        (
            usize,
            AsmHistoricalEnvelopeCache,
            AsmHistoricalEnvelopeCache,
        ),
    >,
}

impl StateCache {
    fn sized(&mut self, states: usize) -> &mut Self {
        if self.held.len() != states {
            self.held = std::iter::repeat_with(Weak::new).take(states).collect();
            self.failed = self.held.iter().map(|_| false).collect();
            self.recent.clear();
            self.checkpoints.clear();
            self.checkpoint_pos.clear();
            self.envelope_checkpoints.clear();
        }
        self
    }

    fn evict_interior_min_gap(
        entries: &mut Vec<(usize, usize)>,
        new_rank: usize,
        new_index: usize,
    ) -> Option<usize> {
        entries.push((new_rank, new_index));
        entries.sort_unstable_by_key(|&(pos, idx)| (pos, idx));
        let mut best: Option<(usize, usize, usize)> = None;
        for j in 1..entries.len() - 1 {
            let (_, idx) = entries[j];
            if idx == new_index {
                continue;
            }
            let gap = entries[j + 1].0 - entries[j - 1].0;
            let candidate = (gap, entries[j].0, idx);
            if best.is_none_or(|cur| candidate < cur) {
                best = Some(candidate);
            }
        }
        best.map(|(_, _, idx)| idx).or_else(|| {
            entries
                .iter()
                .rev()
                .find(|&&(_, idx)| idx != new_index)
                .map(|&(_, idx)| idx)
        })
    }

    fn checkpoint_envelopes(
        &mut self,
        index: usize,
        rank: usize,
        face: &AsmHistoricalEnvelopeCache,
        edge: &AsmHistoricalEnvelopeCache,
    ) {
        if !self.envelope_checkpoints.contains_key(&index) {
            while self.envelope_checkpoints.len() >= RETAINED_ENVELOPE_CHECKPOINTS {
                let mut entries: Vec<(usize, usize)> = self
                    .envelope_checkpoints
                    .iter()
                    .map(|(&idx, &(pos, _, _))| (pos, idx))
                    .collect();
                let Some(evict) = Self::evict_interior_min_gap(&mut entries, rank, index) else {
                    break;
                };
                self.envelope_checkpoints.remove(&evict);
            }
        }
        self.envelope_checkpoints
            .insert(index, (rank, face.clone(), edge.clone()));
    }

    /// Keep `topology` as the checkpoint at `index` (oldest-first `rank`),
    /// bounding retained checkpoints to [`retained_checkpoints`] by evicting the
    /// interior checkpoint whose removal minimizes the maximum gap.
    fn checkpoint(&mut self, index: usize, rank: usize, topology: &Arc<AsmHistoricalTopology>) {
        if let Some(held) = self.held.get_mut(index) {
            *held = Arc::downgrade(topology);
        }
        let limit = retained_checkpoints(self.held.len());
        if !self.checkpoints.contains_key(&index) {
            while self.checkpoints.len() >= limit {
                let mut entries: Vec<(usize, usize)> = self
                    .checkpoint_pos
                    .iter()
                    .map(|(&idx, &pos)| (pos, idx))
                    .collect();
                let Some(evict) = Self::evict_interior_min_gap(&mut entries, rank, index) else {
                    break;
                };
                self.checkpoints.remove(&evict);
                self.checkpoint_pos.remove(&evict);
            }
        }
        self.checkpoints.insert(index, Arc::clone(topology));
        self.checkpoint_pos.insert(index, rank);
    }

    fn get(&self, index: usize) -> Option<Arc<AsmHistoricalTopology>> {
        self.held.get(index)?.upgrade()
    }

    /// Record `topology` as the latest materialization of `index`.
    fn keep(&mut self, index: usize, topology: &Arc<AsmHistoricalTopology>) {
        if let Some(held) = self.held.get_mut(index) {
            *held = Arc::downgrade(topology);
        }
        self.recent.retain(|&(recent, _)| recent != index);
        self.recent.push_back((index, Arc::clone(topology)));
        let kept = if self.held.len() <= KEEP_MATERIALIZED_MAX_STATES {
            self.held.len()
        } else {
            RECENT_TOPOLOGIES
        };
        while self.recent.len() > kept {
            self.recent.pop_front();
        }
    }

    /// Stop keeping `index`; callers that hold it keep their handle.
    fn forget(&mut self, index: usize) {
        if let Some(held) = self.held.get_mut(index) {
            *held = Weak::new();
        }
        if let Some(failed) = self.failed.get_mut(index) {
            *failed = false;
        }
        self.recent.retain(|&(recent, _)| recent != index);
        self.checkpoints.remove(&index);
        self.checkpoint_pos.remove(&index);
        self.envelope_checkpoints.remove(&index);
    }
}

type HeldStateCells = Vec<std::cell::OnceCell<Option<Arc<AsmHistoricalTopology>>>>;

/// The topologies one pass reads, held until the pass ends. Caches keyed by
/// topology address stay valid while the holder lives.
pub(crate) struct HeldTopologies<'a> {
    histories: &'a [AsmHistory],
    held: Vec<std::cell::OnceCell<HeldStateCells>>,
}

impl<'a> HeldTopologies<'a> {
    pub(crate) fn new(histories: &'a [AsmHistory]) -> Self {
        Self {
            histories,
            held: histories
                .iter()
                .map(|_| std::cell::OnceCell::new())
                .collect(),
        }
    }

    /// The topology of `state` in `history`, one of the holder's histories.
    pub(crate) fn topology(
        &self,
        history: &AsmHistory,
        state: &AsmDeltaState,
    ) -> Option<&AsmHistoricalTopology> {
        let position = self
            .histories
            .iter()
            .position(|member| std::ptr::eq(member, history))?;
        let index = history
            .states
            .iter()
            .position(|member| std::ptr::eq(member, state))?;
        let slots = self.held.get(position)?.get_or_init(|| {
            history
                .states
                .iter()
                .map(|_| std::cell::OnceCell::new())
                .collect()
        });
        slots
            .get(index)?
            .get_or_init(|| history.topology(state))
            .as_deref()
    }
}

/// Two-state oldest-first sliding window over a history's transitions.
/// Holds at most two materialized topologies without populating `StateCache`.
pub(crate) struct SlidingTopologies<'h> {
    history: &'h AsmHistory,
    order: Vec<usize>,
    pos_of: FastMap<usize, usize>,
    ptr_of: FastMap<usize, usize>,
    validity: Vec<bool>,
    prev: Option<(usize, AsmHistoricalTopology)>,
    curr: Option<(usize, AsmHistoricalTopology)>,
}

impl<'h> SlidingTopologies<'h> {
    pub(crate) fn new(history: &'h AsmHistory) -> Option<Self> {
        let order = history.states_oldest_first()?;
        let mut pos_of = FastMap::with_capacity_and_hasher(order.len(), FastBuildHasher::default());
        let mut ptr_of = FastMap::with_capacity_and_hasher(order.len(), FastBuildHasher::default());
        for (pos, &state_idx) in order.iter().enumerate() {
            pos_of.insert(state_idx, pos);
            ptr_of.insert(
                std::ptr::from_ref(&history.states[state_idx]).addr(),
                state_idx,
            );
        }
        let newest_first = history.bound_chain_newest_first()?;
        let validity = history.transition_validity(newest_first).to_vec();
        Some(Self {
            history,
            order,
            pos_of,
            ptr_of,
            validity,
            prev: None,
            curr: None,
        })
    }

    pub(crate) fn position_of(&self, state: &AsmDeltaState) -> Option<usize> {
        let state_idx = *self.ptr_of.get(&std::ptr::from_ref(state).addr())?;
        self.pos_of.get(&state_idx).copied()
    }

    /// Materialize the adjacent `(before, after)` state pair, reusing the
    /// sliding window when queries advance oldest-first.
    pub(crate) fn pair(
        &mut self,
        before: &AsmDeltaState,
        after: &AsmDeltaState,
    ) -> Option<(
        Option<&AsmHistoricalTopology>,
        Option<&AsmHistoricalTopology>,
    )> {
        let before_idx = *self.ptr_of.get(&std::ptr::from_ref(before).addr())?;
        let after_idx = *self.ptr_of.get(&std::ptr::from_ref(after).addr())?;
        let before_pos = *self.pos_of.get(&before_idx)?;
        let after_pos = *self.pos_of.get(&after_idx)?;
        if after_pos != before_pos.checked_add(1)? {
            return None;
        }
        if self.validity.get(before_idx) != Some(&true)
            || self.validity.get(after_idx) != Some(&true)
        {
            return None;
        }
        let hit = self.prev.as_ref().is_some_and(|(p, _)| *p == before_pos)
            && self.curr.as_ref().is_some_and(|(p, _)| *p == after_pos);
        if !hit {
            let (mut pos, mut topo) = match self.curr.take() {
                Some((curr_pos, curr_topo)) if curr_pos <= before_pos => (curr_pos + 1, curr_topo),
                _ => {
                    self.prev = None;
                    (0, AsmHistoricalTopology::default())
                }
            };
            while pos <= before_pos {
                let state_idx = self.order[pos];
                let transition = self.history.states.get(state_idx)?.transition.as_ref()?;
                transition
                    .apply_topology_without_envelopes(&mut topo)
                    .ok()?;
                pos += 1;
            }
            let mut next = topo.clone();
            let after_transition = self.history.states.get(after_idx)?.transition.as_ref()?;
            after_transition
                .apply_topology_without_envelopes(&mut next)
                .ok()?;
            self.prev = Some((before_pos, topo));
            self.curr = Some((after_pos, next));
        }
        let retained_only = self.history.topology_scope == AsmTopologyScope::Retained;
        Some((
            self.prev
                .as_ref()
                .and_then(|(_, topo)| (!retained_only || topo.has_retained_rows()).then_some(topo)),
            self.curr
                .as_ref()
                .and_then(|(_, topo)| (!retained_only || topo.has_retained_rows()).then_some(topo)),
        ))
    }
}

fn strictly_sorted(keys: impl IntoIterator<Item = i64>) -> bool {
    let mut previous = None;
    for key in keys {
        if previous.is_some_and(|previous| previous >= key) {
            return false;
        }
        previous = Some(key);
    }
    true
}

fn lookup_sorted(versions: &[(i64, i64)], slot: i64) -> Option<i64> {
    versions
        .binary_search_by_key(&slot, |&(key, _)| key)
        .ok()
        .map(|idx| versions[idx].1)
}

fn entity_delta_sorted(
    newer: &[i64],
    older: &[i64],
    new: &[(i64, i64)],
    old: &[(i64, i64)],
) -> Option<AsmHistoricalEntityDelta> {
    if !strictly_sorted(newer.iter().copied()) || !strictly_sorted(older.iter().copied()) {
        return None;
    }
    let mut result = AsmHistoricalEntityDelta::default();
    if newer == older {
        for &slot in newer {
            if lookup_sorted(new, slot) != lookup_sorted(old, slot) {
                result.updated.push(slot);
            }
        }
        return Some(result);
    }
    let mut new_keys = newer.iter().peekable();
    let mut old_keys = older.iter().peekable();
    while let (Some(&newer), Some(&older)) = (new_keys.peek(), old_keys.peek()) {
        match newer.cmp(older) {
            std::cmp::Ordering::Less => {
                result.inserted.push(*newer);
                new_keys.next();
            }
            std::cmp::Ordering::Greater => {
                result.deleted.push(*older);
                old_keys.next();
            }
            std::cmp::Ordering::Equal => {
                if lookup_sorted(new, *newer) != lookup_sorted(old, *older) {
                    result.updated.push(*newer);
                }
                new_keys.next();
                old_keys.next();
            }
        }
    }
    result.inserted.extend(new_keys);
    result.deleted.extend(old_keys);
    Some(result)
}

#[cfg(test)]
fn entity_delta(
    newer: &[i64],
    older: &[i64],
    new: &BTreeMap<i64, i64>,
    old: &BTreeMap<i64, i64>,
) -> Option<AsmHistoricalEntityDelta> {
    if !strictly_sorted(newer.iter().copied()) || !strictly_sorted(older.iter().copied()) {
        return None;
    }
    let mut result = AsmHistoricalEntityDelta::default();
    if newer == older {
        for slot in newer {
            if new.get(slot) != old.get(slot) {
                result.updated.push(*slot);
            }
        }
        return Some(result);
    }
    let mut new_keys = newer.iter().peekable();
    let mut old_keys = older.iter().peekable();
    while let (Some(&newer), Some(&older)) = (new_keys.peek(), old_keys.peek()) {
        match newer.cmp(older) {
            std::cmp::Ordering::Less => {
                result.inserted.push(*newer);
                new_keys.next();
            }
            std::cmp::Ordering::Greater => {
                result.deleted.push(*older);
                old_keys.next();
            }
            std::cmp::Ordering::Equal => {
                if new.get(newer) != old.get(older) {
                    result.updated.push(*newer);
                }
                new_keys.next();
                old_keys.next();
            }
        }
    }
    result.inserted.extend(new_keys);
    result.deleted.extend(old_keys);
    Some(result)
}

fn ordered_keys<R: AsmHistoricalRow>(rows: &[R]) -> bool {
    if R::SHARED_KEYS {
        rows.windows(2).all(|pair| pair[0].key() <= pair[1].key())
    } else {
        strictly_sorted(rows.iter().map(R::key))
    }
}

/// Split the leading rows whose key is `key` from the rest.
fn split_key<R: AsmHistoricalRow>(rows: &[R], key: i64) -> (&[R], &[R]) {
    rows.split_at(rows.iter().take_while(|row| row.key() == key).count())
}

impl<R: AsmHistoricalRow> AsmHistoricalRowDelta<R> {
    /// A changed key sets all of its rows.
    fn between(older: &[R], newer: &[R]) -> Option<Self> {
        if !ordered_keys(older) || !ordered_keys(newer) {
            return None;
        }
        if older.is_empty() && newer.is_empty() {
            return Some(Self::default());
        }
        if older == newer {
            return Some(Self::default());
        }
        let mut result = Self::default();
        let (mut old, mut new) = (older, newer);
        while let (Some(older), Some(newer)) = (old.first(), new.first()) {
            let key = older.key().min(newer.key());
            let (old_rows, old_rest) = split_key(old, key);
            let (new_rows, new_rest) = split_key(new, key);
            if new_rows.is_empty() {
                result.removed.push(key);
            } else if old_rows != new_rows {
                result.set.extend_from_slice(new_rows);
            }
            (old, new) = (old_rest, new_rest);
        }
        while let Some(older) = old.first() {
            result.removed.push(older.key());
            old = split_key(old, older.key()).1;
        }
        result.set.extend_from_slice(new);
        Some(result)
    }

    #[cfg(test)]
    fn apply(&self, family: &mut Vec<R>) -> Result<(), AsmTransitionError> {
        self.apply_inner(family, false)
    }

    fn apply_inner_shared(
        &self,
        family: &mut crate::history_records::SharedVec<R>,
        trusted_sorted: bool,
    ) -> Result<(), AsmTransitionError> {
        if self.is_empty() {
            return Ok(());
        }
        if !ordered_keys(&self.set)
            || !strictly_sorted(self.removed.iter().copied())
            || (!trusted_sorted && !family.is_sorted_by_key(R::key))
        {
            return Err(AsmTransitionError::UnsortedFamily);
        }
        replace_key_runs_shared(
            family,
            R::key,
            self.set
                .chunk_by(|left, right| left.key() == right.key())
                .map(|rows| (rows[0].key(), rows)),
            &self.removed,
        )
    }

    #[cfg(test)]
    fn apply_inner(
        &self,
        family: &mut Vec<R>,
        trusted_sorted: bool,
    ) -> Result<(), AsmTransitionError> {
        if self.is_empty() {
            return Ok(());
        }
        if !ordered_keys(&self.set)
            || !strictly_sorted(self.removed.iter().copied())
            || (!trusted_sorted && !ordered_keys(family))
        {
            return Err(AsmTransitionError::UnsortedFamily);
        }
        replace_key_runs(
            family,
            R::key,
            self.set
                .chunk_by(|left, right| left.key() == right.key())
                .map(|rows| (rows[0].key(), rows)),
            &self.removed,
        )
    }
}

pub(crate) fn gallop_partition_point<T>(slice: &[T], mut pred: impl FnMut(&T) -> bool) -> usize {
    if slice.is_empty() || !pred(&slice[0]) {
        return 0;
    }
    let mut lo = 0usize;
    let mut step = 1usize;
    while let Some(hi) = lo.checked_add(step).filter(|&hi| hi < slice.len()) {
        if !pred(&slice[hi]) {
            return lo + 1 + slice[lo + 1..hi].partition_point(pred);
        }
        lo = hi;
        step = step.checked_mul(2).unwrap_or(slice.len());
    }
    lo + 1 + slice[lo + 1..].partition_point(pred)
}

/// Replace the run of rows with each set key by that key's rows and drop the
/// run of each removed key, in a family sorted by key. Rows before the first
/// run whose length changes stay in place.
#[cfg(test)]
fn replace_key_runs<'a, R: Clone + 'a>(
    family: &mut Vec<R>,
    key: impl Fn(&R) -> i64,
    set: impl IntoIterator<Item = (i64, &'a [R])>,
    removed: &[i64],
) -> Result<(), AsmTransitionError> {
    let mut cursor = 0;
    let mut set = set.into_iter().peekable();
    let mut removed = removed.iter().copied().peekable();
    let mut resized = Vec::new();
    loop {
        let next_removed = removed.peek().copied();
        let (target, rows, remove) = match set.peek() {
            Some(&(target, rows)) if next_removed.is_none_or(|removed| target <= removed) => {
                set.next();
                (target, rows, next_removed == Some(target))
            }
            _ => match next_removed {
                Some(target) => (target, &[][..], true),
                None => break,
            },
        };
        if remove {
            removed.next();
        }
        let start = cursor + gallop_partition_point(&family[cursor..], |row| key(row) < target);
        cursor = start;
        while cursor < family.len() && key(&family[cursor]) == target {
            cursor += 1;
        }
        let run = start..cursor;
        if remove && run.is_empty() {
            return Err(AsmTransitionError::RemovedRowAbsent);
        }
        if run.len() == rows.len() {
            family[run].clone_from_slice(rows);
        } else {
            resized.push((run, rows));
        }
    }
    let Some(first) = resized.first().map(|(run, _)| run.start) else {
        return Ok(());
    };
    let (kept, replacing) = resized
        .iter()
        .fold((0, 0), |(kept, replacing), (run, rows)| {
            (kept + run.len(), replacing + rows.len())
        });
    if let Some(growth) = replacing.checked_sub(kept).filter(|&g| g > 0) {
        family
            .try_reserve_exact(growth)
            .map_err(|_| AsmTransitionError::Allocation)?;
    }
    if let [(run, rows)] = resized.as_slice() {
        family.splice(run.clone(), rows.iter().cloned());
        return Ok(());
    }
    if replacing == 0 {
        let mut write = first;
        let mut read = first;
        for (run, _) in resized {
            let keep = run.start - read;
            if write == read {
                write += keep;
            } else {
                for _ in 0..keep {
                    family.swap(write, read);
                    write += 1;
                    read += 1;
                }
            }
            read = run.end;
        }
        if write != read {
            while read < family.len() {
                family.swap(write, read);
                write += 1;
                read += 1;
            }
        }
        family.truncate(write);
        return Ok(());
    }
    let out_len = family
        .len()
        .checked_sub(kept)
        .and_then(|len| len.checked_add(replacing))
        .ok_or(AsmTransitionError::Allocation)?;
    let mut next = Vec::new();
    next.try_reserve_exact(out_len)
        .map_err(|_| AsmTransitionError::Allocation)?;
    let mut position = 0usize;
    for (run, rows) in resized {
        next.extend_from_slice(&family[position..run.start]);
        next.extend_from_slice(rows);
        position = run.end;
    }
    next.extend_from_slice(&family[position..]);
    *family = next;
    Ok(())
}

/// Replace sorted key runs directly from `source` into a newly built `Vec`.
fn replace_key_runs_into<'a, R: Clone + 'a>(
    source: &[R],
    key: &impl Fn(&R) -> i64,
    edits: &[(i64, &'a [R], bool)],
) -> Result<Vec<R>, AsmTransitionError> {
    let mut cursor = 0usize;
    let mut out_len = source.len();
    let mut ranges = Vec::new();
    drop(ranges.try_reserve(edits.len()));
    for &(target, rows, remove) in edits {
        let start = cursor + gallop_partition_point(&source[cursor..], |row| key(row) < target);
        cursor = start;
        while cursor < source.len() && key(&source[cursor]) == target {
            cursor += 1;
        }
        let run = start..cursor;
        if remove && run.is_empty() {
            return Err(AsmTransitionError::RemovedRowAbsent);
        }
        out_len = out_len
            .checked_sub(run.len())
            .and_then(|len| len.checked_add(rows.len()))
            .ok_or(AsmTransitionError::Allocation)?;
        ranges.push((run, rows));
    }
    let mut next = Vec::new();
    next.try_reserve_exact(out_len)
        .map_err(|_| AsmTransitionError::Allocation)?;
    let mut position = 0usize;
    for (run, rows) in ranges {
        next.extend_from_slice(&source[position..run.start]);
        next.extend_from_slice(rows);
        position = run.end;
    }
    next.extend_from_slice(&source[position..]);
    Ok(next)
}

/// Apply sorted edits to a single uniquely owned page buffer in place without
/// double-`memmove`.
fn replace_key_runs_edits_in_place<'a, R: Clone + 'a>(
    family: &mut Vec<R>,
    key: &impl Fn(&R) -> i64,
    edits: &[(i64, &'a [R], bool)],
) -> Result<(), AsmTransitionError> {
    let mut cursor = 0usize;
    let mut resized = Vec::new();
    for &(target, rows, remove) in edits {
        let start = cursor + gallop_partition_point(&family[cursor..], |row| key(row) < target);
        cursor = start;
        while cursor < family.len() && key(&family[cursor]) == target {
            cursor += 1;
        }
        let run = start..cursor;
        if remove && run.is_empty() {
            return Err(AsmTransitionError::RemovedRowAbsent);
        }
        if run.len() == rows.len() {
            family[run].clone_from_slice(rows);
        } else {
            resized.push((run, rows));
        }
    }
    let Some(first) = resized.first().map(|(run, _)| run.start) else {
        return Ok(());
    };
    let (kept, replacing) = resized
        .iter()
        .fold((0, 0), |(kept, replacing), (run, rows)| {
            (kept + run.len(), replacing + rows.len())
        });
    if let Some(growth) = replacing.checked_sub(kept).filter(|&g| g > 0) {
        family
            .try_reserve_exact(growth)
            .map_err(|_| AsmTransitionError::Allocation)?;
    }
    if let [(run, rows)] = resized.as_slice() {
        family.splice(run.clone(), rows.iter().cloned());
        return Ok(());
    }
    if replacing == 0 {
        let mut write = first;
        let mut read = first;
        for (run, _) in resized {
            let keep = run.start - read;
            if write == read {
                write += keep;
            } else {
                for _ in 0..keep {
                    family.swap(write, read);
                    write += 1;
                    read += 1;
                }
            }
            read = run.end;
        }
        if write != read {
            while read < family.len() {
                family.swap(write, read);
                write += 1;
                read += 1;
            }
        }
        family.truncate(write);
        return Ok(());
    }
    let out_len = family
        .len()
        .checked_sub(kept)
        .and_then(|len| len.checked_add(replacing))
        .ok_or(AsmTransitionError::Allocation)?;
    let mut next = Vec::new();
    next.try_reserve_exact(out_len)
        .map_err(|_| AsmTransitionError::Allocation)?;
    let mut position = 0usize;
    for (run, rows) in resized {
        next.extend_from_slice(&family[position..run.start]);
        next.extend_from_slice(rows);
        position = run.end;
    }
    next.extend_from_slice(&family[position..]);
    *family = next;
    Ok(())
}

/// Coalesce adjacent underfilled pages produced by edits when their combined
/// length fits within `PAGE_TARGET`.
fn coalesce_neighbor_pages<R: Clone>(pages: &mut Vec<Arc<Vec<R>>>) {
    let mut i = 0usize;
    while i + 1 < pages.len() {
        let left_len = pages[i].len();
        let right_len = pages[i + 1].len();
        if (left_len < crate::history_records::PAGE_MIN
            || right_len < crate::history_records::PAGE_MIN)
            && left_len + right_len <= crate::history_records::PAGE_TARGET
        {
            let right = pages.remove(i + 1);
            if let Some(left_vec) = Arc::get_mut(&mut pages[i]) {
                left_vec.extend_from_slice(&right);
            } else {
                let mut merged = Vec::new();
                drop(merged.try_reserve(left_len + right_len));
                merged.extend_from_slice(&pages[i]);
                match Arc::try_unwrap(right) {
                    Ok(mut right_vec) => merged.append(&mut right_vec),
                    Err(shared) => merged.extend_from_slice(&shared),
                }
                pages[i] = Arc::new(merged);
            }
        } else {
            i += 1;
        }
    }
}

/// Apply sorted key-run replacements to a block-chunked [`SharedVec`]. Only
/// touched pages are mutated or rebuilt; untouched pages are shared by `Arc`.
fn replace_key_runs_shared<'a, R: Clone + 'a>(
    family: &mut crate::history_records::SharedVec<R>,
    key: impl Fn(&R) -> i64,
    set: impl IntoIterator<Item = (i64, &'a [R])>,
    removed: &[i64],
) -> Result<(), AsmTransitionError> {
    let mut set = set.into_iter().peekable();
    let mut removed = removed.iter().copied().peekable();
    let mut edits: Vec<(i64, &'a [R], bool)> = Vec::new();
    loop {
        let next_removed = removed.peek().copied();
        let (target, rows, remove) = match set.peek() {
            Some(&(target, rows)) if next_removed.is_none_or(|r| target <= r) => {
                set.next();
                (target, rows, next_removed == Some(target))
            }
            _ => match next_removed {
                Some(target) => (target, &[][..], true),
                None => break,
            },
        };
        if remove {
            removed.next();
        }
        edits.push((target, rows, remove));
    }
    if edits.is_empty() {
        return Ok(());
    }
    if family.is_empty() {
        if edits.iter().any(|&(_, _, remove)| remove) {
            return Err(AsmTransitionError::RemovedRowAbsent);
        }
        let mut out_len = 0usize;
        for &(_, rows, _) in &edits {
            out_len = out_len
                .checked_add(rows.len())
                .ok_or(AsmTransitionError::Allocation)?;
        }
        let mut next = Vec::new();
        next.try_reserve_exact(out_len)
            .map_err(|_| AsmTransitionError::Allocation)?;
        for &(_, rows, _) in &edits {
            next.extend_from_slice(rows);
        }
        family.commit_pages(crate::history_records::chunk_vec_into_pages(next));
        return Ok(());
    }

    // Pass 1: locate touched page range per edit and validate all `remove`
    // targets BEFORE mutating any page so errors leave `family` untouched.
    let mut windows: Vec<(usize, usize, usize, usize)> = Vec::new();
    {
        let pages = family.pages();
        let mut page_cursor = 0usize;
        for (edit_idx, &(target, _, remove)) in edits.iter().enumerate() {
            let first_ge = page_cursor
                + gallop_partition_point(&pages[page_cursor..], |page| {
                    key(&page[page.len() - 1]) < target
                });
            let (p_start, p_end) = if first_ge == pages.len() {
                if remove {
                    return Err(AsmTransitionError::RemovedRowAbsent);
                }
                (pages.len() - 1, pages.len())
            } else {
                let mut end = first_ge;
                while end < pages.len() && key(&pages[end][0]) <= target {
                    end += 1;
                }
                if end == first_ge {
                    if remove {
                        return Err(AsmTransitionError::RemovedRowAbsent);
                    }
                    (first_ge, first_ge + 1)
                } else {
                    if remove {
                        let found = pages[first_ge..end].iter().any(|page| {
                            let idx = page.partition_point(|row| key(row) < target);
                            idx < page.len() && key(&page[idx]) == target
                        });
                        if !found {
                            return Err(AsmTransitionError::RemovedRowAbsent);
                        }
                    }
                    (first_ge, end)
                }
            };
            page_cursor = p_start;
            if let Some(last) = windows.last_mut().filter(|last| p_start < last.1) {
                last.1 = last.1.max(p_end);
                last.3 = edit_idx + 1;
            } else {
                windows.push((p_start, p_end, edit_idx, edit_idx + 1));
            }
        }
    }

    // Pass 2: apply each window; untouched pages move or Arc::clone with zero element copy.
    let mut old_pages = family.take_pages_for_edit().into_iter();
    let mut old_pos = 0usize;
    let mut new_pages: Vec<Arc<Vec<R>>> = Vec::new();
    drop(new_pages.try_reserve(old_pages.len() + windows.len()));
    for (w_start, w_end, e_start, e_end) in windows {
        while old_pos < w_start {
            if let Some(page) = old_pages.next() {
                new_pages.push(page);
            }
            old_pos += 1;
        }
        let window_edits = &edits[e_start..e_end];
        if w_end - w_start == 1 {
            let Some(mut page) = old_pages.next() else {
                return Err(AsmTransitionError::Allocation);
            };
            old_pos += 1;
            if let Some(vec) = Arc::get_mut(&mut page) {
                replace_key_runs_edits_in_place(vec, &key, window_edits)?;
                if !vec.is_empty() {
                    if vec.len() > crate::history_records::PAGE_MAX {
                        let taken = std::mem::take(vec);
                        new_pages.extend(crate::history_records::chunk_vec_into_pages(taken));
                    } else {
                        new_pages.push(page);
                    }
                }
            } else {
                let rebuilt = replace_key_runs_into(&page, &key, window_edits)?;
                if !rebuilt.is_empty() {
                    new_pages.extend(crate::history_records::chunk_vec_into_pages(rebuilt));
                }
            }
        } else {
            let mut combined = Vec::new();
            for _ in w_start..w_end {
                if let Some(page) = old_pages.next() {
                    combined.extend_from_slice(&page);
                }
                old_pos += 1;
            }
            replace_key_runs_edits_in_place(&mut combined, &key, window_edits)?;
            if !combined.is_empty() {
                new_pages.extend(crate::history_records::chunk_vec_into_pages(combined));
            }
        }
    }
    new_pages.extend(old_pages);
    coalesce_neighbor_pages(&mut new_pages);
    family.commit_pages(new_pages);
    Ok(())
}

fn rebuild_slots(
    source: &[i64],
    window_edits: &[(i64, usize)],
) -> Result<Vec<i64>, AsmTransitionError> {
    let mut cursor = 0usize;
    let mut out_len = source.len();
    let mut ranges = Vec::new();
    drop(ranges.try_reserve(window_edits.len()));
    for &(target, count) in window_edits {
        let start = cursor + gallop_partition_point(&source[cursor..], |&slot| slot < target);
        cursor = start;
        while cursor < source.len() && source[cursor] == target {
            cursor += 1;
        }
        out_len = out_len
            .checked_sub(cursor - start)
            .and_then(|len| len.checked_add(count))
            .ok_or(AsmTransitionError::MembershipCoverage)?;
        ranges.push((start..cursor, target, count));
    }
    let mut next = Vec::new();
    next.try_reserve_exact(out_len)
        .map_err(|_| AsmTransitionError::MembershipCoverage)?;
    let mut pos = 0usize;
    for (run, slot, count) in ranges {
        next.extend_from_slice(&source[pos..run.start]);
        for _ in 0..count {
            next.push(slot);
        }
        pos = run.end;
    }
    next.extend_from_slice(&source[pos..]);
    Ok(next)
}

/// Apply `(slot, count)` edits to a paged slot family without allocating
/// temporary repeated-slot slices.
fn replace_slot_counts_paged(
    family: &mut crate::history_records::PagedSlots,
    edits: &[(i64, usize)],
) -> Result<(), AsmTransitionError> {
    if edits.is_empty() {
        return Ok(());
    }
    if family.is_empty() {
        let total = edits
            .iter()
            .try_fold(0usize, |acc, &(_, c)| acc.checked_add(c))
            .ok_or(AsmTransitionError::MembershipCoverage)?;
        let mut next = Vec::new();
        next.try_reserve_exact(total)
            .map_err(|_| AsmTransitionError::MembershipCoverage)?;
        for &(slot, count) in edits {
            for _ in 0..count {
                next.push(slot);
            }
        }
        family.commit_pages(crate::history_records::chunk_vec_into_pages(next));
        return Ok(());
    }
    let mut windows: Vec<(usize, usize, usize, usize)> = Vec::new();
    {
        let pages = family.pages();
        let mut page_cursor = 0usize;
        for (edit_idx, &(target, _)) in edits.iter().enumerate() {
            let first_ge = page_cursor
                + gallop_partition_point(&pages[page_cursor..], |page| {
                    page[page.len() - 1] < target
                });
            let (p_start, p_end) = if first_ge == pages.len() {
                (pages.len() - 1, pages.len())
            } else {
                let mut end = first_ge;
                while end < pages.len() && pages[end][0] <= target {
                    end += 1;
                }
                if end == first_ge {
                    (first_ge, first_ge + 1)
                } else {
                    (first_ge, end)
                }
            };
            page_cursor = p_start;
            if let Some(last) = windows.last_mut().filter(|last| p_start < last.1) {
                last.1 = last.1.max(p_end);
                last.3 = edit_idx + 1;
            } else {
                windows.push((p_start, p_end, edit_idx, edit_idx + 1));
            }
        }
    }
    let mut old_pages = family.take_pages_for_edit().into_iter();
    let mut old_pos = 0usize;
    let mut new_pages: Vec<Arc<Vec<i64>>> = Vec::new();
    drop(new_pages.try_reserve(old_pages.len() + windows.len()));
    for (w_start, w_end, e_start, e_end) in windows {
        while old_pos < w_start {
            if let Some(page) = old_pages.next() {
                new_pages.push(page);
            }
            old_pos += 1;
        }
        let window_edits = &edits[e_start..e_end];
        if w_end - w_start == 1 {
            let Some(mut page) = old_pages.next() else {
                return Err(AsmTransitionError::MembershipCoverage);
            };
            old_pos += 1;
            if let Some(vec) = Arc::get_mut(&mut page) {
                let rebuilt = rebuild_slots(vec, window_edits)?;
                if !rebuilt.is_empty() {
                    if rebuilt.len() > crate::history_records::PAGE_MAX {
                        new_pages.extend(crate::history_records::chunk_vec_into_pages(rebuilt));
                    } else {
                        *vec = rebuilt;
                        new_pages.push(page);
                    }
                }
            } else {
                let rebuilt = rebuild_slots(&page, window_edits)?;
                if !rebuilt.is_empty() {
                    new_pages.extend(crate::history_records::chunk_vec_into_pages(rebuilt));
                }
            }
        } else {
            let mut combined = Vec::new();
            for _ in w_start..w_end {
                if let Some(page) = old_pages.next() {
                    combined.extend_from_slice(&page);
                }
                old_pos += 1;
            }
            let rebuilt = rebuild_slots(&combined, window_edits)?;
            if !rebuilt.is_empty() {
                new_pages.extend(crate::history_records::chunk_vec_into_pages(rebuilt));
            }
        }
    }
    new_pages.extend(old_pages);
    coalesce_neighbor_pages(&mut new_pages);
    family.commit_pages(new_pages);
    Ok(())
}

/// 2-level paged cursor lookup for sorted `PagedSlots`.
struct PagedSlotCursor<'a> {
    pages: &'a [Arc<Vec<i64>>],
    page: usize,
    offset: usize,
}

impl<'a> PagedSlotCursor<'a> {
    fn new(family: &'a crate::history_records::PagedSlots) -> Self {
        Self {
            pages: family.pages(),
            page: 0,
            offset: 0,
        }
    }

    /// Advance to the first slot `>= target` and return whether `target` is present.
    fn contains_from(&mut self, target: i64) -> bool {
        if self.page >= self.pages.len() {
            return false;
        }
        let cur = &self.pages[self.page];
        if self.offset < cur.len() && cur[cur.len() - 1] >= target {
            self.offset += gallop_partition_point(&cur[self.offset..], |&slot| slot < target);
            return self.offset < cur.len() && cur[self.offset] == target;
        }
        let next_start = self.page + 1;
        if next_start >= self.pages.len() {
            self.page = self.pages.len();
            self.offset = 0;
            return false;
        }
        let page_idx = next_start
            + gallop_partition_point(&self.pages[next_start..], |p| p[p.len() - 1] < target);
        if page_idx >= self.pages.len() {
            self.page = self.pages.len();
            self.offset = 0;
            return false;
        }
        self.page = page_idx;
        let page = &self.pages[page_idx];
        self.offset = gallop_partition_point(page, |&slot| slot < target);
        self.offset < page.len() && page[self.offset] == target
    }

    /// Advance past all occurrences of `target`, returning how many matched.
    fn count_run(&mut self, target: i64) -> usize {
        if !self.contains_from(target) {
            return 0;
        }
        let mut count = 0usize;
        while self.page < self.pages.len() {
            let page = &self.pages[self.page];
            while self.offset < page.len() && page[self.offset] == target {
                count += 1;
                self.offset += 1;
            }
            if self.offset < page.len() {
                break;
            }
            self.page += 1;
            self.offset = 0;
        }
        count
    }
}

fn paged_follows(family: &crate::history_records::PagedSlots, low: i64, high: i64) -> bool {
    let idx = family.partition_point(|&key| key <= low);
    family.get(idx).is_some_and(|&key| key < high)
}

fn entity_tags(topology: &AsmHistoricalTopology) -> Vec<AsmHistoricalEntityTags> {
    group_entity_tags(topology.persistent_subentity_tags.iter().cloned())
}

fn group_entity_tags(
    tags: impl IntoIterator<Item = AsmHistoricalPersistentSubentityTag>,
) -> Vec<AsmHistoricalEntityTags> {
    let mut groups: Vec<AsmHistoricalEntityTags> = Vec::new();
    for tag in tags {
        if let Some(last) = groups
            .last_mut()
            .filter(|last| last.entity_ref == tag.entity_ref)
        {
            last.tags.push(tag);
        } else {
            groups.push(AsmHistoricalEntityTags {
                entity_ref: tag.entity_ref,
                tags: vec![tag],
            });
        }
    }
    groups
}

fn slot_repeats(
    family: &crate::history_records::PagedSlots,
) -> Option<Vec<AsmHistoricalSlotRepeat>> {
    let mut groups: Vec<AsmHistoricalSlotRepeat> = Vec::new();
    let mut previous = None;
    let mut count = 0_u32;
    for &slot in family {
        if previous == Some(slot) {
            count = count.checked_add(1)?;
        } else {
            if previous.is_some_and(|previous| previous > slot) {
                return None;
            }
            if let Some(slot) = previous.filter(|_| count >= 2) {
                groups.push(AsmHistoricalSlotRepeat { slot, count });
            }
            previous = Some(slot);
            count = 1;
        }
    }
    if let Some(slot) = previous.filter(|_| count >= 2) {
        groups.push(AsmHistoricalSlotRepeat { slot, count });
    }
    Some(groups)
}

fn distinct_slots(family: &crate::history_records::PagedSlots) -> Vec<i64> {
    let mut slots = family.to_vec();
    slots.dedup();
    slots
}

#[cfg(test)]
fn apply_slot_repeats_inner(
    membership: &AsmHistoricalEntityDelta,
    rows: &AsmHistoricalRowDelta<AsmHistoricalSlotRepeat>,
    family: &mut Vec<i64>,
    updated_records: &[i64],
    trusted_sorted: bool,
) -> Result<(), AsmTransitionError> {
    let mut paged = crate::history_records::PagedSlots::from(std::mem::take(family));
    let res = apply_slot_repeats_paged(
        membership,
        rows,
        &mut paged,
        updated_records,
        trusted_sorted,
    );
    *family = paged.to_vec();
    res
}

fn apply_slot_repeats_paged(
    membership: &AsmHistoricalEntityDelta,
    rows: &AsmHistoricalRowDelta<AsmHistoricalSlotRepeat>,
    family: &mut crate::history_records::PagedSlots,
    updated_records: &[i64],
    trusted_sorted: bool,
) -> Result<(), AsmTransitionError> {
    if rows.is_empty()
        && membership.inserted.is_empty()
        && membership.deleted.is_empty()
        && membership.updated.is_empty()
    {
        return Ok(());
    }
    if rows.is_empty() && !family.has_adjacent_equal() {
        return apply_membership_paged(membership, family, updated_records, trusted_sorted);
    }
    if !trusted_sorted && family.has_descending_adjacent() {
        return Err(AsmTransitionError::UnsortedFamily);
    }
    check_delta_order(membership)?;
    let updates_match = if updated_records.is_empty() {
        membership.updated.is_empty()
    } else if updated_records.len() < family.len() / 4
        && strictly_sorted(updated_records.iter().copied())
    {
        let mut deleted = membership.deleted.iter().peekable();
        let mut cursor = PagedSlotCursor::new(family);
        let expected_updates = updated_records.iter().copied().filter(|slot| {
            while deleted.peek().is_some_and(|&&key| key < *slot) {
                deleted.next();
            }
            if deleted.peek().is_some_and(|&&key| key == *slot) {
                return false;
            }
            cursor.contains_from(*slot)
        });
        expected_updates.eq(membership.updated.iter().copied())
    } else {
        let mut revisions = updated_records.iter().peekable();
        let mut deleted = membership.deleted.iter().peekable();
        let mut previous = None;
        let expected_updates = family.iter().copied().filter(|&slot| {
            if previous == Some(slot) {
                return false;
            }
            previous = Some(slot);
            while revisions.peek().is_some_and(|&&key| key < slot) {
                revisions.next();
            }
            while deleted.peek().is_some_and(|&&key| key < slot) {
                deleted.next();
            }
            revisions.peek().is_some_and(|&&key| key == slot)
                && deleted.peek().is_none_or(|&&key| key != slot)
        });
        expected_updates.eq(membership.updated.iter().copied())
    };
    if !updates_match {
        return Err(AsmTransitionError::InvalidUpdate);
    }
    if !membership.inserted.is_empty() || !membership.deleted.is_empty() {
        if intersects(&membership.inserted, &membership.deleted) {
            return Err(AsmTransitionError::InsertedPresent);
        }
        let mut ins_cursor = PagedSlotCursor::new(family);
        let mut first_inserted_present = None;
        for &slot in &membership.inserted {
            if ins_cursor.contains_from(slot) {
                first_inserted_present = Some(slot);
                break;
            }
        }
        let mut del_cursor = PagedSlotCursor::new(family);
        let mut first_deleted_absent = None;
        for &slot in &membership.deleted {
            if !del_cursor.contains_from(slot) {
                first_deleted_absent = Some(slot);
                break;
            }
        }
        let follows = |keys: &[i64], low: i64, high: i64| {
            keys.get(keys.partition_point(|&key| key <= low))
                .is_some_and(|&key| key < high)
        };
        match (first_inserted_present, first_deleted_absent) {
            (Some(inserted), Some(absent))
                if absent < inserted
                    && (paged_follows(family, absent, inserted)
                        || follows(&membership.inserted, absent, inserted)) =>
            {
                return Err(AsmTransitionError::DeletedAbsent);
            }
            (Some(_), _) => return Err(AsmTransitionError::InsertedPresent),
            (None, Some(_)) => return Err(AsmTransitionError::DeletedAbsent),
            (None, None) => {}
        }
    }
    if !rows.is_empty()
        && (!ordered_keys(&rows.set) || !strictly_sorted(rows.removed.iter().copied()))
    {
        return Err(AsmTransitionError::UnsortedFamily);
    }
    let mut cursor = PagedSlotCursor::new(family);
    let mut ins = membership.inserted.iter().copied().peekable();
    let mut del = membership.deleted.iter().copied().peekable();
    let mut set = rows.set.iter().peekable();
    let mut rem = rows.removed.iter().copied().peekable();
    let mut edits: Vec<(i64, usize)> = Vec::new();
    let mut deferred_coverage_err = false;
    loop {
        let mut next: Option<i64> = None;
        for candidate in [
            ins.peek().copied(),
            del.peek().copied(),
            set.peek().map(|row| row.slot),
            rem.peek().copied(),
        ]
        .into_iter()
        .flatten()
        {
            next = Some(match next {
                Some(current) => current.min(candidate),
                None => candidate,
            });
        }
        let Some(target) = next else { break };
        let is_ins = ins.next_if_eq(&target).is_some();
        let is_del = del.next_if_eq(&target).is_some();
        let set_count = set.next_if(|row| row.slot == target).map(|row| row.count);
        let is_rem = rem.next_if_eq(&target).is_some();

        let old_count = cursor.count_run(target);
        if u32::try_from(old_count).is_err() {
            return Err(AsmTransitionError::UnsortedFamily);
        }
        if is_rem && old_count < 2 {
            return Err(AsmTransitionError::RemovedRowAbsent);
        }
        let present_after = if is_ins {
            true
        } else if is_del {
            false
        } else {
            old_count > 0
        };
        let post_repeat = if let Some(count) = set_count {
            Some(count)
        } else if is_rem {
            None
        } else if old_count >= 2 {
            u32::try_from(old_count).ok()
        } else {
            None
        };
        if let Some(count) = post_repeat {
            if count < 2 || !present_after {
                deferred_coverage_err = true;
            }
        }
        let new_count = if !present_after {
            0
        } else if let Some(count) = post_repeat {
            usize::try_from(count).map_err(|_| AsmTransitionError::MembershipCoverage)?
        } else {
            1
        };
        if old_count != new_count {
            edits.push((target, new_count));
        }
    }
    if deferred_coverage_err {
        return Err(AsmTransitionError::MembershipCoverage);
    }
    replace_slot_counts_paged(family, &edits)
}

impl AsmHistoricalTransition {
    /// Forward change from `older` (or empty before the tail) to `newer`, using
    /// pre-sorted `(entity_ref, record_ref)` version slices with no map allocation.
    pub(crate) fn between_sorted(
        older: Option<SortedStateSnapshot<'_>>,
        (_newer_state_id, new, new_versions): SortedStateSnapshot<'_>,
    ) -> Option<Self> {
        let empty = AsmHistoricalTopology::default();
        let (older_state_id, old_topology, old_versions) = match older {
            Some((state_id, topology, versions)) => (Some(state_id), topology, versions),
            None => (None, &empty, &[][..]),
        };
        let old_surfaces = slot_repeats(&old_topology.surfaces)?;
        let new_surfaces = slot_repeats(&new.surfaces)?;
        let old_curves = slot_repeats(&old_topology.curves)?;
        let new_curves = slot_repeats(&new.curves)?;
        let delta = |n: &[i64], o: &[i64]| entity_delta_sorted(n, o, new_versions, old_versions);
        let delta_paged = |n: &crate::history_records::PagedSlots,
                           o: &crate::history_records::PagedSlots| {
            entity_delta_sorted(&n.to_vec(), &o.to_vec(), new_versions, old_versions)
        };
        let new_keys: Vec<i64> = new_versions.iter().map(|&(k, _)| k).collect();
        let old_keys: Vec<i64> = old_versions.iter().map(|&(k, _)| k).collect();
        let records = delta(&new_keys, &old_keys)?;
        let revisions: BTreeSet<_> = records
            .inserted
            .iter()
            .chain(&records.updated)
            .copied()
            .collect();
        let record_revisions = revisions
            .into_iter()
            .map(|entity_ref| {
                Some(AsmEntityVersion {
                    entity_ref,
                    record_ref: lookup_sorted(new_versions, entity_ref)?,
                })
            })
            .collect::<Option<_>>()?;
        Self::build_with_delta(
            older_state_id,
            records,
            record_revisions,
            old_topology,
            new,
            (old_surfaces, new_surfaces, old_curves, new_curves),
            (delta_paged, delta),
        )
    }

    fn build_with_delta(
        previous_state_id: Option<i64>,
        records: AsmHistoricalEntityDelta,
        record_revisions: Vec<AsmEntityVersion>,
        old_topology: &AsmHistoricalTopology,
        new: &AsmHistoricalTopology,
        (old_surfaces, new_surfaces, old_curves, new_curves): (
            Vec<AsmHistoricalSlotRepeat>,
            Vec<AsmHistoricalSlotRepeat>,
            Vec<AsmHistoricalSlotRepeat>,
            Vec<AsmHistoricalSlotRepeat>,
        ),
        (delta_paged, delta): (
            impl Fn(
                &crate::history_records::PagedSlots,
                &crate::history_records::PagedSlots,
            ) -> Option<AsmHistoricalEntityDelta>,
            impl Fn(&[i64], &[i64]) -> Option<AsmHistoricalEntityDelta>,
        ),
    ) -> Option<Self> {
        Some(Self {
            geometry_unchanged: false,
            previous_state_id,
            records,
            record_revisions,
            topology: AsmHistoricalTopologyDelta {
                bodies: delta_paged(&new.bodies, &old_topology.bodies)?,
                regions: delta_paged(&new.regions, &old_topology.regions)?,
                shells: delta_paged(&new.shells, &old_topology.shells)?,
                faces: delta_paged(&new.faces, &old_topology.faces)?,
                loops: delta_paged(&new.loops, &old_topology.loops)?,
                coedges: delta_paged(&new.coedges, &old_topology.coedges)?,
                edges: delta_paged(&new.edges, &old_topology.edges)?,
                vertices: delta_paged(&new.vertices, &old_topology.vertices)?,
                points: delta_paged(&new.points, &old_topology.points)?,
                surfaces: delta(
                    &distinct_slots(&new.surfaces),
                    &distinct_slots(&old_topology.surfaces),
                )?,
                curves: delta(
                    &distinct_slots(&new.curves),
                    &distinct_slots(&old_topology.curves),
                )?,
                pcurves: delta_paged(&new.pcurves, &old_topology.pcurves)?,
            },
            rows: AsmHistoricalRowsDelta {
                face_envelopes: AsmHistoricalRowDelta::between(
                    &old_topology.face_envelopes.to_vec(),
                    &new.face_envelopes.to_vec(),
                )?
                .into(),
                edge_envelopes: AsmHistoricalRowDelta::between(
                    &old_topology.edge_envelopes.to_vec(),
                    &new.edge_envelopes.to_vec(),
                )?
                .into(),
                surface_repeats: AsmHistoricalRowDelta::between(&old_surfaces, &new_surfaces)?,
                curve_repeats: AsmHistoricalRowDelta::between(&old_curves, &new_curves)?,
                surface_radii: AsmHistoricalRowDelta::between(
                    &old_topology.surface_radii.to_vec(),
                    &new.surface_radii.to_vec(),
                )?,
                surface_cylinders: AsmHistoricalRowDelta::between(
                    &old_topology.surface_cylinders.to_vec(),
                    &new.surface_cylinders.to_vec(),
                )?,
                surface_planes: AsmHistoricalRowDelta::between(
                    &old_topology.surface_planes.to_vec(),
                    &new.surface_planes.to_vec(),
                )?,
                surface_cones: AsmHistoricalRowDelta::between(
                    &old_topology.surface_cones.to_vec(),
                    &new.surface_cones.to_vec(),
                )?,
                surface_axes: AsmHistoricalRowDelta::between(
                    &old_topology.surface_axes.to_vec(),
                    &new.surface_axes.to_vec(),
                )?,
                curve_axes: AsmHistoricalRowDelta::between(
                    &old_topology.curve_axes.to_vec(),
                    &new.curve_axes.to_vec(),
                )?,
                persistent_subentity_tags: AsmHistoricalRowDelta::between(
                    &entity_tags(old_topology),
                    &entity_tags(new),
                )?,
                body_regions: AsmHistoricalRowDelta::between(
                    &old_topology.body_regions.to_vec(),
                    &new.body_regions.to_vec(),
                )?,
                region_shells: AsmHistoricalRowDelta::between(
                    &old_topology.region_shells.to_vec(),
                    &new.region_shells.to_vec(),
                )?,
                shell_faces: AsmHistoricalRowDelta::between(
                    &old_topology.shell_faces.to_vec(),
                    &new.shell_faces.to_vec(),
                )?,
                shell_wire_edges: AsmHistoricalRowDelta::between(
                    &old_topology.shell_wire_edges.to_vec(),
                    &new.shell_wire_edges.to_vec(),
                )?,
                shell_free_vertices: AsmHistoricalRowDelta::between(
                    &old_topology.shell_free_vertices.to_vec(),
                    &new.shell_free_vertices.to_vec(),
                )?,
                body_design_links: AsmHistoricalRowDelta::between(
                    &old_topology.body_design_links.to_vec(),
                    &new.body_design_links.to_vec(),
                )?,
                face_loops: AsmHistoricalRowDelta::between(
                    &old_topology.face_loops.to_vec(),
                    &new.face_loops.to_vec(),
                )?,
                loop_coedges: AsmHistoricalRowDelta::between(
                    &old_topology.loop_coedges.to_vec(),
                    &new.loop_coedges.to_vec(),
                )?,
                coedge_topology: AsmHistoricalRowDelta::between(
                    &old_topology.coedge_topology.to_vec(),
                    &new.coedge_topology.to_vec(),
                )?,
                edge_vertices: AsmHistoricalRowDelta::between(
                    &old_topology.edge_vertices.to_vec(),
                    &new.edge_vertices.to_vec(),
                )?,
                face_surfaces: AsmHistoricalRowDelta::between(
                    &old_topology.face_surfaces.to_vec(),
                    &new.face_surfaces.to_vec(),
                )?,
                vertex_points: AsmHistoricalRowDelta::between(
                    &old_topology.vertex_points.to_vec(),
                    &new.vertex_points.to_vec(),
                )?,
                face_senses: AsmHistoricalRowDelta::between(
                    &old_topology.face_senses.to_vec(),
                    &new.face_senses.to_vec(),
                )?,
                edge_curves: AsmHistoricalRowDelta::between(
                    &old_topology.edge_curves.to_vec(),
                    &new.edge_curves.to_vec(),
                )?,
                coedge_pcurves: AsmHistoricalRowDelta::between(
                    &old_topology.coedge_pcurves.to_vec(),
                    &new.coedge_pcurves.to_vec(),
                )?,
                point_positions: AsmHistoricalRowDelta::between(
                    &old_topology.point_positions.to_vec(),
                    &new.point_positions.to_vec(),
                )?,
                edge_samples: AsmHistoricalRowDelta::between(
                    &old_topology.edge_samples.to_vec(),
                    &new.edge_samples.to_vec(),
                )?,
                face_samples: AsmHistoricalRowDelta::between(
                    &old_topology.face_samples.to_vec(),
                    &new.face_samples.to_vec(),
                )?,
            },
        })
    }

    /// Forward change from `older`, or empty before the tail, to `newer`.
    #[cfg(test)]
    pub(crate) fn between(
        older: Option<AsmStateSnapshot<'_>>,
        newer: AsmStateSnapshot<'_>,
    ) -> Option<Self> {
        let empty = AsmHistoricalTopology::default();
        let empty_versions = BTreeMap::new();
        let old_topology = older.as_ref().map_or(&empty, |state| state.topology);
        let old_versions = older
            .as_ref()
            .map_or(&empty_versions, |state| state.versions);
        let new = newer.topology;

        let old_surfaces = slot_repeats(&old_topology.surfaces)?;
        let new_surfaces = slot_repeats(&new.surfaces)?;
        let old_curves = slot_repeats(&old_topology.curves)?;
        let new_curves = slot_repeats(&new.curves)?;
        let delta = |new: &[i64], old: &[i64]| entity_delta(new, old, newer.versions, old_versions);
        let delta_paged = |n: &crate::history_records::PagedSlots,
                           o: &crate::history_records::PagedSlots| {
            entity_delta(&n.to_vec(), &o.to_vec(), newer.versions, old_versions)
        };
        let records = delta(
            &newer.versions.keys().copied().collect::<Vec<_>>(),
            &old_versions.keys().copied().collect::<Vec<_>>(),
        )?;
        let revisions: BTreeSet<_> = records
            .inserted
            .iter()
            .chain(&records.updated)
            .copied()
            .collect();
        let record_revisions = revisions
            .into_iter()
            .map(|entity_ref| {
                Some(AsmEntityVersion {
                    entity_ref,
                    record_ref: *newer.versions.get(&entity_ref)?,
                })
            })
            .collect::<Option<_>>()?;
        Self::build_with_delta(
            older.map(|state| state.state_id),
            records,
            record_revisions,
            old_topology,
            new,
            (old_surfaces, new_surfaces, old_curves, new_curves),
            (delta_paged, delta),
        )
    }

    #[cfg(test)]
    fn apply_topology(
        &self,
        topology: &mut AsmHistoricalTopology,
    ) -> Result<(), AsmTransitionError> {
        self.apply_topology_inner(topology, false, true)
    }

    fn apply_topology_sorted(
        &self,
        topology: &mut AsmHistoricalTopology,
    ) -> Result<(), AsmTransitionError> {
        self.apply_topology_inner(topology, true, true)
    }

    pub(crate) fn apply_topology_without_envelopes(
        &self,
        topology: &mut AsmHistoricalTopology,
    ) -> Result<(), AsmTransitionError> {
        self.apply_topology_inner(topology, true, false)
    }

    /// Applies only the membership and row tables read by body-closure walks
    /// (and, when `include_retained_markers` is set, the additional marker
    /// tables checked by `AsmHistoricalTopology::has_retained_rows`).
    pub(crate) fn apply_topology_for_body_closures(
        &self,
        topology: &mut AsmHistoricalTopology,
        include_retained_markers: bool,
    ) -> Result<(), AsmTransitionError> {
        apply_membership_paged(
            &self.topology.bodies,
            &mut topology.bodies,
            &self.records.updated,
            true,
        )?;
        self.rows
            .body_regions
            .apply_inner_shared(&mut topology.body_regions, true)?;
        self.rows
            .region_shells
            .apply_inner_shared(&mut topology.region_shells, true)?;
        self.rows
            .shell_faces
            .apply_inner_shared(&mut topology.shell_faces, true)?;
        self.rows
            .shell_wire_edges
            .apply_inner_shared(&mut topology.shell_wire_edges, true)?;
        self.rows
            .shell_free_vertices
            .apply_inner_shared(&mut topology.shell_free_vertices, true)?;
        self.rows
            .face_loops
            .apply_inner_shared(&mut topology.face_loops, true)?;
        self.rows
            .loop_coedges
            .apply_inner_shared(&mut topology.loop_coedges, true)?;
        self.rows
            .coedge_topology
            .apply_inner_shared(&mut topology.coedge_topology, true)?;
        self.rows
            .edge_vertices
            .apply_inner_shared(&mut topology.edge_vertices, true)?;
        self.rows
            .face_surfaces
            .apply_inner_shared(&mut topology.face_surfaces, true)?;
        self.rows
            .vertex_points
            .apply_inner_shared(&mut topology.vertex_points, true)?;
        self.rows
            .edge_curves
            .apply_inner_shared(&mut topology.edge_curves, true)?;
        self.rows
            .coedge_pcurves
            .apply_inner_shared(&mut topology.coedge_pcurves, true)?;
        if include_retained_markers {
            self.rows
                .surface_planes
                .apply_inner_shared(&mut topology.surface_planes, true)?;
            self.rows
                .surface_cylinders
                .apply_inner_shared(&mut topology.surface_cylinders, true)?;
            self.rows
                .curve_axes
                .apply_inner_shared(&mut topology.curve_axes, true)?;
        }
        Ok(())
    }

    fn apply_envelopes_sorted(
        &self,
        face_envelopes: &mut AsmHistoricalEnvelopeCache,
        edge_envelopes: &mut AsmHistoricalEnvelopeCache,
    ) -> Result<(), AsmTransitionError> {
        if !self.rows.face_envelopes.is_empty() {
            self.rows
                .face_envelopes
                .apply_inner_shared(face_envelopes, true)?;
        }
        if !self.rows.edge_envelopes.is_empty() {
            self.rows
                .edge_envelopes
                .apply_inner_shared(edge_envelopes, true)?;
        }
        Ok(())
    }

    fn apply_topology_inner(
        &self,
        topology: &mut AsmHistoricalTopology,
        trusted_sorted: bool,
        include_envelopes: bool,
    ) -> Result<(), AsmTransitionError> {
        apply_membership_paged(
            &self.topology.bodies,
            &mut topology.bodies,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_membership_paged(
            &self.topology.regions,
            &mut topology.regions,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_membership_paged(
            &self.topology.shells,
            &mut topology.shells,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_membership_paged(
            &self.topology.faces,
            &mut topology.faces,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_membership_paged(
            &self.topology.loops,
            &mut topology.loops,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_membership_paged(
            &self.topology.coedges,
            &mut topology.coedges,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_membership_paged(
            &self.topology.edges,
            &mut topology.edges,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_membership_paged(
            &self.topology.vertices,
            &mut topology.vertices,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_membership_paged(
            &self.topology.points,
            &mut topology.points,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_slot_repeats_paged(
            &self.topology.surfaces,
            &self.rows.surface_repeats,
            &mut topology.surfaces,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_slot_repeats_paged(
            &self.topology.curves,
            &self.rows.curve_repeats,
            &mut topology.curves,
            &self.records.updated,
            trusted_sorted,
        )?;
        apply_membership_paged(
            &self.topology.pcurves,
            &mut topology.pcurves,
            &self.records.updated,
            trusted_sorted,
        )?;
        self.rows
            .surface_radii
            .apply_inner_shared(&mut topology.surface_radii, trusted_sorted)?;
        self.rows
            .surface_cylinders
            .apply_inner_shared(&mut topology.surface_cylinders, trusted_sorted)?;
        self.rows
            .surface_planes
            .apply_inner_shared(&mut topology.surface_planes, trusted_sorted)?;
        self.rows
            .surface_cones
            .apply_inner_shared(&mut topology.surface_cones, trusted_sorted)?;
        self.rows
            .surface_axes
            .apply_inner_shared(&mut topology.surface_axes, trusted_sorted)?;
        self.rows
            .curve_axes
            .apply_inner_shared(&mut topology.curve_axes, trusted_sorted)?;
        self.rows
            .body_regions
            .apply_inner_shared(&mut topology.body_regions, trusted_sorted)?;
        self.rows
            .region_shells
            .apply_inner_shared(&mut topology.region_shells, trusted_sorted)?;
        self.rows
            .shell_faces
            .apply_inner_shared(&mut topology.shell_faces, trusted_sorted)?;
        self.rows
            .shell_wire_edges
            .apply_inner_shared(&mut topology.shell_wire_edges, trusted_sorted)?;
        self.rows
            .shell_free_vertices
            .apply_inner_shared(&mut topology.shell_free_vertices, trusted_sorted)?;
        self.rows
            .body_design_links
            .apply_inner_shared(&mut topology.body_design_links, trusted_sorted)?;
        if include_envelopes {
            if !self.rows.face_envelopes.is_empty() {
                self.rows
                    .face_envelopes
                    .apply_inner_shared(&mut topology.face_envelopes, trusted_sorted)?;
            }
            if !self.rows.edge_envelopes.is_empty() {
                self.rows
                    .edge_envelopes
                    .apply_inner_shared(&mut topology.edge_envelopes, trusted_sorted)?;
            }
        }
        self.rows
            .face_loops
            .apply_inner_shared(&mut topology.face_loops, trusted_sorted)?;
        self.rows
            .loop_coedges
            .apply_inner_shared(&mut topology.loop_coedges, trusted_sorted)?;
        self.rows
            .coedge_topology
            .apply_inner_shared(&mut topology.coedge_topology, trusted_sorted)?;
        self.rows
            .edge_vertices
            .apply_inner_shared(&mut topology.edge_vertices, trusted_sorted)?;
        self.rows
            .face_surfaces
            .apply_inner_shared(&mut topology.face_surfaces, trusted_sorted)?;
        self.rows
            .face_senses
            .apply_inner_shared(&mut topology.face_senses, trusted_sorted)?;
        self.rows
            .vertex_points
            .apply_inner_shared(&mut topology.vertex_points, trusted_sorted)?;
        self.rows
            .edge_curves
            .apply_inner_shared(&mut topology.edge_curves, trusted_sorted)?;
        self.rows
            .coedge_pcurves
            .apply_inner_shared(&mut topology.coedge_pcurves, trusted_sorted)?;
        self.rows
            .point_positions
            .apply_inner_shared(&mut topology.point_positions, trusted_sorted)?;
        self.rows
            .edge_samples
            .apply_inner_shared(&mut topology.edge_samples, trusted_sorted)?;
        self.rows
            .face_samples
            .apply_inner_shared(&mut topology.face_samples, trusted_sorted)?;
        let tags = &self.rows.persistent_subentity_tags;
        if !tags.is_empty() {
            if tags.set.iter().any(|group| {
                group.tags.is_empty()
                    || group
                        .tags
                        .iter()
                        .any(|tag| tag.entity_ref != group.entity_ref)
            }) || !strictly_sorted(tags.set.iter().map(|group| group.entity_ref))
                || !strictly_sorted(tags.removed.iter().copied())
                || (!trusted_sorted
                    && !topology
                        .persistent_subentity_tags
                        .is_sorted_by_key(|tag| tag.entity_ref))
            {
                return Err(AsmTransitionError::UnsortedFamily);
            }
            replace_key_runs_shared(
                &mut topology.persistent_subentity_tags,
                |tag| tag.entity_ref,
                tags.set
                    .iter()
                    .map(|group| (group.entity_ref, group.tags.as_slice())),
                &tags.removed,
            )?;
        }
        Ok(())
    }

    fn check_revision_coverage(&self) -> Result<(), AsmTransitionError> {
        check_delta_order(&self.records)?;
        if !strictly_sorted(self.record_revisions.iter().map(|row| row.entity_ref)) {
            return Err(AsmTransitionError::UnsortedFamily);
        }
        let mut inserted = self.records.inserted.iter().peekable();
        let mut updated = self.records.updated.iter().peekable();
        for row in &self.record_revisions {
            match (inserted.peek().copied(), updated.peek().copied()) {
                (Some(a), Some(b)) if a == b => return Err(AsmTransitionError::RevisionCoverage),
                (Some(a), Some(b)) if a < b && *a == row.entity_ref => {
                    inserted.next();
                }
                (Some(_), Some(b)) if *b == row.entity_ref => {
                    updated.next();
                }
                (Some(a), None) if *a == row.entity_ref => {
                    inserted.next();
                }
                (None, Some(b)) if *b == row.entity_ref => {
                    updated.next();
                }
                _ => return Err(AsmTransitionError::RevisionCoverage),
            }
        }
        if inserted.next().is_some()
            || updated.next().is_some()
            || intersects(&self.records.deleted, &self.records.inserted)
            || intersects(&self.records.deleted, &self.records.updated)
        {
            return Err(AsmTransitionError::RevisionCoverage);
        }
        Ok(())
    }

    fn apply_version_map(
        &self,
        versions: &mut FastMap<i64, i64>,
    ) -> Result<(), AsmTransitionError> {
        self.check_revision_coverage()?;
        for revision in &self.record_revisions {
            if self
                .records
                .inserted
                .binary_search(&revision.entity_ref)
                .is_ok()
            {
                if versions.contains_key(&revision.entity_ref) {
                    return Err(AsmTransitionError::InsertedPresent);
                }
            } else if versions
                .get(&revision.entity_ref)
                .is_none_or(|old| *old == revision.record_ref)
            {
                return Err(AsmTransitionError::InvalidUpdate);
            }
        }
        for slot in &self.records.deleted {
            if versions.remove(slot).is_none() {
                return Err(AsmTransitionError::DeletedAbsent);
            }
        }
        versions.extend(
            self.record_revisions
                .iter()
                .map(|row| (row.entity_ref, row.record_ref)),
        );
        Ok(())
    }
}

fn intersects(left: &[i64], right: &[i64]) -> bool {
    let mut right = right.iter().peekable();
    left.iter().any(|key| {
        while right.peek().is_some_and(|&other| other < key) {
            right.next();
        }
        right.peek().is_some_and(|&other| other == key)
    })
}

fn check_delta_order(delta: &AsmHistoricalEntityDelta) -> Result<(), AsmTransitionError> {
    if [&delta.inserted, &delta.deleted, &delta.updated]
        .iter()
        .any(|keys| !strictly_sorted(keys.iter().copied()))
    {
        return Err(AsmTransitionError::UnsortedFamily);
    }
    Ok(())
}

#[cfg(test)]
fn apply_membership(
    delta: &AsmHistoricalEntityDelta,
    family: &mut Vec<i64>,
    updated_records: &[i64],
) -> Result<(), AsmTransitionError> {
    let mut paged = crate::history_records::PagedSlots::from(std::mem::take(family));
    let res = apply_membership_paged(delta, &mut paged, updated_records, false);
    *family = paged.to_vec();
    res
}

fn apply_membership_paged(
    delta: &AsmHistoricalEntityDelta,
    family: &mut crate::history_records::PagedSlots,
    updated_records: &[i64],
    trusted_sorted: bool,
) -> Result<(), AsmTransitionError> {
    if delta.inserted.is_empty() && delta.deleted.is_empty() && delta.updated.is_empty() {
        return Ok(());
    }
    check_delta_order(delta)?;
    if !trusted_sorted && !family.is_strictly_sorted() {
        return Err(AsmTransitionError::UnsortedFamily);
    }
    let updates_match = if updated_records.is_empty() {
        delta.updated.is_empty()
    } else if updated_records.len() < family.len() / 4
        && strictly_sorted(updated_records.iter().copied())
    {
        let mut deleted = delta.deleted.iter().peekable();
        let mut cursor = PagedSlotCursor::new(family);
        let expected_updates = updated_records.iter().copied().filter(|slot| {
            while deleted.peek().is_some_and(|&&key| key < *slot) {
                deleted.next();
            }
            if deleted.peek().is_some_and(|&&key| key == *slot) {
                return false;
            }
            cursor.contains_from(*slot)
        });
        expected_updates.eq(delta.updated.iter().copied())
    } else {
        let mut revisions = updated_records.iter().peekable();
        let mut deleted = delta.deleted.iter().peekable();
        let expected_updates = family.iter().copied().filter(|slot| {
            while revisions.peek().is_some_and(|&&key| key < *slot) {
                revisions.next();
            }
            while deleted.peek().is_some_and(|&&key| key < *slot) {
                deleted.next();
            }
            revisions.peek().is_some_and(|&&key| key == *slot)
                && deleted.peek().is_none_or(|&&key| key != *slot)
        });
        expected_updates.eq(delta.updated.iter().copied())
    };
    if !updates_match {
        return Err(AsmTransitionError::InvalidUpdate);
    }
    if delta.inserted.is_empty() && delta.deleted.is_empty() {
        return Ok(());
    }
    if intersects(&delta.inserted, &delta.deleted) {
        return Err(AsmTransitionError::InsertedPresent);
    }
    let mut ins_cursor = PagedSlotCursor::new(family);
    let mut first_inserted_present = None;
    for &slot in &delta.inserted {
        if ins_cursor.contains_from(slot) {
            first_inserted_present = Some(slot);
            break;
        }
    }
    let mut del_cursor = PagedSlotCursor::new(family);
    let mut first_deleted_absent = None;
    for &slot in &delta.deleted {
        if !del_cursor.contains_from(slot) {
            first_deleted_absent = Some(slot);
            break;
        }
    }
    let follows = |keys: &[i64], low: i64, high: i64| {
        keys.get(keys.partition_point(|&key| key <= low))
            .is_some_and(|&key| key < high)
    };
    match (first_inserted_present, first_deleted_absent) {
        (Some(inserted), Some(absent))
            if absent < inserted
                && (paged_follows(family, absent, inserted)
                    || follows(&delta.inserted, absent, inserted)) =>
        {
            return Err(AsmTransitionError::DeletedAbsent);
        }
        (Some(_), _) => return Err(AsmTransitionError::InsertedPresent),
        (None, Some(_)) => return Err(AsmTransitionError::DeletedAbsent),
        (None, None) => {}
    }
    replace_key_runs_shared(
        family,
        |slot| *slot,
        delta
            .inserted
            .iter()
            .map(|slot| (*slot, std::slice::from_ref(slot))),
        &delta.deleted,
    )
}

impl AsmHistoricalRowsDelta {
    pub(crate) fn retain_projection_rows(&mut self) {
        self.face_envelopes = AsmHistoricalEnvelopeCache::default();
        self.edge_envelopes = AsmHistoricalEnvelopeCache::default();
        self.surface_radii = AsmHistoricalRowDelta::default();
        self.surface_axes = AsmHistoricalRowDelta::default();
        self.surface_cones = AsmHistoricalRowDelta::default();
        self.persistent_subentity_tags = AsmHistoricalRowDelta::default();
        self.body_regions = AsmHistoricalRowDelta::default();
        self.region_shells = AsmHistoricalRowDelta::default();
        self.shell_faces = AsmHistoricalRowDelta::default();
        self.shell_wire_edges = AsmHistoricalRowDelta::default();
        self.shell_free_vertices = AsmHistoricalRowDelta::default();
        self.body_design_links = AsmHistoricalRowDelta::default();
        self.edge_vertices = AsmHistoricalRowDelta::default();
        self.vertex_points = AsmHistoricalRowDelta::default();
        self.point_positions = AsmHistoricalRowDelta::default();
        self.edge_samples = AsmHistoricalRowDelta::default();
        self.face_senses = AsmHistoricalRowDelta::default();
        self.face_samples = AsmHistoricalRowDelta::default();
    }
}

impl AsmHistoricalTopology {
    pub(crate) fn has_retained_rows(&self) -> bool {
        !self.face_surfaces.is_empty()
            || !self.surface_planes.is_empty()
            || !self.surface_cylinders.is_empty()
            || !self.loop_coedges.is_empty()
            || !self.coedge_topology.is_empty()
            || !self.face_loops.is_empty()
            || !self.edge_curves.is_empty()
            || !self.coedge_pcurves.is_empty()
            || !self.curve_axes.is_empty()
    }
    /// The slot families, each sorted.
    pub(crate) fn families(&self) -> [&crate::history_records::PagedSlots; 12] {
        [
            &self.bodies,
            &self.regions,
            &self.shells,
            &self.faces,
            &self.loops,
            &self.coedges,
            &self.edges,
            &self.vertices,
            &self.points,
            &self.surfaces,
            &self.curves,
            &self.pcurves,
        ]
    }

    /// Whether a family of this topology holds `slot`.
    pub(crate) fn has_slot(&self, slot: i64) -> bool {
        self.families()
            .into_iter()
            .any(|family| family.binary_search(&slot).is_ok())
    }

    pub(crate) fn slots(&self) -> BTreeSet<i64> {
        self.families().into_iter().flatten().copied().collect()
    }
}

fn reserve_topology_prefix(
    states: &[AsmDeltaState],
    ordinals_newest_first: &[usize],
    topology: &mut AsmHistoricalTopology,
) {
    #[inline]
    fn step_delta(cur: &mut usize, peak: &mut usize, add: usize, sub: usize) {
        *cur = cur
            .checked_add(add)
            .and_then(|v| v.checked_sub(sub))
            .unwrap_or(0);
        if *cur > *peak {
            *peak = *cur;
        }
    }

    if ordinals_newest_first.is_empty() {
        return;
    }
    let mut cur: [usize; 37] = [
        topology.bodies.len(),
        topology.regions.len(),
        topology.shells.len(),
        topology.faces.len(),
        topology.loops.len(),
        topology.coedges.len(),
        topology.edges.len(),
        topology.vertices.len(),
        topology.points.len(),
        topology.surfaces.len(),
        topology.curves.len(),
        topology.pcurves.len(),
        topology.surface_radii.len(),
        topology.surface_cylinders.len(),
        topology.surface_planes.len(),
        topology.surface_axes.len(),
        topology.surface_cones.len(),
        topology.curve_axes.len(),
        topology.body_regions.len(),
        topology.region_shells.len(),
        topology.shell_faces.len(),
        topology.shell_wire_edges.len(),
        topology.shell_free_vertices.len(),
        topology.body_design_links.len(),
        topology.face_loops.len(),
        topology.loop_coedges.len(),
        topology.coedge_topology.len(),
        topology.edge_vertices.len(),
        topology.face_surfaces.len(),
        topology.face_senses.len(),
        topology.vertex_points.len(),
        topology.edge_curves.len(),
        topology.coedge_pcurves.len(),
        topology.point_positions.len(),
        topology.edge_samples.len(),
        topology.face_samples.len(),
        topology.persistent_subentity_tags.len(),
    ];
    let start = cur;
    let mut peak = cur;

    for &ordinal in ordinals_newest_first.iter().rev() {
        let Some(t) = states.get(ordinal).and_then(|s| s.transition.as_ref()) else {
            continue;
        };
        let top = &t.topology;
        step_delta(
            &mut cur[0],
            &mut peak[0],
            top.bodies.inserted.len(),
            top.bodies.deleted.len(),
        );
        step_delta(
            &mut cur[1],
            &mut peak[1],
            top.regions.inserted.len(),
            top.regions.deleted.len(),
        );
        step_delta(
            &mut cur[2],
            &mut peak[2],
            top.shells.inserted.len(),
            top.shells.deleted.len(),
        );
        step_delta(
            &mut cur[3],
            &mut peak[3],
            top.faces.inserted.len(),
            top.faces.deleted.len(),
        );
        step_delta(
            &mut cur[4],
            &mut peak[4],
            top.loops.inserted.len(),
            top.loops.deleted.len(),
        );
        step_delta(
            &mut cur[5],
            &mut peak[5],
            top.coedges.inserted.len(),
            top.coedges.deleted.len(),
        );
        step_delta(
            &mut cur[6],
            &mut peak[6],
            top.edges.inserted.len(),
            top.edges.deleted.len(),
        );
        step_delta(
            &mut cur[7],
            &mut peak[7],
            top.vertices.inserted.len(),
            top.vertices.deleted.len(),
        );
        step_delta(
            &mut cur[8],
            &mut peak[8],
            top.points.inserted.len(),
            top.points.deleted.len(),
        );
        step_delta(
            &mut cur[9],
            &mut peak[9],
            top.surfaces.inserted.len(),
            top.surfaces.deleted.len(),
        );
        step_delta(
            &mut cur[10],
            &mut peak[10],
            top.curves.inserted.len(),
            top.curves.deleted.len(),
        );
        step_delta(
            &mut cur[11],
            &mut peak[11],
            top.pcurves.inserted.len(),
            top.pcurves.deleted.len(),
        );

        let rows = &t.rows;
        step_delta(
            &mut cur[12],
            &mut peak[12],
            rows.surface_radii.set.len(),
            rows.surface_radii.removed.len(),
        );
        step_delta(
            &mut cur[13],
            &mut peak[13],
            rows.surface_cylinders.set.len(),
            rows.surface_cylinders.removed.len(),
        );
        step_delta(
            &mut cur[14],
            &mut peak[14],
            rows.surface_planes.set.len(),
            rows.surface_planes.removed.len(),
        );
        step_delta(
            &mut cur[15],
            &mut peak[15],
            rows.surface_axes.set.len(),
            rows.surface_axes.removed.len(),
        );
        step_delta(
            &mut cur[16],
            &mut peak[16],
            rows.surface_cones.set.len(),
            rows.surface_cones.removed.len(),
        );
        step_delta(
            &mut cur[17],
            &mut peak[17],
            rows.curve_axes.set.len(),
            rows.curve_axes.removed.len(),
        );
        step_delta(
            &mut cur[18],
            &mut peak[18],
            rows.body_regions.set.len(),
            rows.body_regions.removed.len(),
        );
        step_delta(
            &mut cur[19],
            &mut peak[19],
            rows.region_shells.set.len(),
            rows.region_shells.removed.len(),
        );
        step_delta(
            &mut cur[20],
            &mut peak[20],
            rows.shell_faces.set.len(),
            rows.shell_faces.removed.len(),
        );
        step_delta(
            &mut cur[21],
            &mut peak[21],
            rows.shell_wire_edges.set.len(),
            rows.shell_wire_edges.removed.len(),
        );
        step_delta(
            &mut cur[22],
            &mut peak[22],
            rows.shell_free_vertices.set.len(),
            rows.shell_free_vertices.removed.len(),
        );
        step_delta(
            &mut cur[23],
            &mut peak[23],
            rows.body_design_links.set.len(),
            rows.body_design_links.removed.len(),
        );
        step_delta(
            &mut cur[24],
            &mut peak[24],
            rows.face_loops.set.len(),
            rows.face_loops.removed.len(),
        );
        step_delta(
            &mut cur[25],
            &mut peak[25],
            rows.loop_coedges.set.len(),
            rows.loop_coedges.removed.len(),
        );
        step_delta(
            &mut cur[26],
            &mut peak[26],
            rows.coedge_topology.set.len(),
            rows.coedge_topology.removed.len(),
        );
        step_delta(
            &mut cur[27],
            &mut peak[27],
            rows.edge_vertices.set.len(),
            rows.edge_vertices.removed.len(),
        );
        step_delta(
            &mut cur[28],
            &mut peak[28],
            rows.face_surfaces.set.len(),
            rows.face_surfaces.removed.len(),
        );
        step_delta(
            &mut cur[29],
            &mut peak[29],
            rows.face_senses.set.len(),
            rows.face_senses.removed.len(),
        );
        step_delta(
            &mut cur[30],
            &mut peak[30],
            rows.vertex_points.set.len(),
            rows.vertex_points.removed.len(),
        );
        step_delta(
            &mut cur[31],
            &mut peak[31],
            rows.edge_curves.set.len(),
            rows.edge_curves.removed.len(),
        );
        step_delta(
            &mut cur[32],
            &mut peak[32],
            rows.coedge_pcurves.set.len(),
            rows.coedge_pcurves.removed.len(),
        );
        step_delta(
            &mut cur[33],
            &mut peak[33],
            rows.point_positions.set.len(),
            rows.point_positions.removed.len(),
        );
        step_delta(
            &mut cur[34],
            &mut peak[34],
            rows.edge_samples.set.len(),
            rows.edge_samples.removed.len(),
        );
        step_delta(
            &mut cur[35],
            &mut peak[35],
            rows.face_samples.set.len(),
            rows.face_samples.removed.len(),
        );
        let tags_added: usize = rows
            .persistent_subentity_tags
            .set
            .iter()
            .map(|group| group.tags.len())
            .sum();
        step_delta(
            &mut cur[36],
            &mut peak[36],
            tags_added,
            rows.persistent_subentity_tags.removed.len(),
        );
    }

    macro_rules! finish_reserve {
        ($field:ident, $idx:expr) => {
            if peak[$idx] > start[$idx] && topology.$field.is_unique() {
                topology.$field.reserve_total(peak[$idx]);
            }
        };
    }
    macro_rules! finish_reserve_shared {
        ($field:ident, $idx:expr) => {
            if peak[$idx] > start[$idx] && topology.$field.is_unique() {
                topology.$field.reserve_total(peak[$idx]);
            }
        };
    }
    finish_reserve!(bodies, 0);
    finish_reserve!(regions, 1);
    finish_reserve!(shells, 2);
    finish_reserve!(faces, 3);
    finish_reserve!(loops, 4);
    finish_reserve!(coedges, 5);
    finish_reserve!(edges, 6);
    finish_reserve!(vertices, 7);
    finish_reserve!(points, 8);
    finish_reserve!(surfaces, 9);
    finish_reserve!(curves, 10);
    finish_reserve!(pcurves, 11);
    finish_reserve_shared!(surface_radii, 12);
    finish_reserve_shared!(surface_cylinders, 13);
    finish_reserve_shared!(surface_planes, 14);
    finish_reserve_shared!(surface_axes, 15);
    finish_reserve_shared!(surface_cones, 16);
    finish_reserve_shared!(curve_axes, 17);
    finish_reserve_shared!(body_regions, 18);
    finish_reserve_shared!(region_shells, 19);
    finish_reserve_shared!(shell_faces, 20);
    finish_reserve_shared!(shell_wire_edges, 21);
    finish_reserve_shared!(shell_free_vertices, 22);
    finish_reserve_shared!(body_design_links, 23);
    finish_reserve_shared!(face_loops, 24);
    finish_reserve_shared!(loop_coedges, 25);
    finish_reserve_shared!(coedge_topology, 26);
    finish_reserve_shared!(edge_vertices, 27);
    finish_reserve_shared!(face_surfaces, 28);
    finish_reserve_shared!(face_senses, 29);
    finish_reserve_shared!(vertex_points, 30);
    finish_reserve_shared!(edge_curves, 31);
    finish_reserve_shared!(coedge_pcurves, 32);
    finish_reserve_shared!(point_positions, 33);
    finish_reserve_shared!(edge_samples, 34);
    finish_reserve_shared!(face_samples, 35);
    finish_reserve_shared!(persistent_subentity_tags, 36);
}

impl AsmHistory {
    fn bound_chain(&self) -> Result<Option<Vec<usize>>, AsmTransitionError> {
        let count = self
            .states
            .iter()
            .filter(|state| state.transition.is_some())
            .count();
        if count == 0 {
            return Ok(None);
        }
        if count != self.states.len() {
            return Err(AsmTransitionError::MissingTransition);
        }
        let chain = StateChain::new(&self.states, AsmDeltaState::links);
        if !chain.complete {
            return Err(AsmTransitionError::Chain);
        }
        let order = chain.ordinals;
        for (position, &index) in order.iter().enumerate() {
            let expected = order
                .get(position + 1)
                .map(|&older| self.states[older].state_id);
            let transition = self.states[index]
                .transition
                .as_ref()
                .ok_or(AsmTransitionError::MissingTransition)?;
            if transition.previous_state_id != expected {
                return Err(AsmTransitionError::PreviousState);
            }
        }
        Ok(Some(order))
    }

    /// Check chain links and all delta application invariants.
    pub(crate) fn check_transitions(&self) -> Result<(), AsmTransitionError> {
        let Some(order) = self.bound_chain()? else {
            return Ok(());
        };
        let mut topology = AsmHistoricalTopology::default();
        reserve_topology_prefix(&self.states, &order, &mut topology);
        let mut versions = FastMap::default();
        for index in order.into_iter().rev() {
            let transition = self.states[index]
                .transition
                .as_ref()
                .ok_or(AsmTransitionError::MissingTransition)?;
            transition.apply_version_map(&mut versions)?;
            transition.apply_topology_sorted(&mut topology)?;
        }
        Ok(())
    }

    fn walk_memberships(&self, order: &[usize]) -> (Vec<bool>, Vec<bool>) {
        let mut validity: Vec<_> = self.states.iter().map(|_| false).collect();
        let mut retained: Vec<_> = self.states.iter().map(|_| false).collect();
        let mut versions = FastMap::default();
        let mut membership = Memberships::default();
        for &index in order.iter().rev() {
            let Some(transition) = self.states[index].transition.as_ref() else {
                break;
            };
            if transition.apply_version_map(&mut versions).is_err()
                || membership.apply(transition).is_err()
            {
                break;
            }
            validity[index] = true;
            retained[index] = membership.has_retained_rows();
        }
        (validity, retained)
    }

    fn validity_and_retained(&self, order: &[usize]) -> &(Vec<bool>, Vec<bool>) {
        self.materialized
            .validity_and_retained
            .get_or_init(|| self.walk_memberships(order))
    }

    fn transition_validity(&self, order: &[usize]) -> &[bool] {
        &self.validity_and_retained(order).0
    }

    fn bound_chain_newest_first(&self) -> Option<&[usize]> {
        self.materialized
            .order
            .get_or_init(|| self.bound_chain())
            .as_ref()
            .ok()?
            .as_deref()
    }

    /// State indexes of the bound chain, newest first, if the chain is valid
    /// and every state holds a distinct `state_id`.
    pub(crate) fn validated_state_chain(&self) -> Option<&[usize]> {
        let order = self.bound_chain_newest_first()?;
        let unique = *self.materialized.unique_state_ids.get_or_init(|| {
            let mut seen = HashSet::with_capacity_and_hasher(
                self.states.len(),
                cadmpeg_ir::index::FastBuildHasher::default(),
            );
            self.states.iter().all(|state| seen.insert(state.state_id))
        });
        unique.then_some(order)
    }

    /// State indexes of the bound chain, oldest first.
    pub(crate) fn states_oldest_first(&self) -> Option<Vec<usize>> {
        self.bound_chain_newest_first()
            .map(|order| order.iter().rev().copied().collect())
    }

    /// Drop cached materializations except the state at `index`.
    pub(crate) fn retain_topology(&mut self, index: usize) {
        let cache = self
            .materialized
            .states
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        for ordinal in 0..cache.held.len() {
            if ordinal != index {
                cache.forget(ordinal);
            }
        }
    }

    pub(crate) fn retain_topology_and_checkpoints(&mut self, index: usize, position: usize) {
        let spacing = checkpoint_spacing(self.states.len());
        let cache = self
            .materialized
            .states
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        if position.is_multiple_of(spacing) {
            if let Some(topology) = cache.get(index) {
                cache.checkpoint(index, position, &topology);
            }
        }
        cache.recent.retain(|&(ordinal, _)| ordinal == index);
    }

    /// Materialize the member state at `index` by applying its transitions to
    /// the nearest older materialization in place; that older state is no
    /// longer kept.
    pub(crate) fn advance_topology(&mut self, index: usize) {
        let Ok(Some(order)) = self.materialized.order.get_or_init(|| self.bound_chain()) else {
            return;
        };
        if self.transition_validity(order).get(index) != Some(&true) {
            return;
        }
        let Some(position) = order.iter().position(|&ordinal| ordinal == index) else {
            return;
        };
        let cache = self
            .materialized
            .states
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .sized(self.states.len());
        if cache.failed.get(index) != Some(&false) || cache.get(index).is_some() {
            return;
        }
        let Some((older, base)) = order
            .iter()
            .enumerate()
            .skip(position + 1)
            .find_map(|(older, &ordinal)| Some((older, cache.get(ordinal)?)))
        else {
            return;
        };
        if !cache.checkpoints.contains_key(&order[older]) {
            cache.forget(order[older]);
        }
        let mut materialized = Arc::try_unwrap(base).unwrap_or_else(|shared| (*shared).clone());
        let slice = &order[position..older];
        reserve_topology_prefix(&self.states, slice, &mut materialized);
        let advanced = slice.iter().rev().try_for_each(|&ordinal| {
            let transition = self.states.get(ordinal)?.transition.as_ref()?;
            transition
                .apply_topology_without_envelopes(&mut materialized)
                .ok()
        });
        match advanced {
            Some(()) => cache.keep(index, &Arc::new(materialized)),
            None => cache.failed[index] = true,
        }
    }

    /// Materialize this member state from the nearest older state that is
    /// still materialized. The state stays materialized while a caller holds
    /// it or while it is among the latest materializations, so a walk from
    /// older to newer states applies each transition once.
    pub(crate) fn topology(&self, state: &AsmDeltaState) -> Option<Arc<AsmHistoricalTopology>> {
        let index = self
            .states
            .iter()
            .position(|member| std::ptr::eq(member, state))?;
        let order = self
            .materialized
            .order
            .get_or_init(|| self.bound_chain())
            .as_ref()
            .ok()?
            .as_ref()?;
        if !self.transition_validity(order).get(index).copied()? {
            return None;
        }
        let position = order.iter().position(|&ordinal| ordinal == index)?;
        let lock = || {
            self.materialized
                .states
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let lookup = |cache: &mut StateCache| {
            let cache = cache.sized(self.states.len());
            if cache.failed[index] {
                return Err(());
            }
            if let Some(found) = cache.get(index) {
                cache.keep(index, &found);
                return Ok(Ok(found));
            }
            let pair = order
                .iter()
                .enumerate()
                .skip(position + 1)
                .find_map(|(older, &ordinal)| Some((Some(cache.get(ordinal)?), older)))
                .unwrap_or((None, order.len()));
            Ok(Err(pair))
        };
        let spacing = checkpoint_spacing(self.states.len());
        let mut gate_guard = None;
        let (base, older) = {
            let (mut base, mut older) = {
                let mut cache = lock();
                match lookup(&mut cache) {
                    Err(()) => return None,
                    Ok(Ok(found)) => return self.in_scope(found),
                    Ok(Err(pair)) => pair,
                }
            };
            // Serialize only long cold-start replays that span more than one
            // checkpoint interval so parallel callers reuse populated
            // checkpoints without blocking short concurrent replays.
            if older.checked_sub(position).is_some_and(|gap| gap > spacing) {
                let guard = self
                    .materialized
                    .replay_gate
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let mut cache = lock();
                match lookup(&mut cache) {
                    Err(()) => return None,
                    Ok(Ok(found)) => return self.in_scope(found),
                    Ok(Err(pair)) => {
                        base = pair.0;
                        older = pair.1;
                    }
                }
                if older.checked_sub(position).is_some_and(|gap| gap > spacing) {
                    gate_guard = Some(guard);
                }
            }
            (base, older)
        };
        let checkpointed = |at: usize| {
            self.states.len() > KEEP_MATERIALIZED_MAX_STATES
                && (order.len() - 1 - at).is_multiple_of(spacing)
        };
        let mut checkpoints = Vec::new();
        let built = (|| {
            let mut materialized =
                base.map_or_else(AsmHistoricalTopology::default, |base| base.as_ref().clone());
            let slice = order.get(position..older)?;
            reserve_topology_prefix(&self.states, slice, &mut materialized);
            for (offset, &ordinal) in slice.iter().enumerate().rev() {
                let transition = self.states.get(ordinal)?.transition.as_ref()?;
                transition
                    .apply_topology_without_envelopes(&mut materialized)
                    .ok()?;
                let at = position + offset;
                if offset != 0 && checkpointed(at) {
                    checkpoints.push((
                        ordinal,
                        order.len() - 1 - at,
                        Arc::new(materialized.clone()),
                    ));
                    reserve_topology_prefix(
                        &self.states,
                        &slice[offset - offset.min(spacing)..offset],
                        &mut materialized,
                    );
                }
            }
            Some(Arc::new(materialized))
        })();
        let mut cache = lock();
        let cache = cache.sized(self.states.len());
        for (ordinal, rank, checkpoint) in &checkpoints {
            cache.checkpoint(*ordinal, *rank, checkpoint);
        }
        drop(gate_guard);
        let Some(built) = built else {
            cache.failed[index] = true;
            return None;
        };
        let topology = cache.get(index).unwrap_or(built);
        cache.keep(index, &topology);
        if checkpointed(position) {
            cache.checkpoint(index, order.len() - 1 - position, &topology);
        }
        self.in_scope(topology)
    }

    /// Whether checkpoints covering `0..=max_rank` are already resident in
    /// the cache so repeated chunked sweeps can skip cold warming.
    pub(crate) fn has_checkpoints_through(&self, max_rank: usize) -> bool {
        let history_len = self.states.len();
        if history_len <= KEEP_MATERIALIZED_MAX_STATES {
            return true;
        }
        let spacing = checkpoint_spacing(history_len);
        let target = (max_rank / spacing) * spacing;
        let cache = self
            .materialized
            .states
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let limit = retained_checkpoints(history_len);
        let needed_buckets = target / spacing + 1;
        if needed_buckets <= limit {
            let mut rank = 0;
            while rank <= target {
                if !cache.checkpoint_pos.values().any(|&pos| pos == rank) {
                    return false;
                }
                rank += spacing;
            }
            true
        } else {
            cache.checkpoint_pos.len() >= limit
                && cache.checkpoint_pos.values().any(|&pos| pos >= target)
        }
    }

    /// Walk oldest-first through `max_rank` once, storing checkpoints at every
    /// multiple of [`checkpoint_spacing`] and signaling `on_bucket_ready(bucket)`
    /// as soon as that bucket's checkpoint is published. Always signals
    /// `usize::MAX` before returning so waiting workers cannot block.
    pub(crate) fn warm_checkpoints_streaming(
        &self,
        max_rank: usize,
        mut on_bucket_ready: impl FnMut(usize),
    ) {
        struct DoneGuard<'a, F: FnMut(usize)> {
            notify: &'a mut F,
        }
        impl<F: FnMut(usize)> Drop for DoneGuard<'_, F> {
            fn drop(&mut self) {
                (self.notify)(usize::MAX);
            }
        }
        let guard = DoneGuard {
            notify: &mut on_bucket_ready,
        };
        let history_len = self.states.len();
        if history_len <= KEEP_MATERIALIZED_MAX_STATES {
            drop(guard);
            return;
        }
        let Some(order) = self
            .materialized
            .order
            .get_or_init(|| self.bound_chain())
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
        else {
            drop(guard);
            return;
        };
        if order.is_empty() {
            drop(guard);
            return;
        }
        let spacing = checkpoint_spacing(history_len);
        let target_rank = ((max_rank.min(order.len() - 1)) / spacing) * spacing;
        let _gate = self
            .materialized
            .replay_gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (base, start_rank) = {
            let mut cache = self
                .materialized
                .states
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let cache = cache.sized(history_len);
            let mut found = None;
            let mut rank = target_rank;
            loop {
                let pos = order.len() - 1 - rank;
                let ordinal = order[pos];
                if let Some(arc) = cache.get(ordinal) {
                    found = Some((arc, rank));
                    break;
                }
                if rank == 0 {
                    break;
                }
                rank -= 1;
            }
            match found {
                Some((arc, r)) => (Some(arc), r + 1),
                None => (None, 0),
            }
        };
        if start_rank > 0 {
            (guard.notify)((start_rank - 1) / spacing);
        }
        if start_rank > target_rank {
            drop(guard);
            return;
        }
        let mut materialized =
            base.map_or_else(AsmHistoricalTopology::default, |arc| arc.as_ref().clone());
        let target_pos = order.len() - 1 - target_rank;
        let start_pos = order.len() - 1 - start_rank;
        if let Some(slice) = order.get(target_pos..=start_pos) {
            reserve_topology_prefix(&self.states, slice, &mut materialized);
        }
        let validity = self.transition_validity(order);
        for rank in start_rank..=target_rank {
            let pos = order.len() - 1 - rank;
            let ordinal = order[pos];
            if !validity.get(ordinal).copied().unwrap_or(false) {
                break;
            }
            let Some(transition) = self
                .states
                .get(ordinal)
                .and_then(|state| state.transition.as_ref())
            else {
                break;
            };
            if transition
                .apply_topology_without_envelopes(&mut materialized)
                .is_err()
            {
                break;
            }
            if rank.is_multiple_of(spacing) {
                let arc = Arc::new(materialized.clone());
                let mut cache_guard = self
                    .materialized
                    .states
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let cache = cache_guard.sized(history_len);
                cache.checkpoint(ordinal, rank, &arc);
                drop(cache_guard);
                (guard.notify)(rank / spacing);
                let next = order.len()
                    - 1
                    - rank
                        .checked_add(spacing)
                        .map_or(target_rank, |next| next.min(target_rank));
                reserve_topology_prefix(&self.states, &order[next..pos], &mut materialized);
            }
        }
        drop(guard);
    }

    fn in_scope(&self, topology: Arc<AsmHistoricalTopology>) -> Option<Arc<AsmHistoricalTopology>> {
        (self.topology_scope != AsmTopologyScope::Retained || topology.has_retained_rows())
            .then_some(topology)
    }

    /// Return the sorted body slots present at `state` without materializing
    /// full topology rows.
    pub(crate) fn body_slots(&self, state: &AsmDeltaState) -> Option<Vec<i64>> {
        let index = self
            .states
            .iter()
            .position(|member| std::ptr::eq(member, state))?;
        let order = self
            .materialized
            .order
            .get_or_init(|| self.bound_chain())
            .as_ref()
            .ok()?
            .as_ref()?;
        let (validity, retained) = self.validity_and_retained(order);
        if !validity.get(index).copied()? {
            return None;
        }
        if self.topology_scope == AsmTopologyScope::Retained && !retained.get(index).copied()? {
            return None;
        }
        let position = order.iter().position(|&ordinal| ordinal == index)?;
        let mut bodies = crate::history_records::PagedSlots::default();
        for &ordinal in order.get(position..)?.iter().rev() {
            let transition = self.states.get(ordinal)?.transition.as_ref()?;
            apply_membership_paged(
                &transition.topology.bodies,
                &mut bodies,
                &transition.records.updated,
                true,
            )
            .ok()?;
        }
        Some(bodies.to_vec())
    }

    /// Return the materialized topologies for adjacent `(before, after)` states
    /// with envelope caches replayed from a bounded checkpoint cache and
    /// advanced one step from `before` to `after`.
    pub(crate) fn topology_pair_with_envelopes(
        &self,
        before: &AsmDeltaState,
        after: &AsmDeltaState,
    ) -> Option<(Arc<AsmHistoricalTopology>, Arc<AsmHistoricalTopology>)> {
        let before_index = self
            .states
            .iter()
            .position(|member| std::ptr::eq(member, before))?;
        let after_index = self
            .states
            .iter()
            .position(|member| std::ptr::eq(member, after))?;
        let order = self
            .materialized
            .order
            .get_or_init(|| self.bound_chain())
            .as_ref()
            .ok()?
            .as_ref()?;
        let before_pos = order.iter().position(|&ordinal| ordinal == before_index)?;
        let after_pos = order.iter().position(|&ordinal| ordinal == after_index)?;
        if before_pos != after_pos.checked_add(1)? {
            return None;
        }
        let base_before = self.topology(before)?;
        let base_after = self.topology(after)?;
        let before_rank = order.len() - 1 - before_pos;
        let spacing = checkpoint_spacing(self.states.len());
        let lookup_envelope = |cache: &StateCache| {
            cache
                .envelope_checkpoints
                .values()
                .filter(|(rank, _, _)| *rank <= before_rank)
                .max_by_key(|(rank, _, _)| *rank)
                .map_or(
                    (
                        0,
                        AsmHistoricalEnvelopeCache::default(),
                        AsmHistoricalEnvelopeCache::default(),
                    ),
                    |(rank, face, edge)| (*rank + 1, face.clone(), edge.clone()),
                )
        };
        let mut env_gate = None;
        let (mut start_rank, mut face_env, mut edge_env) = {
            let cache = self
                .materialized
                .states
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            lookup_envelope(&cache)
        };
        if before_rank
            .checked_sub(start_rank)
            .is_some_and(|gap| gap > spacing)
        {
            let guard = self
                .materialized
                .envelope_replay_gate
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let cache = self
                .materialized
                .states
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            (start_rank, face_env, edge_env) = lookup_envelope(&cache);
            if before_rank
                .checked_sub(start_rank)
                .is_some_and(|gap| gap > spacing)
            {
                env_gate = Some(guard);
            }
        }
        let start_pos = order.len() - 1 - start_rank;
        let replayed = if before_rank >= start_rank {
            before_rank - start_rank + 1
        } else {
            1
        };
        if start_rank <= before_rank {
            for &ordinal in order.get(before_pos..=start_pos)?.iter().rev() {
                let transition = self.states.get(ordinal)?.transition.as_ref()?;
                transition
                    .apply_envelopes_sorted(&mut face_env, &mut edge_env)
                    .ok()?;
            }
        }
        if replayed >= 16 {
            let mut cache = self
                .materialized
                .states
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            cache.sized(self.states.len()).checkpoint_envelopes(
                before_index,
                before_rank,
                &face_env,
                &edge_env,
            );
        }
        drop(env_gate);
        let mut after_face_env = face_env.clone();
        let mut after_edge_env = edge_env.clone();
        let after_transition = self.states.get(after_index)?.transition.as_ref()?;
        after_transition
            .apply_envelopes_sorted(&mut after_face_env, &mut after_edge_env)
            .ok()?;

        let mut before_mat = (*base_before).clone();
        before_mat.face_envelopes = face_env;
        before_mat.edge_envelopes = edge_env;
        let mut after_mat = (*base_after).clone();
        after_mat.face_envelopes = after_face_env;
        after_mat.edge_envelopes = after_edge_env;
        Some((Arc::new(before_mat), Arc::new(after_mat)))
    }

    /// Visit an oldest-first sequence of member state indices by cloning the
    /// nearest older cached topology once and advancing it in place.
    pub(crate) fn visit_chunk_topologies(
        &self,
        state_indices: &[usize],
        mut visit: impl FnMut(usize, &AsmHistoricalTopology),
    ) {
        let Some(&first_index) = state_indices.first() else {
            return;
        };
        let Some(order) = self
            .materialized
            .order
            .get_or_init(|| self.bound_chain())
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
        else {
            return;
        };
        let validity = self.transition_validity(order);
        let mut pos_of = FastMap::with_capacity_and_hasher(order.len(), FastBuildHasher::default());
        for (pos, &ordinal) in order.iter().enumerate() {
            pos_of.insert(ordinal, pos);
        }
        let Some(&first_pos) = pos_of.get(&first_index) else {
            return;
        };
        if !validity.get(first_index).copied().unwrap_or(false) {
            return;
        }
        let (base, mut current_pos) = {
            let mut cache = self
                .materialized
                .states
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let cache = cache.sized(self.states.len());
            if cache.failed.get(first_index).copied().unwrap_or(true) {
                return;
            }
            if let Some(exact) = cache.get(first_index) {
                (Some(exact), first_pos)
            } else {
                order
                    .iter()
                    .enumerate()
                    .skip(first_pos + 1)
                    .find_map(|(older, &ordinal)| Some((Some(cache.get(ordinal)?), older)))
                    .unwrap_or((None, order.len()))
            }
        };
        if state_indices.len() == 1 && current_pos == first_pos {
            if let Some(exact) = base {
                if let Some(in_scope) = self.in_scope(exact) {
                    visit(first_index, &in_scope);
                }
                return;
            }
        }
        let mut materialized =
            base.map_or_else(AsmHistoricalTopology::default, |base| base.as_ref().clone());
        let last_pos = state_indices
            .iter()
            .filter_map(|idx| pos_of.get(idx).copied())
            .min()
            .unwrap_or(first_pos);
        if let Some(prefix) = order.get(last_pos..current_pos) {
            reserve_topology_prefix(&self.states, prefix, &mut materialized);
        }
        let retained_only = self.topology_scope == AsmTopologyScope::Retained;
        for &state_index in state_indices {
            if !validity.get(state_index).copied().unwrap_or(false) {
                break;
            }
            let Some(&target_pos) = pos_of.get(&state_index) else {
                break;
            };
            if target_pos > current_pos {
                if let Some(rebuilt) = self.topology(&self.states[state_index]) {
                    visit(state_index, &rebuilt);
                }
                continue;
            }
            let Some(slice) = order.get(target_pos..current_pos) else {
                break;
            };
            let mut failed = false;
            for &ordinal in slice.iter().rev() {
                let Some(transition) = self
                    .states
                    .get(ordinal)
                    .and_then(|state| state.transition.as_ref())
                else {
                    failed = true;
                    break;
                };
                if transition
                    .apply_topology_without_envelopes(&mut materialized)
                    .is_err()
                {
                    failed = true;
                    break;
                }
            }
            if failed {
                let mut cache = self
                    .materialized
                    .states
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let cache = cache.sized(self.states.len());
                cache.failed[state_index] = true;
                break;
            }
            current_pos = target_pos;
            if !retained_only || materialized.has_retained_rows() {
                visit(state_index, &materialized);
            }
        }
    }

    /// Visit, oldest first, what [`Self::topology`] gives for each member
    /// state at an index in `wanted`, holding one materialization at a time
    /// and caching none.
    #[cfg(test)]
    pub(crate) fn visit_topologies(
        &self,
        wanted: &BTreeSet<usize>,
        mut visit: impl FnMut(usize, Option<&AsmHistoricalTopology>),
    ) {
        let mut pending = wanted.clone();
        if let Ok(Some(order)) = self.materialized.order.get_or_init(|| self.bound_chain()) {
            let validity = self.transition_validity(order);
            let newest = order.iter().position(|ordinal| wanted.contains(ordinal));
            let mut materialized = Some(AsmHistoricalTopology::default());
            for &ordinal in newest
                .map_or(&[][..], |newest| &order[newest..])
                .iter()
                .rev()
            {
                materialized = materialized
                    .filter(|_| validity.get(ordinal) == Some(&true))
                    .and_then(|mut topology| {
                        let transition = self.states.get(ordinal)?.transition.as_ref()?;
                        transition.apply_topology_sorted(&mut topology).ok()?;
                        Some(topology)
                    });
                let Some(topology) = &materialized else {
                    break;
                };
                if pending.remove(&ordinal) {
                    visit(
                        ordinal,
                        Some(topology).filter(|topology| {
                            self.topology_scope != AsmTopologyScope::Retained
                                || topology.has_retained_rows()
                        }),
                    );
                }
            }
        }
        for ordinal in pending {
            visit(ordinal, None);
        }
    }

    /// Visit, oldest first, the 4 carrier tables needed to resolve face
    /// ownership at each state index in `wanted`, caching nothing.
    pub(crate) fn visit_face_carriers(
        &self,
        wanted: &BTreeSet<usize>,
        mut visit: impl FnMut(usize, Option<&FaceCarrierIndex>),
    ) {
        let mut pending = wanted.clone();
        if !pending.is_empty() {
            if let Some(order) = self.bound_chain_newest_first() {
                let (validity, retained) = self.validity_and_retained(order);
                let newest = order.iter().position(|ordinal| wanted.contains(ordinal));
                let mut carriers = FaceCarrierIndex::default();
                for &ordinal in newest
                    .map_or(&[][..], |newest| &order[newest..])
                    .iter()
                    .rev()
                {
                    if validity.get(ordinal) != Some(&true) {
                        break;
                    }
                    let Some(transition) = self
                        .states
                        .get(ordinal)
                        .and_then(|state| state.transition.as_ref())
                    else {
                        break;
                    };
                    carriers.apply(transition);
                    if pending.remove(&ordinal) {
                        let in_scope = self.topology_scope != AsmTopologyScope::Retained
                            || retained.get(ordinal) == Some(&true);
                        visit(ordinal, in_scope.then_some(&carriers));
                    }
                }
            }
        }
        for ordinal in pending {
            visit(ordinal, None);
        }
    }

    /// Requested revisions and entity kinds, in member-state order.
    pub(crate) fn identity_memberships(
        &self,
        requested: &std::collections::HashSet<i64>,
        entities: &std::collections::HashSet<i64>,
    ) -> AsmIdentityMemberships {
        type Slots = HashSet<i64, FastBuildHasher>;
        const KINDS: [AsmHistoricalEntityKind; 12] = [
            AsmHistoricalEntityKind::Body,
            AsmHistoricalEntityKind::Region,
            AsmHistoricalEntityKind::Shell,
            AsmHistoricalEntityKind::Face,
            AsmHistoricalEntityKind::Loop,
            AsmHistoricalEntityKind::Coedge,
            AsmHistoricalEntityKind::Edge,
            AsmHistoricalEntityKind::Vertex,
            AsmHistoricalEntityKind::Point,
            AsmHistoricalEntityKind::Surface,
            AsmHistoricalEntityKind::Curve,
            AsmHistoricalEntityKind::Pcurve,
        ];
        let Some(order) = self
            .materialized
            .order
            .get_or_init(|| self.bound_chain())
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
        else {
            return AsmIdentityMemberships::default();
        };
        let (validity, retained) = self.validity_and_retained(order);
        let mut tracked: Slots = entities.iter().copied().collect();
        if !requested.is_empty() {
            for &index in order.iter().rev() {
                if !validity[index] {
                    break;
                }
                if let Some(transition) = self.states[index].transition.as_ref() {
                    for version in &transition.record_revisions {
                        if requested.contains(&version.record_ref) {
                            tracked.insert(version.entity_ref);
                        }
                    }
                }
            }
        }
        let mut active: [Slots; 12] = std::array::from_fn(|_| Slots::default());
        let mut selected = FastMap::default();
        let mut result = AsmIdentityMemberships::default();
        let mut available = 0;
        for &index in order.iter().rev() {
            if !validity[index] {
                break;
            }
            let Some(transition) = self.states[index].transition.as_ref() else {
                break;
            };
            let topo = &transition.topology;
            let deltas = [
                &topo.bodies,
                &topo.regions,
                &topo.shells,
                &topo.faces,
                &topo.loops,
                &topo.coedges,
                &topo.edges,
                &topo.vertices,
                &topo.points,
                &topo.surfaces,
                &topo.curves,
                &topo.pcurves,
            ];
            for (family, delta) in active.iter_mut().zip(deltas) {
                if !family.is_empty() {
                    for slot in &delta.deleted {
                        family.remove(slot);
                    }
                }
                for &slot in &delta.inserted {
                    if tracked.contains(&slot) {
                        family.insert(slot);
                    }
                }
            }
            if !selected.is_empty() {
                for slot in &transition.records.deleted {
                    selected.remove(slot);
                }
            }
            for version in &transition.record_revisions {
                if requested.contains(&version.record_ref) {
                    selected.insert(version.entity_ref, version.record_ref);
                } else if !selected.is_empty() {
                    selected.remove(&version.entity_ref);
                }
            }
            if self.topology_scope == AsmTopologyScope::Retained && !retained[index] {
                continue;
            }
            available += 1;
            for (kind, family) in KINDS.iter().copied().zip(&active) {
                for &slot in family {
                    if entities.contains(&slot) {
                        result.entities.push((index, slot, kind));
                    }
                }
            }
            for (&entity_ref, &record_ref) in &selected {
                if active.iter().any(|family| family.contains(&entity_ref)) {
                    result.revisions.push((
                        index,
                        AsmEntityVersion {
                            entity_ref,
                            record_ref,
                        },
                    ));
                }
            }
        }
        result
            .revisions
            .sort_by_key(|(index, version)| (*index, version.entity_ref));
        result
            .entities
            .sort_by_key(|(index, slot, _)| (*index, *slot));
        result.all_states_available = available == self.states.len();
        result
    }

    /// Revisions of topology slots.
    #[cfg(test)]
    pub(crate) fn entity_versions(&self, state: &AsmDeltaState) -> Vec<AsmEntityVersion> {
        let Some(topology) = self.topology(state) else {
            return Vec::new();
        };
        let Ok(Some(order)) = self.bound_chain() else {
            return Vec::new();
        };
        let mut versions = FastMap::default();
        for index in order.into_iter().rev() {
            let Some(transition) = self.states[index].transition.as_ref() else {
                return Vec::new();
            };
            if transition.apply_version_map(&mut versions).is_err() {
                return Vec::new();
            }
            if std::ptr::eq(std::ptr::from_ref(&self.states[index]), state) {
                return topology
                    .slots()
                    .into_iter()
                    .filter_map(|entity_ref| {
                        let record_ref = *versions.get(&entity_ref)?;
                        Some(AsmEntityVersion {
                            entity_ref,
                            record_ref,
                        })
                    })
                    .collect();
            }
        }
        Vec::new()
    }

    /// Number of member states whose topology is currently materialized.
    #[cfg(test)]
    pub(crate) fn materialized_state_count(&self) -> usize {
        let cache = self
            .materialized
            .states
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        (0..cache.held.len())
            .filter(|&index| cache.failed[index] || cache.get(index).is_some())
            .count()
    }

    /// Attach a decoded record archive and subtype table for reuse by late passes.
    pub(crate) fn cache_record_archive(&self, archive: CachedRecordArchive) {
        drop(self.materialized.record_archive.set(Box::new(archive)));
    }

    /// Borrow the cached record archive and subtype table, when present.
    pub(crate) fn cached_record_archive(&self) -> Option<&CachedRecordArchive> {
        self.materialized.record_archive.get().map(Box::as_ref)
    }

    /// After the last possible body extraction, only comparisons between
    /// revisions of the same slot still need the decoded records.
    pub(crate) fn compact_record_archive(&mut self) {
        if let Some(cached) = self.materialized.record_archive.take() {
            self.materialized.tail_records = Some(compact(&cached.archive));
        }
    }

    pub(crate) fn tail_records(&self) -> Option<&TailRecords> {
        self.materialized.tail_records.as_ref()
    }

    /// Drop the cached record archive and subtype table.
    pub(crate) fn release_record_archive(&mut self) {
        self.materialized.record_archive = OnceLock::new();
        self.materialized.tail_records = None;
    }

    /// The native ids of the states that hold a body.
    pub(crate) fn body_states(&self) -> Vec<&str> {
        let Some(order) = self
            .materialized
            .order
            .get_or_init(|| self.bound_chain())
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
        else {
            return Vec::new();
        };
        let (validity, _) = self.validity_and_retained(order);
        let mut bodies = HashSet::<i64, cadmpeg_ir::index::FastBuildHasher>::default();
        let mut held = Vec::new();
        for &index in order.iter().rev() {
            let state = &self.states[index];
            let Some(transition) = state.transition.as_ref().filter(|_| validity[index]) else {
                break;
            };
            for slot in &transition.topology.bodies.deleted {
                bodies.remove(slot);
            }
            bodies.extend(&transition.topology.bodies.inserted);
            if !bodies.is_empty() {
                held.push(state.id.as_str());
            }
        }
        held
    }

    /// Drop all cached state topology materializations while retaining
    /// immutable chain metadata and the cached record archive.
    #[cfg(test)]
    pub(crate) fn release_topologies(&mut self) {
        self.materialized.states = Mutex::default();
    }

    /// Drop all derived caches (used when `states` itself is mutated).
    pub(crate) fn invalidate_all_caches(&mut self) {
        self.materialized = MaterializedTopologies::default();
    }
}

#[derive(Clone)]
enum CarrierOwners {
    One { owner: i64, count: u32 },
    Many(Vec<(i64, u32)>),
}

impl CarrierOwners {
    fn unique(&self) -> Option<i64> {
        match self {
            Self::One { owner, .. } => Some(*owner),
            Self::Many(_) => None,
        }
    }
}

fn add_carrier_owner(owners: &mut FastMap<i64, CarrierOwners>, key: i64, owner: i64) {
    use std::collections::hash_map::Entry;
    match owners.entry(key) {
        Entry::Vacant(slot) => {
            slot.insert(CarrierOwners::One { owner, count: 1 });
        }
        Entry::Occupied(mut slot) => match slot.get_mut() {
            CarrierOwners::One { owner: cur, count } => {
                if *cur == owner {
                    *count += 1;
                } else {
                    *slot.get_mut() = CarrierOwners::Many(vec![(*cur, *count), (owner, 1)]);
                }
            }
            CarrierOwners::Many(list) => {
                if let Some((_, count)) = list.iter_mut().find(|(o, _)| *o == owner) {
                    *count += 1;
                } else {
                    list.push((owner, 1));
                }
            }
        },
    }
}

fn remove_carrier_owner(owners: &mut FastMap<i64, CarrierOwners>, key: i64, owner: i64) {
    use std::collections::hash_map::Entry;
    let Entry::Occupied(mut slot) = owners.entry(key) else {
        return;
    };
    let mut remove = false;
    let mut collapse = None;
    match slot.get_mut() {
        CarrierOwners::One { owner: cur, count } => {
            if *cur == owner {
                if *count <= 1 {
                    remove = true;
                } else {
                    *count -= 1;
                }
            }
        }
        CarrierOwners::Many(list) => {
            if let Some(pos) = list.iter().position(|(o, _)| *o == owner) {
                if list[pos].1 <= 1 {
                    list.swap_remove(pos);
                } else {
                    list[pos].1 -= 1;
                }
            }
            if list.len() == 1 {
                collapse = Some(list[0]);
            }
        }
    }
    if remove {
        slot.remove();
    } else if let Some((remaining, count)) = collapse {
        *slot.get_mut() = CarrierOwners::One {
            owner: remaining,
            count,
        };
    }
}

/// Incremental 4-table carrier index for resolving face ownership across a chain.
#[derive(Default)]
pub(crate) struct FaceCarrierIndex {
    face_to_surface: FastMap<i64, i64>,
    surface_faces: FastMap<i64, CarrierOwners>,
    face_to_loops: FastMap<i64, Vec<i64>>,
    loop_faces: FastMap<i64, CarrierOwners>,
    loop_to_coedges: FastMap<i64, Vec<i64>>,
    coedge_loops: FastMap<i64, CarrierOwners>,
    coedge_to_pcurve: FastMap<i64, i64>,
    pcurve_coedges: FastMap<i64, CarrierOwners>,
}

impl FaceCarrierIndex {
    fn apply(&mut self, transition: &AsmHistoricalTransition) {
        let rows = &transition.rows;
        self.apply_face_surfaces(&rows.face_surfaces);
        self.apply_face_loops(&rows.face_loops);
        self.apply_loop_coedges(&rows.loop_coedges);
        self.apply_coedge_pcurves(&rows.coedge_pcurves);
    }

    fn apply_face_surfaces(&mut self, delta: &AsmHistoricalRowDelta<AsmHistoricalCarrierBinding>) {
        if delta.is_empty() {
            return;
        }
        for &face in &delta.removed {
            if let Some(old_surface) = self.face_to_surface.remove(&face) {
                remove_carrier_owner(&mut self.surface_faces, old_surface, face);
            }
        }
        for row in &delta.set {
            if let Some(old_surface) = self.face_to_surface.insert(row.entity, row.carrier) {
                if old_surface != row.carrier {
                    remove_carrier_owner(&mut self.surface_faces, old_surface, row.entity);
                    add_carrier_owner(&mut self.surface_faces, row.carrier, row.entity);
                }
            } else {
                add_carrier_owner(&mut self.surface_faces, row.carrier, row.entity);
            }
        }
    }

    fn apply_relation_delta(
        forward: &mut FastMap<i64, Vec<i64>>,
        reverse: &mut FastMap<i64, CarrierOwners>,
        delta: &AsmHistoricalRowDelta<AsmHistoricalRelation>,
    ) {
        if delta.is_empty() {
            return;
        }
        for &owner in &delta.removed {
            if let Some(old_members) = forward.remove(&owner) {
                for member in old_members {
                    remove_carrier_owner(reverse, member, owner);
                }
            }
        }
        for row in &delta.set {
            if let Some(old_members) = forward.insert(row.owner_ref, row.member_refs.clone()) {
                for member in old_members {
                    remove_carrier_owner(reverse, member, row.owner_ref);
                }
            }
            for &member in &row.member_refs {
                add_carrier_owner(reverse, member, row.owner_ref);
            }
        }
    }

    fn apply_face_loops(&mut self, delta: &AsmHistoricalRowDelta<AsmHistoricalRelation>) {
        Self::apply_relation_delta(&mut self.face_to_loops, &mut self.loop_faces, delta);
    }

    fn apply_loop_coedges(&mut self, delta: &AsmHistoricalRowDelta<AsmHistoricalRelation>) {
        Self::apply_relation_delta(&mut self.loop_to_coedges, &mut self.coedge_loops, delta);
    }

    fn apply_coedge_pcurves(
        &mut self,
        delta: &AsmHistoricalRowDelta<AsmHistoricalOptionalCarrierBinding>,
    ) {
        if delta.is_empty() {
            return;
        }
        for &coedge in &delta.removed {
            if let Some(old_pcurve) = self.coedge_to_pcurve.remove(&coedge) {
                remove_carrier_owner(&mut self.pcurve_coedges, old_pcurve, coedge);
            }
        }
        for row in &delta.set {
            if let Some(old_pcurve) = self.coedge_to_pcurve.remove(&row.entity) {
                if Some(old_pcurve) == row.carrier {
                    self.coedge_to_pcurve.insert(row.entity, old_pcurve);
                    continue;
                }
                remove_carrier_owner(&mut self.pcurve_coedges, old_pcurve, row.entity);
            }
            if let Some(pcurve) = row.carrier {
                self.coedge_to_pcurve.insert(row.entity, pcurve);
                add_carrier_owner(&mut self.pcurve_coedges, pcurve, row.entity);
            }
        }
    }

    fn unique_face_of_loops(&self, loops: &CarrierOwners, found: &mut Option<i64>) -> bool {
        let mut check_loop = |loop_slot: i64| -> bool {
            let Some(faces) = self.loop_faces.get(&loop_slot) else {
                return true;
            };
            match faces {
                CarrierOwners::One { owner, .. } => {
                    if let Some(prev) = *found {
                        prev == *owner
                    } else {
                        *found = Some(*owner);
                        true
                    }
                }
                CarrierOwners::Many(_) => false,
            }
        };
        match loops {
            CarrierOwners::One { owner, .. } => check_loop(*owner),
            CarrierOwners::Many(list) => list.iter().all(|&(loop_slot, _)| check_loop(loop_slot)),
        }
    }

    /// Unique face owning `(kind, entity_ref)` in the current state.
    pub(crate) fn face_of(&self, kind: AsmHistoricalEntityKind, entity_ref: i64) -> Option<i64> {
        use AsmHistoricalEntityKind::{Coedge, Face, Loop, Pcurve, Surface};
        match kind {
            Face => Some(entity_ref),
            Surface => self.surface_faces.get(&entity_ref)?.unique(),
            Loop => self.loop_faces.get(&entity_ref)?.unique(),
            Coedge => {
                let loops = self.coedge_loops.get(&entity_ref)?;
                let mut found = None;
                self.unique_face_of_loops(loops, &mut found)
                    .then_some(found)
                    .flatten()
            }
            Pcurve => {
                let coedges = self.pcurve_coedges.get(&entity_ref)?;
                let mut found = None;
                let ok = match coedges {
                    CarrierOwners::One { owner, .. } => self
                        .coedge_loops
                        .get(owner)
                        .is_none_or(|loops| self.unique_face_of_loops(loops, &mut found)),
                    CarrierOwners::Many(list) => list.iter().all(|&(coedge, _)| {
                        self.coedge_loops
                            .get(&coedge)
                            .is_none_or(|loops| self.unique_face_of_loops(loops, &mut found))
                    }),
                };
                ok.then_some(found).flatten()
            }
            _ => None,
        }
    }
}
#[cfg(test)]
mod compact_tests;
#[cfg(test)]
mod slot_repeat_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod adaptive_checkpoint_tests {
    use super::*;

    #[test]
    fn retains_all_checkpoints_for_1500_state_history_without_eviction() {
        let state_count = 1500usize;
        assert_eq!(retained_checkpoints(state_count), 94);
        assert_eq!(checkpoint_spacing(state_count), 16);

        let mut states = Vec::new();
        for step in (1..=state_count).rev() {
            let state_id = i64::try_from(step).unwrap();
            let prev = (step > 1).then_some(state_id - 1);
            let mut s = crate::test_support::history::linked_state(state_id, prev);
            let faces: Vec<i64> = (1..=state_id).collect();
            s.1 = Some(AsmHistoricalTopology {
                faces: faces.into(),
                ..Default::default()
            });
            states.push(s);
        }
        let history =
            crate::test_support::history::history("f3d:history".into(), 0, None, false, states);

        history.warm_checkpoints_streaming(state_count - 1, |_| {});
        assert!(history.has_checkpoints_through(state_count - 1));
        {
            let cache = history
                .materialized
                .states
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            assert_eq!(cache.checkpoints.len(), 94);
            let expected_ranks: Vec<usize> = (0..state_count).step_by(16).collect();
            let mut stored_ranks: Vec<usize> = cache.checkpoint_pos.values().copied().collect();
            stored_ranks.sort_unstable();
            assert_eq!(stored_ranks, expected_ranks);
        }

        // Two full passes across sampled states must stay bit-identical and evict zero checkpoints.
        let order = history.states_oldest_first().unwrap();
        let probes = [0usize, 15, 16, 511, 512, 1023, 1024, 1488, 1499];
        let mut first_pass = Vec::new();
        for &rank in &probes {
            let state = &history.states()[order[rank]];
            let topo = history.topology(state).unwrap();
            first_pass.push(topo.faces.to_vec());
        }
        for &rank in probes.iter().rev() {
            let state = &history.states()[order[rank]];
            let topo = history.topology(state).unwrap();
            assert_eq!(topo.faces.to_vec().len(), rank + 1);
        }
        for (&rank, expected) in probes.iter().zip(&first_pass) {
            let state = &history.states()[order[rank]];
            let topo = history.topology(state).unwrap();
            assert_eq!(&topo.faces.to_vec(), expected);
        }
        let cache = history
            .materialized
            .states
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert_eq!(cache.checkpoints.len(), 94);
    }
}
