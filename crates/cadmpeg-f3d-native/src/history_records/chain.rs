// SPDX-License-Identifier: Apache-2.0
//! Sorted historical row diffs and lazy chain materialization.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use super::archive::{HistoricalRecordArchive, KEEP_MATERIALIZED_MAX_STATES};
use super::fast_map::FastMap;
use super::tail::{compact, TailRecord};
use super::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalEntityDelta,
    AsmHistoricalEntityTags, AsmHistoricalEnvelopeCache, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalRelation, AsmHistoricalRow, AsmHistoricalRowDelta, AsmHistoricalRowsDelta,
    AsmHistoricalSlotRepeat, AsmHistoricalTopology, AsmHistoricalTopologyDelta,
    AsmHistoricalTransition, AsmHistory, AsmTopologyScope, AsmTransitionError,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_asm::history::StateChain;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use super::states::{HistoryLinks, PredecessorRule};
pub mod checkpoints;
pub mod interval;
/// Hands the slot families that hold each slot once to `$each`.
macro_rules! slot_families {
    ($each:ident) => {
        $each! {
            bodies, regions, shells, faces, loops, coedges, edges, vertices, points, pcurves
        }
    };
}
/// Hands the slot families that can repeat a slot, with the table of their repeats, to `$each`.
macro_rules! repeated_families {
    ($each:ident) => {
        $each! { surfaces: surface_repeats, curves: curve_repeats }
    };
}
/// Hands the row tables that a state and a transition hold alike to `$each`.
macro_rules! row_tables {
    ($each:ident) => {
        $each! {
            surface_radii, surface_cylinders, surface_planes, surface_axes, surface_cones,
            curve_axes, pick_tags, body_regions, region_shells, shell_faces, shell_wire_edges,
            shell_free_vertices, body_design_links, face_loops, loop_coedges, coedge_topology,
            edge_vertices, face_surfaces, face_senses, vertex_points, edge_curves,
            coedge_pcurves, point_positions, edge_samples, face_samples
        }
    };
}
/// Hands the row tables that outlive the projection to `$each`.
macro_rules! retained_tables {
    ($each:ident) => {
        $each! {
            face_surfaces, surface_planes, surface_cylinders, surface_cones, face_loops,
            loop_coedges, coedge_topology, edge_curves, coedge_pcurves, curve_axes
        }
    };
}
mod membership;
use membership::Memberships;

pub enum FamilySlots<'a> {
    Sorted {
        family: &'a crate::history_records::PagedSlots,
        probes: std::cell::Cell<u8>,
        dense: std::cell::OnceCell<Option<super::keyed_rows::DenseRanks>>,
    },
    Hashed(HashSet<i64, cadmpeg_ir::identity_hash::FastBuildHasher>),
}

impl<'a> FamilySlots<'a> {
    pub fn new(family: &'a crate::history_records::PagedSlots) -> Self {
        if family.in_key_order() {
            Self::Sorted {
                family,
                probes: std::cell::Cell::new(0),
                dense: std::cell::OnceCell::new(),
            }
        } else {
            Self::Hashed(family.iter().copied().collect())
        }
    }

    #[inline]
    pub fn contains(&self, slot: i64) -> bool {
        match self {
            Self::Sorted {
                family,
                probes,
                dense,
            } => {
                if let Some(ranks) = dense.get() {
                    return match ranks {
                        Some(dense) => dense.rank(slot).is_some(),
                        None => family.binary_search(&slot).is_ok(),
                    };
                }
                let count = probes.get();
                if count >= 8 {
                    let ranks = dense.get_or_init(|| super::keyed_rows::DenseRanks::new(family));
                    return match ranks {
                        Some(dense) => dense.rank(slot).is_some(),
                        None => family.binary_search(&slot).is_ok(),
                    };
                }
                if let Some(next) = count.checked_add(1) {
                    probes.set(next);
                }
                family.binary_search(&slot).is_ok()
            }
            Self::Hashed(family) => family.contains(&slot),
        }
    }
}

pub type SortedStateSnapshot<'a> = (i64, &'a AsmHistoricalTopology, &'a [(i64, i64)]);

#[derive(Clone, Copy)]
pub struct AsmStateSnapshot<'a> {
    pub state_id: i64,
    pub topology: &'a AsmHistoricalTopology,
    pub versions: &'a BTreeMap<i64, i64>,
}

#[derive(Default)]
pub struct AsmIdentityMemberships {
    pub revisions: Vec<(usize, AsmEntityVersion)>,
    pub entities: Vec<(usize, i64, AsmHistoricalEntityKind)>,
    pub all_states_available: bool,
}

pub struct CachedRecordArchive {
    pub archive: HistoricalRecordArchive,
    pub active_count: i64,
    pub archived_ids: Vec<i64>,
    pub subtypes: cadmpeg_asm::nurbs::toks::SubtypeTable,
}

type TailRecords = FastMap<i64, TailRecord>;

type ChainPositions = FastMap<i64, Option<usize>>;

#[derive(Default)]
pub struct MaterializedTopologies {
    states: Mutex<StateCache>,
    replay_gate: Mutex<()>,
    envelope_replay_gate: Mutex<()>,
    links: OnceLock<HistoryLinks>,
    header_links: OnceLock<HistoryLinks>,
    order: OnceLock<Result<Option<Vec<usize>>, AsmTransitionError>>,
    positions: OnceLock<ChainPositions>,
    ranks: OnceLock<Vec<usize>>,
    validity_and_retained: OnceLock<(Vec<bool>, Vec<bool>)>,
    record_archive: OnceLock<Box<CachedRecordArchive>>,
    tail_records: Option<TailRecords>,
}

impl MaterializedTopologies {
    pub(super) fn links(&self, rule: PredecessorRule) -> &OnceLock<HistoryLinks> {
        match rule {
            PredecessorRule::TransitionOrHeader => &self.links,
            PredecessorRule::HeaderOnly => &self.header_links,
        }
    }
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

const RECENT_TOPOLOGIES: usize = 8;

const CHECKPOINT_SPACING: usize = 16;
const RETAINED_CHECKPOINTS: usize = 32;
const CHECKPOINT_RETENTION_LIMIT: usize = 256;
const RETAINED_ENVELOPE_CHECKPOINTS: usize = 8;

pub fn retained_checkpoints(states_len: usize) -> usize {
    if states_len <= 520 {
        return RETAINED_CHECKPOINTS;
    }
    super::checked_div_ceil(states_len, CHECKPOINT_SPACING)
        .map_or(CHECKPOINT_RETENTION_LIMIT, |count| {
            count.clamp(RETAINED_CHECKPOINTS, CHECKPOINT_RETENTION_LIMIT)
        })
}

pub fn checkpoint_spacing(states_len: usize) -> usize {
    super::checked_div_ceil(states_len, retained_checkpoints(states_len))
        .map_or(32, |spacing| spacing.clamp(CHECKPOINT_SPACING, 32))
}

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
        let last_interior = entries.len().checked_sub(1)?;
        for j in 1..last_interior {
            let (_, idx) = entries[j];
            if idx == new_index {
                continue;
            }
            let gap = entries[j.checked_add(1)?]
                .0
                .checked_sub(entries[j.checked_sub(1)?].0)?;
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

pub struct HeldTopologies<'a> {
    histories: &'a [AsmHistory],
    held: Vec<std::cell::OnceCell<HeldStateCells>>,
    face_envelopes: std::cell::RefCell<FastMap<(usize, usize), Option<AsmHistoricalEnvelopeCache>>>,
}

impl<'a> HeldTopologies<'a> {
    pub fn new(histories: &'a [AsmHistory]) -> Self {
        Self {
            histories,
            held: histories
                .iter()
                .map(|_| std::cell::OnceCell::new())
                .collect(),
            face_envelopes: std::cell::RefCell::default(),
        }
    }

    fn position(&self, history: &AsmHistory, state: &AsmDeltaState) -> Option<(usize, usize)> {
        let position = self
            .histories
            .iter()
            .position(|member| std::ptr::eq(member, history))?;
        let index = history.state_index(state)?;
        Some((position, index))
    }

    /// The face bounds of `state`, replayed once for a state of these histories.
    pub fn face_envelopes(
        &self,
        history: &AsmHistory,
        state: &AsmDeltaState,
    ) -> Option<AsmHistoricalEnvelopeCache> {
        let Some(key) = self.position(history, state) else {
            return history.face_envelopes(state);
        };
        self.face_envelopes
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| history.face_envelopes(state))
            .clone()
    }

    pub fn topology(
        &self,
        history: &AsmHistory,
        state: &AsmDeltaState,
    ) -> Option<&AsmHistoricalTopology> {
        let (position, index) = self.position(history, state)?;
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

pub struct SlidingTopologies<'h> {
    history: &'h AsmHistory,
    validity: Vec<bool>,
    prev: Option<(usize, AsmHistoricalTopology)>,
    curr: Option<(usize, AsmHistoricalTopology)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ApplyMode {
    CheckAll,
    TrustedFamily,
    Validated,
}

fn check_row_delta_order<R: AsmHistoricalRow>(
    delta: &AsmHistoricalRowDelta<R>,
) -> Result<(), AsmTransitionError> {
    if !ordered_keys(&delta.set) || !strictly_sorted(delta.removed.iter().copied()) {
        return Err(AsmTransitionError::UnsortedFamily);
    }
    Ok(())
}

fn check_persistent_tags_order(
    tags: &AsmHistoricalRowDelta<AsmHistoricalEntityTags>,
) -> Result<(), AsmTransitionError> {
    if tags.set.iter().any(|group| {
        group.tags.is_empty()
            || group
                .tags
                .iter()
                .any(|tag| tag.entity_ref != group.entity_ref)
    }) || !strictly_sorted(tags.set.iter().map(|group| group.entity_ref))
        || !strictly_sorted(tags.removed.iter().copied())
    {
        return Err(AsmTransitionError::UnsortedFamily);
    }
    Ok(())
}

fn replay_slice(
    states: &[AsmDeltaState],
    slice: &[usize],
    validity: Option<&[bool]>,
    topology: &mut AsmHistoricalTopology,
    include_envelopes: bool,
    reserve: bool,
    mut on_step: impl FnMut(usize, usize, &mut AsmHistoricalTopology),
) -> Option<()> {
    if reserve {
        reserve_topology_prefix(states, slice, topology);
    }
    for (offset, &ordinal) in slice.iter().enumerate().rev() {
        if let Some(validity) = validity {
            if !validity.get(ordinal).copied().unwrap_or(false) {
                return None;
            }
        }
        let transition = states.get(ordinal)?.transition.as_ref()?;
        transition
            .apply_topology_inner(topology, ApplyMode::Validated, include_envelopes)
            .ok()?;
        on_step(offset, ordinal, topology);
    }
    Some(())
}

impl<'h> SlidingTopologies<'h> {
    pub fn new(history: &'h AsmHistory) -> Option<Self> {
        let newest_first = history.bound_chain_newest_first()?;
        let validity = history.transition_validity(newest_first).to_vec();
        Some(Self {
            history,
            validity,
            prev: None,
            curr: None,
        })
    }

    pub fn position_of(&self, state: &AsmDeltaState) -> Option<usize> {
        self.position_at(self.history.state_index(state)?)
    }

    fn position_at(&self, index: usize) -> Option<usize> {
        let newest_first = self.history.bound_chain_newest_first()?;
        let rank = self.history.chain_rank(newest_first, index)?;
        newest_first.len().checked_sub(rank.checked_add(1)?)
    }

    pub fn pair(
        &mut self,
        before: &AsmDeltaState,
        after: &AsmDeltaState,
    ) -> Option<(
        Option<&AsmHistoricalTopology>,
        Option<&AsmHistoricalTopology>,
    )> {
        let before_idx = self.history.state_index(before)?;
        let after_idx = self.history.state_index(after)?;
        let before_pos = self.position_at(before_idx)?;
        let after_pos = self.position_at(after_idx)?;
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
            let spacing = checkpoint_spacing(self.history.states.len());
            let (pos, mut topo) = match self.curr.take() {
                Some((curr_pos, curr_topo))
                    if curr_pos <= before_pos
                        && before_pos
                            .checked_sub(curr_pos)
                            .is_some_and(|delta| delta <= spacing) =>
                {
                    (curr_pos.checked_add(1)?, curr_topo)
                }
                _ => {
                    self.prev = None;
                    if let Some(arc) = self.history.topology(before) {
                        (before_pos.checked_add(1)?, (*arc).clone())
                    } else {
                        (0, AsmHistoricalTopology::default())
                    }
                }
            };
            if pos <= before_pos {
                let newest_first = self.history.bound_chain_newest_first()?;
                let start = newest_first.len().checked_sub(before_pos.checked_add(1)?)?;
                let end = newest_first.len().checked_sub(pos)?;
                let slice = newest_first.get(start..end)?;
                replay_slice(
                    &self.history.states,
                    slice,
                    Some(&self.validity),
                    &mut topo,
                    false,
                    true,
                    |_, _, _| {},
                )?;
            }
            let mut next = topo.clone();
            let after_transition = self.history.states.get(after_idx)?.transition.as_ref()?;
            after_transition
                .apply_topology_inner(&mut next, ApplyMode::Validated, false)
                .ok()?;
            self.prev = Some((before_pos, topo));
            self.curr = Some((after_pos, next));
        }
        let history = self.history;
        let given = |(_, topology): &'_ (usize, AsmHistoricalTopology)| {
            history.admits(|| topology.has_retained_rows())
        };
        let [prev, curr] =
            [&self.prev, &self.curr].map(|held| Some(&held.as_ref().filter(|held| given(held))?.1));
        Some((prev, curr))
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

fn entity_delta(
    newer: impl IntoIterator<Item = i64>,
    older: impl IntoIterator<Item = i64>,
    version_changed: impl Fn(i64) -> bool,
) -> Option<AsmHistoricalEntityDelta> {
    let mut result = AsmHistoricalEntityDelta::default();
    let (mut newer, mut older) = (newer.into_iter().peekable(), older.into_iter().peekable());
    let mut previous = None;
    while let Some(slot) = newer.peek().into_iter().chain(older.peek()).min().copied() {
        if previous
            .replace(slot)
            .is_some_and(|previous| previous >= slot)
        {
            return None;
        }
        let held = (
            older.next_if_eq(&slot).is_some(),
            newer.next_if_eq(&slot).is_some(),
        );
        match held {
            (false, _) => result.inserted.push(slot),
            (true, false) => result.deleted.push(slot),
            (true, true) if version_changed(slot) => result.updated.push(slot),
            (true, true) => {}
        }
    }
    Some(result)
}

fn ordered_keys<R: AsmHistoricalRow>(rows: &[R]) -> bool {
    if R::SHARED_KEYS {
        rows.windows(2).all(|pair| pair[0].key() <= pair[1].key())
    } else {
        strictly_sorted(rows.iter().map(R::key))
    }
}

/// Reads the rows of a paged table one key at a time.
struct RowCursor<'a, R> {
    pages: &'a [Arc<Vec<R>>],
    at: usize,
}

impl<'a, R: AsmHistoricalRow> RowCursor<'a, R> {
    fn new(table: &'a super::SharedVec<R>) -> Self {
        Self {
            pages: table.pages(),
            at: 0,
        }
    }

    fn peek(&self) -> Option<&'a R> {
        self.pages.first()?.get(self.at)
    }

    fn next_page(&mut self) {
        self.pages = &self.pages[1..];
        self.at = 0;
    }

    /// Moves past the rows of `key` and leaves them in `rows`.
    fn take_key(&mut self, key: i64, rows: &mut Vec<&'a R>) {
        rows.clear();
        while let Some(row) = self.peek().filter(|row| row.key() == key) {
            rows.push(row);
            if let Some(next) = self.at.checked_add(1) {
                self.at = next;
            }
            if self.at == self.pages[0].len() {
                self.next_page();
            }
        }
    }

    /// Moves both cursors past the page that both stand in and gives its last
    /// key, unless the rows of that key go on in the next page of either table.
    fn skip_shared_page(&mut self, other: &mut Self) -> Option<i64> {
        let page = self.pages.first()?;
        if self.at != other.at || !Arc::ptr_eq(page, other.pages.first()?) {
            return None;
        }
        let last = page.last()?.key();
        let goes_on = |pages: &[Arc<Vec<R>>]| {
            pages
                .get(1)
                .and_then(|page| page.first())
                .is_some_and(|row| row.key() == last)
        };
        if goes_on(self.pages) || goes_on(other.pages) {
            return None;
        }
        self.next_page();
        other.next_page();
        Some(last)
    }
}

impl<R: AsmHistoricalRow> AsmHistoricalRowDelta<R> {
    /// The change from `older` to `newer`; none when a compared page is out of
    /// key order. Pages that both tables share are not compared.
    fn between(older: &super::SharedVec<R>, newer: &super::SharedVec<R>) -> Option<Self> {
        let mut result = Self::default();
        let (mut old, mut new) = (RowCursor::new(older), RowCursor::new(newer));
        let (mut old_rows, mut new_rows) = (Vec::new(), Vec::new());
        let mut previous = None;
        loop {
            if let Some(last) = old.skip_shared_page(&mut new) {
                previous = Some(last);
                continue;
            }
            let heads = old.peek().into_iter().chain(new.peek());
            let Some(key) = heads.map(R::key).min() else {
                return Some(result);
            };
            if previous
                .replace(key)
                .is_some_and(|previous| previous >= key)
            {
                return None;
            }
            old.take_key(key, &mut old_rows);
            new.take_key(key, &mut new_rows);
            if !R::SHARED_KEYS && (old_rows.len() > 1 || new_rows.len() > 1) {
                return None;
            }
            if new_rows.is_empty() {
                result.removed.push(key);
            } else if old_rows != new_rows {
                result.set.extend(new_rows.iter().map(|&row| row.clone()));
            }
        }
    }

    fn apply_inner_shared(
        &self,
        family: &mut crate::history_records::SharedVec<R>,
        mode: ApplyMode,
    ) -> Result<(), AsmTransitionError> {
        if self.is_empty() {
            return Ok(());
        }
        if mode != ApplyMode::Validated {
            check_row_delta_order(self)?;
            if mode == ApplyMode::CheckAll && !family.is_sorted_by_key(R::key) {
                return Err(AsmTransitionError::UnsortedFamily);
            }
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
}

pub fn gallop_partition_point<T>(slice: &[T], mut pred: impl FnMut(&T) -> bool) -> usize {
    if slice.is_empty() || !pred(&slice[0]) {
        return 0;
    }
    let mut lo = 0_usize;
    let mut step = 1_usize;
    while let Some(hi) = lo.checked_add(step).filter(|&hi| hi < slice.len()) {
        if !pred(&slice[hi]) {
            let Some(start) = lo.checked_add(1) else {
                return lo;
            };
            let Some(sub) = slice.get(start..hi) else {
                return lo;
            };
            return start
                .checked_add(sub.partition_point(pred))
                .unwrap_or(slice.len());
        }
        lo = hi;
        match step.checked_mul(2) {
            Some(next) => step = next,
            None => break,
        }
    }
    let Some(start) = lo.checked_add(1) else {
        return slice.len();
    };
    let Some(sub) = slice.get(start..) else {
        return slice.len();
    };
    start
        .checked_add(sub.partition_point(pred))
        .unwrap_or(slice.len())
}

/// The rows that replace the run of one key.
trait RunRows<R>: Copy {
    fn count(self) -> usize;
    fn rows(self) -> impl Iterator<Item = R>;
}

impl<R: Clone> RunRows<R> for &[R] {
    fn count(self) -> usize {
        self.len()
    }

    fn rows(self) -> impl Iterator<Item = R> {
        self.iter().cloned()
    }
}

#[derive(Clone, Copy)]
struct RepeatedSlot {
    slot: i64,
    count: usize,
}

impl RunRows<i64> for RepeatedSlot {
    fn count(self) -> usize {
        self.count
    }

    fn rows(self) -> impl Iterator<Item = i64> {
        (0..self.count).map(move |_| self.slot)
    }
}

struct RunEdit<Rows> {
    key: i64,
    rows: Rows,
    present: bool,
}

fn run_edits<'a, R: 'a>(
    set: impl IntoIterator<Item = (i64, &'a [R])>,
    removed: &[i64],
) -> Vec<RunEdit<&'a [R]>> {
    let mut set = set.into_iter().peekable();
    let mut removed = removed.iter().copied().peekable();
    let mut edits = Vec::new();
    loop {
        let next_removed = removed.peek().copied();
        let (key, rows, present) = match set.peek() {
            Some(&(key, rows)) if next_removed.is_none_or(|removed| key <= removed) => {
                set.next();
                (key, rows, next_removed == Some(key))
            }
            _ => match next_removed {
                Some(key) => (key, &[][..], true),
                None => break,
            },
        };
        if present {
            removed.next();
        }
        edits.push(RunEdit { key, rows, present });
    }
    edits
}

fn key_run<R, Rows>(
    source: &[R],
    key: &impl Fn(&R) -> i64,
    cursor: usize,
    edit: &RunEdit<Rows>,
) -> Result<std::ops::Range<usize>, AsmTransitionError> {
    let start = cursor
        .checked_add(gallop_partition_point(&source[cursor..], |row| {
            key(row) < edit.key
        }))
        .ok_or(AsmTransitionError::Allocation)?;
    let mut end = start;
    while end < source.len() && key(&source[end]) == edit.key {
        end = end.checked_add(1).ok_or(AsmTransitionError::Allocation)?;
    }
    if edit.present && start == end {
        return Err(AsmTransitionError::RemovedRowAbsent);
    }
    Ok(start..end)
}

fn with_runs_replaced<R: Clone, Rows: RunRows<R>>(
    source: &[R],
    runs: impl IntoIterator<Item = (std::ops::Range<usize>, Rows)>,
    out_len: usize,
) -> Result<Vec<R>, AsmTransitionError> {
    let mut next = Vec::new();
    next.try_reserve_exact(out_len)
        .map_err(|_| AsmTransitionError::Allocation)?;
    let mut position = 0usize;
    for (run, rows) in runs {
        next.extend_from_slice(&source[position..run.start]);
        next.extend(rows.rows());
        position = run.end;
    }
    next.extend_from_slice(&source[position..]);
    Ok(next)
}

fn edited_page<R: Clone, Rows: RunRows<R>>(
    source: &[R],
    key: &impl Fn(&R) -> i64,
    edits: &[RunEdit<Rows>],
) -> Result<Vec<R>, AsmTransitionError> {
    let mut cursor = 0usize;
    let mut out_len = source.len();
    let mut runs = Vec::new();
    drop(runs.try_reserve(edits.len()));
    for edit in edits {
        let run = key_run(source, key, cursor, edit)?;
        cursor = run.end;
        out_len = out_len
            .checked_sub(run.len())
            .and_then(|len| len.checked_add(edit.rows.count()))
            .ok_or(AsmTransitionError::Allocation)?;
        runs.push((run, edit.rows));
    }
    with_runs_replaced(source, runs, out_len)
}

fn edit_page_in_place<R: Clone, Rows: RunRows<R>>(
    family: &mut Vec<R>,
    key: &impl Fn(&R) -> i64,
    edits: &[RunEdit<Rows>],
) -> Result<(), AsmTransitionError> {
    let mut cursor = 0usize;
    let mut resized = Vec::new();
    for edit in edits {
        let run = key_run(family, key, cursor, edit)?;
        cursor = run.end;
        if run.len() == edit.rows.count() {
            for (row, replacement) in family[run].iter_mut().zip(edit.rows.rows()) {
                *row = replacement;
            }
        } else {
            resized.push((run, edit.rows));
        }
    }
    let Some(first) = resized.first().map(|(run, _)| run.start) else {
        return Ok(());
    };
    let (kept, replacing) = resized
        .iter()
        .try_fold((0usize, 0usize), |(kept, replacing), (run, rows)| {
            Some((
                kept.checked_add(run.len())?,
                replacing.checked_add(rows.count())?,
            ))
        })
        .ok_or(AsmTransitionError::Allocation)?;
    if let Some(growth) = replacing.checked_sub(kept).filter(|&g| g > 0) {
        family
            .try_reserve_exact(growth)
            .map_err(|_| AsmTransitionError::Allocation)?;
    }
    if let [(run, rows)] = resized.as_slice() {
        family.splice(run.clone(), rows.rows());
        return Ok(());
    }
    if replacing == 0 {
        let mut write = first;
        let mut read = first;
        for (run, _) in resized {
            let keep = run
                .start
                .checked_sub(read)
                .ok_or(AsmTransitionError::Allocation)?;
            if write == read {
                write = write
                    .checked_add(keep)
                    .ok_or(AsmTransitionError::Allocation)?;
            } else {
                for _ in 0..keep {
                    family.swap(write, read);
                    write = write.checked_add(1).ok_or(AsmTransitionError::Allocation)?;
                    read = read.checked_add(1).ok_or(AsmTransitionError::Allocation)?;
                }
            }
            read = run.end;
        }
        if write != read {
            while read < family.len() {
                family.swap(write, read);
                write = write.checked_add(1).ok_or(AsmTransitionError::Allocation)?;
                read = read.checked_add(1).ok_or(AsmTransitionError::Allocation)?;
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
    *family = with_runs_replaced(family, resized, out_len)?;
    Ok(())
}

fn coalesce_neighbor_pages<R: Clone>(pages: &mut Vec<Arc<Vec<R>>>) {
    let mut i = 0_usize;
    while let Some(next_i) = i.checked_add(1) {
        if next_i >= pages.len() {
            break;
        }
        let left_len = pages[i].len();
        let right_len = pages[next_i].len();
        if (left_len < crate::history_records::PAGE_MIN
            || right_len < crate::history_records::PAGE_MIN)
            && left_len
                .checked_add(right_len)
                .is_some_and(|sum| sum <= crate::history_records::PAGE_TARGET)
        {
            let right = pages.remove(next_i);
            if let Some(left_vec) = Arc::get_mut(&mut pages[i]) {
                left_vec.extend_from_slice(&right);
            } else {
                let mut merged = Vec::new();
                if let Some(cap) = left_len.checked_add(right_len) {
                    drop(merged.try_reserve(cap));
                }
                merged.extend_from_slice(&pages[i]);
                match Arc::try_unwrap(right) {
                    Ok(mut right_vec) => merged.append(&mut right_vec),
                    Err(shared) => merged.extend_from_slice(&shared),
                }
                pages[i] = Arc::new(merged);
            }
        } else {
            i = next_i;
        }
    }
}

fn replace_key_runs_shared<'a, R: Clone + 'a>(
    family: &mut crate::history_records::SharedVec<R>,
    key: impl Fn(&R) -> i64,
    set: impl IntoIterator<Item = (i64, &'a [R])>,
    removed: &[i64],
) -> Result<(), AsmTransitionError> {
    edit_pages(family, &key, &run_edits(set, removed))
}

fn edit_pages<R: Clone, Rows: RunRows<R>>(
    family: &mut crate::history_records::SharedVec<R>,
    key: &impl Fn(&R) -> i64,
    edits: &[RunEdit<Rows>],
) -> Result<(), AsmTransitionError> {
    if edits.is_empty() {
        return Ok(());
    }
    if family.is_empty() {
        let next = edited_page(&[], key, edits)?;
        family.commit_pages(crate::history_records::chunk_vec_into_pages(next));
        return Ok(());
    }

    let mut windows: Vec<(usize, usize, usize, usize)> = Vec::new();
    {
        let pages = family.pages();
        let mut page_cursor = 0_usize;
        for (edit_idx, edit) in edits.iter().enumerate() {
            let (target, remove) = (edit.key, edit.present);
            let first_ge = page_cursor
                .checked_add(gallop_partition_point(&pages[page_cursor..], |page| {
                    page.last().is_some_and(|row| key(row) < target)
                }))
                .ok_or(AsmTransitionError::Allocation)?;
            let (p_start, p_end) = if first_ge == pages.len() {
                if remove {
                    return Err(AsmTransitionError::RemovedRowAbsent);
                }
                let last_page = pages
                    .len()
                    .checked_sub(1)
                    .ok_or(AsmTransitionError::Allocation)?;
                (last_page, pages.len())
            } else {
                let mut end = first_ge;
                while end < pages.len() && key(&pages[end][0]) <= target {
                    end = end.checked_add(1).ok_or(AsmTransitionError::Allocation)?;
                }
                if end == first_ge {
                    if remove {
                        return Err(AsmTransitionError::RemovedRowAbsent);
                    }
                    let next_ge = first_ge
                        .checked_add(1)
                        .ok_or(AsmTransitionError::Allocation)?;
                    (first_ge, next_ge)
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
            let next_edit_idx = edit_idx
                .checked_add(1)
                .ok_or(AsmTransitionError::Allocation)?;
            if let Some(last) = windows.last_mut().filter(|last| p_start < last.1) {
                last.1 = last.1.max(p_end);
                last.3 = next_edit_idx;
            } else {
                windows.push((p_start, p_end, edit_idx, next_edit_idx));
            }
        }
    }

    let mut old_pages = family.take_pages_for_edit().into_iter();
    let mut old_pos = 0_usize;
    let mut new_pages: Vec<Arc<Vec<R>>> = Vec::new();
    if let Some(cap) = old_pages.len().checked_add(windows.len()) {
        drop(new_pages.try_reserve(cap));
    }
    for (w_start, w_end, e_start, e_end) in windows {
        while old_pos < w_start {
            if let Some(page) = old_pages.next() {
                new_pages.push(page);
            }
            old_pos = old_pos
                .checked_add(1)
                .ok_or(AsmTransitionError::Allocation)?;
        }
        let window_edits = &edits[e_start..e_end];
        if w_end.checked_sub(w_start) == Some(1) {
            let Some(mut page) = old_pages.next() else {
                return Err(AsmTransitionError::Allocation);
            };
            old_pos = old_pos
                .checked_add(1)
                .ok_or(AsmTransitionError::Allocation)?;
            if let Some(vec) = Arc::get_mut(&mut page) {
                edit_page_in_place(vec, key, window_edits)?;
                if !vec.is_empty() {
                    if vec.len() > crate::history_records::PAGE_MAX {
                        let taken = std::mem::take(vec);
                        new_pages.extend(crate::history_records::chunk_vec_into_pages(taken));
                    } else {
                        new_pages.push(page);
                    }
                }
            } else {
                let rebuilt = edited_page(&page, key, window_edits)?;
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
                old_pos = old_pos
                    .checked_add(1)
                    .ok_or(AsmTransitionError::Allocation)?;
            }
            edit_page_in_place(&mut combined, key, window_edits)?;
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

    fn contains_from(&mut self, target: i64) -> bool {
        if self.page >= self.pages.len() {
            return false;
        }
        let cur = &self.pages[self.page];
        if self.offset < cur.len() && cur.last().is_some_and(|&slot| slot >= target) {
            if let Some(next) = self
                .offset
                .checked_add(gallop_partition_point(&cur[self.offset..], |&slot| {
                    slot < target
                }))
            {
                self.offset = next;
            }
            return self.offset < cur.len() && cur[self.offset] == target;
        }
        let Some(next_start) = self.page.checked_add(1) else {
            self.page = self.pages.len();
            self.offset = 0;
            return false;
        };
        if next_start >= self.pages.len() {
            self.page = self.pages.len();
            self.offset = 0;
            return false;
        }
        let Some(page_idx) = next_start
            .checked_add(gallop_partition_point(&self.pages[next_start..], |p| {
                p.last().is_some_and(|&slot| slot < target)
            }))
        else {
            self.page = self.pages.len();
            self.offset = 0;
            return false;
        };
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

    fn count_run(&mut self, target: i64) -> usize {
        if !self.contains_from(target) {
            return 0;
        }
        let mut count = 0_usize;
        while self.page < self.pages.len() {
            let page = &self.pages[self.page];
            while self.offset < page.len() && page[self.offset] == target {
                if let Some(next) = count.checked_add(1) {
                    count = next;
                }
                if let Some(next) = self.offset.checked_add(1) {
                    self.offset = next;
                } else {
                    break;
                }
            }
            if self.offset < page.len() {
                break;
            }
            match self.page.checked_add(1) {
                Some(next) => self.page = next,
                None => break,
            }
            self.offset = 0;
        }
        count
    }
}

fn paged_follows(family: &crate::history_records::PagedSlots, low: i64, high: i64) -> bool {
    let idx = family.partition_point(|&key| key <= low);
    family.get(idx).is_some_and(|&key| key < high)
}

fn entity_tags(topology: &AsmHistoricalTopology) -> super::SharedVec<AsmHistoricalEntityTags> {
    let mut groups: Vec<AsmHistoricalEntityTags> = Vec::new();
    for tag in topology.persistent_subentity_tags.iter().cloned() {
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
    groups.into()
}

/// The repeated slots of a family; none when the family is out of order.
fn slot_repeats(family: &super::PagedSlots) -> Option<super::SharedVec<AsmHistoricalSlotRepeat>> {
    let mut groups: Vec<AsmHistoricalSlotRepeat> = Vec::new();
    let mut run: Option<AsmHistoricalSlotRepeat> = None;
    for &slot in family {
        match &mut run {
            Some(run) if run.slot == slot => run.count = run.count.checked_add(1)?,
            Some(run) if run.slot > slot => return None,
            _ => groups.extend(run.replace(AsmHistoricalSlotRepeat { slot, count: 1 })),
        }
    }
    groups.extend(run);
    groups.retain(|run| run.count >= 2);
    Some(groups.into())
}

fn distinct_slots(family: &super::PagedSlots) -> impl Iterator<Item = i64> + '_ {
    let mut previous = None;
    family
        .iter()
        .copied()
        .filter(move |&slot| previous.replace(slot) != Some(slot))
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
    let mode = if trusted_sorted {
        ApplyMode::TrustedFamily
    } else {
        ApplyMode::CheckAll
    };
    let res = apply_slot_repeats_paged(membership, rows, &mut paged, updated_records, mode);
    *family = paged.to_vec();
    res
}

fn apply_slot_repeats_paged(
    membership: &AsmHistoricalEntityDelta,
    rows: &AsmHistoricalRowDelta<AsmHistoricalSlotRepeat>,
    family: &mut crate::history_records::PagedSlots,
    updated_records: &[i64],
    mode: ApplyMode,
) -> Result<(), AsmTransitionError> {
    if rows.is_empty() && (membership.is_empty() || !family.has_adjacent_equal()) {
        return apply_membership_paged(membership, family, updated_records, mode);
    }
    check_slot_change(membership, family, updated_records, mode, |family| {
        !family.has_descending_adjacent()
    })?;
    if mode != ApplyMode::Validated {
        check_row_delta_order(rows)?;
    }
    let mut cursor = PagedSlotCursor::new(family);
    let mut ins = membership.inserted.iter().copied().peekable();
    let mut del = membership.deleted.iter().copied().peekable();
    let mut set = rows.set.iter().peekable();
    let mut rem = rows.removed.iter().copied().peekable();
    let mut edits: Vec<RunEdit<RepeatedSlot>> = Vec::new();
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
            edits.push(RunEdit {
                key: target,
                rows: RepeatedSlot {
                    slot: target,
                    count: new_count,
                },
                present: false,
            });
        }
    }
    if deferred_coverage_err {
        return Err(AsmTransitionError::MembershipCoverage);
    }
    edit_pages(family, &|slot| *slot, &edits)
}

impl AsmHistoricalTransition {
    pub fn between_sorted(
        older: Option<SortedStateSnapshot<'_>>,
        (_, new, new_versions): SortedStateSnapshot<'_>,
    ) -> Option<Self> {
        let empty = AsmHistoricalTopology::default();
        let (previous_state_id, old, old_versions) = match older {
            Some((state_id, topology, versions)) => (Some(state_id), topology, versions),
            None => (None, &empty, &[][..]),
        };
        let revised = |slot| lookup_sorted(new_versions, slot) != lookup_sorted(old_versions, slot);
        let [old_slots, new_slots] =
            [old_versions, new_versions].map(|versions| versions.iter().map(|&(slot, _)| slot));
        let records = entity_delta(new_slots, old_slots, revised)?;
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
        macro_rules! families {
            ($($family:ident),*) => {
                AsmHistoricalTopologyDelta {
                    $($family: entity_delta(
                        new.$family.iter().copied(),
                        old.$family.iter().copied(),
                        revised,
                    )?,)*
                    surfaces: entity_delta(
                        distinct_slots(&new.surfaces),
                        distinct_slots(&old.surfaces),
                        revised,
                    )?,
                    curves: entity_delta(
                        distinct_slots(&new.curves),
                        distinct_slots(&old.curves),
                        revised,
                    )?,
                }
            };
        }
        macro_rules! tables {
            ($($table:ident),*) => {
                AsmHistoricalRowsDelta {
                    face_envelopes: AsmHistoricalRowDelta::between(
                        &old.face_envelopes,
                        &new.face_envelopes,
                    )?
                    .into(),
                    edge_envelopes: AsmHistoricalRowDelta::between(
                        &old.edge_envelopes,
                        &new.edge_envelopes,
                    )?
                    .into(),
                    surface_repeats: AsmHistoricalRowDelta::between(
                        &slot_repeats(&old.surfaces)?,
                        &slot_repeats(&new.surfaces)?,
                    )?,
                    curve_repeats: AsmHistoricalRowDelta::between(
                        &slot_repeats(&old.curves)?,
                        &slot_repeats(&new.curves)?,
                    )?,
                    persistent_subentity_tags: AsmHistoricalRowDelta::between(
                        &entity_tags(old),
                        &entity_tags(new),
                    )?,
                    $($table: AsmHistoricalRowDelta::between(&old.$table, &new.$table)?,)*
                }
            };
        }
        Some(Self {
            geometry_unchanged: false,
            previous_state_id,
            records,
            record_revisions,
            topology: slot_families!(families),
            rows: row_tables!(tables),
        })
    }

    pub fn between(
        older: Option<AsmStateSnapshot<'_>>,
        newer: AsmStateSnapshot<'_>,
    ) -> Option<Self> {
        let sorted = |state: &AsmStateSnapshot<'_>| -> Vec<_> {
            state
                .versions
                .iter()
                .map(|(&slot, &record)| (slot, record))
                .collect()
        };
        let old_versions = older.as_ref().map(sorted).unwrap_or_default();
        let new_versions = sorted(&newer);
        Self::between_sorted(
            older.map(|state| (state.state_id, state.topology, &old_versions[..])),
            (newer.state_id, newer.topology, &new_versions),
        )
    }

    #[cfg(test)]
    fn apply_topology(
        &self,
        topology: &mut AsmHistoricalTopology,
    ) -> Result<(), AsmTransitionError> {
        self.apply_topology_inner(topology, ApplyMode::CheckAll, true)
    }

    fn apply_topology_sorted(
        &self,
        topology: &mut AsmHistoricalTopology,
    ) -> Result<(), AsmTransitionError> {
        self.apply_topology_inner(topology, ApplyMode::TrustedFamily, true)
    }

    pub fn apply_topology_without_envelopes(
        &self,
        topology: &mut AsmHistoricalTopology,
    ) -> Result<(), AsmTransitionError> {
        self.apply_topology_inner(topology, ApplyMode::TrustedFamily, false)
    }

    pub fn apply_topology_for_body_closures(
        &self,
        topology: &mut AsmHistoricalTopology,
        include_retained_markers: bool,
    ) -> Result<(), AsmTransitionError> {
        let mode = ApplyMode::TrustedFamily;
        apply_membership_paged(
            &self.topology.bodies,
            &mut topology.bodies,
            &self.records.updated,
            mode,
        )?;
        macro_rules! apply {
            ($($table:ident),*) => {
                $(self.rows.$table.apply_inner_shared(&mut topology.$table, mode)?;)*
            };
        }
        apply!(
            body_regions,
            region_shells,
            shell_faces,
            shell_wire_edges,
            shell_free_vertices,
            face_loops,
            loop_coedges,
            coedge_topology,
            edge_vertices,
            face_surfaces,
            vertex_points,
            edge_curves,
            coedge_pcurves
        );
        if include_retained_markers {
            apply!(surface_planes, surface_cylinders, curve_axes);
        }
        Ok(())
    }

    fn apply_envelopes(
        &self,
        face_envelopes: &mut AsmHistoricalEnvelopeCache,
        edge_envelopes: &mut AsmHistoricalEnvelopeCache,
        mode: ApplyMode,
    ) -> Result<(), AsmTransitionError> {
        self.rows
            .face_envelopes
            .apply_inner_shared(face_envelopes, mode)?;
        self.rows
            .edge_envelopes
            .apply_inner_shared(edge_envelopes, mode)
    }

    fn apply_topology_inner(
        &self,
        topology: &mut AsmHistoricalTopology,
        mode: ApplyMode,
        include_envelopes: bool,
    ) -> Result<(), AsmTransitionError> {
        let updated = &self.records.updated;
        macro_rules! apply_slots {
            ($($family:ident),*) => {
                $(apply_membership_paged(
                    &self.topology.$family,
                    &mut topology.$family,
                    updated,
                    mode,
                )?;)*
            };
        }
        macro_rules! apply_repeated {
            ($($family:ident: $repeats:ident),*) => {
                $(apply_slot_repeats_paged(
                    &self.topology.$family,
                    &self.rows.$repeats,
                    &mut topology.$family,
                    updated,
                    mode,
                )?;)*
            };
        }
        macro_rules! apply_rows {
            ($($table:ident),*) => {
                $(self.rows.$table.apply_inner_shared(&mut topology.$table, mode)?;)*
            };
        }
        slot_families!(apply_slots);
        repeated_families!(apply_repeated);
        row_tables!(apply_rows);
        if include_envelopes {
            self.apply_envelopes(
                &mut topology.face_envelopes,
                &mut topology.edge_envelopes,
                mode,
            )?;
        }
        let tags = &self.rows.persistent_subentity_tags;
        if !tags.is_empty() {
            if mode != ApplyMode::Validated {
                check_persistent_tags_order(tags)?;
                if mode == ApplyMode::CheckAll
                    && !topology
                        .persistent_subentity_tags
                        .is_sorted_by_key(|tag| tag.entity_ref)
                {
                    return Err(AsmTransitionError::UnsortedFamily);
                }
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

pub(super) trait EntityMembership {
    fn updates_match(&self, delta: &AsmHistoricalEntityDelta, updated: &[i64]) -> bool;
    fn first_present(&self, keys: &[i64]) -> Option<i64>;
    fn first_absent(&self, keys: &[i64]) -> Option<i64>;
    fn has_between(&self, low: i64, high: i64) -> bool;
}

impl EntityMembership for crate::history_records::PagedSlots {
    fn updates_match(&self, delta: &AsmHistoricalEntityDelta, updated_records: &[i64]) -> bool {
        if updated_records.is_empty() {
            delta.updated.is_empty()
        } else if updated_records.len() < self.len() / 4
            && strictly_sorted(updated_records.iter().copied())
        {
            let mut deleted = delta.deleted.iter().peekable();
            let mut cursor = PagedSlotCursor::new(self);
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
            let mut previous = None;
            let expected_updates = self.iter().copied().filter(|&slot| {
                if previous.replace(slot) == Some(slot) {
                    return false;
                }
                while revisions.peek().is_some_and(|&&key| key < slot) {
                    revisions.next();
                }
                while deleted.peek().is_some_and(|&&key| key < slot) {
                    deleted.next();
                }
                revisions.peek().is_some_and(|&&key| key == slot)
                    && deleted.peek().is_none_or(|&&key| key != slot)
            });
            expected_updates.eq(delta.updated.iter().copied())
        }
    }

    fn first_present(&self, keys: &[i64]) -> Option<i64> {
        let mut held = PagedSlotCursor::new(self);
        keys.iter().copied().find(|&slot| held.contains_from(slot))
    }

    fn first_absent(&self, keys: &[i64]) -> Option<i64> {
        let mut held = PagedSlotCursor::new(self);
        keys.iter().copied().find(|&slot| !held.contains_from(slot))
    }

    fn has_between(&self, low: i64, high: i64) -> bool {
        paged_follows(self, low, high)
    }
}

pub(super) fn check_entity_membership<M: EntityMembership>(
    delta: &AsmHistoricalEntityDelta,
    family: &M,
    updated_records: &[i64],
) -> Result<(), AsmTransitionError> {
    if !family.updates_match(delta, updated_records) {
        return Err(AsmTransitionError::InvalidUpdate);
    }
    if delta.inserted.is_empty() && delta.deleted.is_empty() {
        return Ok(());
    }
    if intersects(&delta.inserted, &delta.deleted) {
        return Err(AsmTransitionError::InsertedPresent);
    }
    let inserted_present = family.first_present(&delta.inserted);
    let deleted_absent = family.first_absent(&delta.deleted);
    let follows = |keys: &[i64], low: i64, high: i64| {
        keys.get(keys.partition_point(|&key| key <= low))
            .is_some_and(|&key| key < high)
    };
    match (inserted_present, deleted_absent) {
        (Some(inserted), Some(absent))
            if absent < inserted
                && (family.has_between(absent, inserted)
                    || follows(&delta.inserted, absent, inserted)) =>
        {
            Err(AsmTransitionError::DeletedAbsent)
        }
        (Some(_), _) => Err(AsmTransitionError::InsertedPresent),
        (None, Some(_)) => Err(AsmTransitionError::DeletedAbsent),
        (None, None) => Ok(()),
    }
}

#[cfg(test)]
fn apply_membership(
    delta: &AsmHistoricalEntityDelta,
    family: &mut Vec<i64>,
    updated_records: &[i64],
) -> Result<(), AsmTransitionError> {
    let mut paged = crate::history_records::PagedSlots::from(std::mem::take(family));
    let res = apply_membership_paged(delta, &mut paged, updated_records, ApplyMode::CheckAll);
    *family = paged.to_vec();
    res
}

fn check_slot_change(
    delta: &AsmHistoricalEntityDelta,
    family: &super::PagedSlots,
    updated_records: &[i64],
    mode: ApplyMode,
    in_order: impl FnOnce(&super::PagedSlots) -> bool,
) -> Result<(), AsmTransitionError> {
    if mode == ApplyMode::Validated {
        return Ok(());
    }
    check_delta_order(delta)?;
    if mode == ApplyMode::CheckAll && !in_order(family) {
        return Err(AsmTransitionError::UnsortedFamily);
    }
    check_entity_membership(delta, family, updated_records)
}

fn apply_membership_paged(
    delta: &AsmHistoricalEntityDelta,
    family: &mut crate::history_records::PagedSlots,
    updated_records: &[i64],
    mode: ApplyMode,
) -> Result<(), AsmTransitionError> {
    if delta.is_empty() {
        return Ok(());
    }
    check_slot_change(
        delta,
        family,
        updated_records,
        mode,
        super::PagedSlots::is_strictly_sorted,
    )?;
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
    pub fn retain_projection_rows(&mut self) {
        let dropped = std::mem::take(self);
        macro_rules! keep {
            ($($table:ident),*) => {
                *self = Self {
                    surface_repeats: dropped.surface_repeats,
                    curve_repeats: dropped.curve_repeats,
                    $($table: dropped.$table,)*
                    ..Self::default()
                }
            };
        }
        retained_tables!(keep);
    }
}

impl AsmHistoricalTopology {
    pub fn has_retained_rows(&self) -> bool {
        macro_rules! any {
            ($($table:ident),*) => { false $(|| !self.$table.is_empty())* };
        }
        retained_tables!(any)
    }
    pub fn families(&self) -> [&crate::history_records::PagedSlots; 12] {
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

    pub fn has_slot(&self, slot: i64) -> bool {
        self.families()
            .into_iter()
            .any(|family| family.binary_search(&slot).is_ok())
    }

    pub fn slots(&self) -> BTreeSet<i64> {
        self.families().into_iter().flatten().copied().collect()
    }
}

/// Reserves a table for its largest size while `changes`, in the order of
/// their use, add and remove rows.
fn reserve_table<T>(
    table: &mut super::SharedVec<T>,
    changes: impl Iterator<Item = (usize, usize)>,
) {
    if !table.is_unique() {
        return;
    }
    let mut size = table.len();
    let mut peak = size;
    for (added, removed) in changes {
        let Some(next) = size
            .checked_add(added)
            .and_then(|grown| grown.checked_sub(removed))
        else {
            return;
        };
        size = next;
        peak = peak.max(size);
    }
    if peak > table.len() {
        table.reserve_total(peak);
    }
}

fn total_topology_slots(topology: &AsmHistoricalTopology) -> Option<usize> {
    topology
        .families()
        .iter()
        .try_fold(0usize, |acc, family| acc.checked_add(family.len()))
}

fn apply_window_parallel(
    states: &[AsmDeltaState],
    window_newest_first: &[usize],
    topology: &mut AsmHistoricalTopology,
    workers: usize,
) -> bool {
    enum TableTask {
        Slot {
            id: u8,
            data: crate::history_records::PagedSlots,
        },
        Repeated {
            id: u8,
            data: crate::history_records::PagedSlots,
        },
        Radii(crate::history_records::SharedVec<super::AsmHistoricalSurfaceRadius>),
        Cylinders(crate::history_records::SharedVec<super::AsmHistoricalCylinder>),
        Planes(crate::history_records::SharedVec<super::AsmHistoricalPlane>),
        Axes(crate::history_records::SharedVec<super::AsmHistoricalSurfaceAxis>),
        Cones(crate::history_records::SharedVec<super::AsmHistoricalCone>),
        CurveAxes(crate::history_records::SharedVec<super::AsmHistoricalCurveAxis>),
        PickTags(crate::history_records::SharedVec<super::AsmHistoricalPickTags>),
        BodyRegions(crate::history_records::SharedVec<AsmHistoricalRelation>),
        RegionShells(crate::history_records::SharedVec<AsmHistoricalRelation>),
        ShellFaces(crate::history_records::SharedVec<AsmHistoricalRelation>),
        ShellWireEdges(crate::history_records::SharedVec<AsmHistoricalRelation>),
        ShellFreeVertices(crate::history_records::SharedVec<AsmHistoricalRelation>),
        BodyDesignLinks(crate::history_records::SharedVec<super::AsmHistoricalBodyDesignLink>),
        FaceLoops(crate::history_records::SharedVec<AsmHistoricalRelation>),
        LoopCoedges(crate::history_records::SharedVec<AsmHistoricalRelation>),
        CoedgeTopology(crate::history_records::SharedVec<super::AsmHistoricalCoedge>),
        EdgeVertices(crate::history_records::SharedVec<super::AsmHistoricalEdge>),
        FaceSurfaces(crate::history_records::SharedVec<AsmHistoricalCarrierBinding>),
        FaceSenses(crate::history_records::SharedVec<super::AsmHistoricalFaceSense>),
        VertexPoints(crate::history_records::SharedVec<AsmHistoricalCarrierBinding>),
        EdgeCurves(crate::history_records::SharedVec<AsmHistoricalOptionalCarrierBinding>),
        CoedgePcurves(crate::history_records::SharedVec<AsmHistoricalOptionalCarrierBinding>),
        PointPositions(crate::history_records::SharedVec<super::AsmHistoricalPoint>),
        EdgeSamples(crate::history_records::SharedVec<super::AsmHistoricalEdgeSample>),
        FaceSamples(crate::history_records::SharedVec<super::AsmHistoricalFaceSample>),
        PersistentTags(
            crate::history_records::SharedVec<super::AsmHistoricalPersistentSubentityTag>,
        ),
    }

    impl TableTask {
        fn len(&self) -> usize {
            match self {
                Self::Slot { data, .. } | Self::Repeated { data, .. } => data.len(),
                Self::Radii(d) => d.len(),
                Self::Cylinders(d) => d.len(),
                Self::Planes(d) => d.len(),
                Self::Axes(d) => d.len(),
                Self::Cones(d) => d.len(),
                Self::CurveAxes(d) => d.len(),
                Self::PickTags(d) => d.len(),
                Self::BodyRegions(d) => d.len(),
                Self::RegionShells(d) => d.len(),
                Self::ShellFaces(d) => d.len(),
                Self::ShellWireEdges(d) => d.len(),
                Self::ShellFreeVertices(d) => d.len(),
                Self::BodyDesignLinks(d) => d.len(),
                Self::FaceLoops(d) => d.len(),
                Self::LoopCoedges(d) => d.len(),
                Self::CoedgeTopology(d) => d.len(),
                Self::EdgeVertices(d) => d.len(),
                Self::FaceSurfaces(d) => d.len(),
                Self::FaceSenses(d) => d.len(),
                Self::VertexPoints(d) => d.len(),
                Self::EdgeCurves(d) => d.len(),
                Self::CoedgePcurves(d) => d.len(),
                Self::PointPositions(d) => d.len(),
                Self::EdgeSamples(d) => d.len(),
                Self::FaceSamples(d) => d.len(),
                Self::PersistentTags(d) => d.len(),
            }
        }

        fn apply(
            &mut self,
            states: &[AsmDeltaState],
            window_newest_first: &[usize],
        ) -> Result<(), AsmTransitionError> {
            let transitions = || {
                window_newest_first
                    .iter()
                    .rev()
                    .filter_map(|&ordinal| states.get(ordinal)?.transition.as_ref())
            };
            macro_rules! run_row {
                ($data:expr, $field:ident) => {{
                    reserve_table(
                        $data,
                        transitions().map(|tr| {
                            let d = &tr.rows.$field;
                            (d.set.len(), d.removed.len())
                        }),
                    );
                    for tr in transitions() {
                        tr.rows
                            .$field
                            .apply_inner_shared($data, ApplyMode::Validated)?;
                    }
                    Ok(())
                }};
            }
            match self {
                Self::Slot { id, data } => {
                    macro_rules! run_slot {
                        ($field:ident) => {{
                            reserve_table(
                                data,
                                transitions().map(|tr| {
                                    let d = &tr.topology.$field;
                                    (d.inserted.len(), d.deleted.len())
                                }),
                            );
                            for tr in transitions() {
                                apply_membership_paged(
                                    &tr.topology.$field,
                                    data,
                                    &tr.records.updated,
                                    ApplyMode::Validated,
                                )?;
                            }
                            Ok(())
                        }};
                    }
                    match *id {
                        0 => run_slot!(bodies),
                        1 => run_slot!(regions),
                        2 => run_slot!(shells),
                        3 => run_slot!(faces),
                        4 => run_slot!(loops),
                        5 => run_slot!(coedges),
                        6 => run_slot!(edges),
                        7 => run_slot!(vertices),
                        8 => run_slot!(points),
                        _ => run_slot!(pcurves),
                    }
                }
                Self::Repeated { id, data } => {
                    macro_rules! run_rep {
                        ($field:ident, $repeats:ident) => {{
                            reserve_table(
                                data,
                                transitions().map(|tr| {
                                    let d = &tr.topology.$field;
                                    (d.inserted.len(), d.deleted.len())
                                }),
                            );
                            for tr in transitions() {
                                apply_slot_repeats_paged(
                                    &tr.topology.$field,
                                    &tr.rows.$repeats,
                                    data,
                                    &tr.records.updated,
                                    ApplyMode::Validated,
                                )?;
                            }
                            Ok(())
                        }};
                    }
                    if *id == 0 {
                        run_rep!(surfaces, surface_repeats)
                    } else {
                        run_rep!(curves, curve_repeats)
                    }
                }
                Self::Radii(d) => run_row!(d, surface_radii),
                Self::Cylinders(d) => run_row!(d, surface_cylinders),
                Self::Planes(d) => run_row!(d, surface_planes),
                Self::Axes(d) => run_row!(d, surface_axes),
                Self::Cones(d) => run_row!(d, surface_cones),
                Self::CurveAxes(d) => run_row!(d, curve_axes),
                Self::PickTags(d) => run_row!(d, pick_tags),
                Self::BodyRegions(d) => run_row!(d, body_regions),
                Self::RegionShells(d) => run_row!(d, region_shells),
                Self::ShellFaces(d) => run_row!(d, shell_faces),
                Self::ShellWireEdges(d) => run_row!(d, shell_wire_edges),
                Self::ShellFreeVertices(d) => run_row!(d, shell_free_vertices),
                Self::BodyDesignLinks(d) => run_row!(d, body_design_links),
                Self::FaceLoops(d) => run_row!(d, face_loops),
                Self::LoopCoedges(d) => run_row!(d, loop_coedges),
                Self::CoedgeTopology(d) => run_row!(d, coedge_topology),
                Self::EdgeVertices(d) => run_row!(d, edge_vertices),
                Self::FaceSurfaces(d) => run_row!(d, face_surfaces),
                Self::FaceSenses(d) => run_row!(d, face_senses),
                Self::VertexPoints(d) => run_row!(d, vertex_points),
                Self::EdgeCurves(d) => run_row!(d, edge_curves),
                Self::CoedgePcurves(d) => run_row!(d, coedge_pcurves),
                Self::PointPositions(d) => run_row!(d, point_positions),
                Self::EdgeSamples(d) => run_row!(d, edge_samples),
                Self::FaceSamples(d) => run_row!(d, face_samples),
                Self::PersistentTags(data) => {
                    reserve_table(
                        data,
                        transitions().map(|tr| {
                            let d = &tr.rows.persistent_subentity_tags;
                            let added = d.set.iter().map(|g| g.tags.len()).sum();
                            (added, d.removed.len())
                        }),
                    );
                    for tr in transitions() {
                        let tags = &tr.rows.persistent_subentity_tags;
                        if !tags.is_empty() {
                            replace_key_runs_shared(
                                data,
                                |tag| tag.entity_ref,
                                tags.set.iter().map(|g| (g.entity_ref, g.tags.as_slice())),
                                &tags.removed,
                            )?;
                        }
                    }
                    Ok(())
                }
            }
        }

        fn put_back(self, topology: &mut AsmHistoricalTopology) {
            match self {
                Self::Slot { id, data } => match id {
                    0 => topology.bodies = data,
                    1 => topology.regions = data,
                    2 => topology.shells = data,
                    3 => topology.faces = data,
                    4 => topology.loops = data,
                    5 => topology.coedges = data,
                    6 => topology.edges = data,
                    7 => topology.vertices = data,
                    8 => topology.points = data,
                    _ => topology.pcurves = data,
                },
                Self::Repeated { id, data } => {
                    if id == 0 {
                        topology.surfaces = data;
                    } else {
                        topology.curves = data;
                    }
                }
                Self::Radii(d) => topology.surface_radii = d,
                Self::Cylinders(d) => topology.surface_cylinders = d,
                Self::Planes(d) => topology.surface_planes = d,
                Self::Axes(d) => topology.surface_axes = d,
                Self::Cones(d) => topology.surface_cones = d,
                Self::CurveAxes(d) => topology.curve_axes = d,
                Self::PickTags(d) => topology.pick_tags = d,
                Self::BodyRegions(d) => topology.body_regions = d,
                Self::RegionShells(d) => topology.region_shells = d,
                Self::ShellFaces(d) => topology.shell_faces = d,
                Self::ShellWireEdges(d) => topology.shell_wire_edges = d,
                Self::ShellFreeVertices(d) => topology.shell_free_vertices = d,
                Self::BodyDesignLinks(d) => topology.body_design_links = d,
                Self::FaceLoops(d) => topology.face_loops = d,
                Self::LoopCoedges(d) => topology.loop_coedges = d,
                Self::CoedgeTopology(d) => topology.coedge_topology = d,
                Self::EdgeVertices(d) => topology.edge_vertices = d,
                Self::FaceSurfaces(d) => topology.face_surfaces = d,
                Self::FaceSenses(d) => topology.face_senses = d,
                Self::VertexPoints(d) => topology.vertex_points = d,
                Self::EdgeCurves(d) => topology.edge_curves = d,
                Self::CoedgePcurves(d) => topology.coedge_pcurves = d,
                Self::PointPositions(d) => topology.point_positions = d,
                Self::EdgeSamples(d) => topology.edge_samples = d,
                Self::FaceSamples(d) => topology.face_samples = d,
                Self::PersistentTags(d) => topology.persistent_subentity_tags = d,
            }
        }
    }

    let mut tasks: Vec<(usize, TableTask)> = Vec::new();
    macro_rules! push_slot {
        ($id:expr, $field:ident) => {
            if window_newest_first.iter().any(|&ord| {
                states[ord]
                    .transition
                    .as_ref()
                    .is_some_and(|tr| !tr.topology.$field.is_empty())
            }) {
                let data = std::mem::take(&mut topology.$field);
                let task = TableTask::Slot { id: $id, data };
                tasks.push((task.len(), task));
            }
        };
    }
    macro_rules! push_rep {
        ($id:expr, $field:ident, $repeats:ident) => {
            if window_newest_first.iter().any(|&ord| {
                states[ord].transition.as_ref().is_some_and(|tr| {
                    !tr.topology.$field.is_empty() || !tr.rows.$repeats.is_empty()
                })
            }) {
                let data = std::mem::take(&mut topology.$field);
                let task = TableTask::Repeated { id: $id, data };
                tasks.push((task.len(), task));
            }
        };
    }
    macro_rules! push_row {
        ($variant:ident, $field:ident) => {
            if window_newest_first.iter().any(|&ord| {
                states[ord]
                    .transition
                    .as_ref()
                    .is_some_and(|tr| !tr.rows.$field.is_empty())
            }) {
                let data = std::mem::take(&mut topology.$field);
                let task = TableTask::$variant(data);
                tasks.push((task.len(), task));
            }
        };
    }
    push_slot!(0, bodies);
    push_slot!(1, regions);
    push_slot!(2, shells);
    push_slot!(3, faces);
    push_slot!(4, loops);
    push_slot!(5, coedges);
    push_slot!(6, edges);
    push_slot!(7, vertices);
    push_slot!(8, points);
    push_slot!(9, pcurves);
    push_rep!(0, surfaces, surface_repeats);
    push_rep!(1, curves, curve_repeats);
    push_row!(Radii, surface_radii);
    push_row!(Cylinders, surface_cylinders);
    push_row!(Planes, surface_planes);
    push_row!(Axes, surface_axes);
    push_row!(Cones, surface_cones);
    push_row!(CurveAxes, curve_axes);
    push_row!(PickTags, pick_tags);
    push_row!(BodyRegions, body_regions);
    push_row!(RegionShells, region_shells);
    push_row!(ShellFaces, shell_faces);
    push_row!(ShellWireEdges, shell_wire_edges);
    push_row!(ShellFreeVertices, shell_free_vertices);
    push_row!(BodyDesignLinks, body_design_links);
    push_row!(FaceLoops, face_loops);
    push_row!(LoopCoedges, loop_coedges);
    push_row!(CoedgeTopology, coedge_topology);
    push_row!(EdgeVertices, edge_vertices);
    push_row!(FaceSurfaces, face_surfaces);
    push_row!(FaceSenses, face_senses);
    push_row!(VertexPoints, vertex_points);
    push_row!(EdgeCurves, edge_curves);
    push_row!(CoedgePcurves, coedge_pcurves);
    push_row!(PointPositions, point_positions);
    push_row!(EdgeSamples, edge_samples);
    push_row!(FaceSamples, face_samples);
    push_row!(PersistentTags, persistent_subentity_tags);

    if tasks.is_empty() {
        return true;
    }
    if tasks.len() == 1 || workers <= 1 {
        let mut ok = true;
        for (_, mut task) in tasks {
            if task.apply(states, window_newest_first).is_err() {
                ok = false;
            }
            task.put_back(topology);
        }
        return ok;
    }

    tasks.sort_by_key(|(len, _)| std::cmp::Reverse(*len));
    let bucket_count = workers.min(tasks.len());
    let mut loads: Vec<Option<usize>> = (0..bucket_count).map(|_| Some(0)).collect();
    let mut buckets: Vec<Vec<TableTask>> = (0..bucket_count).map(|_| Vec::new()).collect();
    for (len, task) in tasks {
        let target = loads
            .iter()
            .enumerate()
            .min_by_key(|(_, &load)| (load.is_none(), load))
            .map_or(0, |(idx, _)| idx);
        loads[target] = loads[target].and_then(|load| load.checked_add(len.max(1)));
        buckets[target].push(task);
    }
    let slots: Vec<Mutex<Vec<TableTask>>> = buckets.into_iter().map(Mutex::new).collect();
    let results = Schedule::at_once(workers).map(slots.len(), |idx| {
        let mut bucket = slots[idx].lock().unwrap_or_else(PoisonError::into_inner);
        let mut ok = true;
        for task in &mut *bucket {
            if task.apply(states, window_newest_first).is_err() {
                ok = false;
                break;
            }
        }
        ok
    });
    let ok = results.into_iter().all(|r| r);
    for slot in slots {
        let bucket = slot.into_inner().unwrap_or_else(PoisonError::into_inner);
        for task in bucket {
            task.put_back(topology);
        }
    }
    ok
}

fn reserve_topology_prefix(
    states: &[AsmDeltaState],
    ordinals_newest_first: &[usize],
    topology: &mut AsmHistoricalTopology,
) {
    let transitions = || {
        ordinals_newest_first
            .iter()
            .rev()
            .filter_map(|&ordinal| states.get(ordinal)?.transition.as_ref())
    };
    macro_rules! reserve_slots {
        ($($family:ident),*) => {
            $(reserve_table(
                &mut topology.$family,
                transitions().map(|transition| {
                    let delta = &transition.topology.$family;
                    (delta.inserted.len(), delta.deleted.len())
                }),
            );)*
        };
    }
    macro_rules! reserve_repeated {
        ($($family:ident: $repeats:ident),*) => { reserve_slots!($($family),*) };
    }
    macro_rules! reserve_rows {
        ($($table:ident),*) => {
            $(reserve_table(
                &mut topology.$table,
                transitions().map(|transition| {
                    let delta = &transition.rows.$table;
                    (delta.set.len(), delta.removed.len())
                }),
            );)*
        };
    }
    slot_families!(reserve_slots);
    repeated_families!(reserve_repeated);
    row_tables!(reserve_rows);
    reserve_table(
        &mut topology.persistent_subentity_tags,
        transitions().map(|transition| {
            let delta = &transition.rows.persistent_subentity_tags;
            let added = delta.set.iter().map(|group| group.tags.len()).sum();
            (added, delta.removed.len())
        }),
    );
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
            let expected = position
                .checked_add(1)
                .and_then(|next| order.get(next))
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

    pub fn check_transitions(&self) -> Result<(), AsmTransitionError> {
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

    pub fn validated_state_chain(&self) -> Option<&[usize]> {
        let (order, positions) = self.chain_positions()?;
        (positions.len() == order.len()).then_some(order)
    }

    fn chain_positions(&self) -> Option<(&[usize], &ChainPositions)> {
        let order = self.bound_chain_newest_first()?;
        let positions = self.materialized.positions.get_or_init(|| {
            let mut positions = ChainPositions::default();
            positions.reserve(order.len());
            for (position, &index) in order.iter().enumerate() {
                cadmpeg_core::decode::insert_unique(
                    &mut positions,
                    self.states[index].state_id,
                    position,
                );
            }
            positions
        });
        Some((order, positions))
    }

    #[inline]
    fn rank_from_pos(len: usize, pos: usize) -> Option<usize> {
        len.checked_sub(1)?.checked_sub(pos)
    }

    /// Place of a state of this history among its states.
    fn state_index(&self, state: &AsmDeltaState) -> Option<usize> {
        let start = self.states.as_ptr().addr();
        let offset = std::ptr::from_ref(state).addr().checked_sub(start)?;
        let index = offset.checked_div(std::mem::size_of::<AsmDeltaState>())?;
        std::ptr::eq(self.states.get(index)?, state).then_some(index)
    }

    /// Place in the newest-first `order` of the state at `index`.
    fn chain_rank(&self, order: &[usize], index: usize) -> Option<usize> {
        let ranks = self.materialized.ranks.get_or_init(|| {
            let mut ranks = order.to_vec();
            for (rank, &index) in order.iter().enumerate() {
                ranks[index] = rank;
            }
            ranks
        });
        ranks.get(index).copied()
    }

    pub fn states_oldest_first(&self) -> Option<Vec<usize>> {
        self.bound_chain_newest_first()
            .map(|order| order.iter().rev().copied().collect())
    }

    fn state_cache(&self) -> MutexGuard<'_, StateCache> {
        let mut cache = self
            .materialized
            .states
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        cache.sized(self.states.len());
        cache
    }

    /// Whether the topology scope of this history gives out a state, told
    /// whether the state has retained rows.
    fn admits(&self, has_retained_rows: impl FnOnce() -> bool) -> bool {
        self.topology_scope != AsmTopologyScope::Retained || has_retained_rows()
    }

    /// The nearest held topology at or before `position` of the newest-first
    /// `order`, and its place there. Without one the replay starts at the
    /// empty state behind the oldest.
    fn nearest_held(
        cache: &StateCache,
        order: &[usize],
        position: usize,
    ) -> (Option<Arc<AsmHistoricalTopology>>, usize) {
        order
            .iter()
            .enumerate()
            .skip(position)
            .find_map(|(place, &ordinal)| Some((Some(cache.get(ordinal)?), place)))
            .unwrap_or((None, order.len()))
    }

    pub fn retain_topology_and_checkpoints(&mut self, index: usize, position: usize) {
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

    pub fn advance_topology(&mut self, index: usize) {
        let Some(order) = self.bound_chain_newest_first() else {
            return;
        };
        if self.transition_validity(order).get(index) != Some(&true) {
            return;
        }
        let Some(position) = self.chain_rank(order, index) else {
            return;
        };
        let mut cache = self.state_cache();
        let (Some(base), older) = Self::nearest_held(&cache, order, position) else {
            return;
        };
        if older == position || cache.failed.get(index) != Some(&false) {
            return;
        }
        if !cache.checkpoints.contains_key(&order[older]) {
            cache.forget(order[older]);
        }
        let mut materialized = Arc::try_unwrap(base).unwrap_or_else(|shared| (*shared).clone());
        let slice = &order[position..older];
        let advanced = replay_slice(
            &self.states,
            slice,
            None,
            &mut materialized,
            false,
            true,
            |_, _, _| {},
        );
        match advanced {
            Some(()) => cache.keep(index, &Arc::new(materialized)),
            None => cache.failed[index] = true,
        }
    }

    pub fn topology(&self, state: &AsmDeltaState) -> Option<Arc<AsmHistoricalTopology>> {
        let index = self.state_index(state)?;
        let order = self.bound_chain_newest_first()?;
        if !self.transition_validity(order).get(index).copied()? {
            return None;
        }
        let position = self.chain_rank(order, index)?;
        let lookup = |cache: &mut StateCache| {
            if cache.failed[index] {
                return Err(());
            }
            match Self::nearest_held(cache, order, position) {
                (Some(found), held) if held == position => {
                    cache.keep(index, &found);
                    Ok(Ok(found))
                }
                pair => Ok(Err(pair)),
            }
        };
        let spacing = checkpoint_spacing(self.states.len());
        let mut gate_guard = None;
        let (base, older) = {
            let (mut base, mut older) = {
                let mut cache = self.state_cache();
                match lookup(&mut cache) {
                    Err(()) => return None,
                    Ok(Ok(found)) => return self.in_scope(found),
                    Ok(Err(pair)) => pair,
                }
            };
            if older.checked_sub(position).is_some_and(|gap| gap > spacing) {
                let guard = self
                    .materialized
                    .replay_gate
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let mut cache = self.state_cache();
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
                && Self::rank_from_pos(order.len(), at)
                    .is_some_and(|rank| rank.is_multiple_of(spacing))
        };
        let mut checkpoints = Vec::new();
        let built = (|| {
            let mut materialized =
                base.map_or_else(AsmHistoricalTopology::default, |base| base.as_ref().clone());
            let slice = order.get(position..older)?;
            replay_slice(
                &self.states,
                slice,
                None,
                &mut materialized,
                false,
                true,
                |offset, ordinal, materialized| {
                    let Some(at) = position.checked_add(offset) else {
                        return;
                    };
                    if offset != 0 && checkpointed(at) {
                        if let Some(rank) = Self::rank_from_pos(order.len(), at) {
                            checkpoints.push((ordinal, rank, Arc::new(materialized.clone())));
                        }
                        let window_start = if offset >= spacing {
                            offset.abs_diff(spacing)
                        } else {
                            0
                        };
                        reserve_topology_prefix(
                            &self.states,
                            &slice[window_start..offset],
                            materialized,
                        );
                    }
                },
            )?;
            Some(Arc::new(materialized))
        })();
        let mut cache = self.state_cache();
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
            if let Some(rank) = Self::rank_from_pos(order.len(), position) {
                cache.checkpoint(index, rank, &topology);
            }
        }
        self.in_scope(topology)
    }

    pub fn has_checkpoints_through(&self, max_rank: usize) -> bool {
        let history_len = self.states.len();
        if history_len <= KEEP_MATERIALIZED_MAX_STATES {
            return true;
        }
        let spacing = checkpoint_spacing(history_len);
        let Some(target) = max_rank
            .checked_div(spacing)
            .and_then(|bucket| bucket.checked_mul(spacing))
        else {
            return false;
        };
        let cache = self.state_cache();
        let limit = retained_checkpoints(history_len);
        let Some(needed_buckets) = target
            .checked_div(spacing)
            .and_then(|bucket| bucket.checked_add(1))
        else {
            return false;
        };
        if needed_buckets <= limit {
            let mut rank = 0_usize;
            while rank <= target {
                if !cache.checkpoint_pos.values().any(|&pos| pos == rank) {
                    return false;
                }
                let Some(next) = rank.checked_add(spacing) else {
                    break;
                };
                rank = next;
            }
            true
        } else {
            cache.checkpoint_pos.len() >= limit
                && cache.checkpoint_pos.values().any(|&pos| pos >= target)
        }
    }

    pub fn warm_checkpoints_streaming(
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
        let Some(order) = self.bound_chain_newest_first() else {
            drop(guard);
            return;
        };
        if order.is_empty() {
            drop(guard);
            return;
        }
        let spacing = checkpoint_spacing(history_len);
        let Some(last_rank_in_order) = order.len().checked_sub(1) else {
            drop(guard);
            return;
        };
        let Some(target_rank) = max_rank
            .min(last_rank_in_order)
            .checked_div(spacing)
            .and_then(|bucket| bucket.checked_mul(spacing))
        else {
            drop(guard);
            return;
        };
        let _gate = self
            .materialized
            .replay_gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (base, found_rank) = {
            let cache = self.state_cache();
            let mut found = None;
            let mut rank = target_rank;
            while let Some(pos) = last_rank_in_order.checked_sub(rank) {
                let ordinal = order[pos];
                if let Some(arc) = cache.get(ordinal) {
                    found = Some((arc, rank));
                    break;
                }
                let Some(prev) = rank.checked_sub(1) else {
                    break;
                };
                rank = prev;
            }
            match found {
                Some((arc, r)) => (Some(arc), Some(r)),
                None => (None, None),
            }
        };
        let start_rank = match found_rank {
            Some(r) => {
                if let Some(bucket) = r.checked_div(spacing) {
                    (guard.notify)(bucket);
                }
                let Some(next) = r.checked_add(1) else {
                    drop(guard);
                    return;
                };
                next
            }
            None => 0_usize,
        };
        if start_rank > target_rank {
            drop(guard);
            return;
        }
        let mut materialized =
            base.map_or_else(AsmHistoricalTopology::default, |arc| arc.as_ref().clone());
        let (Some(target_pos), Some(start_pos)) = (
            last_rank_in_order.checked_sub(target_rank),
            last_rank_in_order.checked_sub(start_rank),
        ) else {
            drop(guard);
            return;
        };
        let validity = self.transition_validity(order);
        if let Some(slice) = order.get(target_pos..=start_pos) {
            let workers = cadmpeg_core::parallelism();
            if history_len > 64 && workers > 1 {
                let mut end = slice.len();
                while end > 0 {
                    let mut start = end;
                    while start > 0 {
                        let Some(prev) = start.checked_sub(1) else {
                            break;
                        };
                        start = prev;
                        let Some(rank) = target_pos
                            .checked_add(start)
                            .and_then(|pos| last_rank_in_order.checked_sub(pos))
                        else {
                            break;
                        };
                        if rank.is_multiple_of(spacing) {
                            break;
                        }
                    }
                    let window = &slice[start..end];
                    let valid = window.iter().rev().all(|&ordinal| {
                        validity.get(ordinal).copied().unwrap_or(false)
                            && self
                                .states
                                .get(ordinal)
                                .is_some_and(|s| s.transition.is_some())
                    });
                    if !valid {
                        break;
                    }
                    let avail_workers = cadmpeg_core::parallelism::available_helpers()
                        .checked_add(1)
                        .unwrap_or(1)
                        .min(workers);
                    let applied = if avail_workers > 1
                        && total_topology_slots(&materialized).is_some_and(|n| n >= 16_384)
                    {
                        apply_window_parallel(
                            &self.states,
                            window,
                            &mut materialized,
                            avail_workers,
                        )
                    } else {
                        replay_slice(
                            &self.states,
                            window,
                            Some(validity),
                            &mut materialized,
                            false,
                            true,
                            |_, _, _| {},
                        )
                        .is_some()
                    };
                    if !applied {
                        break;
                    }
                    let last_ordinal = window[0];
                    if let Some(last_rank) = target_pos
                        .checked_add(start)
                        .and_then(|last_pos| last_rank_in_order.checked_sub(last_pos))
                    {
                        if last_rank.is_multiple_of(spacing) {
                            let arc = Arc::new(materialized.clone());
                            let mut cache = self.state_cache();
                            cache.checkpoint(last_ordinal, last_rank, &arc);
                            drop(cache);
                            if let Some(bucket) = last_rank.checked_div(spacing) {
                                (guard.notify)(bucket);
                            }
                        }
                    }
                    end = start;
                }
            } else {
                replay_slice(
                    &self.states,
                    slice,
                    Some(validity),
                    &mut materialized,
                    false,
                    true,
                    |offset, ordinal, materialized| {
                        let Some(pos) = target_pos.checked_add(offset) else {
                            return;
                        };
                        let Some(rank) = last_rank_in_order.checked_sub(pos) else {
                            return;
                        };
                        if rank.is_multiple_of(spacing) {
                            let arc = Arc::new(materialized.clone());
                            let mut cache = self.state_cache();
                            cache.checkpoint(ordinal, rank, &arc);
                            drop(cache);
                            if let Some(bucket) = rank.checked_div(spacing) {
                                (guard.notify)(bucket);
                            }
                            let next_rank = rank
                                .checked_add(spacing)
                                .map_or(target_rank, |next| next.min(target_rank));
                            if let Some(next) = last_rank_in_order.checked_sub(next_rank) {
                                if let Some(prefix) = order.get(next..pos) {
                                    reserve_topology_prefix(&self.states, prefix, materialized);
                                }
                            }
                        }
                    },
                );
            }
        }
        drop(guard);
    }

    fn in_scope(&self, topology: Arc<AsmHistoricalTopology>) -> Option<Arc<AsmHistoricalTopology>> {
        self.admits(|| topology.has_retained_rows())
            .then_some(topology)
    }

    pub fn body_slots(&self, state: &AsmDeltaState) -> Option<Vec<i64>> {
        let index = self.state_index(state)?;
        let order = self.bound_chain_newest_first()?;
        let (validity, retained) = self.validity_and_retained(order);
        if !validity.get(index).copied()? {
            return None;
        }
        if !self.admits(|| retained.get(index) == Some(&true)) {
            return None;
        }
        let position = self.chain_rank(order, index)?;
        let mut bodies = crate::history_records::PagedSlots::default();
        for &ordinal in order.get(position..)?.iter().rev() {
            let transition = self.states.get(ordinal)?.transition.as_ref()?;
            apply_membership_paged(
                &transition.topology.bodies,
                &mut bodies,
                &transition.records.updated,
                ApplyMode::Validated,
            )
            .ok()?;
        }
        Some(bodies.to_vec())
    }

    /// The face bounds of `state`, which [`Self::topology`] leaves out.
    pub fn face_envelopes(&self, state: &AsmDeltaState) -> Option<AsmHistoricalEnvelopeCache> {
        let index = self.state_index(state)?;
        let order = self.bound_chain_newest_first()?;
        if !self.transition_validity(order).get(index).copied()? {
            return None;
        }
        let position = self.chain_rank(order, index)?;
        self.envelopes_at(order, index, position)
            .map(|(faces, _)| faces)
    }

    /// The face and the edge bounds of the state `index`, which has the place
    /// `position` in `order`.
    fn envelopes_at(
        &self,
        order: &[usize],
        index: usize,
        position: usize,
    ) -> Option<(AsmHistoricalEnvelopeCache, AsmHistoricalEnvelopeCache)> {
        let state_rank = Self::rank_from_pos(order.len(), position)?;
        let spacing = checkpoint_spacing(self.states.len());
        let lookup_envelope = |cache: &StateCache| {
            let found = cache
                .envelope_checkpoints
                .values()
                .filter(|(rank, _, _)| *rank <= state_rank)
                .max_by_key(|(rank, _, _)| *rank);
            match found {
                Some((rank, face, edge)) => {
                    Some((rank.checked_add(1)?, face.clone(), edge.clone()))
                }
                None => Some((
                    0_usize,
                    AsmHistoricalEnvelopeCache::default(),
                    AsmHistoricalEnvelopeCache::default(),
                )),
            }
        };
        let mut env_gate = None;
        let (mut start_rank, mut face_env, mut edge_env) = {
            let cache = self.state_cache();
            lookup_envelope(&cache)?
        };
        if state_rank
            .checked_sub(start_rank)
            .is_some_and(|gap| gap > spacing)
        {
            let guard = self
                .materialized
                .envelope_replay_gate
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let cache = self.state_cache();
            (start_rank, face_env, edge_env) = lookup_envelope(&cache)?;
            if state_rank
                .checked_sub(start_rank)
                .is_some_and(|gap| gap > spacing)
            {
                env_gate = Some(guard);
            }
        }
        // A checkpoint of this state itself leaves nothing to replay.
        let replayed = state_rank.checked_add(1)?.checked_sub(start_rank)?;
        let replay_end = position.checked_add(replayed)?;
        for &ordinal in order.get(position..replay_end)?.iter().rev() {
            let transition = self.states.get(ordinal)?.transition.as_ref()?;
            transition
                .apply_envelopes(&mut face_env, &mut edge_env, ApplyMode::TrustedFamily)
                .ok()?;
        }
        if replayed >= 16 {
            let mut cache = self.state_cache();
            cache.checkpoint_envelopes(index, state_rank, &face_env, &edge_env);
        }
        drop(env_gate);
        Some((face_env, edge_env))
    }

    pub fn topology_pair_with_envelopes(
        &self,
        before: &AsmDeltaState,
        after: &AsmDeltaState,
    ) -> Option<(Arc<AsmHistoricalTopology>, Arc<AsmHistoricalTopology>)> {
        let before_index = self.state_index(before)?;
        let after_index = self.state_index(after)?;
        let order = self.bound_chain_newest_first()?;
        let before_pos = self.chain_rank(order, before_index)?;
        let after_pos = self.chain_rank(order, after_index)?;
        if before_pos != after_pos.checked_add(1)? {
            return None;
        }
        let base_before = self.topology(before)?;
        let base_after = self.topology(after)?;
        let (face_env, edge_env) = self.envelopes_at(order, before_index, before_pos)?;
        let mut after_face_env = face_env.clone();
        let mut after_edge_env = edge_env.clone();
        let after_transition = self.states.get(after_index)?.transition.as_ref()?;
        after_transition
            .apply_envelopes(
                &mut after_face_env,
                &mut after_edge_env,
                ApplyMode::TrustedFamily,
            )
            .ok()?;

        let mut before_mat = (*base_before).clone();
        before_mat.face_envelopes = face_env;
        before_mat.edge_envelopes = edge_env;
        let mut after_mat = (*base_after).clone();
        after_mat.face_envelopes = after_face_env;
        after_mat.edge_envelopes = after_edge_env;
        Some((Arc::new(before_mat), Arc::new(after_mat)))
    }

    pub fn visit_chunk_topologies(
        &self,
        state_indices: &[usize],
        mut visit: impl FnMut(usize, &AsmHistoricalTopology),
    ) {
        let Some(&first_index) = state_indices.first() else {
            return;
        };
        let Some(order) = self.bound_chain_newest_first() else {
            return;
        };
        let validity = self.transition_validity(order);
        let Some(first_pos) = self.chain_rank(order, first_index) else {
            return;
        };
        if !validity.get(first_index).copied().unwrap_or(false) {
            return;
        }
        let (base, mut current_pos) = {
            let cache = self.state_cache();
            if cache.failed.get(first_index) != Some(&false) {
                return;
            }
            Self::nearest_held(&cache, order, first_pos)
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
            .filter_map(|&index| self.chain_rank(order, index))
            .min()
            .unwrap_or(first_pos);
        if let Some(prefix) = order.get(last_pos..current_pos) {
            reserve_topology_prefix(&self.states, prefix, &mut materialized);
        }
        for &state_index in state_indices {
            if !validity.get(state_index).copied().unwrap_or(false) {
                break;
            }
            let Some(target_pos) = self.chain_rank(order, state_index) else {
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
            let replayed = replay_slice(
                &self.states,
                slice,
                None,
                &mut materialized,
                false,
                false,
                |_, _, _| {},
            );
            if replayed.is_none() {
                let mut cache = self.state_cache();
                cache.failed[state_index] = true;
                break;
            }
            current_pos = target_pos;
            if self.admits(|| materialized.has_retained_rows()) {
                visit(state_index, &materialized);
            }
        }
    }

    #[cfg(test)]
    pub fn visit_topologies(
        &self,
        wanted: &BTreeSet<usize>,
        mut visit: impl FnMut(usize, Option<&AsmHistoricalTopology>),
    ) {
        let mut pending = wanted.clone();
        if let Some(order) = self.bound_chain_newest_first() {
            let validity = self.transition_validity(order);
            let newest = order.iter().position(|ordinal| wanted.contains(ordinal));
            let mut materialized = AsmHistoricalTopology::default();
            if let Some(slice) = newest.map(|newest| &order[newest..]) {
                replay_slice(
                    &self.states,
                    slice,
                    Some(validity),
                    &mut materialized,
                    true,
                    true,
                    |_, ordinal, topology| {
                        if pending.remove(&ordinal) {
                            visit(
                                ordinal,
                                Some(&*topology).filter(|topology| {
                                    self.admits(|| topology.has_retained_rows())
                                }),
                            );
                        }
                    },
                );
            }
        }
        for ordinal in pending {
            visit(ordinal, None);
        }
    }

    pub fn visit_face_carriers(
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
                    if !carriers.apply(transition) {
                        break;
                    }
                    if pending.remove(&ordinal) {
                        let in_scope = self.admits(|| retained.get(ordinal) == Some(&true));
                        visit(ordinal, in_scope.then_some(&carriers));
                    }
                }
            }
        }
        for ordinal in pending {
            visit(ordinal, None);
        }
    }

    pub fn identity_memberships<S1: std::hash::BuildHasher, S2: std::hash::BuildHasher>(
        &self,
        requested: &std::collections::HashSet<i64, S1>,
        entities: &std::collections::HashSet<i64, S2>,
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
        let Some(order) = self.bound_chain_newest_first() else {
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
        let mut available = 0_usize;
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
            let Some(next) = available.checked_add(1) else {
                break;
            };
            available = next;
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

    pub fn entity_versions(&self, state: &AsmDeltaState) -> Vec<AsmEntityVersion> {
        let Some(topology) = self.topology(state) else {
            return Vec::new();
        };
        let Some(order) = self.bound_chain_newest_first() else {
            return Vec::new();
        };
        let mut versions = FastMap::default();
        for &index in order.iter().rev() {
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

    pub fn materialized_state_count(&self) -> usize {
        let cache = self.state_cache();
        (0..cache.held.len())
            .filter(|&index| cache.failed[index] || cache.get(index).is_some())
            .count()
    }

    pub fn cache_record_archive(&self, archive: CachedRecordArchive) {
        drop(self.materialized.record_archive.set(Box::new(archive)));
    }

    pub fn cached_record_archive(&self) -> Option<&CachedRecordArchive> {
        self.materialized.record_archive.get().map(Box::as_ref)
    }

    pub fn compact_record_archive(&mut self) {
        if let Some(cached) = self.materialized.record_archive.take() {
            self.materialized.tail_records = Some(compact(&cached.archive));
        }
    }

    pub fn tail_records(&self) -> Option<&TailRecords> {
        self.materialized.tail_records.as_ref()
    }

    pub fn set_tail_records(&mut self, tail: TailRecords) {
        self.materialized.tail_records = Some(tail);
    }

    pub fn release_record_archive(&mut self) {
        self.materialized.record_archive = OnceLock::new();
        self.materialized.tail_records = None;
    }

    /// The native id of the first state, where the read bodies of that state
    /// show that it holds none.
    pub fn bodiless_start(&self) -> Option<&str> {
        let order = self.bound_chain_newest_first()?;
        let &first = order.last()?;
        let (validity, _) = self.validity_and_retained(order);
        let state = &self.states[first];
        let transition = state.transition.as_ref().filter(|_| validity[first])?;
        transition
            .topology
            .bodies
            .inserted
            .is_empty()
            .then_some(state.id.as_str())
    }

    pub fn body_states(&self) -> Vec<&str> {
        let Some(order) = self.bound_chain_newest_first() else {
            return Vec::new();
        };
        let (validity, _) = self.validity_and_retained(order);
        let mut bodies = HashSet::<i64, cadmpeg_ir::identity_hash::FastBuildHasher>::default();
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

    #[cfg(test)]
    pub fn release_topologies(&mut self) {
        self.materialized.states = Mutex::default();
    }

    pub fn invalidate_all_caches(&mut self) {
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

fn add_carrier_owner(owners: &mut FastMap<i64, CarrierOwners>, key: i64, owner: i64) -> bool {
    use std::collections::hash_map::Entry;
    match owners.entry(key) {
        Entry::Vacant(slot) => {
            slot.insert(CarrierOwners::One { owner, count: 1 });
        }
        Entry::Occupied(mut slot) => match slot.get_mut() {
            CarrierOwners::One { owner: cur, count } => {
                if *cur == owner {
                    let Some(next) = count.checked_add(1) else {
                        return false;
                    };
                    *count = next;
                } else {
                    *slot.get_mut() = CarrierOwners::Many(vec![(*cur, *count), (owner, 1)]);
                }
            }
            CarrierOwners::Many(list) => {
                if let Some((_, count)) = list.iter_mut().find(|(o, _)| *o == owner) {
                    let Some(next) = count.checked_add(1) else {
                        return false;
                    };
                    *count = next;
                } else {
                    list.push((owner, 1));
                }
            }
        },
    }
    true
}

fn remove_carrier_owner(owners: &mut FastMap<i64, CarrierOwners>, key: i64, owner: i64) -> bool {
    use std::collections::hash_map::Entry;
    let Entry::Occupied(mut slot) = owners.entry(key) else {
        return true;
    };
    let mut remove = false;
    let mut collapse = None;
    match slot.get_mut() {
        CarrierOwners::One { owner: cur, count } => {
            if *cur == owner {
                if *count <= 1 {
                    remove = true;
                } else {
                    let Some(next) = count.checked_sub(1) else {
                        return false;
                    };
                    *count = next;
                }
            }
        }
        CarrierOwners::Many(list) => {
            if let Some(pos) = list.iter().position(|(o, _)| *o == owner) {
                if list[pos].1 <= 1 {
                    list.swap_remove(pos);
                } else {
                    let Some(next) = list[pos].1.checked_sub(1) else {
                        return false;
                    };
                    list[pos].1 = next;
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
    true
}

#[derive(Default)]
pub struct FaceCarrierIndex {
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
    fn apply(&mut self, transition: &AsmHistoricalTransition) -> bool {
        let rows = &transition.rows;
        self.apply_face_surfaces(&rows.face_surfaces)
            && self.apply_face_loops(&rows.face_loops)
            && self.apply_loop_coedges(&rows.loop_coedges)
            && self.apply_coedge_pcurves(&rows.coedge_pcurves)
    }

    fn apply_face_surfaces(
        &mut self,
        delta: &AsmHistoricalRowDelta<AsmHistoricalCarrierBinding>,
    ) -> bool {
        if delta.is_empty() {
            return true;
        }
        for &face in &delta.removed {
            if let Some(old_surface) = self.face_to_surface.remove(&face) {
                if !remove_carrier_owner(&mut self.surface_faces, old_surface, face) {
                    return false;
                }
            }
        }
        for row in &delta.set {
            if let Some(old_surface) = self.face_to_surface.insert(row.entity, row.carrier) {
                if old_surface != row.carrier
                    && (!remove_carrier_owner(&mut self.surface_faces, old_surface, row.entity)
                        || !add_carrier_owner(&mut self.surface_faces, row.carrier, row.entity))
                {
                    return false;
                }
            } else if !add_carrier_owner(&mut self.surface_faces, row.carrier, row.entity) {
                return false;
            }
        }
        true
    }

    fn apply_relation_delta(
        forward: &mut FastMap<i64, Vec<i64>>,
        reverse: &mut FastMap<i64, CarrierOwners>,
        delta: &AsmHistoricalRowDelta<AsmHistoricalRelation>,
    ) -> bool {
        if delta.is_empty() {
            return true;
        }
        for &owner in &delta.removed {
            if let Some(old_members) = forward.remove(&owner) {
                for member in old_members {
                    if !remove_carrier_owner(reverse, member, owner) {
                        return false;
                    }
                }
            }
        }
        for row in &delta.set {
            if let Some(old_members) = forward.insert(row.owner_ref, row.member_refs.clone()) {
                for member in old_members {
                    if !remove_carrier_owner(reverse, member, row.owner_ref) {
                        return false;
                    }
                }
            }
            for &member in &row.member_refs {
                if !add_carrier_owner(reverse, member, row.owner_ref) {
                    return false;
                }
            }
        }
        true
    }

    fn apply_face_loops(&mut self, delta: &AsmHistoricalRowDelta<AsmHistoricalRelation>) -> bool {
        Self::apply_relation_delta(&mut self.face_to_loops, &mut self.loop_faces, delta)
    }

    fn apply_loop_coedges(&mut self, delta: &AsmHistoricalRowDelta<AsmHistoricalRelation>) -> bool {
        Self::apply_relation_delta(&mut self.loop_to_coedges, &mut self.coedge_loops, delta)
    }

    fn apply_coedge_pcurves(
        &mut self,
        delta: &AsmHistoricalRowDelta<AsmHistoricalOptionalCarrierBinding>,
    ) -> bool {
        if delta.is_empty() {
            return true;
        }
        for &coedge in &delta.removed {
            if let Some(old_pcurve) = self.coedge_to_pcurve.remove(&coedge) {
                if !remove_carrier_owner(&mut self.pcurve_coedges, old_pcurve, coedge) {
                    return false;
                }
            }
        }
        for row in &delta.set {
            if let Some(old_pcurve) = self.coedge_to_pcurve.remove(&row.entity) {
                if Some(old_pcurve) == row.carrier {
                    self.coedge_to_pcurve.insert(row.entity, old_pcurve);
                    continue;
                }
                if !remove_carrier_owner(&mut self.pcurve_coedges, old_pcurve, row.entity) {
                    return false;
                }
            }
            if let Some(pcurve) = row.carrier {
                self.coedge_to_pcurve.insert(row.entity, pcurve);
                if !add_carrier_owner(&mut self.pcurve_coedges, pcurve, row.entity) {
                    return false;
                }
            }
        }
        true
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

    pub fn face_of(&self, kind: AsmHistoricalEntityKind, entity_ref: i64) -> Option<i64> {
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
            let mut s = crate::history_records::test_support::linked_state(state_id, prev);
            let faces: Vec<i64> = (1..=state_id).collect();
            s.1 = Some(AsmHistoricalTopology {
                faces: faces.into(),
                ..Default::default()
            });
            states.push(s);
        }
        let history = crate::history_records::test_support::history(
            "f3d:history".into(),
            0,
            None,
            false,
            states,
        );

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
