// SPDX-License-Identifier: Apache-2.0
//! The stored states of one ASM history as topology records, for the design
//! states of a timeline (§5.4).
//!
//! The walk from the head undoes the changes of each `delta_state` in turn,
//! so each visit holds the record table of one stored state. A state's
//! records are those its table decodes to, as the model blob is decoded,
//! confined to the bodies of the current geometry, the bodies the head
//! does not hold that are no sketch region, the consumed bodies that the
//! timeline position of the state keeps, and, where the timeline gives
//! them an owner, the bodies of the head that no body-map pair names
//! (§5.5). A state whose table
//! takes the revision of a slot from the board of a later state that updates
//! that slot twice is not read. The history, its head, and each state are
//! decoded as tasks of the decode: one whose charges the decode's resource
//! limits left refuse is not read, and the decode goes on. The records of a
//! state are not output, so the decode gets their charges back. The design
//! states charge the differences between states that they keep.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, Rollback, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::unknown::UnknownRecord;

use cadmpeg_asm::brep::units::{
    ArenaOrigins, Decoded, Origins, Source, StreamUnits, TableDelta, TailSegment, NEW,
};
use cadmpeg_asm::brep::AsmBrep;

use crate::brep::Brep;
use crate::geometry_admission::{self, Note};
use cadmpeg_asm::history::content::{changes_attributes_only, payload};
use cadmpeg_asm::history::{DeltaStateView, EntityChange, EntityVersionWalker, SlotVersions};
use cadmpeg_asm::sab::Record;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};

use self::step::{HeadState, Refusals, RequestRole, WantRead};

mod engine;
pub(crate) mod patch;
pub(crate) mod reach_witness;
mod retention;
pub(crate) mod row_snapshot;
pub(crate) mod sketch_regions;
mod step;
pub(crate) mod subset_spring;
mod table;
#[cfg(test)]
mod tests;

// resource-cap: MAX_STATE_WORK = 4
pub(crate) const MAX_STATE_WORK: usize = 1 << 22;

// resource-cap: MAX_INFLIGHT_BYTES = N
pub(crate) const MAX_INFLIGHT_BYTES: u64 = 128 << 20;

pub(crate) const STATE_WORK_PER_BYTE: usize = 4;

pub(crate) struct StateReader {
    tolerances: Tolerances,
    pub(crate) work: WorkBudget,
}

pub(crate) fn task<T>(
    ctx: &DecodeContext<'_>,
    what: &str,
    work: impl FnOnce(&DecodeContext<'_>) -> Result<Result<T, String>, CodecError>,
) -> Result<Result<T, String>, CodecError> {
    let arena = DecodeArena::new();
    fitting(what, ctx.try_transaction(&arena, work))
}

fn fitting<T>(
    what: &str,
    outcome: Result<Result<T, String>, Rollback<CodecError>>,
) -> Result<Result<T, String>, CodecError> {
    match outcome {
        Ok(out) => Ok(out),
        Err(Rollback::Failed(error)) => Err(error),
        Err(Rollback::Unfit) => Ok(Err(format!(
            "{what} does not fit the decode's resource limits left"
        ))),
    }
}

fn transient<T>(
    ctx: &DecodeContext<'_>,
    work: impl FnOnce(&DecodeContext<'_>) -> Result<T, CodecError>,
) -> Result<T, Rollback<CodecError>> {
    let arena = DecodeArena::new();
    let returned: Result<std::convert::Infallible, _> =
        ctx.try_transaction(&arena, |attempt| Err(work(attempt)));
    match returned {
        Ok(never) => match never {},
        Err(Rollback::Failed(out)) => out.map_err(Rollback::Failed),
        Err(Rollback::Unfit) => Err(Rollback::Unfit),
    }
}

fn state_task(
    ctx: &DecodeContext<'_>,
    kept: usize,
    work: impl FnOnce(&DecodeContext<'_>) -> Result<Result<StateRecords, String>, CodecError>,
) -> Result<Result<StateRecords, String>, CodecError> {
    match fitting(RECORD_TABLE, transient(ctx, work))? {
        Ok(state) => Ok(fits_beside(ctx, kept, state.records.entity_count())?.map(|()| state)),
        Err(reason) => Ok(Err(reason)),
    }
}

fn state_task_snapshot(
    ctx: &DecodeContext<'_>,
    kept: usize,
    work: impl FnOnce(
        &DecodeContext<'_>,
    ) -> Result<Result<row_snapshot::RequestedSnapshot, String>, CodecError>,
) -> Result<Result<row_snapshot::RequestedSnapshot, String>, CodecError> {
    match fitting(RECORD_TABLE, transient(ctx, work))? {
        Ok(state) => Ok(fits_beside(ctx, kept, state.rows.logical_entity_count)?.map(|()| state)),
        Err(reason) => Ok(Err(reason)),
    }
}

fn fits_beside(
    ctx: &DecodeContext<'_>,
    kept: usize,
    count: usize,
) -> Result<Result<(), String>, CodecError> {
    if kept == 0 {
        return Ok(Ok(()));
    }
    fitting(
        RECORD_TABLE,
        transient(ctx, |attempt| {
            for records in [kept, count] {
                attempt.charge_entities(u64_from_index(records), "keep F3D stored states")?;
            }
            Ok(Ok(()))
        }),
    )
}

const RECORD_TABLE: &str = "its record table";

pub(crate) struct Blob<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) stream: &'a str,
    pub(crate) width: RefWidth,
    pub(crate) namespace: Option<&'a str>,
    pub(crate) history_boundary: usize,
}

pub(crate) const UNNUMBERED_HEAD: i64 = i64::MAX;

fn ordered_id(state_id: i64, previous_ref: Option<i64>, next_ref: Option<i64>) -> i64 {
    if state_id == 0 && previous_ref.is_none() && next_ref.is_some() {
        UNNUMBERED_HEAD
    } else {
        state_id
    }
}

pub(crate) fn stored_id(ordered: i64) -> i64 {
    if ordered == UNNUMBERED_HEAD {
        0
    } else {
        ordered
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Want {
    pub(crate) state: i64,
    pub(crate) consumed: BTreeSet<u64>,
}

fn wants_at(wanted: &BTreeSet<Want>, state: i64) -> impl Iterator<Item = &Want> {
    wanted
        .range(
            Want {
                state,
                consumed: BTreeSet::new(),
            }..,
        )
        .take_while(move |want| want.state == state)
}

enum UnboundHistory<'b> {
    Pooled(super::archive_pool::PooledArchiveLease<'b>),
    Fallback(
        Vec<DeltaStateView<'static>>,
        cadmpeg_f3d_native::history_records::CachedRecordArchive,
    ),
}

fn state_views_from_raw(
    archive: &cadmpeg_asm::history::RawSabArchive,
) -> Vec<DeltaStateView<'static>> {
    (0..archive.state_count())
        .filter_map(|ordinal| {
            let header = archive.state_header(ordinal)?;
            Some(DeltaStateView {
                state_id: header.state_id,
                node_index: header.node_index,
                previous_ref: header.previous_ref(),
                next_ref: header.next_ref(),
                changes: archive.state_changes(ordinal).to_vec(),
                records: Vec::new(),
            })
        })
        .collect()
}

/// Acquire a pooled [`cadmpeg_asm::history::RawSabArchive`] and replay its
/// [`cadmpeg_core::decode::DecodeTrace`] in `O(1)` inside `task(...)` when
/// `!unbound_parse_trace.is_refused()`; on trace rejection or failed build,
/// re-execute the original bounded framing admission inside the real `task(...)`
/// transaction so resource limits and refusal messages remain exact.
fn acquire_unbound_history<'b>(
    ctx: &DecodeContext<'_>,
    blob: &Blob<'b>,
    max_workers: usize,
) -> Result<Result<UnboundHistory<'b>, String>, CodecError> {
    let (pool, scope) = match super::archive_pool::active_pool() {
        Some((pool, scope)) => (pool, scope),
        None => (
            std::sync::Arc::new(super::archive_pool::HistoryArchivePool::new()),
            String::new(),
        ),
    };
    let identity = super::archive_pool::ArchiveIdentity {
        raw: super::archive_pool::RawBufferKey::new(scope, blob.stream),
        width: blob.width,
        history_boundary: blob.history_boundary,
    };
    let pooled = match pool.get_or_build(
        ctx,
        &identity,
        blob.bytes,
        cadmpeg_asm::history::ExecutionAuthority::GlobalCoordinator,
    )? {
        super::archive_pool::PooledArchiveOutcome::Built(lease)
            if !lease.archive().unbound_parse_trace().is_refused() =>
        {
            Some(lease)
        }
        _ => None,
    };
    let mut pooled = pooled;
    task(ctx, "the history and its record archive", |tx| {
        if let Some(lease) = pooled.take() {
            if tx.accept_trace(lease.archive().unbound_parse_trace()) {
                return Ok(Ok(UnboundHistory::Pooled(lease)));
            }
        }
        Ok(super::decode_unbound(
            tx,
            blob.bytes,
            blob.stream,
            blob.width,
            blob.history_boundary,
            max_workers,
        )?
        .map(|(states, cached)| UnboundHistory::Fallback(states, cached))
        .ok_or_else(|| "the history or its record archive does not decode".to_owned()))
    })
}

pub(crate) fn same_geometry_since(
    ctx: &DecodeContext<'_>,
    blob: &Blob<'_>,
    state: i64,
) -> Result<bool, CodecError> {
    compared_since(
        ctx,
        blob,
        state,
        false,
        |lease, before, after| {
            let key_of = |rev: Option<i64>| rev.and_then(|r| lease.archive().record_key(r));
            let (bk, ak) = (key_of(before), key_of(after));
            bk.is_some() == before.is_some()
                && ak.is_some() == after.is_some()
                && super::binding::transition_geometry::changes_attributes_only_lease(lease, bk, ak)
        },
        |before, after| {
            before.1.is_some() == before.0.is_some()
                && after.1.is_some() == after.0.is_some()
                && changes_attributes_only(before.1, after.1)
        },
    )
}

pub(crate) fn same_records_since(
    ctx: &DecodeContext<'_>,
    blob: &Blob<'_>,
    state: i64,
) -> Result<bool, CodecError> {
    compared_since(
        ctx,
        blob,
        state,
        true,
        |lease, before, after| {
            let key_of = |rev: Option<i64>| rev.and_then(|r| lease.archive().record_key(r));
            matches!(
                (key_of(before), key_of(after)),
                (Some(before), Some(after))
                    if super::binding::transition_geometry::same_payload_lease(lease, before, after)
            )
        },
        |before, after| {
            matches!(
                (before.1, after.1),
                (Some(before), Some(after))
                    if before.name == after.name && payload(before) == payload(after)
            )
        },
    )
}

type Held<'r> = (Option<i64>, Option<&'r Record>);

fn compared_since(
    ctx: &DecodeContext<'_>,
    blob: &Blob<'_>,
    state: i64,
    each: bool,
    same_lease: impl Fn(&cadmpeg_asm::history::ArchiveLease<'_>, Option<i64>, Option<i64>) -> bool,
    same_legacy: impl Fn(Held<'_>, Held<'_>) -> bool,
) -> Result<bool, CodecError> {
    let unbound = acquire_unbound_history(ctx, blob, cadmpeg_core::parallelism())?;
    let Ok(unbound) = unbound else {
        return Ok(false);
    };
    match unbound {
        UnboundHistory::Pooled(pooled) => {
            let archive = pooled.archive();
            let Ok(active_count) = i64::try_from(archive.active_count()) else {
                return Ok(false);
            };
            let archived_ids: Vec<i64> = archive.archived_ids().collect();
            let states = state_views_from_raw(archive);
            let lease = pooled.lease()?;
            let mut walker = EntityVersionWalker::new(&states, active_count, &archived_ids);
            let mut head = FastMap::<i64, Option<i64>>::default();
            let mut changed = FastSet::default();
            while let Some(index) = walker.next_step() {
                let versions = walker.versions();
                let reached = states[index].state_id == state;
                if reached || each {
                    let kept = |slot: &i64| {
                        let head = head.get(slot).copied().flatten();
                        same_lease(&lease, versions.get(*slot), head)
                    };
                    let equal = if each {
                        changed.iter().all(kept)
                    } else {
                        head.keys().all(kept)
                    };
                    if reached || !equal {
                        return Ok(equal);
                    }
                }
                changed.clear();
                for change in &states[index].changes {
                    if let Some(slot) = change.new_ref().or_else(|| change.old_ref()) {
                        if !changed.insert(slot) {
                            return Ok(false);
                        }
                        head.entry(slot).or_insert_with(|| versions.get(slot));
                    }
                }
            }
            Ok(false)
        }
        UnboundHistory::Fallback(states, cached) => {
            let archive = &cached.archive;
            let mut walker =
                EntityVersionWalker::new(&states, cached.active_count, &cached.archived_ids);
            let mut head = FastMap::<i64, Option<i64>>::default();
            let mut changed = FastSet::default();
            while let Some(index) = walker.next_step() {
                let versions = walker.versions();
                let reached = states[index].state_id == state;
                if reached || each {
                    let held = |revision: Option<i64>| {
                        (revision, revision.and_then(|found| archive.get(found)))
                    };
                    let kept = |slot: &i64| {
                        let head = head.get(slot).copied().flatten();
                        same_legacy(held(versions.get(*slot)), held(head))
                    };
                    let equal = if each {
                        changed.iter().all(kept)
                    } else {
                        head.keys().all(kept)
                    };
                    if reached || !equal {
                        return Ok(equal);
                    }
                }
                changed.clear();
                for change in &states[index].changes {
                    if let Some(slot) = change.new_ref().or_else(|| change.old_ref()) {
                        if !changed.insert(slot) {
                            return Ok(false);
                        }
                        head.entry(slot).or_insert_with(|| versions.get(slot));
                    }
                }
            }
            Ok(false)
        }
    }
}

#[cfg_attr(test, derive(Debug))]
pub(crate) struct StateRecords {
    pub(crate) records: Topology,
    pub(crate) projected_ends: usize,
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) notes: Vec<Note>,
    pub(crate) helix_axes_assumed: usize,
    pub(crate) sequence: u64,
    pub(crate) dirty: Option<patch::Dirty>,
    pub(crate) prior: Option<Topology>,
}

#[cfg(test)]
impl StateRecords {
    fn stated(self) -> (Topology, Vec<UnknownRecord>, Vec<Note>) {
        (self.records, self.unknowns, self.notes)
    }
}

pub(crate) struct Read {
    pub(crate) head: i64,
    pub(crate) head_consumed: BTreeMap<u64, BodyId>,
    pub(crate) head_unnamed: BTreeSet<BodyId>,
    pub(crate) head_working: BTreeSet<BodyId>,
    pub(crate) head_key_lost: BTreeSet<BodyId>,
    pub(crate) head_unread: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Revisions(std::sync::Arc<[(i64, i64)]>);

#[derive(Default, Clone)]
pub(crate) struct Slots(FastSet<i64>);

impl Revisions {
    /// Build revisions from a [`SlotVersions`] map without sorting when no
    /// overflow entries are present.
    pub(crate) fn from_slot_versions(versions: &SlotVersions) -> Self {
        if !versions.has_overflow() {
            let pairs: Vec<(i64, i64)> = versions.iter().collect();
            return Self(std::sync::Arc::from(pairs));
        }
        versions.iter().collect()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    #[cfg(test)]
    pub(crate) fn changes(&self, before: Option<&Self>, head: Option<&Self>) -> (Slots, Slots) {
        #[inline]
        fn cursor_matches(slice: &[(i64, i64)], cursor: &mut usize, slot: i64, rev: i64) -> bool {
            while *cursor < slice.len() && slice[*cursor].0 < slot {
                *cursor += 1;
            }
            if *cursor < slice.len() && slice[*cursor].0 == slot {
                let matches = slice[*cursor].1 == rev;
                *cursor += 1;
                matches
            } else {
                false
            }
        }

        let before_slice = before.map_or(&[][..], |t| &t.0);
        let head_slice = head.map_or(&[][..], |t| &t.0);
        let (mut changed, mut historical) = (Slots::default(), Slots::default());
        let (mut jb, mut jh) = (0_usize, 0_usize);
        for &(slot, revision) in &*self.0 {
            if !cursor_matches(before_slice, &mut jb, slot, revision) {
                changed.0.insert(slot);
            }
            if !cursor_matches(head_slice, &mut jh, slot, revision) {
                historical.0.insert(slot);
            }
        }
        (changed, historical)
    }
}

impl FromIterator<(i64, i64)> for Revisions {
    fn from_iter<I: IntoIterator<Item = (i64, i64)>>(revisions: I) -> Self {
        let mut pairs: Vec<(i64, i64)> = revisions.into_iter().collect();
        if !pairs.windows(2).all(|w| w[0].0 < w[1].0) {
            pairs.sort_by_key(|&(slot, _)| slot);
            let mut write = 0_usize;
            for read in 0..pairs.len() {
                let pair = pairs[read];
                if write > 0 && pairs[write - 1].0 == pair.0 {
                    pairs[write - 1] = pair;
                } else {
                    pairs[write] = pair;
                    write += 1;
                }
            }
            pairs.truncate(write);
        }
        Self(std::sync::Arc::from(pairs))
    }
}

impl Slots {
    pub(crate) fn insert(&mut self, slot: i64) {
        self.0.insert(slot);
    }

    pub(crate) fn contains(&self, slot: i64) -> bool {
        self.0.contains(&slot)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = i64> + '_ {
        self.0.iter().copied()
    }
}

pub(crate) struct CompactStep {
    pub(crate) outcome: Result<Box<dyn std::any::Any + Send>, String>,
    pub(crate) records: Option<Box<StateRecords>>,
    pub(crate) count: usize,
}

pub(crate) enum StepRevisions {
    Delta,
}

pub(crate) trait StepCompactor: Sync {
    fn can_compact(&self, prev: &Want, curr: &Want) -> bool;

    /// Whether the worker must retain full `StateRecords` for `want` even when
    /// it is compacted (for example when a later target reuses `want`).
    fn must_keep_records(&self, _want: &Want) -> bool {
        false
    }

    /// Whether the sink is guaranteed to retain `prev` as a base for a
    /// [`StateDeltaPatch`] applied to a subsequent item.
    fn can_delta_base(&self, _prev: &Want) -> bool {
        false
    }

    fn compact_step(
        &self,
        restored_prev: Option<&StateRecords>,
        prev_sequence: u64,
        curr: &mut StateRecords,
        revisions: StepRevisions,
    ) -> CompactStep;
}

pub(crate) trait Sink {
    /// Whether this sink consumes persistent [`row_snapshot::RowSnapshot`] and
    /// [`row_snapshot::SlotRevisionTree`] natively (enabling the zero-`Topology`
    /// hot path and subphase-barriered wave execution).
    fn supports_row_snapshots(&self) -> bool {
        false
    }
    fn revisions(&mut self, _state: i64, _revisions: Revisions) {}
    /// Records the first-seen persistent [`row_snapshot::SlotRevisionTree`] for `state`.
    fn revisions_tree(&mut self, state: i64, tree: row_snapshot::SlotRevisionTree) {
        self.revisions(state, tree.to_revisions());
    }
    /// Whether the sink accepts [`Self::state_with_delta`] for `want` (instead
    /// of needing [`Self::revisions`] before [`Self::state`]).
    fn accepts_delta(&self, _want: &Want) -> bool {
        false
    }
    /// Whether the sink also requires full [`Revisions`] for `want` to be
    /// saved for a subsequent non-delta target.
    fn must_save_revisions(&self, _want: &Want) -> bool {
        true
    }
    /// The state whose records the next step of the sink leaves, where that
    /// is a stored state.
    fn stands_at(&self) -> Option<i64> {
        None
    }
    /// Takes the wanted state `want` together with the exact slot-revision
    /// delta from the state [`Self::stands_at`].
    fn state_with_delta(
        &mut self,
        want: &Want,
        records: Result<StateRecords, String>,
        _changed: &Slots,
        after: &cadmpeg_asm::history::SlotVersions,
        _active_count: i64,
    ) {
        self.revisions(want.state, Revisions::from_slot_versions(after));
        self.state(want, records);
    }
    /// Takes the wanted state `want` as a [`row_snapshot::RequestedSnapshot`]
    /// together with the exact slot-revision delta from [`Self::stands_at`].
    fn state_snapshot_with_delta(
        &mut self,
        want: &Want,
        snapshot: Result<row_snapshot::RequestedSnapshot, String>,
        changed: &Slots,
        _tree: row_snapshot::SlotRevisionTree,
        after: &cadmpeg_asm::history::SlotVersions,
        active_count: i64,
    ) {
        self.state_with_delta(
            want,
            snapshot.map(|snap| snap.to_state_records()),
            changed,
            after,
            active_count,
        );
    }
    /// Takes the records of the head that the current bodies reach, and
    /// their sequence number.
    fn head(&mut self, records: Topology, sequence: u64);
    /// Takes the full state records of the head so the sink may release them
    /// for the first step.
    fn head_records(&mut self, records: StateRecords) {
        self.head(records.records, records.sequence);
    }
    /// Takes the initial Head as a persistent [`row_snapshot::InitialHeadSnapshot`].
    fn head_snapshot(&mut self, snapshot: row_snapshot::InitialHeadSnapshot) {
        self.head_records(snapshot.rows.to_state_records(snapshot.sequence));
    }
    /// Takes the wanted state `want`, or why it is not read.
    fn state(&mut self, want: &Want, records: Result<StateRecords, String>);
    /// Takes the wanted state `want` as a persistent [`row_snapshot::RequestedSnapshot`].
    fn state_snapshot(
        &mut self,
        want: &Want,
        snapshot: Result<row_snapshot::RequestedSnapshot, String>,
    ) {
        self.state(want, snapshot.map(|snap| snap.to_state_records()));
    }
    /// The records of the last state that the sink took, where the sink
    /// needs no more of them than what the records of `want`, the state
    /// read next, do not take.
    fn release(&mut self, _want: &Want) -> Option<StateRecords> {
        None
    }
    /// Releases the last [`row_snapshot::RequestedSnapshot`] for `want` without
    /// materializing a dense [`Topology`].
    fn release_snapshot(&mut self, want: &Want) -> Option<row_snapshot::RequestedSnapshot> {
        self.release(want)
            .map(|rec| row_snapshot::RequestedSnapshot::from_state_records(&rec))
    }
    /// The number of records of the states that the sink keeps for later
    /// steps.
    fn kept(&self) -> usize {
        0
    }
    /// Takes back the records that [`Sink::release`] gave, where the
    /// records of the state read next do not take them.
    fn restore(&mut self, _records: StateRecords) {}
    /// Restores a released [`row_snapshot::RequestedSnapshot`].
    fn restore_snapshot(&mut self, snapshot: row_snapshot::RequestedSnapshot) {
        self.restore(snapshot.to_state_records());
    }
    /// The sink uses no state after the head that it has not taken.
    fn done(&self) -> bool {
        false
    }
    /// Whether this sink supports receiving non-compacted states as
    /// order-preserving [`StateDeltaPatch`] diffs against the immediately
    /// preceding state in the segment.
    fn supports_delta_patch(&self) -> bool {
        false
    }
    /// Borrows the records of `prev_want` if this sink currently holds them as
    /// its `previous` state (safe to pair with [`Self::release`]).
    fn peek_previous(&self, _prev_want: &Want) -> Option<&StateRecords> {
        None
    }
    /// Borrows the records of `prev_want` if this sink holds them buffered
    /// out of order (must NOT call [`Self::release`] for this base).
    fn peek_buffered(&self, _prev_want: &Want) -> Option<&StateRecords> {
        None
    }
    /// Whether this sink supports worker-local compact delta emission.
    fn supports_compaction(&self) -> bool {
        false
    }
    /// Optional compactor for computing consecutive state deltas inside
    /// parallel segment workers.
    fn step_compactor<'a>(
        &'a self,
        _walk_wants: &[&'a Want],
    ) -> Option<Box<dyn StepCompactor + 'a>> {
        None
    }
    /// Like [`Self::step_compactor`], also supplying the previous wave's final
    /// want so Wave 1+ segment entry can compact across wave boundaries.
    fn step_compactor_after<'a>(
        &'a self,
        walk_wants: &[&'a Want],
        _prev_wave_want: Option<&'a Want>,
    ) -> Option<Box<dyn StepCompactor + 'a>> {
        self.step_compactor(walk_wants)
    }
    /// Commits a pre-computed compact step produced by [`Self::step_compactor`].
    /// The step into `want` must be the sink's next one: the sink takes any
    /// other `want` as a state that is not read.
    fn commit_compact_step(&mut self, _want: &Want, _step: CompactStep) {}
}

pub(crate) struct HeadBodies<'a> {
    pub(crate) prefix: &'a str,
    pub(crate) current: &'a BTreeSet<BodyId>,
    pub(crate) keys: &'a BTreeSet<u64>,
    pub(crate) unnamed: bool,
    pub(crate) unconsumed: &'a BTreeSet<u64>,
    pub(crate) ordinal_keys: bool,
    pub(crate) null_keys: bool,
}

impl HeadBodies<'_> {
    pub(crate) fn projected(&self) -> bool {
        self.unnamed || !self.unconsumed.is_empty()
    }

    pub(crate) fn key_bodies<'b>(
        &self,
        body_keys: &'b [cadmpeg_asm::brep::records::BodyNativeKey],
    ) -> Result<BTreeMap<u64, &'b BodyId>, String> {
        let mut bodies = BTreeMap::new();
        let mut candidates = BTreeMap::<_, Vec<_>>::new();
        for body in body_keys {
            let ordinal = u64::from(body.body_ordinal);
            candidates.entry(ordinal).or_default().push(body);
            if let Some(native) = body
                .asm_body_key
                .filter(|&native| !self.ordinal_keys && native != ordinal)
            {
                candidates.entry(native).or_default().push(body);
            }
        }
        for key in self.keys {
            let Some(matches) = candidates.get(key) else {
                continue;
            };
            match crate::brep::resolve_map_selector(
                matches.iter().copied(),
                *key,
                self.ordinal_keys,
            ) {
                Ok(Some(body)) => {
                    bodies.insert(*key, body);
                }
                Ok(None) => {}
                Err(error) => return Err(format!("its head does not select key {key}: {error}")),
            }
        }
        Ok(bodies)
    }
}

impl StateReader {
    pub(crate) fn new(tolerances: Tolerances, work: usize) -> Self {
        Self {
            tolerances,
            work: WorkBudget::new(work),
        }
    }

    pub(crate) fn with_budget(tolerances: Tolerances, work: WorkBudget) -> Self {
        Self { tolerances, work }
    }

    #[cfg(test)]
    pub(crate) fn read(
        &self,
        ctx: &DecodeContext<'_>,
        blob: &Blob<'_>,
        held: &HeadBodies<'_>,
        wanted: &BTreeSet<Want>,
        sink: &mut dyn Sink,
    ) -> Result<Result<Read, String>, CodecError> {
        self.read_with_workers(ctx, blob, held, wanted, sink, cadmpeg_core::parallelism())
    }

    pub(crate) fn read_with_workers(
        &self,
        ctx: &DecodeContext<'_>,
        blob: &Blob<'_>,
        held: &HeadBodies<'_>,
        wanted: &BTreeSet<Want>,
        sink: &mut dyn Sink,
        max_workers: usize,
    ) -> Result<Result<Read, String>, CodecError> {
        let prefix = held.prefix;
        let Some(header) = cadmpeg_asm::asm_header::parse(blob.bytes) else {
            return Ok(Err("the blob has no ASM header".to_owned()));
        };
        let unbound = acquire_unbound_history(ctx, blob, max_workers)?;
        let unbound = match unbound {
            Ok(unbound) => unbound,
            Err(reason) => return Ok(Err(reason)),
        };
        let pooled_guard;
        let fallback_guard;
        let subtypes_owned;
        let archived_ids_owned;
        let (mut states, active_count, archived_ids, subtypes, archive) = match unbound {
            UnboundHistory::Pooled(pooled) => {
                pooled_guard = pooled;
                let raw = pooled_guard.archive();
                let Ok(active_count) = i64::try_from(raw.active_count()) else {
                    return Ok(Err("active revision count exceeds i64".to_owned()));
                };
                archived_ids_owned = raw.archived_ids().collect::<Vec<i64>>();
                let lease = pooled_guard.lease()?;
                let Ok(subtypes) = super::archive_pool::subtype_table_from_lease(
                    &lease,
                    pooled_guard.ledger(),
                    cadmpeg_asm::history::ExecutionAuthority::GlobalCoordinator,
                ) else {
                    return Ok(Err(
                        "the history or its record archive does not decode".to_owned()
                    ));
                };
                subtypes_owned = subtypes;
                (
                    state_views_from_raw(raw),
                    active_count,
                    archived_ids_owned.as_slice(),
                    &subtypes_owned,
                    table::StateArchive::Lease {
                        lease,
                        ledger: pooled_guard.ledger(),
                        authority: cadmpeg_asm::history::ExecutionAuthority::GlobalCoordinator,
                    },
                )
            }
            UnboundHistory::Fallback(states, cached) => {
                fallback_guard = cached;
                (
                    states,
                    fallback_guard.active_count,
                    fallback_guard.archived_ids.as_slice(),
                    &fallback_guard.subtypes,
                    table::StateArchive::Legacy(&fallback_guard.archive),
                )
            }
        };
        for state in &mut states {
            state.state_id = ordered_id(state.state_id, state.previous_ref, state.next_ref);
        }
        let (wave_width, min_parallel_wants) =
            parallel_wave_plan(active_count, max_workers, sink.supports_compaction());
        let wave_override = WaveOverride::from_env();
        let run_parallel =
            wave_width > 1 && min_parallel_wants.is_some_and(|min| wanted.len() >= min);
        let factory = DecoderFactory {
            blob,
            prefix,
            header: &header.metadata,
            subtypes,
            archive,
            tolerances: &self.tolerances,
            frozen_carriers: None,
        };
        if run_parallel {
            if sink.supports_row_snapshots() || !sink.supports_delta_patch() {
                return self.read_wave_incremental(
                    ctx,
                    ParallelInput {
                        states: &states,
                        active_count,
                        archived_ids,
                        factory,
                    },
                    (held, wanted),
                    sink,
                    wave_width,
                    wave_override,
                );
            }
            return self.read_parallel(
                ctx,
                ParallelInput {
                    states: &states,
                    active_count,
                    archived_ids,
                    factory,
                },
                (held, wanted),
                sink,
                wave_width,
            );
        }
        let decoder = factory.make(&self.work, 0, max_workers);
        let archive_key = match archive {
            table::StateArchive::Lease { lease, .. } => Some(lease.archive().key()),
            table::StateArchive::Legacy(_) => None,
        };
        let ledger = match archive {
            table::StateArchive::Lease { ledger, .. } => Some(ledger),
            table::StateArchive::Legacy(_) => None,
        };
        let wanted_states: FastSet<i64> = wanted.iter().map(|want| want.state).collect();
        let mut state_want_counts: FastMap<i64, usize> = FastMap::default();
        for want in wanted {
            *state_want_counts.entry(want.state).or_default() += 1;
        }
        let mut revisions = FastSet::default();
        let mut rev_tree: Option<row_snapshot::SlotRevisionTree> = None;
        let mut before_revs: FastMap<i64, Option<i64>> = FastMap::default();
        let mut anchor = None::<i64>;
        let mut head = None::<Result<HeadState<'_>, String>>;
        let mut refusals = Refusals::default();
        let mut undone = None::<usize>;
        let mut ambiguous = Ambiguous::default();
        let mut walker = EntityVersionWalker::new(&states, active_count, archived_ids);
        loop {
            if anchor.is_some() {
                if let Some(later) = undone {
                    let prev_versions = walker.versions();
                    for change in &states[later].changes {
                        if let Some(slot) = change.new_ref().or_else(|| change.old_ref()) {
                            before_revs
                                .entry(slot)
                                .or_insert_with(|| prev_versions.get(slot));
                        }
                    }
                }
            }
            let Some(index) = walker.next_step() else {
                break;
            };
            if matches!(head, Some(Err(_))) || (head.is_some() && sink.done()) {
                break;
            }
            let versions = walker.versions();
            if let Some(later) = undone.replace(index) {
                ambiguous.undo(&states[later]);
                decoder.undo_state(&states[later]);
                if let Some(tree) = rev_tree.as_mut() {
                    tree.apply_undo(&states[later], versions, ledger);
                }
            }
            let state_id = states[index].state_id;
            let state_wants: Vec<&Want> = wants_at(wanted, state_id).collect();
            let hands_over = head.is_none() || !state_wants.is_empty();
            let single_delta_want = if head.is_some()
                && refusals.stopped.is_none()
                && anchor.is_some()
                && !revisions.contains(&state_id)
                && state_want_counts.get(&state_id).copied().unwrap_or(0) == 1
                && state_wants.len() == 1
            {
                let only = state_wants[0];
                let at_head = held.projected()
                    && head
                        .as_ref()
                        .and_then(|res| res.as_ref().ok())
                        .is_some_and(|head| state_id == head.id);
                (!at_head && sink.accepts_delta(only)).then_some(only)
            } else {
                None
            };
            let ensure_tree = |rev_tree: &mut Option<row_snapshot::SlotRevisionTree>| {
                rev_tree
                    .get_or_insert_with(|| {
                        row_snapshot::SlotRevisionTree::from_slot_versions(
                            versions,
                            archive_key,
                            ledger,
                        )
                    })
                    .clone()
            };
            let mut delta_changed: Option<Slots> = None;
            if let Some(only) = single_delta_want {
                if sink.must_save_revisions(only) {
                    revisions.insert(state_id);
                    sink.revisions_tree(state_id, ensure_tree(&mut rev_tree));
                }
                let mut changed = Slots::default();
                for (&slot, &before_rev) in &before_revs {
                    if let Some(after_rev) = versions.get(slot) {
                        if Some(after_rev) != before_rev {
                            changed.insert(slot);
                        }
                    }
                }
                delta_changed = Some(changed);
            } else if refusals.stopped.is_none()
                && (head.is_none() || wanted_states.contains(&state_id))
                && !revisions.contains(&state_id)
            {
                revisions.insert(state_id);
                sink.revisions_tree(state_id, ensure_tree(&mut rev_tree));
            }
            if head.is_none() {
                head = Some(decoder.read_head(ctx, sink, &states, (state_id, versions), held)?);
                decoder.carriers.clear();
            }
            let Some(Ok(head)) = &head else {
                continue;
            };
            for read in head.wants(wanted, state_id) {
                let at = (StepVersions::Live(versions), &ambiguous);
                let records = decoder.step(ctx, sink, (head, at, read), &mut refusals, None)?;
                if let Some(changed) = delta_changed.take() {
                    let tree = ensure_tree(&mut rev_tree);
                    sink.state_snapshot_with_delta(
                        read.want,
                        records,
                        &changed,
                        tree,
                        versions,
                        active_count,
                    );
                } else {
                    sink.state_snapshot(read.want, records);
                }
            }
            if hands_over {
                let walked = Some(state_id);
                let stands_at = sink.stands_at();
                if stands_at == walked {
                    before_revs.clear();
                    anchor = walked;
                } else if stands_at != anchor {
                    before_revs.clear();
                    anchor = None;
                }
            }
        }
        if !walker.finish() {
            return Ok(Err("the walk of its states is incomplete".to_owned()));
        }
        match head {
            Some(Ok(head)) => Ok(Ok(head.into_read(refusals))),
            Some(Err(reason)) => Ok(Err(reason)),
            None => Ok(Err("the history stores no state".to_owned())),
        }
    }

    /// Subphase-barriered incremental wave execution over `&F3dEngineSnapshot`
    /// using [`cadmpeg_asm::brep::incremental::AsmIncrementalEngine::apply_wave`].
    ///
    /// Plans up to `M` physical walker states bounded by [`MAX_INFLIGHT_BYTES`]
    /// via `MemoryLedger` reservations, stops waves BEFORE any `DecodeWhole` or
    /// oversized step, checks `sink.done()` ONCE at each physical-state
    /// boundary, and commits all content-ordered wants of each physical state
    /// in order.
    fn read_wave_incremental(
        &self,
        ctx: &DecodeContext<'_>,
        input: ParallelInput<'_, '_>,
        (held, wanted): (&HeadBodies<'_>, &BTreeSet<Want>),
        sink: &mut dyn Sink,
        wave_width: usize,
        wave_override: WaveOverride,
    ) -> Result<Result<Read, String>, CodecError> {
        struct PlannedPhysicalState {
            state_id: i64,
            active_slot_count: usize,
            delta_slots: Vec<i64>,
            delta_changes: Vec<cadmpeg_asm::brep::incremental::AsmSlotChange>,
            rev_tree: row_snapshot::SlotRevisionTree,
            ambiguous: Ambiguous,
            save_revs: bool,
            wants: Vec<Want>,
            roles: Vec<RequestRole>,
        }

        let ParallelInput {
            states,
            active_count,
            archived_ids,
            factory,
        } = input;
        let archive_key = match factory.archive {
            table::StateArchive::Lease { lease, .. } => Some(lease.archive().key()),
            table::StateArchive::Legacy(_) => None,
        };
        let owned_ledger = cadmpeg_asm::history::MemoryLedger::with_budget(MAX_INFLIGHT_BYTES);
        let ledger = match factory.archive {
            table::StateArchive::Lease { ledger, .. } => ledger,
            table::StateArchive::Legacy(_) => &owned_ledger,
        };

        let decoder = factory.make(&self.work, 0, wave_width.max(1));
        let wanted_states: FastSet<i64> = wanted.iter().map(|want| want.state).collect();
        let mut revisions = FastSet::default();
        let mut rev_tree: Option<row_snapshot::SlotRevisionTree> = None;
        let mut head = None::<Result<HeadState<'_>, String>>;
        let mut refusals = Refusals::default();
        let mut undone = None::<usize>;
        let mut ambiguous = Ambiguous::default();
        let mut walker = EntityVersionWalker::new(states, active_count, archived_ids);

        // Step 0: Decode initial Head state (seeds `F3dEngineSnapshot`).
        if let Some(index) = walker.next_step() {
            let versions = walker.versions();
            undone = Some(index);
            let state_id = states[index].state_id;
            let tree = row_snapshot::SlotRevisionTree::from_slot_versions(
                versions,
                archive_key,
                Some(ledger),
            );
            revisions.insert(state_id);
            sink.revisions_tree(state_id, tree.clone());
            rev_tree = Some(tree);
            let read = decoder.read_head(ctx, sink, states, (state_id, versions), held)?;
            decoder.carriers.clear();
            if let Ok(head_state) = &read {
                for want_read in head_state.wants(wanted, state_id) {
                    let at = (StepVersions::Live(versions), &ambiguous);
                    let records = decoder.step(
                        ctx,
                        sink,
                        (head_state, at, want_read),
                        &mut refusals,
                        None,
                    )?;
                    sink.state_snapshot(want_read.want, records);
                }
            }
            head = Some(read);
        }

        let head = match head {
            Some(Ok(head)) => head,
            read => {
                if !walker.finish() {
                    return Ok(Err("the walk of its states is incomplete".to_owned()));
                }
                return Ok(Err(match read {
                    Some(Err(reason)) => reason,
                    _ => "the history stores no state".to_owned(),
                }));
            }
        };

        let max_wave_len = wave_override
            .len
            .unwrap_or_else(|| wave_width.checked_mul(2).map_or(16, |n| n.clamp(2, 16)));
        let max_dirty_slots_for_wave = usize::try_from(active_count).ok().map(|n| (n / 4).max(64));
        let mut walker_exhausted = false;
        let mut accumulated_delta_slots: Vec<i64> = Vec::new();
        let mut wave_refusals_stopped = refusals.stopped.is_some();

        while !walker_exhausted && !sink.done() {
            let mut planned: Vec<PlannedPhysicalState> = Vec::with_capacity(max_wave_len);
            let mut wave_reservations = Vec::new();
            let mut wave_inflight_bytes = 0_u64;
            let mut wave_batch_len = 0_usize;
            let wave_eligible = {
                let eng = decoder.engine.borrow();
                eng.is_initialized() && eng.has_no_unapplied()
            } && !wave_refusals_stopped
                && !engine::env_shadow_oracle_enabled();

            while planned.len() < max_wave_len {
                let Some(index) = walker.next_step() else {
                    walker_exhausted = true;
                    break;
                };
                let versions = walker.versions();
                if let Some(later) = undone.replace(index) {
                    ambiguous.undo(&states[later]);
                    for change in &states[later].changes {
                        if let Some(slot) = change.new_ref().or_else(|| change.old_ref()) {
                            accumulated_delta_slots.push(slot);
                        }
                    }
                    if let Some(tree) = rev_tree.as_mut() {
                        tree.apply_undo(&states[later], versions, Some(ledger));
                    }
                }
                let state_id = states[index].state_id;
                let state_wants: Vec<WantRead<'_>> = head.wants(wanted, state_id).collect();
                if state_wants.is_empty() {
                    continue;
                }

                let mut delta_slots = std::mem::take(&mut accumulated_delta_slots);
                delta_slots.sort_unstable();
                delta_slots.dedup();
                let tree = rev_tree
                    .get_or_insert_with(|| {
                        row_snapshot::SlotRevisionTree::from_slot_versions(
                            versions,
                            archive_key,
                            Some(ledger),
                        )
                    })
                    .clone();
                let tree_overhead = tree.reserved_bytes() / 64;
                let est_step_bytes = u64_from_index(delta_slots.len())
                    .checked_mul(512)
                    .and_then(|b| b.checked_add(tree_overhead))
                    .map(|b| b.max(64 << 10));
                let step_oversized = max_dirty_slots_for_wave
                    .is_some_and(|limit| delta_slots.len() > limit)
                    || est_step_bytes.is_none_or(|b| b > MAX_INFLIGHT_BYTES)
                    || ambiguous.first().is_some();

                // Stop wave BEFORE any `DecodeWhole` or oversized step.
                let next_inflight = est_step_bytes.and_then(|b| wave_inflight_bytes.checked_add(b));
                let reserved =
                    if !step_oversized && next_inflight.is_some_and(|n| n <= MAX_INFLIGHT_BYTES) {
                        est_step_bytes.and_then(|b| ledger.try_reserve(b))
                    } else {
                        None
                    };

                let save_revs = !wave_refusals_stopped
                    && wanted_states.contains(&state_id)
                    && revisions.insert(state_id);
                let delta_changes =
                    engine::build_delta_slot_changes(&delta_slots, versions, factory.archive);
                let item = PlannedPhysicalState {
                    state_id,
                    active_slot_count: versions.len(),
                    delta_slots,
                    delta_changes,
                    rev_tree: tree,
                    ambiguous: ambiguous.clone(),
                    save_revs,
                    wants: state_wants.iter().map(|r| r.want.clone()).collect(),
                    roles: state_wants.iter().map(|r| r.role).collect(),
                };
                if step_oversized || reserved.is_none() {
                    // Clean prefix `planned[..wave_batch_len]` (if >= 2) still executes
                    // as a wave; this trailing oversized step runs serially afterward.
                    planned.push(item);
                    break;
                }
                if let (Some(guard), Some(next_bytes)) = (reserved, next_inflight) {
                    wave_inflight_bytes = next_bytes;
                    wave_reservations.push(guard);
                }
                planned.push(item);
                wave_batch_len = planned.len();
                if planned.len() >= max_wave_len {
                    break;
                }
            }

            if planned.is_empty() {
                break;
            }

            // Execute subphase-barriered ASM wave over the clean prefix `planned[..wave_batch_len]`
            // when `>= 2` clean incremental states.
            let wave_output = if wave_eligible && wave_batch_len >= 2 && wave_width > 1 {
                let wave_changes: Vec<Vec<cadmpeg_asm::brep::incremental::AsmSlotChange>> = planned
                    [..wave_batch_len]
                    .iter()
                    .map(|p| p.delta_changes.clone())
                    .collect();
                let source = decoder.unit_source();
                decoder
                    .engine
                    .borrow_mut()
                    .execute_asm_wave(ctx, wave_changes, &source, wave_width)
                    .ok()
            } else {
                None
            };

            // Physical-state-grouped interleaved commit (`p_1..p_M`):
            // check `sink.done()` ONCE at each physical-state boundary!
            let mut last_committed_cp =
                wave_output.as_ref().map(|w| w.wave_base_checkpoint.clone());
            let mut pending_unapplied: Vec<i64> = Vec::new();
            let mut fall_back_serial = wave_output.is_none();
            for (step_idx, item) in planned.into_iter().enumerate() {
                if sink.done() {
                    if let Some(cp) = last_committed_cp.take() {
                        decoder
                            .engine
                            .borrow_mut()
                            .rewind_asm(&cp, std::mem::take(&mut pending_unapplied));
                    }
                    break;
                }
                if cfg!(test) || decoder.oracle.borrow().is_some() {
                    decoder.table.borrow_mut().mark_changed(&item.delta_slots);
                }
                if item.save_revs && refusals.stopped.is_none() {
                    sink.revisions_tree(item.state_id, item.rev_tree.clone());
                }
                if !fall_back_serial {
                    if let Some(wave_step) =
                        wave_output.as_ref().and_then(|w| w.steps.get(step_idx))
                    {
                        let mut step_accepted = false;
                        for (want, role) in item.wants.iter().zip(&item.roles) {
                            let read = WantRead { want, role: *role };
                            let step_versions = StepVersions::Planned {
                                active_slot_count: item.active_slot_count,
                                delta_slots: &item.delta_slots,
                                delta_changes: &item.delta_changes,
                                rev_tree: &item.rev_tree,
                            };
                            let at = (step_versions, &item.ambiguous);
                            let records = decoder.step(
                                ctx,
                                sink,
                                (&head, at, read),
                                &mut refusals,
                                Some(step::PredecodedWaveStep {
                                    output: &wave_step.output,
                                    checkpoint: &wave_step.checkpoint,
                                    accepted: &mut step_accepted,
                                }),
                            )?;
                            sink.state_snapshot(want, records);
                        }
                        let still_healthy = {
                            let eng = decoder.engine.borrow();
                            eng.is_initialized() && eng.has_no_unapplied()
                        };
                        if still_healthy && step_accepted {
                            last_committed_cp = Some(wave_step.checkpoint.clone());
                        } else {
                            fall_back_serial = true;
                            if still_healthy {
                                pending_unapplied.extend_from_slice(&item.delta_slots);
                            } else {
                                last_committed_cp = None;
                            }
                        }
                        wave_refusals_stopped = refusals.stopped.is_some();
                        continue;
                    }
                    fall_back_serial = true;
                }
                if let Some(cp) = last_committed_cp.take() {
                    decoder
                        .engine
                        .borrow_mut()
                        .rewind_asm(&cp, std::mem::take(&mut pending_unapplied));
                }
                decoder.push_delta_slots(&item.delta_slots);
                for (want_idx, (want, role)) in item.wants.iter().zip(&item.roles).enumerate() {
                    let read = WantRead { want, role: *role };
                    let step_versions = if want_idx == 0 {
                        StepVersions::Planned {
                            active_slot_count: item.active_slot_count,
                            delta_slots: &item.delta_slots,
                            delta_changes: &item.delta_changes,
                            rev_tree: &item.rev_tree,
                        }
                    } else {
                        StepVersions::Planned {
                            active_slot_count: item.active_slot_count,
                            delta_slots: &[],
                            delta_changes: &[],
                            rev_tree: &item.rev_tree,
                        }
                    };
                    let at = (step_versions, &item.ambiguous);
                    let records =
                        decoder.step(ctx, sink, (&head, at, read), &mut refusals, None)?;
                    sink.state_snapshot(want, records);
                }
                wave_refusals_stopped = refusals.stopped.is_some();
            }
            if !pending_unapplied.is_empty() {
                if let Some(cp) = last_committed_cp.take() {
                    decoder
                        .engine
                        .borrow_mut()
                        .rewind_asm(&cp, std::mem::take(&mut pending_unapplied));
                }
            }
            drop(wave_reservations);
        }

        if !walker.finish() {
            return Ok(Err("the walk of its states is incomplete".to_owned()));
        }
        Ok(Ok(head.into_read(refusals)))
    }

    fn read_parallel(
        &self,
        ctx: &DecodeContext<'_>,
        input: ParallelInput<'_, '_>,
        (held, wanted): (&HeadBodies<'_>, &BTreeSet<Want>),
        sink: &mut dyn Sink,
        workers: usize,
    ) -> Result<Result<Read, String>, CodecError> {
        struct PlannedItem {
            step: WalkStep,
            undo_indices: Vec<usize>,
            want: Want,
            projection: bool,
            charge: usize,
            needs_revs: bool,
        }
        struct PlannedWarmup {
            versions: SlotVersions,
            want: Want,
            seq: u64,
            undo_to_first: Vec<usize>,
        }
        struct PlannedSegment {
            start_versions: std::sync::Mutex<Option<SlotVersions>>,
            entry_undos: Vec<usize>,
            first_seq: u64,
            items: Vec<PlannedItem>,
            warmup: std::sync::Mutex<Option<PlannedWarmup>>,
            warmup_meta: Option<(Want, u64, Vec<usize>)>,
        }
        struct PostStop {
            step: WalkStep,
            want: Want,
            reason: String,
            exhaust_work: bool,
        }
        enum SegmentItemOutcome {
            Full(Result<Box<StateRecords>, String>, Option<(i64, Revisions)>),
            DeltaPatch(Box<StateDeltaPatch>, Option<(i64, Revisions)>),
            Compact(CompactStep, Option<(i64, Revisions)>),
        }
        struct SegmentOutput {
            items: Vec<SegmentItemOutcome>,
        }
        let ParallelInput {
            states,
            active_count,
            archived_ids,
            mut factory,
        } = input;

        let head_unit_workers = workers.max(1);
        let mut head_decoder = factory.make(&self.work, 0, head_unit_workers);
        let wave_width = workers.max(2);
        let seg_size = WaveOverride::from_env().segment_size(wanted.len(), wave_width);
        let use_delta_patch = sink.supports_delta_patch();
        let wanted_states: FastSet<i64> = wanted.iter().map(|want| want.state).collect();
        let mut state_want_counts: FastMap<i64, usize> = FastMap::default();
        for want in wanted {
            *state_want_counts.entry(want.state).or_default() += 1;
        }
        let mut revisions = FastSet::default();
        let mut head = None::<Result<HeadState<'_>, String>>;
        let mut refusals = Refusals::default();
        let mut undone = None::<usize>;
        let mut ambiguous = Ambiguous::default();
        let mut walker = EntityVersionWalker::new(states, active_count, archived_ids);
        let mut step = WalkStep::HEAD;
        let repeated = repeated_states(states);

        if let Some(index) = walker.next_step() {
            let versions = walker.versions();
            undone = Some(index);
            let state_id = states[index].state_id;
            revisions.insert(state_id);
            sink.revisions(state_id, Revisions::from_slot_versions(versions));
            let read = head_decoder.read_head(ctx, sink, states, (state_id, versions), held)?;
            if let Ok(head) = &read {
                for read in head.wants(wanted, state_id) {
                    let at = (StepVersions::Live(versions), &ambiguous);
                    let records =
                        head_decoder.step(ctx, sink, (head, at, read), &mut refusals, None)?;
                    sink.state_snapshot(read.want, records);
                }
            }
            head = Some(read);
        }
        let mut planned_work = self.work.remaining();
        let mut next_seq = head_decoder.sequence.get();
        let head = match head {
            Some(Ok(head)) => head,
            read => {
                if !walker.finish() {
                    return Ok(Err("the walk of its states is incomplete".to_owned()));
                }
                return Ok(Err(match read {
                    Some(Err(reason)) => reason,
                    _ => "the history stores no state".to_owned(),
                }));
            }
        };

        if sink.done() {
            drop(head_decoder);
        } else {
            let frozen_carriers = std::mem::replace(
                &mut head_decoder.carriers,
                cadmpeg_asm::brep::carriers::StreamCarriers::new(factory.subtypes),
            )
            .into_frozen();
            drop(head_decoder);
            factory.frozen_carriers = Some(std::sync::Arc::new(frozen_carriers));
        }

        let mut gate = DoneGate::new();
        let mut pending_undos = Vec::new();
        let mut current_start_versions = None::<SlotVersions>;
        let mut current_entry_undos = Vec::new();
        let mut current_items: Vec<PlannedItem> = Vec::new();
        let mut current_first_seq = 0_u64;
        let mut current_warmup: Option<PlannedWarmup> = None;
        let mut last_item_end: Option<(SlotVersions, Want, u64)> = None;
        let mut post_stop: Vec<PostStop> = Vec::new();
        let mut walker_exhausted = false;
        let mut fell_back_to_serial = false;
        let mut plan = Refusals {
            stopped: refusals.stopped.clone(),
            unread: None,
        };

        let run_serial_segment = |seg: &PlannedSegment,
                                  start_item: usize,
                                  start_versions: &SlotVersions,
                                  warmup: Option<&PlannedWarmup>,
                                  sink: &mut dyn Sink,
                                  refusals: &mut Refusals,
                                  gate: &mut DoneGate|
         -> Result<(), CodecError> {
            let serial_start_seq = seg
                .first_seq
                .checked_add(u64_from_index(start_item))
                .ok_or_else(|| {
                    CodecError::malformed("stored-state sequence exceeds the u64 range")
                })?;
            let serial_decoder = factory.make(&self.work, serial_start_seq, head_unit_workers);
            let mut versions = start_versions.clone();
            for (item_idx, item) in seg.items.iter().enumerate() {
                if item_idx >= start_item && !gate.admits(sink, item.step) {
                    break;
                }
                for &later in &item.undo_indices {
                    versions.apply_undo(&states[later]);
                    serial_decoder.table.borrow_mut().undo(&states[later]);
                }
                if item_idx < start_item {
                    continue;
                }
                if let Some(reason) = &refusals.stopped {
                    sink.state(&item.want, Err(reason.clone()));
                    continue;
                }
                if item.needs_revs {
                    sink.revisions(item.want.state, Revisions::from_slot_versions(&versions));
                }
                let mut released = sink.release(&item.want);
                if released.is_none() && item_idx == 0 {
                    if let Some(warmup) = warmup {
                        let saved_seq = serial_decoder.sequence.get();
                        serial_decoder.sequence.set(warmup.seq);
                        let prior = transient(ctx, |attempt| {
                            serial_decoder.state(
                                attempt,
                                &warmup.versions,
                                held,
                                &head.found,
                                &warmup.want.consumed,
                                false,
                            )
                        });
                        *serial_decoder.table.borrow_mut() = table::RecordTable::default();
                        *serial_decoder.patch.borrow_mut() = None;
                        serial_decoder.carriers.clear();
                        serial_decoder.sequence.set(saved_seq);
                        if let Ok(Ok(prior)) = prior {
                            sink.restore(prior);
                        }
                        released = sink.release(&item.want);
                    }
                }
                let read = WantRead {
                    want: &item.want,
                    role: RequestRole::of(item.projection),
                };
                let released_snap =
                    released.map(|r| row_snapshot::RequestedSnapshot::from_state_records(&r));
                let records = serial_decoder.read_state(
                    ctx,
                    sink,
                    (&head, StepVersions::Live(&versions), read),
                    released_snap,
                    None,
                )?;
                let records = refusals.settle(step::StepDisposition::of(records, read.role));
                sink.state_snapshot(&item.want, records);
            }
            Ok(())
        };

        let run_segment = |local_ctx: &DecodeContext<'_>,
                           seg: &PlannedSegment,
                           compactor: Option<&dyn StepCompactor>,
                           drop_last_records: bool,
                           kept: &std::sync::atomic::AtomicUsize|
         -> Option<SegmentOutput> {
            let holds = |state: &StateRecords| {
                let count = state.records.entity_count();
                let before = kept.fetch_add(count, std::sync::atomic::Ordering::Relaxed);
                matches!(fits_beside(local_ctx, before, count), Ok(Ok(())))
            };
            let noop_budget = WorkBudget::new(usize::MAX);
            let local_decoder = factory.make(&noop_budget, seg.first_seq, 1);
            let mut versions = seg
                .start_versions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()?;
            let warmup = seg
                .warmup
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            let mut outcomes: Vec<SegmentItemOutcome> = Vec::with_capacity(seg.items.len());
            let mut seg_stopped: Option<String> = None;
            let mut prev_state: Option<StateRecords> = None;
            let mut warmup_undo: Option<Vec<usize>> = None;
            let mut warmup_can_compact = false;
            let mut changed_slots = Vec::<i64>::new();
            let mut before_revs = Vec::<(i64, Option<i64>)>::new();
            if let Some(warmup) = warmup {
                let PlannedWarmup {
                    versions: warmup_versions,
                    want: warmup_want,
                    seq: warmup_seq,
                    undo_to_first,
                } = warmup;
                if let Some(first) = seg.items.first() {
                    let can_compact_first = !first.projection
                        && compactor.is_some_and(|c| c.can_compact(&warmup_want, &first.want));
                    let can_delta_first = use_delta_patch
                        && !first.projection
                        && compactor.is_none_or(|c| c.can_delta_base(&warmup_want));
                    let should_warmup = can_compact_first || can_delta_first;
                    if should_warmup {
                        local_decoder.sequence.set(warmup_seq);
                        let warmup_state = transient(local_ctx, |attempt| {
                            local_decoder.state(
                                attempt,
                                &warmup_versions,
                                held,
                                &head.found,
                                &warmup_want.consumed,
                                false,
                            )
                        })
                        .ok()?;
                        if let Ok(rec) = warmup_state {
                            versions = warmup_versions;
                            warmup_undo = Some(undo_to_first);
                            warmup_can_compact = can_compact_first;
                            prev_state = Some(rec);
                        } else {
                            drop(warmup_versions);
                            *local_decoder.table.borrow_mut() = table::RecordTable::default();
                            *local_decoder.patch.borrow_mut() = None;
                            local_decoder.carriers.clear();
                        }
                        local_decoder.sequence.set(seg.first_seq);
                    } else {
                        drop(warmup_versions);
                    }
                }
            }
            for i in 0..seg.items.len() {
                let item = &seg.items[i];
                if let Some(reason) = &seg_stopped {
                    prev_state = None;
                    outcomes.push(SegmentItemOutcome::Full(Err(reason.clone()), None));
                    continue;
                }
                let prev_want = if i > 0 { Some(&seg.items[i - 1]) } else { None };
                let can_compact_curr = if let Some(prev) = prev_want {
                    !prev.projection
                        && !item.projection
                        && prev_state.is_some()
                        && compactor.is_some_and(|c| c.can_compact(&prev.want, &item.want))
                } else {
                    warmup_can_compact && !item.projection && prev_state.is_some()
                };
                let delta_base_ok = match prev_want {
                    Some(prev) => compactor.is_none_or(|c| c.can_delta_base(&prev.want)),
                    None => seg
                        .warmup_meta
                        .as_ref()
                        .is_some_and(|(w, _, _)| compactor.is_none_or(|c| c.can_delta_base(w))),
                };
                let can_delta_curr = use_delta_patch
                    && !item.projection
                    && prev_state.is_some()
                    && prev_want.is_none_or(|prev| !prev.projection)
                    && delta_base_ok;
                let undo_indices: &[usize] = if i == 0 {
                    warmup_undo.as_deref().unwrap_or(&item.undo_indices)
                } else {
                    &item.undo_indices
                };
                let mut changed = Slots::default();
                if can_compact_curr && !undo_indices.is_empty() {
                    changed_slots.clear();
                    for &later in undo_indices {
                        for change in &states[later].changes {
                            if let Some(slot) = change.new_ref().or_else(|| change.old_ref()) {
                                changed_slots.push(slot);
                            }
                        }
                    }
                    changed_slots.sort_unstable();
                    changed_slots.dedup();
                    before_revs.clear();
                    before_revs
                        .extend(changed_slots.iter().map(|&slot| (slot, versions.get(slot))));
                    for &later in undo_indices {
                        versions.apply_undo(&states[later]);
                        local_decoder.table.borrow_mut().undo(&states[later]);
                    }
                    for &(slot, before_rev) in &before_revs {
                        if let Some(after_rev) = versions.get(slot) {
                            if Some(after_rev) != before_rev {
                                changed.insert(slot);
                            }
                        }
                    }
                } else {
                    for &later in undo_indices {
                        versions.apply_undo(&states[later]);
                        local_decoder.table.borrow_mut().undo(&states[later]);
                    }
                }
                let prev_seq = prev_state.as_ref().map_or(0, |prev| prev.sequence);
                let delta_prev = if can_delta_curr && !can_compact_curr {
                    prev_state.take()
                } else {
                    if let Some(prev_rec) = prev_state.take() {
                        *local_decoder.prior.borrow_mut() = Some(prev_rec);
                    }
                    None
                };
                let decoded = state_task(local_ctx, 0, |attempt| {
                    local_decoder.state(
                        attempt,
                        &versions,
                        held,
                        &head.found,
                        &item.want.consumed,
                        false,
                    )
                });
                let restored_prev = local_decoder.prior.borrow_mut().take().or(delta_prev);
                let next_will_compact = i + 1 < seg.items.len()
                    && !item.projection
                    && !seg.items[i + 1].projection
                    && compactor.is_some_and(|c| c.can_compact(&item.want, &seg.items[i + 1].want));
                let must_keep_curr = compactor.is_some_and(|c| c.must_keep_records(&item.want));
                let next_must_keep = i + 1 < seg.items.len()
                    && compactor.is_some_and(|c| c.must_keep_records(&seg.items[i + 1].want));
                let multi_use = must_keep_curr
                    || state_want_counts
                        .get(&item.want.state)
                        .copied()
                        .unwrap_or(0)
                        > 1;
                let need_full_revs = item.needs_revs
                    && (!can_compact_curr || !next_will_compact || multi_use || next_must_keep);
                match decoded {
                    Ok(Ok(mut records)) => {
                        if can_compact_curr {
                            if let Some(compactor) = compactor {
                                if let (Some(patch), Some(dirty)) = (
                                    local_decoder.patch.borrow().as_ref(),
                                    records.dirty.as_mut(),
                                ) {
                                    if dirty.prior == prev_seq {
                                        patch.extend_revised(&changed, dirty);
                                    }
                                }
                                let mut step = compactor.compact_step(
                                    restored_prev.as_ref(),
                                    prev_seq,
                                    &mut records,
                                    StepRevisions::Delta,
                                );
                                drop(restored_prev);
                                let step_revs_out = need_full_revs.then(|| {
                                    (item.want.state, Revisions::from_slot_versions(&versions))
                                });
                                if step.outcome.is_ok() {
                                    let keep_for_sink = must_keep_curr
                                        || !(next_will_compact
                                            || i + 1 == seg.items.len() && drop_last_records);
                                    if keep_for_sink {
                                        if i + 1 < seg.items.len() {
                                            prev_state = Some(prior_for_patch(&records));
                                        }
                                        if !holds(&records) {
                                            return None;
                                        }
                                        step.records = Some(Box::new(records));
                                    } else if next_will_compact {
                                        prev_state = Some(records);
                                    }
                                }
                                outcomes.push(SegmentItemOutcome::Compact(step, step_revs_out));
                                continue;
                            }
                        }
                        let item_revs = need_full_revs
                            .then(|| (item.want.state, Revisions::from_slot_versions(&versions)));
                        if can_delta_curr {
                            if let Some(prev_rec) = restored_prev.as_ref() {
                                if let Some(delta_patch) =
                                    build_delta_patch(prev_rec, prev_seq, &mut records)
                                {
                                    drop(restored_prev);
                                    if i + 1 < seg.items.len() {
                                        prev_state = Some(records);
                                    }
                                    outcomes.push(SegmentItemOutcome::DeltaPatch(
                                        Box::new(delta_patch),
                                        item_revs,
                                    ));
                                    continue;
                                }
                            }
                        }
                        drop(restored_prev);
                        records.prior = None;
                        if !holds(&records) {
                            return None;
                        }
                        if i + 1 < seg.items.len() {
                            prev_state = Some(prior_for_patch(&records));
                        }
                        outcomes.push(SegmentItemOutcome::Full(Ok(Box::new(records)), item_revs));
                    }
                    Ok(Err(reason)) => {
                        drop(restored_prev);
                        if !item.projection {
                            seg_stopped = Some(format!("a later state is not read ({reason})"));
                        }
                        let item_revs = item
                            .needs_revs
                            .then(|| (item.want.state, Revisions::from_slot_versions(&versions)));
                        outcomes.push(SegmentItemOutcome::Full(Err(reason), item_revs));
                    }
                    Err(_) => return None,
                }
            }
            let local_refused = local_ctx.resource_refusal().is_some();
            // Eagerly release per-worker decoder, StreamUnits, RecordTable, and
            // scratch buffers before returning to the wave barrier so finished
            // workers free memory immediately.
            drop(prev_state);
            drop(warmup_undo);
            drop(changed_slots);
            drop(before_revs);
            drop(versions);
            drop(local_decoder);
            if local_refused {
                return None;
            }
            Some(SegmentOutput { items: outcomes })
        };

        while !fell_back_to_serial && (!walker_exhausted || !current_items.is_empty()) {
            let resumes = match current_items.first() {
                Some(item) => gate.admits(sink, item.step),
                None => gate.admits_later(sink),
            };
            if !resumes {
                break;
            }
            let wave_start_versions = current_start_versions
                .clone()
                .unwrap_or_else(|| walker.versions().clone());
            let mut wave_segments: Vec<PlannedSegment> = Vec::with_capacity(wave_width);
            while wave_segments.len() < wave_width {
                let Some(index) = walker.next_step() else {
                    walker_exhausted = true;
                    break;
                };
                step = step.next();
                let versions = walker.versions();
                if let Some(later) = undone.replace(index) {
                    ambiguous.undo(&states[later]);
                    pending_undos.push(later);
                }
                let state_id = states[index].state_id;
                let mut item_needs_revs = plan.stopped.is_none()
                    && wanted_states.contains(&state_id)
                    && revisions.insert(state_id);
                for WantRead { want, role } in head.wants(wanted, state_id) {
                    let projection = role.is_projection();
                    if let Some(reason) = plan.next(&ambiguous) {
                        post_stop.push(PostStop {
                            step,
                            want: want.clone(),
                            reason,
                            exhaust_work: false,
                        });
                        continue;
                    }
                    let charge = if projection { 0 } else { versions.len() };
                    if charge > planned_work {
                        plan.note(WORK_BOUND, RequestRole::OrdinaryState);
                        post_stop.push(PostStop {
                            step,
                            want: want.clone(),
                            reason: WORK_BOUND.to_owned(),
                            exhaust_work: true,
                        });
                        continue;
                    }
                    planned_work -= charge;
                    let undo_indices = if current_items.is_empty() {
                        current_start_versions = Some(versions.clone());
                        current_first_seq = next_seq;
                        current_entry_undos = std::mem::take(&mut pending_undos);
                        current_warmup = last_item_end.take().and_then(|(w_ver, w_want, w_seq)| {
                            (!projection).then(|| PlannedWarmup {
                                versions: w_ver,
                                want: w_want,
                                seq: w_seq,
                                undo_to_first: current_entry_undos.clone(),
                            })
                        });
                        Vec::new()
                    } else {
                        std::mem::take(&mut pending_undos)
                    };
                    let item_seq = next_seq;
                    next_seq += 1;
                    current_items.push(PlannedItem {
                        step,
                        undo_indices,
                        want: want.clone(),
                        projection,
                        charge,
                        needs_revs: item_needs_revs,
                    });
                    item_needs_revs = false;
                    if current_items.len() >= seg_size {
                        if let Some(start_versions) = current_start_versions.take() {
                            last_item_end =
                                (!projection).then(|| (versions.clone(), want.clone(), item_seq));
                            let warmup = current_warmup.take();
                            let warmup_meta = warmup
                                .as_ref()
                                .map(|w| (w.want.clone(), w.seq, w.undo_to_first.clone()));
                            wave_segments.push(PlannedSegment {
                                start_versions: std::sync::Mutex::new(Some(start_versions)),
                                entry_undos: std::mem::take(&mut current_entry_undos),
                                first_seq: current_first_seq,
                                items: std::mem::take(&mut current_items),
                                warmup: std::sync::Mutex::new(warmup),
                                warmup_meta,
                            });
                        }
                    }
                }
            }
            if wave_segments.len() < wave_width && walker_exhausted {
                if let Some(start_versions) = current_start_versions.take() {
                    let warmup = current_warmup.take();
                    let warmup_meta = warmup
                        .as_ref()
                        .map(|w| (w.want.clone(), w.seq, w.undo_to_first.clone()));
                    wave_segments.push(PlannedSegment {
                        start_versions: std::sync::Mutex::new(Some(start_versions)),
                        entry_undos: std::mem::take(&mut current_entry_undos),
                        first_seq: current_first_seq,
                        items: std::mem::take(&mut current_items),
                        warmup: std::sync::Mutex::new(warmup),
                        warmup_meta,
                    });
                }
            }
            if wave_segments.is_empty() {
                break;
            }
            let wave_wants: Vec<&Want> = wave_segments
                .iter()
                .flat_map(|seg| seg.items.iter().map(|item| &item.want))
                .collect();
            let prev_wave_want = wave_segments[0]
                .warmup_meta
                .as_ref()
                .map(|(w_want, _, _)| w_want);
            let compactor = sink
                .step_compactor_after(&wave_wants, prev_wave_want)
                .map(|compactor| SingleOccurrence::guard(compactor, &repeated));
            let predicted_full: usize = wave_segments
                .iter()
                .map(|seg| {
                    let mut full = 0_usize;
                    let mut prev_compact_ok = false;
                    for (i, item) in seg.items.iter().enumerate() {
                        let has_prev = if i == 0 {
                            seg.warmup_meta.is_some()
                        } else {
                            !seg.items[i - 1].projection
                        };
                        let compact = if item.projection {
                            false
                        } else if i == 0 {
                            seg.warmup_meta.as_ref().is_some_and(|(w_want, _, _)| {
                                compactor
                                    .as_deref()
                                    .is_some_and(|c| c.can_compact(w_want, &item.want))
                            })
                        } else {
                            let prev = &seg.items[i - 1];
                            !prev.projection
                                && prev_compact_ok
                                && compactor
                                    .as_deref()
                                    .is_some_and(|c| c.can_compact(&prev.want, &item.want))
                        };
                        let delta_patchable = use_delta_patch && !item.projection && has_prev && {
                            let bw = if i == 0 {
                                seg.warmup_meta.as_ref().map(|(w, _, _)| w)
                            } else {
                                Some(&seg.items[i - 1].want)
                            };
                            bw.is_some_and(|bw| {
                                compactor.as_deref().is_none_or(|c| c.can_delta_base(bw))
                            })
                        };
                        if !compact && !delta_patchable {
                            full += 1;
                        }
                        prev_compact_ok = !item.projection;
                    }
                    full
                })
                .sum();
            let full_exceeds_budget =
                active_count > 10_000 && !full_outcomes_fit(active_count, predicted_full);
            let seg_tasks: Vec<(usize, &PlannedSegment, bool)> = wave_segments
                .iter()
                .enumerate()
                .map(|(s, seg)| {
                    let last_must_keep = seg.items.last().is_some_and(|last| {
                        compactor
                            .as_deref()
                            .is_some_and(|c| c.must_keep_records(&last.want))
                    });
                    let drop_last = !last_must_keep
                        && s + 1 < wave_segments.len()
                        && wave_segments[s + 1].warmup_meta.as_ref().is_some_and(
                            |(w_want, _, _)| {
                                wave_segments[s + 1].items.first().is_some_and(|first| {
                                    !first.projection
                                        && compactor
                                            .as_deref()
                                            .is_some_and(|c| c.can_compact(w_want, &first.want))
                                })
                            },
                        );
                    (s, seg, drop_last)
                })
                .collect();
            let kept = std::sync::atomic::AtomicUsize::new(sink.kept());
            let (forks, wave_aborted_early) = if full_exceeds_budget {
                (Vec::new(), true)
            } else {
                (
                    ctx.fork_each(wave_width, &seg_tasks, |local, &(_, seg, drop_last)| {
                        run_segment(local, seg, compactor.as_deref(), drop_last, &kept)
                    }),
                    false,
                )
            };
            drop(compactor);
            let forks_len = forks.len();
            let mut committed_in_wave = 0_usize;
            let mut delta_fallback_at: Option<usize> = None;
            let mut wave_aborted = wave_aborted_early;
            for (seg, fork) in wave_segments.iter().zip(forks) {
                if wave_aborted
                    || !seg
                        .items
                        .first()
                        .is_none_or(|item| gate.admits(sink, item.step))
                {
                    break;
                }
                if !ctx.commit_fork(&fork) {
                    wave_aborted = true;
                    break;
                }
                let mut seg_aborted = false;
                for (item_idx, (item, outcome)) in
                    seg.items.iter().zip(fork.value.items).enumerate()
                {
                    if !gate.admits(sink, item.step) {
                        break;
                    }
                    let item_revs = match &outcome {
                        SegmentItemOutcome::Full(_, revs)
                        | SegmentItemOutcome::DeltaPatch(_, revs)
                        | SegmentItemOutcome::Compact(_, revs) => revs,
                    };
                    if let Some((sid, revs)) = item_revs {
                        sink.revisions(*sid, revs.clone());
                    }
                    if let Some(reason) = &refusals.stopped {
                        sink.state(&item.want, Err(reason.clone()));
                        continue;
                    }
                    // Verify delta-patch base availability before charging work
                    // so a fallback replays cleanly without double-charging or
                    // poisoning `refusals.stopped`.
                    if let SegmentItemOutcome::DeltaPatch(patch, _) = &outcome {
                        let base_want = if item_idx == 0 {
                            seg.warmup_meta.as_ref().map(|(w, _, _)| w)
                        } else {
                            Some(&seg.items[item_idx - 1].want)
                        };
                        let seq_matches = base_want
                            .and_then(|bw| {
                                sink.peek_previous(bw).or_else(|| sink.peek_buffered(bw))
                            })
                            .is_some_and(|p| p.sequence == patch.dirty.prior);
                        if !seq_matches {
                            delta_fallback_at = Some(item_idx);
                            seg_aborted = true;
                            wave_aborted = true;
                            break;
                        }
                    }
                    if item.charge != 0 && !self.work.charge_by(item.charge) {
                        refusals.note(WORK_BOUND, RequestRole::OrdinaryState);
                        sink.state(&item.want, Err(WORK_BOUND.to_owned()));
                        continue;
                    }
                    let count = match &outcome {
                        SegmentItemOutcome::Full(Ok(records), _) => {
                            Some(records.records.entity_count())
                        }
                        SegmentItemOutcome::Full(Err(_), _) => None,
                        SegmentItemOutcome::DeltaPatch(patch, _) => Some(patch.count),
                        SegmentItemOutcome::Compact(step, _) => Some(step.count),
                    };
                    let room = match count {
                        Some(count) => fits_beside(ctx, sink.kept(), count)?,
                        None => Ok(()),
                    };
                    let outcome = match room {
                        Ok(()) => outcome,
                        Err(reason) => SegmentItemOutcome::Full(Err(reason), None),
                    };
                    match outcome {
                        SegmentItemOutcome::Full(outcome, _) => {
                            let outcome = outcome.map(|records| *records);
                            if let Err(reason) = &outcome {
                                refusals.note(reason, RequestRole::of(item.projection));
                            }
                            sink.state(&item.want, outcome);
                        }
                        SegmentItemOutcome::DeltaPatch(patch, _) => {
                            let base_want = if item_idx == 0 {
                                seg.warmup_meta.as_ref().map(|(w, _, _)| w)
                            } else {
                                Some(&seg.items[item_idx - 1].want)
                            };
                            let base_is_previous = base_want
                                .and_then(|bw| sink.peek_previous(bw))
                                .is_some_and(|p| p.sequence == patch.dirty.prior);
                            let materialized = if base_is_previous {
                                if let Some(mut prev) = sink.release(&item.want) {
                                    apply_delta_patch(&mut prev, *patch)
                                        .map(|()| prev)
                                        .map_err(str::to_owned)
                                } else if let Some(prev_ref) =
                                    base_want.and_then(|bw| sink.peek_previous(bw))
                                {
                                    apply_delta_patch_from_ref(prev_ref, *patch)
                                        .map_err(str::to_owned)
                                } else {
                                    Err("the base state of a delta patch is not held".to_owned())
                                }
                            } else if let Some(prev_ref) = base_want
                                .and_then(|bw| sink.peek_buffered(bw))
                                .filter(|p| p.sequence == patch.dirty.prior)
                            {
                                apply_delta_patch_from_ref(prev_ref, *patch).map_err(str::to_owned)
                            } else {
                                Err("the base state of a delta patch is not held".to_owned())
                            };
                            match materialized {
                                Ok(rec) => sink.state(&item.want, Ok(rec)),
                                Err(_) => {
                                    delta_fallback_at = Some(item_idx);
                                    seg_aborted = true;
                                    wave_aborted = true;
                                    break;
                                }
                            }
                        }
                        SegmentItemOutcome::Compact(step, _) => {
                            sink.commit_compact_step(&item.want, step);
                        }
                    }
                }
                if seg_aborted {
                    break;
                }
                committed_in_wave += 1;
            }
            if wave_aborted || forks_len < wave_segments.len() {
                let mut replay_versions = wave_start_versions;
                for (s, seg) in wave_segments.iter().enumerate() {
                    if gate.closed() {
                        break;
                    }
                    let prev_end_versions = (s >= committed_in_wave && seg.warmup_meta.is_some())
                        .then(|| replay_versions.clone());
                    for &later in &seg.entry_undos {
                        replay_versions.apply_undo(&states[later]);
                    }
                    if s >= committed_in_wave {
                        let start_item = if s == committed_in_wave {
                            delta_fallback_at.unwrap_or(0)
                        } else {
                            0
                        };
                        let seg_warmup = (start_item == 0)
                            .then(|| seg.warmup_meta.as_ref().zip(prev_end_versions))
                            .flatten()
                            .map(|((want, seq, undo_to_first), versions)| PlannedWarmup {
                                versions,
                                want: want.clone(),
                                seq: *seq,
                                undo_to_first: undo_to_first.clone(),
                            });
                        run_serial_segment(
                            seg,
                            start_item,
                            &replay_versions,
                            seg_warmup.as_ref(),
                            sink,
                            &mut refusals,
                            &mut gate,
                        )?;
                    }
                    for item in &seg.items {
                        for &later in &item.undo_indices {
                            replay_versions.apply_undo(&states[later]);
                        }
                    }
                }
                if let Some(start_versions) = current_start_versions.take() {
                    if !gate.closed() {
                        let warmup = current_warmup.take();
                        let warmup_meta = warmup
                            .as_ref()
                            .map(|w| (w.want.clone(), w.seq, w.undo_to_first.clone()));
                        let rem = PlannedSegment {
                            start_versions: std::sync::Mutex::new(None),
                            entry_undos: std::mem::take(&mut current_entry_undos),
                            first_seq: current_first_seq,
                            items: std::mem::take(&mut current_items),
                            warmup: std::sync::Mutex::new(None),
                            warmup_meta,
                        };
                        run_serial_segment(
                            &rem,
                            0,
                            &start_versions,
                            warmup.as_ref(),
                            sink,
                            &mut refusals,
                            &mut gate,
                        )?;
                    }
                }
                fell_back_to_serial = true;
            }
        }

        // The wants past a stop come after every item planned before them and
        // before the states that the walk has not reached yet.
        for PostStop {
            step,
            want,
            reason,
            exhaust_work,
        } in post_stop
        {
            if !gate.admits(sink, step) {
                break;
            }
            let reason = match &refusals.stopped {
                Some(stopped) => stopped.clone(),
                None => {
                    if exhaust_work {
                        self.work.exhaust();
                    }
                    refusals.note(&reason, RequestRole::OrdinaryState);
                    reason
                }
            };
            sink.state(&want, Err(reason));
        }

        if fell_back_to_serial && !walker_exhausted && gate.admits_later(sink) {
            let tail_decoder = factory.make(&self.work, next_seq, head_unit_workers);
            while let Some(index) = walker.next_step() {
                step = step.next();
                if !gate.admits(sink, step) {
                    break;
                }
                let versions = walker.versions();
                if let Some(later) = undone.replace(index) {
                    ambiguous.undo(&states[later]);
                    tail_decoder.table.borrow_mut().undo(&states[later]);
                }
                let state_id = states[index].state_id;
                if refusals.stopped.is_none()
                    && wanted_states.contains(&state_id)
                    && revisions.insert(state_id)
                {
                    sink.revisions(state_id, Revisions::from_slot_versions(versions));
                }
                for read in head.wants(wanted, state_id) {
                    let at = (StepVersions::Live(versions), &ambiguous);
                    let records =
                        tail_decoder.step(ctx, sink, (&head, at, read), &mut refusals, None)?;
                    sink.state_snapshot(read.want, records);
                }
            }
        }

        if !walker.finish() {
            return Ok(Err("the walk of its states is incomplete".to_owned()));
        }

        Ok(Ok(head.into_read(refusals)))
    }
}

const WORK_BOUND: &str = "the state work bound is reached";

/// The most items of one segment of a parallel walk that reads `wants` wants
/// in waves of `wave_width` segments.
fn segment_size(wants: usize, wave_width: usize) -> usize {
    wants.div_ceil(wave_width).clamp(4, 24)
}

/// The position of one physical state in the walk of a history. The walk
/// visits each `delta_state` record once, and two records may store one
/// state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WalkStep(usize);

impl WalkStep {
    const HEAD: Self = Self(0);

    fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

/// Asks [`Sink::done`] where the serial walk asks it: before the first item
/// of each physical state after the head, never between the wants of one
/// state. Every path by which the parallel walk hands an item to the sink
/// passes this gate, so the sink takes the items that the serial walk gives
/// it.
struct DoneGate {
    at: WalkStep,
    closed: bool,
}

impl DoneGate {
    fn new() -> Self {
        Self {
            at: WalkStep::HEAD,
            closed: false,
        }
    }

    /// Whether the walk hands the sink an item of the physical state `step`.
    fn admits(&mut self, sink: &dyn Sink, step: WalkStep) -> bool {
        if step == self.at {
            return true;
        }
        if !self.admits_later(sink) {
            return false;
        }
        self.at = step;
        true
    }

    /// Whether the walk goes on past the physical state of the last item
    /// that it admitted.
    fn admits_later(&mut self, sink: &dyn Sink) -> bool {
        self.closed = self.closed || sink.done();
        !self.closed
    }

    fn closed(&self) -> bool {
        self.closed
    }
}

/// The state ids that more than one physical state of the walk stores.
fn repeated_states(states: &[DeltaStateView<'_>]) -> FastSet<i64> {
    let mut seen = FastSet::default();
    states
        .iter()
        .filter(|state| !seen.insert(state.state_id))
        .map(|state| state.state_id)
        .collect()
}

/// A [`StepCompactor`] that takes no worker-local step from or into a state
/// that two physical states of the walk store. A worker steps from the
/// physical state just before; the sink may step from another occurrence of
/// the same want, so only the sink can take such a step.
struct SingleOccurrence<'c> {
    inner: Box<dyn StepCompactor + 'c>,
    repeated: &'c FastSet<i64>,
}

impl<'c> SingleOccurrence<'c> {
    fn guard(
        inner: Box<dyn StepCompactor + 'c>,
        repeated: &'c FastSet<i64>,
    ) -> Box<dyn StepCompactor + 'c> {
        if repeated.is_empty() {
            inner
        } else {
            Box::new(Self { inner, repeated })
        }
    }
}

impl StepCompactor for SingleOccurrence<'_> {
    fn can_compact(&self, prev: &Want, curr: &Want) -> bool {
        !self.repeated.contains(&prev.state)
            && !self.repeated.contains(&curr.state)
            && self.inner.can_compact(prev, curr)
    }

    fn must_keep_records(&self, want: &Want) -> bool {
        self.inner.must_keep_records(want)
    }

    fn can_delta_base(&self, prev: &Want) -> bool {
        self.inner.can_delta_base(prev)
    }

    fn compact_step(
        &self,
        restored_prev: Option<&StateRecords>,
        prev_sequence: u64,
        curr: &mut StateRecords,
        revisions: StepRevisions,
    ) -> CompactStep {
        self.inner
            .compact_step(restored_prev, prev_sequence, curr, revisions)
    }
}

struct ParallelInput<'a, 'b> {
    states: &'b [DeltaStateView<'a>],
    active_count: i64,
    archived_ids: &'b [i64],
    factory: DecoderFactory<'b>,
}

struct DecoderFactory<'a> {
    blob: &'a Blob<'a>,
    prefix: &'a str,
    header: &'a cadmpeg_asm::kernel_header::KernelHeader,
    subtypes: &'a cadmpeg_asm::nurbs::toks::SubtypeTable,
    archive: table::StateArchive<'a>,
    tolerances: &'a Tolerances,
    frozen_carriers: Option<std::sync::Arc<cadmpeg_asm::brep::carriers::FrozenCarriers>>,
}
impl DecoderFactory<'_> {
    fn make<'b>(
        &'b self,
        budget: &'b WorkBudget,
        seq: u64,
        unit_workers: usize,
    ) -> StateDecoder<'b> {
        let carriers = match &self.frozen_carriers {
            Some(frozen) => cadmpeg_asm::brep::carriers::StreamCarriers::with_frozen(
                self.subtypes,
                std::sync::Arc::clone(frozen),
            ),
            None => cadmpeg_asm::brep::carriers::StreamCarriers::new(self.subtypes),
        };
        StateDecoder {
            blob: self.blob,
            prefix: self.prefix,
            header: self.header,
            carriers,
            archive: self.archive,
            tolerances: self.tolerances,
            budget,
            engine: std::cell::RefCell::new(engine::F3dIncrementalDecoder::new(
                self.blob.namespace,
                *self.tolerances,
            )),
            pending_delta_slots: std::cell::RefCell::new(None),
            table: std::cell::RefCell::default(),
            patch: std::cell::RefCell::default(),
            prior: std::cell::RefCell::default(),
            sequence: std::cell::Cell::new(seq),
            unit_workers: unit_workers.max(1),
            oracle: std::cell::RefCell::new(engine::shadow_oracle().map(engine::ShadowOracle::new)),
            #[cfg(test)]
            last: std::cell::RefCell::default(),
            #[cfg(test)]
            shadow: std::cell::Cell::new(None),
        }
    }
}

/// Compact, exact order-preserving diff between two consecutive
/// [`StateRecords`] decoded inside a parallel segment worker.
pub(crate) struct StateDeltaPatch {
    /// Inserted/modified rows per arena in ascending `dirty.arenas.$field.here`
    /// order.
    pub(crate) rows: Topology,
    /// Predecessor length of each topology arena for exactness checking.
    pub(crate) expected_old_lens: [usize; 15],
    /// Candidate position lists preserving `dirty.prior == prev_seq`.
    pub(crate) dirty: patch::Dirty,
    pub(crate) projected_ends: usize,
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) notes: Vec<Note>,
    pub(crate) helix_axes_assumed: usize,
    pub(crate) sequence: u64,
    pub(crate) count: usize,
}

macro_rules! delta_arenas {
    ($cb:ident) => {
        $cb! {
            0 => bodies,
            1 => regions,
            2 => shells,
            3 => faces,
            4 => loops,
            5 => coedges,
            6 => edges,
            7 => vertices,
            8 => points,
            9 => surfaces,
            10 => curves,
            11 => subds,
            12 => pcurves,
            13 => procedural_surfaces,
            14 => procedural_curves
        }
    };
}

fn delta_arena_lens(topology: &Topology) -> [usize; 15] {
    let mut lens = [0_usize; 15];
    macro_rules! fill {
        ($($idx:expr => $field:ident),*) => {
            $(lens[$idx] = topology.$field.len();)*
        };
    }
    delta_arenas!(fill);
    lens
}

fn is_strictly_sorted(slice: &[usize]) -> bool {
    slice.windows(2).all(|w| w[0] < w[1])
}

/// Verifies that removing `there` from `old` and skipping `here` in `new`
/// yields the exact same sequence of rows in identical element order.
fn is_exact_splice<T: PartialEq>(old: &[T], new: &[T], there: &[usize], here: &[usize]) -> bool {
    if !is_strictly_sorted(there)
        || !is_strictly_sorted(here)
        || old.len() < there.len()
        || new.len() < here.len()
        || old.len() - there.len() != new.len() - here.len()
    {
        return false;
    }
    if there.is_empty() && here.is_empty() {
        return old == new;
    }
    let mut old_pos = 0_usize;
    let mut new_pos = 0_usize;
    let mut t_idx = 0_usize;
    let mut h_idx = 0_usize;
    while old_pos < old.len() || new_pos < new.len() {
        if let Some(&t) = there.get(t_idx) {
            if t == old_pos {
                old_pos += 1;
                t_idx += 1;
                continue;
            }
        }
        if let Some(&h) = here.get(h_idx) {
            if h == new_pos {
                new_pos += 1;
                h_idx += 1;
                continue;
            }
        }
        if old_pos >= old.len() || new_pos >= new.len() || old[old_pos] != new[new_pos] {
            return false;
        }
        old_pos += 1;
        new_pos += 1;
    }
    t_idx == there.len() && h_idx == here.len()
}

fn build_delta_patch(
    prev: &StateRecords,
    prev_seq: u64,
    records: &mut StateRecords,
) -> Option<StateDeltaPatch> {
    let dirty_ref = records.dirty.as_ref()?;
    if dirty_ref.prior != prev_seq || !records.records.subds.is_empty() {
        return None;
    }
    let expected_old_lens = delta_arena_lens(&prev.records);
    let mut rows = Topology::default();
    let mut cloned_dirty = patch::Dirty {
        prior: dirty_ref.prior,
        arenas: patch::DirtyArenas::default(),
        revised_included: dirty_ref.revised_included,
    };
    macro_rules! pack {
        ($($idx:expr => $field:ident),*) => {$({
            let cand = &dirty_ref.arenas.$field;
            let here = &cand.here;
            let there = &cand.there;
            let old = &prev.records.$field;
            let new = &records.records.$field;
            if !is_exact_splice(old, new, there, here) {
                return None;
            }
            if !here.is_empty() {
                rows.$field.reserve(here.len());
                for &pos in here {
                    let row = new.get(pos)?;
                    rows.$field.push(row.clone());
                }
            }
            cloned_dirty.arenas.$field = patch::Candidates {
                here: here.clone(),
                there: there.clone(),
            };
        })*};
    }
    delta_arenas!(pack);
    let count = records.records.entity_count();
    Some(StateDeltaPatch {
        rows,
        expected_old_lens,
        dirty: cloned_dirty,
        projected_ends: records.projected_ends,
        unknowns: std::mem::take(&mut records.unknowns),
        notes: std::mem::take(&mut records.notes),
        helix_axes_assumed: records.helix_axes_assumed,
        sequence: records.sequence,
        count,
    })
}

fn check_arena_delta(
    old_len: usize,
    expected_old_len: usize,
    there: &[usize],
    here: &[usize],
    here_rows_len: usize,
) -> Result<(), &'static str> {
    if old_len != expected_old_len {
        return Err("delta patch predecessor arena length mismatch");
    }
    if here.len() != here_rows_len {
        return Err("delta patch inserted row count mismatch");
    }
    if there.iter().any(|&pos| pos >= old_len) {
        return Err("delta patch removal index out of bounds");
    }
    let remaining = old_len
        .checked_sub(there.len())
        .ok_or("delta patch removes more rows than predecessor holds")?;
    let new_len = remaining
        .checked_add(here.len())
        .ok_or("delta patch length overflow")?;
    if here.iter().any(|&pos| pos >= new_len) {
        return Err("delta patch insertion index out of bounds");
    }
    Ok(())
}

fn contiguous_runs(indices: &[usize], limit: usize) -> Option<Vec<(usize, usize)>> {
    let mut runs = Vec::new();
    let mut i = 0_usize;
    while i < indices.len() {
        let start = indices[i];
        let mut end = start + 1;
        while i + 1 < indices.len() && indices[i + 1] == end {
            i += 1;
            end += 1;
        }
        runs.push((start, end - start));
        if runs.len() > limit {
            return None;
        }
        i += 1;
    }
    Some(runs)
}

fn apply_arena_delta<T>(
    old: &mut Vec<T>,
    removed_out: &mut Vec<T>,
    there: &[usize],
    here: &[usize],
    here_rows: Vec<T>,
) {
    if there.is_empty() && here.is_empty() {
        return;
    }
    if there.len() == here.len() && there.iter().zip(here).all(|(&t, &h)| t == h) {
        removed_out.reserve(there.len());
        for (&pos, row) in there.iter().zip(here_rows) {
            removed_out.push(std::mem::replace(&mut old[pos], row));
        }
        return;
    }
    if there.len() <= 256 && here.len() <= 256 {
        if let (Some(rem_runs), Some(ins_runs)) =
            (contiguous_runs(there, 8), contiguous_runs(here, 8))
        {
            removed_out.reserve(there.len());
            let mut shifted = 0_usize;
            for (start, len) in rem_runs {
                let adj = start - shifted;
                removed_out.extend(old.drain(adj..adj + len));
                shifted += len;
            }
            let mut rows_iter = here_rows.into_iter();
            for (start, len) in ins_runs {
                if start == old.len() {
                    old.extend(rows_iter.by_ref().take(len));
                } else {
                    old.splice(start..start, rows_iter.by_ref().take(len));
                }
            }
            return;
        }
    }
    let old_len = old.len();
    let new_len = old_len - there.len() + here.len();
    let prev = std::mem::replace(old, Vec::with_capacity(new_len));
    removed_out.reserve(there.len());
    let mut prev_iter = prev.into_iter();
    let mut here_iter = here.iter().copied().zip(here_rows).peekable();
    let mut there_iter = there.iter().copied().peekable();
    let mut old_pos = 0_usize;
    let mut new_pos = 0_usize;
    while new_pos < new_len {
        if let Some((_, row)) = here_iter.next_if(|&(h, _)| h == new_pos) {
            old.push(row);
            new_pos += 1;
            continue;
        }
        while there_iter.next_if(|&t| t == old_pos).is_some() {
            if let Some(removed) = prev_iter.next() {
                removed_out.push(removed);
            }
            old_pos += 1;
        }
        if let Some(kept) = prev_iter.next() {
            old.push(kept);
            old_pos += 1;
            new_pos += 1;
        }
    }
    for removed in prev_iter {
        removed_out.push(removed);
    }
}

pub(crate) fn apply_delta_patch(
    prev: &mut StateRecords,
    patch: StateDeltaPatch,
) -> Result<(), &'static str> {
    if prev.sequence != patch.dirty.prior {
        return Err("delta patch sequence mismatch");
    }
    macro_rules! verify_all {
        ($($idx:expr => $field:ident),*) => {
            $(check_arena_delta(
                prev.records.$field.len(),
                patch.expected_old_lens[$idx],
                &patch.dirty.arenas.$field.there,
                &patch.dirty.arenas.$field.here,
                patch.rows.$field.len(),
            )?;)*
        };
    }
    delta_arenas!(verify_all);
    let mut removed = Topology::default();
    let StateDeltaPatch {
        rows,
        expected_old_lens: _,
        dirty,
        projected_ends,
        unknowns,
        notes,
        helix_axes_assumed,
        sequence,
        count: _,
    } = patch;
    macro_rules! apply_all {
        ($($idx:expr => $field:ident),*) => {
            $(apply_arena_delta(
                &mut prev.records.$field,
                &mut removed.$field,
                &dirty.arenas.$field.there,
                &dirty.arenas.$field.here,
                rows.$field,
            );)*
        };
    }
    delta_arenas!(apply_all);
    prev.projected_ends = projected_ends;
    prev.unknowns = unknowns;
    prev.notes = notes;
    prev.helix_axes_assumed = helix_axes_assumed;
    prev.sequence = sequence;
    prev.dirty = Some(dirty);
    prev.prior = Some(removed);
    Ok(())
}

fn apply_delta_patch_from_ref(
    prev: &StateRecords,
    patch: StateDeltaPatch,
) -> Result<StateRecords, &'static str> {
    let mut cloned = prior_for_patch(prev);
    apply_delta_patch(&mut cloned, patch)?;
    Ok(cloned)
}

fn prior_for_patch(state: &StateRecords) -> StateRecords {
    StateRecords {
        records: state.records.clone(),
        projected_ends: state.projected_ends,
        unknowns: Vec::new(),
        notes: Vec::new(),
        helix_axes_assumed: state.helix_axes_assumed,
        sequence: state.sequence,
        dirty: None,
        prior: None,
    }
}

#[cfg_attr(test, derive(Debug, PartialEq))]
struct Head {
    bodies: BTreeSet<BodyId>,
    consumed: BTreeMap<u64, BodyId>,
    unnamed: BTreeSet<BodyId>,
    working: BTreeMap<BodyId, i64>,
}

#[cfg(test)]
fn record_transfer_eligibility(follows: bool, is_live_eligible: bool) {
    engine::note(|obs| {
        obs.transfers.push(if follows && is_live_eligible {
            engine::TransferEligibility::LivePatch
        } else {
            engine::TransferEligibility::FullPatch
        });
    });
}

#[cfg(not(test))]
const fn record_transfer_eligibility(_: bool, _: bool) {}

/// The bodies of `body_keys` that store a null key where another body stores
/// a key (f3d.md, "States of a document"), each with its slot.
fn working_bodies(
    body_keys: &[cadmpeg_asm::brep::records::BodyNativeKey],
) -> impl Iterator<Item = (&BodyId, i64)> {
    let keyed = body_keys.iter().any(|body| body.asm_body_key.is_some());
    body_keys
        .iter()
        .filter(move |body| keyed && body.asm_body_key.is_none())
        .map(|body| (&body.body, i64::from(body.record_index)))
}

struct StateDecoder<'a> {
    prefix: &'a str,
    blob: &'a Blob<'a>,
    header: &'a cadmpeg_asm::kernel_header::KernelHeader,
    carriers: cadmpeg_asm::brep::carriers::StreamCarriers<'a>,
    archive: table::StateArchive<'a>,
    tolerances: &'a Tolerances,
    budget: &'a WorkBudget,
    engine: std::cell::RefCell<engine::F3dIncrementalDecoder>,
    pending_delta_slots: std::cell::RefCell<Option<Vec<i64>>>,
    table: std::cell::RefCell<table::RecordTable<'a>>,
    patch: std::cell::RefCell<Option<patch::Patch>>,
    prior: std::cell::RefCell<Option<StateRecords>>,
    sequence: std::cell::Cell<u64>,
    unit_workers: usize,
    oracle: std::cell::RefCell<Option<engine::ShadowOracle>>,
    #[cfg(test)]
    last: std::cell::RefCell<Option<Topology>>,
    #[cfg(test)]
    shadow: std::cell::Cell<Option<Decode>>,
}

#[cfg(test)]
#[derive(Clone, Copy)]
enum Decode {
    Model,
    State,
}

#[derive(Clone, Copy)]
pub(super) enum StepVersions<'a> {
    Live(&'a SlotVersions),
    Planned {
        active_slot_count: usize,
        delta_slots: &'a [i64],
        delta_changes: &'a [cadmpeg_asm::brep::incremental::AsmSlotChange],
        rev_tree: &'a row_snapshot::SlotRevisionTree,
    },
}

impl<'a> StepVersions<'a> {
    #[inline]
    fn len(self) -> usize {
        match self {
            Self::Live(versions) => versions.len(),
            Self::Planned {
                active_slot_count, ..
            } => active_slot_count,
        }
    }

    fn to_cow_versions(self) -> std::borrow::Cow<'a, SlotVersions> {
        match self {
            Self::Live(versions) => std::borrow::Cow::Borrowed(versions),
            Self::Planned { rev_tree, .. } => std::borrow::Cow::Owned(rev_tree.to_slot_versions()),
        }
    }
}

enum HotDecoded {
    Incremental(Box<cadmpeg_asm::brep::incremental::AsmStepOutput>),
    WholeLocal(Box<cadmpeg_asm::brep::LocalAsmBrep>),
}

impl StateDecoder<'_> {
    fn undo_state(&self, state: &DeltaStateView<'_>) {
        if let Some(slots) = self.pending_delta_slots.borrow_mut().as_mut() {
            slots.extend(
                state
                    .changes
                    .iter()
                    .filter_map(|change| change.new_ref().or_else(|| change.old_ref())),
            );
        }
        if self.oracle.borrow().is_some() {
            self.table.borrow_mut().undo(state);
        }
    }

    fn push_delta_slots(&self, slots: &[i64]) {
        if let Some(pending) = self.pending_delta_slots.borrow_mut().as_mut() {
            pending.extend_from_slice(slots);
        }
    }

    /// Production hot-path Head decode via `F3dEngineSnapshot` -> `InitialHeadSnapshot`.
    fn head_snapshot(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &SlotVersions,
        held: &HeadBodies<'_>,
    ) -> Result<Result<(Head, row_snapshot::InitialHeadSnapshot), String>, CodecError> {
        #[cfg(test)]
        if let Some(Decode::Model) = self.shadow.get() {
            return Ok(self.head(ctx, versions, held)?.map(|(head, records)| {
                let rows = row_snapshot::RowSnapshot::from_state_records(&records);
                (
                    head,
                    row_snapshot::InitialHeadSnapshot {
                        rows,
                        sequence: records.sequence,
                    },
                )
            }));
        }

        let oracle_before = self.should_run_shadow().then(|| ctx.checkpoint());
        let current = held.current;
        let decoded = match self.brep_hot(ctx, StepVersions::Live(versions), true)? {
            Ok(decoded) => decoded,
            Err(reason) => {
                if let Some(before) = oracle_before {
                    self.verify_head_shadow(&before, versions, held, &Err(reason.clone()));
                }
                return Ok(Err(format!("its head is not read ({reason})")));
            }
        };

        let result: Result<Result<(Head, row_snapshot::InitialHeadSnapshot), String>, CodecError> =
            match decoded {
                HotDecoded::Incremental(out) => {
                    let selector = self
                        .engine
                        .borrow()
                        .body_selector(self.blob.namespace, self.prefix);
                    let mut graph = BTreeMap::new();
                    for body in out.arenas().bodies().values() {
                        graph.insert(selector.select(&body.id)?, body.id.clone());
                    }
                    let bodies = graph.keys().cloned().collect::<BTreeSet<_>>();
                    if let Some(body) = current.iter().find(|body| !bodies.contains(*body)) {
                        Ok(Err(format!("its head holds no body {body}")))
                    } else {
                        let mut regions = BTreeSet::new();
                        {
                            let eng = self.engine.borrow();
                            for body in out.arenas().bodies().values() {
                                if eng.is_sketch_region_body(&body.id) {
                                    regions.insert(selector.select(&body.id)?);
                                }
                            }
                        }
                        let body_native_keys: Vec<cadmpeg_asm::brep::records::BodyNativeKey> =
                            out.body_native_keys().to_vec();
                        let mut keyed = BTreeMap::new();
                        let key_result = held.key_bodies(&body_native_keys);
                        match key_result {
                            Ok(found_keys) => {
                                for (key, body) in found_keys {
                                    keyed.insert(key, selector.select(body)?);
                                }
                                let selected = keyed.values().collect::<BTreeSet<_>>();
                                let mut working = BTreeMap::new();
                                let mut unnamed = bodies
                                    .iter()
                                    .filter(|body| {
                                        !(current.contains(*body)
                                            || selected.contains(body)
                                            || regions.contains(*body))
                                    })
                                    .cloned()
                                    .collect::<BTreeSet<_>>();
                                if !held.null_keys {
                                    for (body, slot) in working_bodies(&body_native_keys) {
                                        if let Some(body) = unnamed.take(&selector.select(body)?) {
                                            working.insert(body, slot);
                                        }
                                    }
                                }
                                let kept: Vec<BodyId> = current
                                    .iter()
                                    .filter_map(|body| graph.get(body).cloned())
                                    .collect();
                                let sequence = self.next_sequence();
                                Ok(self
                                    .retain_or_fresh_incremental(
                                        ctx, &out, &kept, false, false, sequence,
                                    )?
                                    .map(|rows| {
                                        (
                                            Head {
                                                bodies,
                                                consumed: keyed,
                                                unnamed,
                                                working,
                                            },
                                            row_snapshot::InitialHeadSnapshot { rows, sequence },
                                        )
                                    }))
                            }
                            Err(reason) => Ok(Err(reason)),
                        }
                    }
                }
                HotDecoded::WholeLocal(local) => {
                    let asm = local.into_inner();
                    let selector = engine::GraphBodySelector::Local {
                        namespace: self.blob.namespace,
                        prefix: self.prefix,
                    };
                    let mut graph = BTreeMap::new();
                    for body in &asm.bodies {
                        graph.insert(selector.select(&body.id)?, body.id.clone());
                    }
                    let bodies = graph.keys().cloned().collect::<BTreeSet<_>>();
                    if let Some(body) = current.iter().find(|body| !bodies.contains(*body)) {
                        Ok(Err(format!("its head holds no body {body}")))
                    } else {
                        let regions = crate::brep::graph_ops::sketch_region_bodies(&asm)
                            .iter()
                            .map(|body| selector.select(body))
                            .collect::<Result<BTreeSet<_>, _>>()?;
                        let mut keyed = BTreeMap::new();
                        match held.key_bodies(&asm.body_native_keys) {
                            Ok(found_keys) => {
                                for (key, body) in found_keys {
                                    keyed.insert(key, selector.select(body)?);
                                }
                                let selected = keyed.values().collect::<BTreeSet<_>>();
                                let mut working = BTreeMap::new();
                                let mut unnamed = bodies
                                    .iter()
                                    .filter(|body| {
                                        !(current.contains(*body)
                                            || selected.contains(body)
                                            || regions.contains(*body))
                                    })
                                    .cloned()
                                    .collect::<BTreeSet<_>>();
                                if !held.null_keys {
                                    for (body, slot) in working_bodies(&asm.body_native_keys) {
                                        if let Some(body) = unnamed.take(&selector.select(body)?) {
                                            working.insert(body, slot);
                                        }
                                    }
                                }
                                let kept: Vec<BodyId> = current
                                    .iter()
                                    .filter_map(|body| graph.get(body).cloned())
                                    .collect();
                                let sequence = self.next_sequence();
                                Ok(self
                                    .transfer_whole_local(ctx, asm, &kept, false, sequence)?
                                    .map(|rows| {
                                        (
                                            Head {
                                                bodies,
                                                consumed: keyed,
                                                unnamed,
                                                working,
                                            },
                                            row_snapshot::InitialHeadSnapshot { rows, sequence },
                                        )
                                    }))
                            }
                            Err(reason) => Ok(Err(reason)),
                        }
                    }
                }
            };
        let result = result?;

        if let Some(before) = oracle_before {
            self.verify_head_shadow(&before, versions, held, &result);
        }
        Ok(result)
    }

    /// Production hot-path state decode via `F3dEngineSnapshot` -> `RequestedSnapshot`.
    fn state_snapshot(
        &self,
        ctx: &DecodeContext<'_>,
        versions: StepVersions<'_>,
        (held, head, consumed): (&HeadBodies<'_>, &Head, &BTreeSet<u64>),
        charge: bool,
        follows: bool,
        predecoded: Option<step::PredecodedWaveStep<'_>>,
    ) -> Result<Result<row_snapshot::RequestedSnapshot, String>, CodecError> {
        #[cfg(test)]
        if let Some(Decode::Model) = self.shadow.get() {
            let cow = versions.to_cow_versions();
            return Ok(self
                .state(ctx, &cow, held, head, consumed, charge)?
                .map(|records| row_snapshot::RequestedSnapshot::from_state_records(&records)));
        }

        let oracle_before =
            (predecoded.is_none() && self.should_run_shadow()).then(|| ctx.checkpoint());

        let result = if let Some(wave) = predecoded {
            #[cfg(test)]
            let charged = charge && self.shadow.get().is_none();
            #[cfg(not(test))]
            let charged = charge;
            if charged && !self.budget.charge_by(versions.len()) {
                return Ok(Err(WORK_BOUND.to_owned()));
            }
            let already_accepted = *wave.accepted;
            let accepted = if !already_accepted {
                match self.engine.borrow_mut().accept_wave_step_output(
                    ctx,
                    wave.output,
                    wave.checkpoint,
                ) {
                    Ok(()) => {
                        *wave.accepted = true;
                        Ok(())
                    }
                    Err(err) => Err(err),
                }
            } else if wave.output.trace_totals().apply_to(ctx) {
                Ok(())
            } else {
                Err(engine::WaveStepAcceptError::ResourceLimit)
            };
            match accepted {
                Ok(()) => {
                    #[cfg(test)]
                    engine::note(|obs| obs.units += 1);
                    self.select_and_retain_incremental(
                        ctx,
                        wave.output,
                        (held, head, consumed),
                        follows,
                        already_accepted,
                    )?
                }
                Err(engine::WaveStepAcceptError::Links(reason)) => {
                    #[cfg(test)]
                    engine::note(|obs| obs.link_failures += 1);
                    Err(format!("its record table does not decode: {reason}"))
                }
                Err(
                    engine::WaveStepAcceptError::ResourceLimit
                    | engine::WaveStepAcceptError::NotInitialized,
                ) => {
                    // Wave step exceeded tight resource limits on `ctx` or snapshot
                    // was abandoned: fall back cleanly to transactional `Purpose::State`.
                    let checkpoint = self
                        .engine
                        .borrow_mut()
                        .abandon("wave step exceeded decode resource limits");
                    let cow = versions.to_cow_versions();
                    match self
                        .engine
                        .borrow_mut()
                        .retry_as_state_purpose_from_versions(
                            ctx,
                            checkpoint,
                            &cow,
                            self.archive,
                            &self.unit_source(),
                        ) {
                        Ok(engine::UnitDecodeResult::WholeLocal(local)) => {
                            #[cfg(test)]
                            engine::note(|obs| obs.state_purposes += 1);
                            self.select_and_transfer_whole_local(
                                ctx,
                                local.into_inner(),
                                held,
                                head,
                                consumed,
                                follows,
                            )?
                        }
                        Ok(_) => Err("its record table does not decode".to_owned()),
                        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                        Err(error) => Err(format!("its record table does not decode: {error}")),
                    }
                }
            }
        } else {
            let decoded = match self.brep_hot(ctx, versions, charge)? {
                Ok(decoded) => decoded,
                Err(reason) => {
                    if let Some(before) = oracle_before {
                        let cow = versions.to_cow_versions();
                        self.verify_state_shadow(
                            &before,
                            &cow,
                            held,
                            head,
                            consumed,
                            &Err(reason.clone()),
                        );
                    }
                    return Ok(Err(reason));
                }
            };
            match decoded {
                HotDecoded::Incremental(out) => self.select_and_retain_incremental(
                    ctx,
                    &out,
                    (held, head, consumed),
                    follows,
                    false,
                )?,
                HotDecoded::WholeLocal(local) => self.select_and_transfer_whole_local(
                    ctx,
                    local.into_inner(),
                    held,
                    head,
                    consumed,
                    follows,
                )?,
            }
        };

        if let Some(before) = oracle_before {
            let cow = versions.to_cow_versions();
            self.verify_state_shadow(&before, &cow, held, head, consumed, &result);
        }
        Ok(result)
    }

    fn select_and_retain_incremental(
        &self,
        ctx: &DecodeContext<'_>,
        out: &cadmpeg_asm::brep::incremental::AsmStepOutput,
        (held, head, consumed): (&HeadBodies<'_>, &Head, &BTreeSet<u64>),
        follows: bool,
        skip_manifest: bool,
    ) -> Result<Result<row_snapshot::RequestedSnapshot, String>, CodecError> {
        let selector = self
            .engine
            .borrow()
            .body_selector(self.blob.namespace, self.prefix);
        let kept_consumed: BTreeSet<&BodyId> = consumed
            .iter()
            .chain(held.unconsumed)
            .filter_map(|key| head.consumed.get(key))
            .collect();
        let mut kept = Vec::new();
        {
            let eng = self.engine.borrow();
            for body in out.arenas().bodies().values() {
                let id = selector.select(&body.id)?;
                if held.current.contains(&id)
                    || kept_consumed.contains(&id)
                    || held.unnamed && head.unnamed.contains(&id)
                    || !(head.bodies.contains(&id) || eng.is_sketch_region_body(&body.id))
                {
                    kept.push(body.id.clone());
                }
            }
        }
        let sequence = self.next_sequence();
        Ok(self
            .retain_or_fresh_incremental(ctx, out, &kept, follows, skip_manifest, sequence)?
            .map(|rows| row_snapshot::RequestedSnapshot::from_rows(rows, sequence)))
    }

    fn select_and_transfer_whole_local(
        &self,
        ctx: &DecodeContext<'_>,
        asm: AsmBrep,
        held: &HeadBodies<'_>,
        head: &Head,
        consumed: &BTreeSet<u64>,
        follows: bool,
    ) -> Result<Result<row_snapshot::RequestedSnapshot, String>, CodecError> {
        let selector = engine::GraphBodySelector::Local {
            namespace: self.blob.namespace,
            prefix: self.prefix,
        };
        let mut regions = None;
        let kept_consumed: BTreeSet<&BodyId> = consumed
            .iter()
            .chain(held.unconsumed)
            .filter_map(|key| head.consumed.get(key))
            .collect();
        let mut kept = Vec::new();
        for body in &asm.bodies {
            let id = selector.select(&body.id)?;
            if held.current.contains(&id)
                || kept_consumed.contains(&id)
                || held.unnamed && head.unnamed.contains(&id)
                || !(head.bodies.contains(&id)
                    || regions
                        .get_or_insert_with(|| crate::brep::graph_ops::sketch_region_bodies(&asm))
                        .contains(&body.id))
            {
                kept.push(body.id.clone());
            }
        }
        let sequence = self.next_sequence();
        Ok(self
            .transfer_whole_local(ctx, asm, &kept, follows, sequence)?
            .map(|rows| row_snapshot::RequestedSnapshot::from_rows(rows, sequence)))
    }

    fn next_sequence(&self) -> u64 {
        let sequence = self.sequence.get();
        #[cfg(test)]
        if self.shadow.get().is_none() {
            self.sequence.set(sequence + 1);
        }
        #[cfg(not(test))]
        self.sequence.set(sequence + 1);
        sequence
    }

    fn brep_hot(
        &self,
        ctx: &DecodeContext<'_>,
        versions: StepVersions<'_>,
        charge: bool,
    ) -> Result<Result<HotDecoded, String>, CodecError> {
        #[cfg(test)]
        let charged = charge && self.shadow.get().is_none();
        #[cfg(not(test))]
        let charged = charge;
        if charged && !self.budget.charge_by(versions.len()) {
            return Ok(Err(WORK_BOUND.to_owned()));
        }

        let delta_slots = self.pending_delta_slots.borrow_mut().replace(Vec::new());
        let source = self.unit_source();
        let outcome = match versions {
            StepVersions::Live(live) => self.engine.borrow_mut().decode_unit_from_versions(
                ctx,
                live,
                delta_slots.as_deref(),
                self.archive,
                &source,
                self.unit_workers,
            ),
            StepVersions::Planned {
                delta_slots: planned_slots,
                delta_changes,
                rev_tree,
                ..
            } => self.engine.borrow_mut().decode_unit_from_planned(
                ctx,
                (
                    delta_slots.as_deref(),
                    planned_slots,
                    delta_changes,
                    rev_tree,
                ),
                self.archive,
                &source,
                self.unit_workers,
            ),
        };
        self.carriers.end_table();
        match outcome {
            engine::HotUnitOutcome::IncompleteTable => {
                Ok(Err("its record table is incomplete".to_owned()))
            }
            engine::HotUnitOutcome::Result(engine::UnitDecodeResult::Incremental(out)) => {
                #[cfg(test)]
                engine::note(|obs| obs.units += 1);
                Ok(Ok(HotDecoded::Incremental(out)))
            }
            engine::HotUnitOutcome::Result(engine::UnitDecodeResult::DecodeFailed(reason)) => {
                #[cfg(test)]
                engine::note(|obs| obs.link_failures += 1);
                Ok(Err(format!("its record table does not decode: {reason}")))
            }
            engine::HotUnitOutcome::Result(engine::UnitDecodeResult::RetryAsStatePurpose(
                checkpoint,
            )) => {
                #[cfg(test)]
                engine::note(|obs| obs.state_purposes += 1);
                let cow = versions.to_cow_versions();
                let retried = self
                    .engine
                    .borrow_mut()
                    .retry_as_state_purpose_from_versions(
                        ctx,
                        checkpoint,
                        &cow,
                        self.archive,
                        &source,
                    );
                self.carriers.end_table();
                match retried {
                    Ok(engine::UnitDecodeResult::WholeLocal(local)) => {
                        Ok(Ok(HotDecoded::WholeLocal(local)))
                    }
                    Ok(_) => Ok(Err("its record table does not decode".to_owned())),
                    Err(error @ CodecError::ResourceLimit(_)) => Err(error),
                    Err(error) => Ok(Err(format!("its record table does not decode: {error}"))),
                }
            }
            engine::HotUnitOutcome::Result(engine::UnitDecodeResult::WholeLocal(local)) => {
                Ok(Ok(HotDecoded::WholeLocal(local)))
            }
        }
    }

    fn retain_or_fresh_incremental(
        &self,
        ctx: &DecodeContext<'_>,
        out: &cadmpeg_asm::brep::incremental::AsmStepOutput,
        kept: &[BodyId],
        follows: bool,
        skip_manifest: bool,
        sequence: u64,
    ) -> Result<Result<row_snapshot::RowSnapshot, String>, CodecError> {
        let arena = DecodeArena::new();
        let mut stage1: Option<(row_snapshot::RowSnapshot, bool)> = None;
        let tx = ctx.try_transaction(&arena, |attempt| {
            stage1 = self.engine.borrow_mut().retain_and_admit(
                attempt,
                out,
                kept,
                self.prefix,
                skip_manifest,
            )?;
            if stage1.is_none() {
                return Err(CodecError::malformed("duplicate live entity keys"));
            }
            Ok::<_, CodecError>(())
        });
        if tx.is_ok() {
            if let Some((snapshot, is_live_eligible)) = stage1 {
                record_transfer_eligibility(follows, is_live_eligible);
                return Ok(Ok(snapshot));
            }
        }
        // Stage-1 rolled back: invalidate retention cache and fall back to Stage-2 Fresh!
        self.engine.borrow_mut().invalidate_retention();
        #[cfg(test)]
        engine::note(|obs| obs.transfers.push(engine::TransferEligibility::Fresh));
        let asm = out.to_asm_brep_for_oracle();
        let scoped = self.engine.borrow().is_scoped();
        let fresh_res = if scoped {
            self.fresh_scoped(ctx, asm, kept, sequence)?
        } else {
            self.fresh(ctx, asm, kept, sequence)?
        };
        Ok(fresh_res.map(|rec| row_snapshot::RowSnapshot::from_state_records(&rec)))
    }

    /// Transfers a `Purpose::State` fallback (`WholeLocal`, `OriginAvailability::AllNew`)
    /// preserving decoupled `OriginAvailability` × `TransferEligibility`:
    /// Stage 1 runs with `attributes = 0` (`LivePatch` when `follows && unique && !has_subsets`
    /// else `FullPatch`), rolling back to Stage 2 `Fresh` (`attributes = asm.attributes.len()`)
    /// ONLY if Stage 1 fails.
    fn transfer_whole_local(
        &self,
        ctx: &DecodeContext<'_>,
        asm: AsmBrep,
        kept: &[BodyId],
        follows: bool,
        sequence: u64,
    ) -> Result<Result<row_snapshot::RowSnapshot, String>, CodecError> {
        let helix_axes_assumed = asm.stats.helix_axes_assumed;
        let mut brep = Brep::from_asm(asm)?;
        brep.retain_bodies(ctx, kept)?;
        if let Some(namespace) = self.blob.namespace {
            brep.qualify_ids(ctx, cadmpeg_f3d_native::ids::ID_FORMAT, namespace)?;
        }
        let has_subsets = brep.asm.procedural_curves.iter().any(|(_, pc)| {
            matches!(
                pc.definition(),
                cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(_)
            )
        });
        let mut scratch = CadIr::empty();
        scratch.tolerances = *self.tolerances;
        let mut notes = Vec::new();
        let admitted = cadmpeg_asm::brep::transfer::transfer_geometry(
            ctx,
            &mut scratch.geometry,
            &mut brep.asm,
            0,
        )
        .and_then(|()| geometry_admission::admit_noted(ctx, &mut scratch, &mut notes));
        match admitted {
            Ok(projected_ends) => {
                let mut records = StateRecords {
                    records: scratch.geometry,
                    projected_ends,
                    unknowns: brep.asm.unknowns,
                    notes,
                    helix_axes_assumed,
                    sequence,
                    dirty: None,
                    prior: None,
                };
                records = self.qualify(ctx, records)?;
                let is_live_eligible = !has_subsets && records.records.subds.is_empty();
                record_transfer_eligibility(follows, is_live_eligible);
                Ok(Ok(row_snapshot::RowSnapshot::from_state_records(&records)))
            }
            Err(error @ CodecError::ResourceLimit(_)) => Err(error),
            Err(error) => {
                #[cfg(test)]
                engine::note(|obs| obs.transfers.push(engine::TransferEligibility::Fresh));
                Ok(Err(format!("its records do not transfer: {error}")))
            }
        }
    }

    /// Stage-2 `Fresh` fallback for an `AsmBrep` already minted with a validated
    /// `BrepIdScope`: skips double qualification while replaying the exact
    /// `enter_nested("rewrite F3D BREP typed fields")` recursion-depth check.
    fn fresh_scoped(
        &self,
        ctx: &DecodeContext<'_>,
        asm: AsmBrep,
        kept: &[BodyId],
        sequence: u64,
    ) -> Result<Result<StateRecords, String>, CodecError> {
        let helix_axes_assumed = asm.stats.helix_axes_assumed;
        let mut brep = Brep::from_asm(asm)?;
        brep.retain_bodies(ctx, kept)?;
        if self.blob.namespace.is_some() {
            let _depth = ctx.enter_nested("rewrite F3D BREP typed fields")?;
        }
        let mut scratch = CadIr::empty();
        scratch.tolerances = *self.tolerances;
        let attributes = brep.asm.attributes.len();
        let mut notes = Vec::new();
        let admitted = cadmpeg_asm::brep::transfer::transfer_geometry(
            ctx,
            &mut scratch.geometry,
            &mut brep.asm,
            attributes,
        )
        .and_then(|()| geometry_admission::admit_noted(ctx, &mut scratch, &mut notes));
        match admitted {
            Ok(projected_ends) => {
                let records = StateRecords {
                    records: scratch.geometry,
                    projected_ends,
                    unknowns: brep.asm.unknowns,
                    notes,
                    helix_axes_assumed,
                    sequence,
                    dirty: None,
                    prior: None,
                };
                Ok(Ok(self.qualify(ctx, records)?))
            }
            Err(error @ CodecError::ResourceLimit(_)) => Err(error),
            Err(error) => Ok(Err(format!("its records do not transfer: {error}"))),
        }
    }

    fn should_run_shadow(&self) -> bool {
        #[cfg(test)]
        if self.shadow.get().is_some() {
            return false;
        }
        self.oracle.borrow().is_some()
    }

    fn verify_head_shadow(
        &self,
        before: &cadmpeg_core::decode::DecodeCheckpoint,
        versions: &SlotVersions,
        held: &HeadBodies<'_>,
        hot: &Result<(Head, row_snapshot::InitialHeadSnapshot), String>,
    ) {
        if let Err(reason) = hot {
            if reason == WORK_BOUND {
                return;
            }
        }
        let saved_oracle = self.oracle.borrow_mut().take();
        let saved_seq = self.sequence.get();
        let arena = DecodeArena::new();
        let legacy_ctx = before.resume(&arena);
        #[cfg(test)]
        let saved_obs = engine::observed();
        #[cfg(test)]
        let saved_forced = engine::forced();
        let legacy = self.head_legacy_for_oracle(&legacy_ctx, versions, held);
        #[cfg(test)]
        {
            engine::restore_observed(saved_obs);
            engine::force_unit_failures(saved_forced.0, saved_forced.1);
        }
        self.sequence.set(saved_seq);
        *self.oracle.borrow_mut() = saved_oracle;
        if let Ok(legacy) = legacy {
            match (hot, &legacy) {
                (Ok((hot_head, hot_snap)), Ok((leg_head, leg_rec))) => {
                    assert_eq!(
                        hot_head.bodies, leg_head.bodies,
                        "F3D PR-3D shadow oracle: head bodies differ on {}",
                        self.blob.stream
                    );
                    assert_eq!(
                        hot_head.consumed, leg_head.consumed,
                        "F3D PR-3D shadow oracle: head consumed differ on {}",
                        self.blob.stream
                    );
                    assert_eq!(
                        hot_head.unnamed, leg_head.unnamed,
                        "F3D PR-3D shadow oracle: head unnamed differ on {}",
                        self.blob.stream
                    );
                    assert_eq!(
                        hot_head.working, leg_head.working,
                        "F3D PR-3D shadow oracle: head working differ on {}",
                        self.blob.stream
                    );
                    assert_snapshot_matches_legacy(&hot_snap.rows, leg_rec, self.blob.stream);
                }
                (Err(_), Err(_)) => {}
                (Ok(_), Err(_)) if legacy_ctx.resource_refusal().is_some() => {}
                (hot_res, leg_res) => {
                    assert_eq!(
                        hot_res.as_ref().err(),
                        leg_res.as_ref().err(),
                        "F3D PR-3D shadow oracle: head outcome differs on {}",
                        self.blob.stream
                    );
                }
            }
        }
    }

    fn verify_state_shadow(
        &self,
        before: &cadmpeg_core::decode::DecodeCheckpoint,
        versions: &SlotVersions,
        held: &HeadBodies<'_>,
        head: &Head,
        consumed: &BTreeSet<u64>,
        hot: &Result<row_snapshot::RequestedSnapshot, String>,
    ) {
        if let Err(reason) = hot {
            if reason == WORK_BOUND {
                return;
            }
        }
        let saved_oracle = self.oracle.borrow_mut().take();
        let saved_seq = self.sequence.get();
        let arena = DecodeArena::new();
        let legacy_ctx = before.resume(&arena);
        #[cfg(test)]
        let saved_obs = engine::observed();
        #[cfg(test)]
        let saved_forced = engine::forced();
        let legacy = self.state(&legacy_ctx, versions, held, head, consumed, false);
        #[cfg(test)]
        {
            engine::restore_observed(saved_obs);
            engine::force_unit_failures(saved_forced.0, saved_forced.1);
        }
        self.sequence.set(saved_seq);
        *self.oracle.borrow_mut() = saved_oracle;
        if let Ok(legacy) = legacy {
            match (hot, &legacy) {
                (Ok(hot_snap), Ok(leg_rec)) => {
                    assert_snapshot_matches_legacy(&hot_snap.rows, leg_rec, self.blob.stream);
                }
                (Err(_), Err(_)) => {}
                (Ok(_), Err(_)) if legacy_ctx.resource_refusal().is_some() => {}
                (hot_res, leg_res) => {
                    assert_eq!(
                        hot_res.as_ref().err(),
                        leg_res.as_ref().err(),
                        "F3D PR-3D shadow oracle: state outcome differs on {}",
                        self.blob.stream
                    );
                }
            }
        }
    }

    fn head_legacy_for_oracle(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &SlotVersions,
        held: &HeadBodies<'_>,
    ) -> Result<Result<(Head, StateRecords), String>, CodecError> {
        let current = held.current;
        let (asm, origins) = match self.brep(ctx, versions, false)? {
            Ok(decoded) => decoded,
            Err(reason) => return Ok(Err(format!("its head is not read ({reason})"))),
        };
        let mut graph = BTreeMap::new();
        for body in &asm.bodies {
            graph.insert(self.qualified(&body.id)?, body.id.clone());
        }
        let bodies = graph.keys().cloned().collect::<BTreeSet<_>>();
        if let Some(body) = current.iter().find(|body| !bodies.contains(*body)) {
            return Ok(Err(format!("its head holds no body {body}")));
        }
        let regions = crate::brep::graph_ops::sketch_region_bodies(&asm)
            .iter()
            .map(|body| self.qualified(body))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let mut keyed = BTreeMap::new();
        match held.key_bodies(&asm.body_native_keys) {
            Ok(bodies) => {
                for (key, body) in bodies {
                    keyed.insert(key, self.qualified(body)?);
                }
            }
            Err(reason) => return Ok(Err(reason)),
        }
        let selected = keyed.values().collect::<BTreeSet<_>>();
        let mut working = BTreeMap::new();
        let mut unnamed = bodies
            .iter()
            .filter(|body| {
                !(current.contains(*body) || selected.contains(body) || regions.contains(*body))
            })
            .cloned()
            .collect::<BTreeSet<_>>();
        if !held.null_keys {
            for (body, slot) in working_bodies(&asm.body_native_keys) {
                if let Some(body) = unnamed.take(&self.qualified(body)?) {
                    working.insert(body, slot);
                }
            }
        }
        let kept = current
            .iter()
            .filter_map(|body| graph.get(body).cloned())
            .collect::<Vec<_>>();
        Ok(self
            .records(ctx, asm, origins.origins(), &kept)?
            .map(|records| {
                (
                    Head {
                        bodies,
                        consumed: keyed,
                        unnamed,
                        working,
                    },
                    records,
                )
            }))
    }

    #[cfg(test)]
    fn head(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &SlotVersions,
        held: &HeadBodies<'_>,
    ) -> Result<Result<(Head, StateRecords), String>, CodecError> {
        let current = held.current;
        let (asm, origins) = match self.brep(ctx, versions, true)? {
            Ok(decoded) => decoded,
            Err(reason) => return Ok(Err(format!("its head is not read ({reason})"))),
        };
        let mut graph = BTreeMap::new();
        for body in &asm.bodies {
            graph.insert(self.qualified(&body.id)?, body.id.clone());
        }
        let bodies = graph.keys().cloned().collect::<BTreeSet<_>>();
        if let Some(body) = current.iter().find(|body| !bodies.contains(*body)) {
            return Ok(Err(format!("its head holds no body {body}")));
        }
        let regions = crate::brep::graph_ops::sketch_region_bodies(&asm)
            .iter()
            .map(|body| self.qualified(body))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let mut keyed = BTreeMap::new();
        match held.key_bodies(&asm.body_native_keys) {
            Ok(bodies) => {
                for (key, body) in bodies {
                    keyed.insert(key, self.qualified(body)?);
                }
            }
            Err(reason) => return Ok(Err(reason)),
        }
        let selected = keyed.values().collect::<BTreeSet<_>>();
        let mut working = BTreeMap::new();
        let mut unnamed = bodies
            .iter()
            .filter(|body| {
                !(current.contains(*body) || selected.contains(body) || regions.contains(*body))
            })
            .cloned()
            .collect::<BTreeSet<_>>();
        if !held.null_keys {
            for (body, slot) in working_bodies(&asm.body_native_keys) {
                if let Some(body) = unnamed.take(&self.qualified(body)?) {
                    working.insert(body, slot);
                }
            }
        }
        let kept = current
            .iter()
            .filter_map(|body| graph.get(body).cloned())
            .collect::<Vec<_>>();
        Ok(self
            .records(ctx, asm, origins.origins(), &kept)?
            .map(|records| {
                (
                    Head {
                        bodies,
                        consumed: keyed,
                        unnamed,
                        working,
                    },
                    records,
                )
            }))
    }

    fn state(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &SlotVersions,
        held: &HeadBodies<'_>,
        head: &Head,
        consumed: &BTreeSet<u64>,
        charge: bool,
    ) -> Result<Result<StateRecords, String>, CodecError> {
        let (asm, origins) = match self.brep(ctx, versions, charge)? {
            Ok(decoded) => decoded,
            Err(reason) => return Ok(Err(reason)),
        };
        let mut regions = None;
        let kept_consumed = consumed
            .iter()
            .chain(held.unconsumed)
            .filter_map(|key| head.consumed.get(key))
            .collect::<BTreeSet<_>>();
        let mut kept = Vec::new();
        for body in &asm.bodies {
            let id = self.qualified(&body.id)?;
            if held.current.contains(&id)
                || kept_consumed.contains(&id)
                || held.unnamed && head.unnamed.contains(&id)
                || !(head.bodies.contains(&id)
                    || regions
                        .get_or_insert_with(|| crate::brep::graph_ops::sketch_region_bodies(&asm))
                        .contains(&body.id))
            {
                kept.push(body.id.clone());
            }
        }
        self.records(ctx, asm, origins.origins(), &kept)
    }

    fn qualified(&self, body: &BodyId) -> Result<BodyId, CodecError> {
        engine::GraphBodySelector::for_scope(None, self.blob.namespace, self.prefix).select(body)
    }

    fn brep(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &SlotVersions,
        charge: bool,
    ) -> Result<Result<(AsmBrep, engine::OriginAvailability), String>, CodecError> {
        #[cfg(test)]
        let charged = charge && self.shadow.get().is_none();
        #[cfg(not(test))]
        let charged = charge;
        if charged && !self.budget.charge_by(versions.len()) {
            return Ok(Err(WORK_BOUND.to_owned()));
        }
        let mut patched = self.table.borrow_mut();
        let table_delta = patched.records_and_changes_from(versions, self.archive);
        #[cfg(test)]
        if let table::StateArchive::Legacy(legacy) = self.archive {
            let hashed = versions
                .iter()
                .collect::<cadmpeg_f3d_native::history_records::fast_map::FastMap<i64, i64>>();
            let fresh = super::history_bodies::materialize_hashed_table(&hashed, legacy);
            assert_eq!(
                table_delta.as_ref().map(|(table, _)| table
                    .iter()
                    .map(|r| table::Identity::of(r.as_ref()))
                    .collect::<Vec<_>>()),
                fresh.as_ref().map(|fresh| fresh
                    .iter()
                    .copied()
                    .map(table::Identity::of)
                    .collect()),
                "a patched record table differs from the table of its revisions"
            );
        }
        let Some((table, delta)) = table_delta else {
            return Ok(Err("its record table is incomplete".to_owned()));
        };
        let decoded = self.by_unit(ctx, table, delta);
        self.carriers.end_table();
        match decoded {
            Ok(decoded) => Ok(Ok(decoded)),
            Err(error @ CodecError::ResourceLimit(_)) => Err(error),
            Err(error) => Ok(Err(format!("its record table does not decode: {error}"))),
        }
    }

    fn by_unit(
        &self,
        ctx: &DecodeContext<'_>,
        table: &[table::TableRecord<'_>],
        delta: TableDelta<'_>,
    ) -> Result<(AsmBrep, engine::OriginAvailability), CodecError> {
        #[cfg(test)]
        if let Some(Decode::Model) = self.shadow.get() {
            return crate::brep::decode_state_as_model(
                ctx,
                table,
                self.blob.bytes,
                self.header,
                &self.carriers,
                self.blob.stream,
            )
            .map(|asm| (asm, engine::OriginAvailability::AllNew));
        }
        let mut patch = self.patch.borrow_mut();
        let units = &mut patch.get_or_insert_with(patch::Patch::default).units;
        let mut oracle = self.oracle.borrow_mut();
        let before = oracle.as_ref().map(|_| ctx.checkpoint());
        #[cfg(test)]
        if engine::forced_unit_failure() {
            return self.by_state(
                ctx,
                units,
                (table, delta),
                oracle.as_mut().zip(before.as_ref()),
                engine::UnitFailure::Forced,
            );
        }
        let arena = DecodeArena::new();
        let decoded = ctx.try_transaction(&arena, |attempt| {
            units.decode_delta_with_workers(
                attempt,
                table,
                delta,
                Source {
                    bytes: self.blob.bytes,
                    header: Some(self.header),
                    carriers: &self.carriers,
                    stream: self.blob.stream,
                    format: cadmpeg_f3d_native::ids::ID_FORMAT,
                },
                self.unit_workers,
            )
        });
        let decoded = match decoded {
            Ok(decoded) => decoded,
            Err(failure) => {
                let unit = match failure {
                    Rollback::Unfit | Rollback::Failed(CodecError::ResourceLimit(_)) => {
                        engine::UnitFailure::Unfit
                    }
                    Rollback::Failed(error) => engine::UnitFailure::Failed(error.to_string()),
                };
                return self.by_state(
                    ctx,
                    units,
                    (table, delta),
                    oracle.as_mut().zip(before.as_ref()),
                    unit,
                );
            }
        };
        let Decoded { graph, origins } = decoded;
        #[cfg(test)]
        if let Some(oracle) = oracle.as_mut() {
            oracle.legacy_usage = Some(ctx.usage());
        }
        let linked = new_links(&graph, &origins);
        if let (Some(oracle), Some(before)) = (oracle.as_mut(), &before) {
            engine::verify(oracle.observe(
                before,
                (table, delta),
                &self.unit_source(),
                engine::LegacyUnit::Decoded {
                    graph: &graph,
                    linked: linked.as_ref().map_err(ToString::to_string).copied(),
                },
            ));
        }
        linked?;
        Ok((
            graph,
            engine::OriginAvailability::Incremental(Box::new(origins)),
        ))
    }

    /// The decode of `table` for its state, after its unit decode failed for
    /// `unit`.
    fn by_state(
        &self,
        ctx: &DecodeContext<'_>,
        units: &mut StreamUnits,
        (table, delta): (&[table::TableRecord<'_>], TableDelta<'_>),
        oracle: Option<(
            &mut engine::ShadowOracle,
            &cadmpeg_core::decode::DecodeCheckpoint,
        )>,
        unit: engine::UnitFailure,
    ) -> Result<(AsmBrep, engine::OriginAvailability), CodecError> {
        *units = StreamUnits::new();
        let state = crate::brep::decode_state(
            ctx,
            table,
            self.blob.bytes,
            self.header,
            &self.carriers,
            self.blob.stream,
        );
        if let Some((oracle, before)) = oracle {
            engine::verify(oracle.observe(
                before,
                (table, delta),
                &self.unit_source(),
                engine::LegacyUnit::StatePurpose {
                    unit,
                    state: state.as_ref().map_err(ToString::to_string),
                },
            ));
        }
        state.map(|asm| (asm, engine::OriginAvailability::AllNew))
    }

    fn unit_source(&self) -> engine::UnitSource<'_, '_> {
        engine::UnitSource {
            bytes: self.blob.bytes,
            header: self.header,
            carriers: &self.carriers,
            stream: self.blob.stream,
        }
    }

    fn records(
        &self,
        ctx: &DecodeContext<'_>,
        asm: AsmBrep,
        origins: Option<&Origins>,
        kept: &[BodyId],
    ) -> Result<Result<StateRecords, String>, CodecError> {
        let sequence = self.sequence.get();
        #[cfg(test)]
        if let Some(Decode::Model) = self.shadow.get() {
            return self.fresh(ctx, asm, kept, sequence);
        }
        #[cfg(test)]
        if self.shadow.get().is_none() {
            self.sequence.set(sequence + 1);
        }
        #[cfg(not(test))]
        self.sequence.set(sequence + 1);
        let mut patch = self.patch.take().unwrap_or_default();
        let records = match self.patched(ctx, &mut patch, &asm, origins, kept, sequence) {
            Some(patched) => {
                #[cfg(test)]
                engine::note(|observed| observed.transfers.push(patched.transfer()));
                let records = patch.commit(asm, patched, origins);
                *self.patch.borrow_mut() = Some(patch);
                Ok(Ok(records))
            }
            None => {
                #[cfg(test)]
                engine::note(|observed| {
                    observed.transfers.push(engine::TransferEligibility::Fresh);
                });
                self.fresh(ctx, asm, kept, sequence)
            }
        };
        #[cfg(test)]
        if let (Ok(Ok(records)), None) = (&records, self.shadow.get()) {
            let mut last = self.last.borrow_mut();
            if let (Some(dirty), Some(before)) = (&records.dirty, last.as_ref()) {
                patch::verify(dirty, before, &records.records);
            }
            *last = Some(records.records.clone());
        }
        records
    }

    fn patched(
        &self,
        ctx: &DecodeContext<'_>,
        patch: &mut patch::Patch,
        asm: &AsmBrep,
        origins: Option<&Origins>,
        kept: &[BodyId],
        sequence: u64,
    ) -> Option<patch::Patched> {
        let arena = DecodeArena::new();
        let mut patched = None;
        let result = ctx.try_transaction(&arena, |attempt| {
            patched = Some(patch.records(attempt, self, asm, origins, kept, sequence)?);
            Ok::<_, CodecError>(())
        });
        if result.is_ok() {
            return patched;
        }
        if let Some(records) = patched?.restore() {
            *self.prior.borrow_mut() = Some(records);
        }
        None
    }

    fn fresh(
        &self,
        ctx: &DecodeContext<'_>,
        asm: AsmBrep,
        kept: &[BodyId],
        sequence: u64,
    ) -> Result<Result<StateRecords, String>, CodecError> {
        let helix_axes_assumed = asm.stats.helix_axes_assumed;
        let mut brep = Brep::from_asm(asm)?;
        brep.retain_bodies(ctx, kept)?;
        if let Some(namespace) = self.blob.namespace {
            brep.qualify_ids(ctx, cadmpeg_f3d_native::ids::ID_FORMAT, namespace)?;
        }
        let mut scratch = CadIr::empty();
        scratch.tolerances = *self.tolerances;
        let attributes = brep.asm.attributes.len();
        let mut notes = Vec::new();
        let admitted = cadmpeg_asm::brep::transfer::transfer_geometry(
            ctx,
            &mut scratch.geometry,
            &mut brep.asm,
            attributes,
        )
        .and_then(|()| geometry_admission::admit_noted(ctx, &mut scratch, &mut notes));
        match admitted {
            Ok(projected_ends) => {
                let records = StateRecords {
                    records: scratch.geometry,
                    projected_ends,
                    unknowns: brep.asm.unknowns,
                    notes,
                    helix_axes_assumed,
                    sequence,
                    dirty: None,
                    prior: None,
                };
                Ok(Ok(self.qualify(ctx, records)?))
            }
            Err(error @ CodecError::ResourceLimit(_)) => Err(error),
            Err(error) => Ok(Err(format!("its records do not transfer: {error}"))),
        }
    }

    fn qualify(
        &self,
        ctx: &DecodeContext<'_>,
        mut records: StateRecords,
    ) -> Result<StateRecords, CodecError> {
        prefix_records(
            ctx,
            self.prefix,
            &mut records.records,
            &mut records.unknowns,
            &mut records.notes,
        )?;
        Ok(records)
    }
}

/// `check_links` over the attributes of `graph` that `origins` makes new, in
/// row order.
fn new_links(graph: &AsmBrep, origins: &Origins) -> Result<(), CodecError> {
    match &origins.attributes {
        ArenaOrigins::Identity(_) => Ok(()),
        ArenaOrigins::PrefixIdentity {
            prefix_len,
            segments,
            ..
        } => {
            let mut cursor = cadmpeg_core::decode::index_from_u32(*prefix_len);
            for seg in segments {
                match seg {
                    TailSegment::Copy { len, .. } => {
                        cursor += cadmpeg_core::decode::index_from_u32(*len);
                    }
                    TailSegment::Rows(tail) => {
                        let end = cursor + tail.len();
                        crate::brep::check_links(
                            graph.attributes[cursor..end]
                                .iter()
                                .zip(tail)
                                .filter(|(_, origin)| **origin == NEW)
                                .map(|(attribute, _)| attribute),
                        )?;
                        cursor = end;
                    }
                }
            }
            Ok(())
        }
        ArenaOrigins::Full(vec) => crate::brep::check_links(
            graph
                .attributes
                .iter()
                .zip(vec)
                .filter(|(_, origin)| **origin == NEW)
                .map(|(attribute, _)| attribute),
        ),
    }
}

fn prefixed(prefix: &str, id: &str) -> String {
    id.strip_prefix("f3d:")
        .map_or_else(|| id.to_owned(), |local| format!("f3d:{prefix}{local}"))
}

fn prefix_note(prefix: &str, note: &mut Note) {
    if prefix.is_empty() {
        return;
    }
    let id = match note {
        Note::LineEndpointOffCarrier { edge, .. } => edge,
        Note::SupportChart { curve, .. } | Note::SpringPcurve { curve } => curve,
    };
    *id = prefixed(prefix, id);
}

fn prefix_records(
    ctx: &DecodeContext<'_>,
    prefix: &str,
    records: &mut Topology,
    unknowns: &mut Vec<UnknownRecord>,
    notes: &mut [Note],
) -> Result<(), CodecError> {
    if prefix.is_empty() {
        return Ok(());
    }
    let mut map = IdentityMap::new(|id: &str| Ok(prefixed(prefix, id)));
    *records = std::mem::take(records).rewrite_identities(ctx, &mut map)?;
    *unknowns = std::mem::take(unknowns).rewrite_identities(ctx, &mut map)?;
    map.finish()?;
    for note in notes {
        prefix_note(prefix, note);
    }
    Ok(())
}

/// Verifies exact 0-diff parity between the production `F3dEngineSnapshot`
/// [`row_snapshot::RowSnapshot`] and the legacy `StreamUnits + Patch`
/// [`StateRecords`]. Runs only when [`engine::shadow_oracle`] is active.
fn assert_snapshot_matches_legacy(
    hot: &row_snapshot::RowSnapshot,
    legacy: &StateRecords,
    stream: &str,
) {
    assert_eq!(
        hot.logical_entity_count,
        legacy.records.entity_count(),
        "F3D PR-3D shadow oracle: logical_entity_count differs on {stream}"
    );
    assert_eq!(
        hot.arenas.to_topology(),
        legacy.records,
        "F3D PR-3D shadow oracle: retained topology differs on {stream}"
    );
    assert_eq!(
        hot.target_meta.unknowns.as_ref(),
        legacy.unknowns.as_slice(),
        "F3D PR-3D shadow oracle: unknowns differ on {stream}"
    );
    assert_eq!(
        hot.target_meta.notes.as_ref(),
        legacy.notes.as_slice(),
        "F3D PR-3D shadow oracle: notes differ on {stream}"
    );
    assert_eq!(
        hot.target_meta.projected_ends, legacy.projected_ends,
        "F3D PR-3D shadow oracle: projected_ends differ on {stream}"
    );
    assert_eq!(
        hot.target_meta.helix_axes_assumed, legacy.helix_axes_assumed,
        "F3D PR-3D shadow oracle: helix_axes_assumed differ on {stream}"
    );
}

#[cfg(test)]
impl StateDecoder<'_> {
    fn check_state<T: PartialEq + std::fmt::Debug>(
        &self,
        ctx: &DecodeContext<'_>,
        decode: impl Fn(&DecodeContext<'_>) -> Result<Result<T, String>, CodecError>,
    ) {
        let run = |how| {
            self.shadow.set(Some(how));
            let arena = DecodeArena::new();
            let local = ctx.checkpoint().resume(&arena);
            let out = decode(&local).map_err(|error| error.to_string());
            self.shadow.set(None);
            let refused = local.resource_refusal().is_some();
            (refused, (!refused).then(|| (out, local.usage())))
        };
        let engine_backup = self.engine.borrow().clone();
        let delta_slots_backup = self.pending_delta_slots.borrow().clone();
        let table_backup = self.table.borrow().clone();
        let prior = self.prior.take();
        let observed = engine::observed();
        let forced = engine::forced();
        let model = run(Decode::Model);
        *self.engine.borrow_mut() = engine_backup.clone();
        *self.pending_delta_slots.borrow_mut() = delta_slots_backup.clone();
        *self.table.borrow_mut() = table_backup.clone();
        let patch = self.patch.borrow().clone();
        let oracle = self.oracle.borrow().clone();
        let state = run(Decode::State);
        *self.engine.borrow_mut() = engine_backup;
        *self.pending_delta_slots.borrow_mut() = delta_slots_backup;
        *self.table.borrow_mut() = table_backup;
        *self.patch.borrow_mut() = patch;
        *self.oracle.borrow_mut() = oracle;
        *self.prior.borrow_mut() = prior;
        engine::restore_observed(observed);
        engine::force_unit_failures(forced.0, forced.1);
        match (model, state) {
            ((false, Some((model_out, model_usage))), (false, Some((state_out, state_usage)))) => {
                assert_eq!(
                    model_out, state_out,
                    "a stored state decodes unlike the model decode"
                );
                assert_eq!(state_usage.input, model_usage.input);
                assert_eq!(state_usage.decompressed, model_usage.decompressed);
                assert!(
                    state_usage.retained <= model_usage.retained
                        && state_usage.entities <= model_usage.entities
                        && state_usage.depth <= model_usage.depth,
                    "stored state charged more than model decode: state={state_usage:?} model={model_usage:?}"
                );
            }
            ((true, None), (true, None)) => {}
            ((true, None), (false, Some(_))) => {}
            (model, state) => {
                assert_eq!(
                    model, state,
                    "a stored state decodes unlike the model decode"
                );
            }
        }
    }
}

pub(crate) fn state_ids(blob: &Blob<'_>) -> Option<BTreeMap<i64, String>> {
    let index = match super::archive_pool::active_pool() {
        Some((pool, scope)) => pool.header_index(&scope, blob.stream, blob.width, 0, blob.bytes)?,
        None => cadmpeg_f3d_native::history_records::framing::HistoryHeaderIndex::read(
            blob.bytes, blob.width, 0,
        )?,
    };
    Some(ordered_states(&index.history(blob.stream)))
}

pub(crate) fn ordered_states(
    history: &cadmpeg_f3d_native::history_records::AsmHistory,
) -> BTreeMap<i64, String> {
    history
        .states()
        .iter()
        .map(|state| {
            (
                ordered_id(state.state_id, state.previous_ref, state.next_ref),
                state.id.clone(),
            )
        })
        .collect()
}

#[derive(Clone, Default)]
struct Ambiguous(BTreeMap<i64, i64>);

impl Ambiguous {
    fn undo(&mut self, state: &DeltaStateView<'_>) {
        let mut updated = BTreeSet::new();
        let mut twice = BTreeSet::new();
        for &change in &state.changes {
            if let EntityChange::Update { new, .. } = change {
                if !updated.insert(new) {
                    twice.insert(new);
                }
            }
        }
        for &change in &state.changes {
            let slot = match change {
                EntityChange::Insert { new } | EntityChange::Update { new, .. } => new,
                EntityChange::Delete { old } => old,
            };
            if twice.contains(&slot) {
                self.0.insert(slot, state.state_id);
            } else {
                self.0.remove(&slot);
            }
        }
    }

    fn first(&self) -> Option<(i64, i64)> {
        self.0.iter().next().map(|(slot, by)| (*slot, *by))
    }
}

fn full_outcomes_fit(active_count: i64, predicted_full: usize) -> bool {
    const FULL_OUTCOME_BUDGET: usize = 256 << 20;
    let Ok(active_records) = usize::try_from(active_count) else {
        return false;
    };
    let Some(est_state_bytes) = active_records
        .checked_mul(256)
        .map(|bytes| bytes.max(1 << 20))
    else {
        return false;
    };
    predicted_full
        .checked_mul(est_state_bytes)
        .is_some_and(|total| total <= FULL_OUTCOME_BUDGET)
}

/// The environment variable that sets the wave width of the parallel walk
/// for measurement only.
const TEST_WAVE_WORKERS_ENV: &str = "CADMPEG_F3D_TEST_WAVE_WORKERS";

/// The environment variable that sets the items of one segment of the
/// parallel walk for measurement only.
const TEST_WAVE_LEN_ENV: &str = "CADMPEG_F3D_TEST_WAVE_LEN";

/// A measurement-only override of the parallel walk of a history.
///
/// It exists so that a benchmark can measure the peak memory and the work of
/// the walk at chosen worker counts and segment lengths, including histories
/// over 150 000 records that the production plan walks with one worker. It is
/// read once from the environment, ignored when unset, invalid, or zero, and
/// never read by test builds, so that the production plan holds wherever it is
/// not set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WaveOverride {
    workers: Option<usize>,
    len: Option<usize>,
}

impl WaveOverride {
    fn from_env() -> Self {
        static OVERRIDE: std::sync::OnceLock<WaveOverride> = std::sync::OnceLock::new();
        if cfg!(test) {
            return Self::default();
        }
        *OVERRIDE.get_or_init(|| {
            Self::parse(
                std::env::var_os(TEST_WAVE_WORKERS_ENV).as_deref(),
                std::env::var_os(TEST_WAVE_LEN_ENV).as_deref(),
            )
        })
    }

    fn parse(workers: Option<&std::ffi::OsStr>, len: Option<&std::ffi::OsStr>) -> Self {
        let positive = |value: Option<&std::ffi::OsStr>| {
            value
                .and_then(std::ffi::OsStr::to_str)
                .and_then(|value| value.trim().parse::<usize>().ok())
                .filter(|&value| value > 0)
        };
        Self {
            workers: positive(workers),
            len: positive(len),
        }
    }

    /// The items of one segment of a parallel walk of `wants` wants in waves
    /// of `wave_width` segments.
    fn segment_size(self, wants: usize, wave_width: usize) -> usize {
        self.len.unwrap_or_else(|| segment_size(wants, wave_width))
    }
}

fn parallel_wave_plan(
    active_count: i64,
    max_workers: usize,
    streaming_compact: bool,
) -> (usize, Option<usize>) {
    wave_plan(
        active_count,
        max_workers,
        streaming_compact,
        WaveOverride::from_env(),
    )
}

fn wave_plan(
    active_count: i64,
    max_workers: usize,
    streaming_compact: bool,
    measured: WaveOverride,
) -> (usize, Option<usize>) {
    if let Some(workers) = measured.workers {
        let wave_width = workers.min(max_workers.max(1));
        let min_parallel_wants = wave_width.checked_mul(4).map(|count| count.max(12));
        return (wave_width, min_parallel_wants);
    }
    let active_records = usize::try_from(active_count).ok();
    let wave_width = if streaming_compact {
        match active_records {
            Some(n) if n > 10_000 => max_workers.min(8),
            Some(_) => max_workers,
            None => 1,
        }
    } else {
        let (mem_budget, bytes_per_record): (usize, usize) = (256 << 20, 4096);
        active_records
            .and_then(|n| n.checked_mul(bytes_per_record))
            .map_or(1, |est_worker_bytes| {
                let wave_cap = if active_records.is_some_and(|n| n > 10_000) {
                    max_workers.min(8)
                } else {
                    max_workers
                };
                (mem_budget / est_worker_bytes.max(8 << 20)).min(wave_cap)
            })
    };
    let min_parallel_wants = wave_width.checked_mul(4).map(|count| count.max(12));
    (wave_width, min_parallel_wants)
}

#[cfg(test)]
mod wave_plan_tests {
    use std::collections::BTreeSet;

    use super::{
        full_outcomes_fit, parallel_wave_plan, CompactStep, HeadBodies, Revisions, Sink,
        StateReader, StateRecords, StepCompactor, StepRevisions, Want,
    };
    use cadmpeg_core::decode::DecodePolicy;
    use cadmpeg_ir::units::Tolerances;

    #[test]
    fn large_active_histories_respect_memory_budget() {
        let (w200, _) = parallel_wave_plan(200_000, 16, false);
        assert_eq!(w200, 0);

        let (w100, _) = parallel_wave_plan(100_000, 16, false);
        assert_eq!(w100, 0);

        let (w50, min50) = parallel_wave_plan(50_000, 16, false);
        assert_eq!(w50, 1);
        assert_eq!(min50, Some(12));

        let (w10, min10) = parallel_wave_plan(10_000, 16, false);
        assert_eq!(w10, 6);
        assert_eq!(min10, Some(24));

        let (w1, _) = parallel_wave_plan(10_000, 1, false);
        assert_eq!(w1, 1);

        let (cw10, cmin10) = parallel_wave_plan(10_000, 16, true);
        assert_eq!(cw10, 16);
        assert_eq!(cmin10, Some(64));

        let (cw50, cmin50) = parallel_wave_plan(50_000, 16, true);
        assert_eq!(cw50, 8);
        assert_eq!(cmin50, Some(32));

        let (cw100, cmin100) = parallel_wave_plan(100_000, 16, true);
        assert_eq!(cw100, 8);
        assert_eq!(cmin100, Some(32));

        let (cw200, cmin200) = parallel_wave_plan(200_000, 16, true);
        assert_eq!(cw200, 8);
        assert_eq!(cmin200, Some(32));

        let (cw234, cmin234) = parallel_wave_plan(233_831, 16, true);
        assert_eq!(cw234, 8);
        assert_eq!(cmin234, Some(32));

        let (cw299, cmin299) = parallel_wave_plan(299_000, 16, true);
        assert_eq!(cw299, 8);
        assert_eq!(cmin299, Some(32));

        let (cw_one, _) = parallel_wave_plan(299_000, 1, true);
        assert_eq!(cw_one, 1);

        assert!(full_outcomes_fit(10_000, 1));
        assert!(full_outcomes_fit(10_000, 8));
        assert!(!full_outcomes_fit(200_000, 10));
    }

    #[test]
    fn measurement_override_lifts_the_large_history_cap_only_when_set() {
        use super::{wave_plan, WaveOverride};
        use std::ffi::OsStr;

        // Unset, the production plan uses up to 8 workers over 150 000 records.
        assert_eq!(WaveOverride::from_env(), WaveOverride::default());
        assert_eq!(
            wave_plan(233_831, 16, true, WaveOverride::default()),
            parallel_wave_plan(233_831, 16, true)
        );
        assert_eq!(wave_plan(299_000, 16, true, WaveOverride::default()).0, 8);

        for workers in [1_usize, 2, 4, 8, 16] {
            let measured = WaveOverride::parse(Some(OsStr::new(&workers.to_string())), None);
            let (width, min) = wave_plan(299_000, 16, true, measured);
            assert_eq!(width, workers);
            assert_eq!(min, Some((workers * 4).max(12)));
            assert_eq!(
                measured.segment_size(100, width),
                super::segment_size(100, width)
            );
        }
        // The override never exceeds the workers the decode has.
        let measured = WaveOverride::parse(Some(OsStr::new("16")), Some(OsStr::new("1")));
        assert_eq!(wave_plan(299_000, 4, true, measured).0, 4);
        assert_eq!(measured.segment_size(100, 4), 1);
        // Invalid, empty, and zero values are ignored.
        for ignored in ["", "0", "-2", "x", "1.5"] {
            assert_eq!(
                WaveOverride::parse(Some(OsStr::new(ignored)), Some(OsStr::new(ignored))),
                WaveOverride::default()
            );
        }
    }

    struct ParityCompactor;

    impl StepCompactor for ParityCompactor {
        fn can_compact(&self, _prev: &Want, _curr: &Want) -> bool {
            true
        }

        fn compact_step(
            &self,
            _restored_prev: Option<&StateRecords>,
            _prev_sequence: u64,
            curr: &mut StateRecords,
            _revisions: StepRevisions,
        ) -> CompactStep {
            CompactStep {
                outcome: Ok(Box::new(())),
                records: None,
                count: curr.records.entity_count(),
            }
        }
    }

    #[derive(Default)]
    struct ParityCompactSink {
        head: Option<cadmpeg_ir::document::Topology>,
        states: Vec<(Want, Result<usize, String>)>,
        revs: Vec<(i64, usize)>,
    }

    impl Sink for ParityCompactSink {
        fn supports_compaction(&self) -> bool {
            true
        }

        fn step_compactor<'a>(
            &'a self,
            _walk_wants: &[&'a Want],
        ) -> Option<Box<dyn StepCompactor + 'a>> {
            Some(Box::new(ParityCompactor))
        }

        fn revisions(&mut self, state: i64, revisions: Revisions) {
            self.revs.push((state, revisions.0.len()));
        }

        fn head(&mut self, records: cadmpeg_ir::document::Topology, _sequence: u64) {
            self.head = Some(records);
        }

        fn state(&mut self, want: &Want, records: Result<StateRecords, String>) {
            self.states
                .push((want.clone(), records.map(|rec| rec.records.entity_count())));
        }

        fn commit_compact_step(&mut self, want: &Want, step: CompactStep) {
            self.states
                .push((want.clone(), step.outcome.map(|_| step.count)));
        }
    }

    #[test]
    fn parallel_compact_matches_serial_across_worker_counts_and_refusals() {
        let scale = crate::test_support::history_stream::DesignScale {
            states: 36,
            bodies: 36,
            faces_per_body: 2,
            updates_per_state: 2,
        };
        let bytes = scale.history_smbh();
        let blob = super::Blob {
            bytes: &bytes,
            stream: "history",
            width: cadmpeg_asm::kernel_header::RefWidth::Eight,
            namespace: None,
            history_boundary: 0,
        };
        let ordered = super::state_ids(&blob).expect("state headers");
        let head_state = *ordered.keys().next_back().expect("head");
        let wanted: BTreeSet<Want> = ordered
            .keys()
            .rev()
            .skip(1)
            .map(|&state| Want {
                state,
                consumed: BTreeSet::new(),
            })
            .collect();
        let current = crate::test_support::with_decode_context(|ctx| {
            let reader = StateReader::new(Tolerances::default(), super::MAX_STATE_WORK);
            reader
                .read_with_workers(
                    ctx,
                    &blob,
                    &HeadBodies {
                        prefix: "",
                        current: &BTreeSet::new(),
                        keys: &BTreeSet::new(),
                        ordinal_keys: false,
                        null_keys: false,
                        unnamed: false,
                        unconsumed: &BTreeSet::new(),
                    },
                    &BTreeSet::new(),
                    &mut ParityCompactSink::default(),
                    1,
                )
                .expect("no ceiling")
                .expect("history read")
                .head_unnamed
        });
        assert!(!current.is_empty());

        let run = |workers: usize, max_work: usize, max_recursion_depth: u64| {
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = max_recursion_depth;
            crate::test_support::with_decode_policy(&policy, |ctx| {
                let reader = StateReader::new(Tolerances::default(), max_work);
                let held = HeadBodies {
                    prefix: "",
                    current: &current,
                    keys: &BTreeSet::new(),
                    ordinal_keys: false,
                    null_keys: false,
                    unnamed: false,
                    unconsumed: &BTreeSet::new(),
                };
                let mut sink = ParityCompactSink::default();
                let res = reader
                    .read_with_workers(ctx, &blob, &held, &wanted, &mut sink, workers)
                    .expect("no ceiling")
                    .expect("history read");
                assert_eq!(res.head, head_state);
                sink.states
            })
        };

        let default_depth = DecodePolicy::default().limits.max_recursion_depth;
        let s1 = run(1, super::MAX_STATE_WORK, default_depth);
        assert!(s1.iter().all(|(_, r)| r.is_ok()));
        for w in [2, 4, 8] {
            assert_eq!(
                run(w, super::MAX_STATE_WORK, default_depth),
                s1,
                "workers={w}"
            );
            assert_eq!(
                run(w, 2_000, default_depth),
                run(1, 2_000, default_depth),
                "work limit workers={w}"
            );
            assert_eq!(
                run(w, super::MAX_STATE_WORK, 18),
                run(1, super::MAX_STATE_WORK, 18),
                "depth refusal workers={w}"
            );
        }
    }

    #[test]
    fn delta_patch_roundtrip_and_non_compactable_multi_worker_parity() {
        use super::{apply_arena_delta, apply_delta_patch, apply_delta_patch_from_ref};
        // Unit check for order-preserving arena delta (single replace, multi block, general path).
        let mut old: Vec<i32> = (0..10).collect();
        let mut removed = Vec::new();
        apply_arena_delta(&mut old, &mut removed, &[2, 5], &[2, 5], vec![20, 50]);
        assert_eq!(removed, vec![2, 5]);
        assert_eq!(old, vec![0, 1, 20, 3, 4, 50, 6, 7, 8, 9]);

        let mut old2: Vec<i32> = vec![10, 20, 30, 40, 50, 60, 70];
        let mut removed2 = Vec::new();
        apply_arena_delta(
            &mut old2,
            &mut removed2,
            &[1, 2, 5],
            &[0, 3, 5, 6],
            vec![100, 200, 300, 400],
        );
        assert_eq!(removed2, vec![20, 30, 60]);
        assert_eq!(old2, vec![100, 10, 40, 200, 50, 300, 400, 70]);

        // General >8 block sweep path.
        let mut old3: Vec<i32> = (0..40).collect();
        let mut removed3 = Vec::new();
        let there3: Vec<usize> = (0..20).map(|i| i * 2).collect();
        let here3: Vec<usize> = (0..20).map(|i| i * 2 + 1).collect();
        let rows3: Vec<i32> = (0..20).map(|i| 1000 + i).collect();
        apply_arena_delta(&mut old3, &mut removed3, &there3, &here3, rows3);
        assert_eq!(removed3, (0..20).map(|i| i * 2).collect::<Vec<_>>());
        let expected3: Vec<i32> = (0..20).flat_map(|i| [i * 2 + 1, 1000 + i]).collect();
        assert_eq!(old3, expected3);

        // Full StateDeltaPatch round-trip with DeltaPatch-only sink (non-compactable).
        #[allow(clippy::items_after_statements)]
        type SinkStateEntry = (Want, Result<(usize, usize), String>);
        #[allow(clippy::items_after_statements)]
        #[derive(Default)]
        struct DeltaOnlySink {
            head: Option<cadmpeg_ir::document::Topology>,
            prev: Option<(Want, StateRecords)>,
            states: Vec<SinkStateEntry>,
            full_after_first: usize,
        }
        impl Sink for DeltaOnlySink {
            fn supports_delta_patch(&self) -> bool {
                true
            }
            fn supports_compaction(&self) -> bool {
                true
            }
            fn peek_previous(&self, prev_want: &Want) -> Option<&StateRecords> {
                match &self.prev {
                    Some((w, rec)) if w == prev_want => Some(rec),
                    _ => None,
                }
            }
            fn release(&mut self, _want: &Want) -> Option<StateRecords> {
                self.prev.take().map(|(_, rec)| rec)
            }
            fn head(&mut self, records: cadmpeg_ir::document::Topology, sequence: u64) {
                self.head = Some(records.clone());
                self.prev = None;
                let _ = sequence;
            }
            fn head_records(&mut self, records: StateRecords) {
                self.head = Some(records.records.clone());
                self.prev = None;
            }
            fn state(&mut self, want: &Want, records: Result<StateRecords, String>) {
                if let Ok(rec) = &records {
                    if !self.states.is_empty() && rec.prior.is_none() {
                        self.full_after_first += 1;
                    }
                }
                match records {
                    Ok(rec) => {
                        let summary = (rec.records.entity_count(), rec.records.bodies.len());
                        self.prev = Some((want.clone(), rec));
                        self.states.push((want.clone(), Ok(summary)));
                    }
                    Err(e) => {
                        self.states.push((want.clone(), Err(e)));
                    }
                }
            }
        }

        let scale = crate::test_support::history_stream::DesignScale {
            states: 40,
            bodies: 40,
            faces_per_body: 2,
            updates_per_state: 2,
        };
        let bytes = scale.history_smbh();
        let blob = super::Blob {
            bytes: &bytes,
            stream: "history",
            width: cadmpeg_asm::kernel_header::RefWidth::Eight,
            namespace: None,
            history_boundary: 0,
        };
        let ordered = super::state_ids(&blob).expect("state headers");
        let wanted: BTreeSet<Want> = ordered
            .keys()
            .rev()
            .skip(1)
            .map(|&state| Want {
                state,
                consumed: BTreeSet::new(),
            })
            .collect();
        let current = crate::test_support::with_decode_context(|ctx| {
            let reader = StateReader::new(Tolerances::default(), super::MAX_STATE_WORK);
            reader
                .read_with_workers(
                    ctx,
                    &blob,
                    &HeadBodies {
                        prefix: "",
                        current: &BTreeSet::new(),
                        keys: &BTreeSet::new(),
                        ordinal_keys: false,
                        null_keys: false,
                        unnamed: false,
                        unconsumed: &BTreeSet::new(),
                    },
                    &BTreeSet::new(),
                    &mut DeltaOnlySink::default(),
                    1,
                )
                .expect("no ceiling")
                .expect("history read")
                .head_unnamed
        });
        let run = |workers: usize, max_work: usize, max_recursion_depth: u64| {
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = max_recursion_depth;
            crate::test_support::with_decode_policy(&policy, |ctx| {
                let reader = StateReader::new(Tolerances::default(), max_work);
                let held = HeadBodies {
                    prefix: "",
                    current: &current,
                    keys: &BTreeSet::new(),
                    ordinal_keys: false,
                    null_keys: false,
                    unnamed: false,
                    unconsumed: &BTreeSet::new(),
                };
                let mut sink = DeltaOnlySink::default();
                reader
                    .read_with_workers(ctx, &blob, &held, &wanted, &mut sink, workers)
                    .expect("no ceiling")
                    .expect("history read");
                (sink.states, sink.full_after_first)
            })
        };
        let default_depth = DecodePolicy::default().limits.max_recursion_depth;
        let (s1, _) = run(1, super::MAX_STATE_WORK, default_depth);
        for w in [2, 4, 8] {
            let (sw, full_after_first) = run(w, super::MAX_STATE_WORK, default_depth);
            assert_eq!(sw, s1, "delta patch parity workers={w}");
            assert_eq!(
                full_after_first, 0,
                "expected 0 full outcomes buffered after item 0 for workers={w}"
            );
            assert_eq!(
                run(w, 2_000, default_depth).0,
                run(1, 2_000, default_depth).0,
                "delta patch work limit workers={w}"
            );
            assert_eq!(
                run(w, super::MAX_STATE_WORK, 18).0,
                run(1, super::MAX_STATE_WORK, 18).0,
                "delta patch depth refusal workers={w}"
            );
        }

        // Verify apply_delta_patch_from_ref matches apply_delta_patch.
        let mut base = StateRecords {
            records: cadmpeg_ir::document::Topology::default(),
            projected_ends: 0,
            unknowns: Vec::new(),
            notes: Vec::new(),
            helix_axes_assumed: 0,
            sequence: 7,
            dirty: None,
            prior: None,
        };
        let patch = super::StateDeltaPatch {
            rows: cadmpeg_ir::document::Topology::default(),
            expected_old_lens: [0; 15],
            dirty: super::patch::Dirty {
                prior: 7,
                arenas: super::patch::DirtyArenas::default(),
                revised_included: false,
            },
            projected_ends: 2,
            unknowns: Vec::new(),
            notes: Vec::new(),
            helix_axes_assumed: 1,
            sequence: 8,
            count: 0,
        };
        let via_ref = apply_delta_patch_from_ref(
            &base,
            super::StateDeltaPatch {
                rows: cadmpeg_ir::document::Topology::default(),
                expected_old_lens: [0; 15],
                dirty: super::patch::Dirty {
                    prior: 7,
                    arenas: super::patch::DirtyArenas::default(),
                    revised_included: false,
                },
                projected_ends: 2,
                unknowns: Vec::new(),
                notes: Vec::new(),
                helix_axes_assumed: 1,
                sequence: 8,
                count: 0,
            },
        )
        .expect("from_ref");
        apply_delta_patch(&mut base, patch).expect("in_place");
        assert_eq!(via_ref.sequence, base.sequence);
        assert_eq!(via_ref.projected_ends, base.projected_ends);
        assert_eq!(via_ref.helix_axes_assumed, base.helix_axes_assumed);
    }
}
