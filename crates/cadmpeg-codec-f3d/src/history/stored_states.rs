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

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, Rollback, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::units::Tolerances;

use cadmpeg_asm::brep::AsmBrep;

use crate::brep::Brep;
use crate::geometry_admission::{self, Note};
use cadmpeg_asm::history::content::{changes_attributes_only, payload};
use cadmpeg_asm::history::{DeltaStateView, EntityChange, EntityVersionWalker, SlotVersions};
use cadmpeg_asm::sab::Record;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};

use self::step::{HeadState, Refusals, RequestRole, WantRead};

mod engine;
pub(crate) mod reach_witness;
mod retention;
pub(crate) mod row_snapshot;
pub(crate) mod sketch_regions;
mod step;
pub(crate) mod subset_spring;
#[cfg(test)]
mod tests;

// resource-cap: MAX_STATE_WORK = 4
pub(crate) const MAX_STATE_WORK: usize = 1 << 22;

// resource-cap: MAX_INFLIGHT_BYTES = N
pub(crate) const MAX_INFLIGHT_BYTES: u64 = 128 << 20;

/// Per-history transient scratch budget for in-flight incremental wave steps.
const WAVE_SCRATCH_BUDGET: u64 = 48 << 20;

/// Unpinned Tier-2 archive residency cap retained when a large incremental
/// history (`active_count > 50_000`) begins wave decoding.
const HEAVY_WAVE_TIER2_TRIM_BYTES: u64 = 64 << 20;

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
                    let slot = change.slot();
                    if !changed.insert(slot) {
                        return Ok(false);
                    }
                    head.entry(slot).or_insert_with(|| versions.get(slot));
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
                    let slot = change.slot();
                    if !changed.insert(slot) {
                        return Ok(false);
                    }
                    head.entry(slot).or_insert_with(|| versions.get(slot));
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
                let prev_idx = write.checked_sub(1_usize);
                if prev_idx.is_some_and(|prev| pairs[prev].0 == pair.0) {
                    if let Some(prev) = prev_idx {
                        pairs[prev] = pair;
                    }
                } else {
                    pairs[write] = pair;
                    let next_write = write.checked_add(1_usize);
                    assert!(next_write.is_some(), "revisions write index overflow");
                    if let Some(next_write) = next_write {
                        write = next_write;
                    }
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
    ) -> BTreeMap<u64, &'b BodyId> {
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
            let found =
                crate::brep::resolve_map_selector(matches.iter().copied(), *key, self.ordinal_keys);
            bodies.extend(found.map(|found| (*key, found.value)));
        }
        bodies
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
                    engine::StateArchive::Lease {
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
                    engine::StateArchive::Legacy(&fallback_guard.archive),
                )
            }
        };
        for state in &mut states {
            state.state_id = ordered_id(state.state_id, state.previous_ref, state.next_ref);
        }
        let (wave_width, min_parallel_wants) =
            parallel_wave_plan(active_count, max_workers, sink.supports_row_snapshots());
        let run_parallel =
            wave_width > 1 && min_parallel_wants.is_some_and(|min| wanted.len() >= min);
        let factory = DecoderFactory {
            blob,
            prefix,
            header: &header.metadata,
            subtypes,
            archive,
            tolerances: &self.tolerances,
        };
        if run_parallel {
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
            );
        }
        let decoder = factory.make(&self.work, 0, max_workers);
        let archive_key = match archive {
            engine::StateArchive::Lease { lease, .. } => Some(lease.archive().key()),
            engine::StateArchive::Legacy(_) => None,
        };
        let ledger = match archive {
            engine::StateArchive::Lease { ledger, .. } => Some(ledger),
            engine::StateArchive::Legacy(_) => None,
        };
        let wanted_states: FastSet<i64> = wanted.iter().map(|want| want.state).collect();
        let once_wanted = cadmpeg_core::decode::unique_keys(wanted.iter().map(|want| want.state));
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
                        let slot = change.slot();
                        before_revs
                            .entry(slot)
                            .or_insert_with(|| prev_versions.get(slot));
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
                && once_wanted.contains(&state_id)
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
    ) -> Result<Result<Read, String>, CodecError> {
        struct PlannedPhysicalState {
            state_id: i64,
            active_slot_count: usize,
            delta_slots: Vec<i64>,
            delta_changes: std::sync::Arc<[cadmpeg_asm::brep::incremental::AsmSlotChange]>,
            step_pairs: Vec<(i64, Option<i64>)>,
            rev_tree: row_snapshot::SlotRevisionTree,
            ambiguous: Ambiguous,
            save_revs: bool,
            wants: Vec<Want>,
            roles: Vec<RequestRole>,
        }
        struct PlannedWave {
            items: Vec<PlannedPhysicalState>,
            reservations: Vec<cadmpeg_asm::history::MemoryReservation>,
            batch_len: usize,
            eligible: bool,
            lexed: bool,
        }
        enum CommitOutcome {
            AllCommitted,
            Done {
                last_committed_cp: Option<cadmpeg_asm::brep::incremental::AsmRewindCheckpoint>,
            },
            FallbackAt {
                step_idx: usize,
                want_idx: usize,
                step_accepted: bool,
                last_committed_cp: Option<cadmpeg_asm::brep::incremental::AsmRewindCheckpoint>,
                pending_unapplied: Vec<i64>,
                need_abandon: bool,
                revisions_tree_emitted: bool,
            },
        }

        let ParallelInput {
            states,
            active_count,
            archived_ids,
            factory,
        } = input;
        let archive_key = match factory.archive {
            engine::StateArchive::Lease { lease, .. } => Some(lease.archive().key()),
            engine::StateArchive::Legacy(_) => None,
        };
        let pool_ledger = match factory.archive {
            engine::StateArchive::Lease { ledger, .. } => Some(ledger),
            engine::StateArchive::Legacy(_) => None,
        };
        let active_pool = super::archive_pool::active_pool();
        if active_count > 50_000 {
            if let Some((pool, _)) = &active_pool {
                if pool.evictable_bytes() > HEAVY_WAVE_TIER2_TRIM_BYTES {
                    pool.trim_unpinned_tier2(HEAVY_WAVE_TIER2_TRIM_BYTES);
                }
            }
        }
        let wave_budget_cap = WAVE_SCRATCH_BUDGET.min(MAX_INFLIGHT_BYTES);
        let wave_ledger = cadmpeg_asm::history::MemoryLedger::with_budget(wave_budget_cap);
        let is_ledger_pressured = || {
            let pool_pinned_pressured = match (pool_ledger, active_pool.as_ref()) {
                (Some(pl), Some((pool, _))) => {
                    let budget = pl.budget_bytes();
                    budget != u64::MAX
                        && u128::from(pool.pinned_bytes())
                            .checked_mul(100_u128)
                            .zip(u128::from(budget).checked_mul(85_u128))
                            .is_some_and(|(lhs, rhs)| lhs > rhs)
                }
                _ => false,
            };
            let wave_budget = wave_ledger.budget_bytes();
            let wave_pressured = wave_budget != u64::MAX
                && u128::from(wave_ledger.live_bytes())
                    .checked_mul(4_u128)
                    .zip(u128::from(wave_budget).checked_mul(3_u128))
                    .is_some_and(|(lhs, rhs)| lhs > rhs);
            pool_pinned_pressured || wave_pressured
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
                pool_ledger,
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

        let max_wave_len = if active_count > 50_000 {
            if wave_width <= 1 {
                1
            } else {
                wave_width.clamp(4, 6)
            }
        } else {
            wave_width.checked_mul(2).map_or(16, |n| n.clamp(2, 16))
        };
        let max_dirty_slots_for_wave = usize::try_from(active_count).ok().map(|n| (n / 4).max(64));
        let mut walker_exhausted = false;
        let mut accumulated_delta_slots: Vec<i64> = Vec::new();
        let mut stashed_item: Option<(PlannedPhysicalState, u64, bool)> = None;
        let mut wave_refusals_stopped = refusals.stopped.is_some();

        let lex_planned_wave = |wave: &mut PlannedWave,
                                archive: engine::StateArchive<'_>,
                                width: usize| {
            if wave.lexed {
                return;
            }
            let pairs: Vec<Vec<(i64, Option<i64>)>> = wave
                .items
                .iter_mut()
                .map(|item| std::mem::take(&mut item.step_pairs))
                .collect();
            if wave.batch_len > 0 {
                let mut batch_changes =
                    engine::build_wave_delta_slot_changes(&pairs[..wave.batch_len], archive, width);
                for (item, changes) in wave.items[..wave.batch_len]
                    .iter_mut()
                    .zip(batch_changes.drain(..))
                {
                    item.delta_changes = changes;
                }
            }
            if wave.batch_len < wave.items.len() {
                let mut tail_changes =
                    engine::build_wave_delta_slot_changes(&pairs[wave.batch_len..], archive, width);
                for (item, changes) in wave.items[wave.batch_len..]
                    .iter_mut()
                    .zip(tail_changes.drain(..))
                {
                    item.delta_changes = changes;
                }
            }
            wave.lexed = true;
        };

        let plan_next_wave_meta = |walker: &mut EntityVersionWalker<'_>,
                                   undone: &mut Option<usize>,
                                   ambiguous: &mut Ambiguous,
                                   rev_tree: &mut Option<row_snapshot::SlotRevisionTree>,
                                   revisions: &mut FastSet<i64>,
                                   accumulated_delta_slots: &mut Vec<i64>,
                                   stashed_item: &mut Option<(PlannedPhysicalState, u64, bool)>,
                                   walker_exhausted: &mut bool,
                                   wave_eligible: bool,
                                   refusals_stopped: bool,
                                   allow_unreserved_single: bool|
         -> Option<PlannedWave> {
            let mut planned: Vec<PlannedPhysicalState> = Vec::with_capacity(max_wave_len);
            let mut wave_reservations = Vec::new();
            let mut wave_inflight_bytes = 0_u64;
            let mut wave_batch_len = 0_usize;
            if let (Some(pl), Some((pool, _))) = (pool_ledger, active_pool.as_ref()) {
                let budget = pl.budget_bytes();
                if budget != u64::MAX
                    && u128::from(pl.live_bytes())
                        .checked_mul(4_u128)
                        .zip(u128::from(budget).checked_mul(3_u128))
                        .is_some_and(|(lhs, rhs)| lhs > rhs)
                    && pool.evictable_bytes() > 0
                {
                    pool.evict_unpinned_to_fit(WAVE_SCRATCH_BUDGET);
                }
                if active_count > 50_000
                    && HEAVY_WAVE_TIER2_TRIM_BYTES
                        .checked_mul(2_u64)
                        .is_some_and(|threshold| pool.evictable_bytes() > threshold)
                {
                    pool.trim_unpinned_tier2(HEAVY_WAVE_TIER2_TRIM_BYTES);
                }
            }
            let effective_max_wave_len = if is_ledger_pressured() {
                1
            } else {
                max_wave_len
            };

            while planned.len() < effective_max_wave_len {
                let (item, est_bytes, step_oversized) = if let Some(stashed) = stashed_item.take() {
                    stashed
                } else {
                    let Some(index) = walker.next_step() else {
                        *walker_exhausted = true;
                        break;
                    };
                    let versions = walker.versions();
                    if let Some(later) = undone.replace(index) {
                        ambiguous.undo(&states[later]);
                        for change in &states[later].changes {
                            accumulated_delta_slots.push(change.slot());
                        }
                        if let Some(tree) = rev_tree.as_mut() {
                            tree.apply_undo(&states[later], versions, pool_ledger);
                        }
                    }
                    let state_id = states[index].state_id;
                    let state_wants: Vec<WantRead<'_>> = head.wants(wanted, state_id).collect();
                    if state_wants.is_empty() {
                        continue;
                    }

                    let mut delta_slots = std::mem::take(accumulated_delta_slots);
                    delta_slots.sort_unstable();
                    delta_slots.dedup();
                    let tree = rev_tree
                        .get_or_insert_with(|| {
                            row_snapshot::SlotRevisionTree::from_slot_versions(
                                versions,
                                archive_key,
                                pool_ledger,
                            )
                        })
                        .clone();
                    let tree_top_overhead = tree.reserved_bytes() / 1024;
                    let est_step_bytes = u64_from_index(delta_slots.len())
                        .checked_mul(512)
                        .and_then(|b| b.checked_add(64 << 10))
                        .and_then(|b| b.checked_add(tree_top_overhead));
                    let step_oversized = max_dirty_slots_for_wave
                        .is_some_and(|limit| delta_slots.len() > limit)
                        || est_step_bytes.is_none_or(|b| b > wave_budget_cap)
                        || ambiguous.first().is_some();

                    let save_revs = !refusals_stopped
                        && wanted_states.contains(&state_id)
                        && revisions.insert(state_id);
                    let pairs: Vec<(i64, Option<i64>)> = delta_slots
                        .iter()
                        .map(|&slot| (slot, versions.get(slot)))
                        .collect();
                    let item = PlannedPhysicalState {
                        state_id,
                        active_slot_count: versions.len(),
                        delta_slots,
                        delta_changes: std::sync::Arc::from([]),
                        step_pairs: pairs,
                        rev_tree: tree,
                        ambiguous: ambiguous.clone(),
                        save_revs,
                        wants: state_wants.iter().map(|r| r.want.clone()).collect(),
                        roles: state_wants.iter().map(|r| r.role).collect(),
                    };
                    (
                        item,
                        est_step_bytes.unwrap_or(wave_budget_cap),
                        step_oversized,
                    )
                };

                if step_oversized {
                    if !planned.is_empty() {
                        *stashed_item = Some((item, est_bytes, true));
                        break;
                    }
                    planned.push(item);
                    break;
                }

                let next_inflight = wave_inflight_bytes.checked_add(est_bytes);
                let reserved = if next_inflight.is_some_and(|n| n <= wave_budget_cap) {
                    wave_ledger.try_reserve(est_bytes)
                } else {
                    None
                };

                if reserved.is_none() {
                    if planned.is_empty() && allow_unreserved_single {
                        planned.push(item);
                        break;
                    }
                    // Defer to the next wave instead of appending an un-batched tail item.
                    *stashed_item = Some((item, est_bytes, false));
                    if planned.is_empty() {
                        return None;
                    }
                    break;
                }

                if let (Some(guard), Some(next_bytes)) = (reserved, next_inflight) {
                    wave_inflight_bytes = next_bytes;
                    wave_reservations.push(guard);
                }
                planned.push(item);
                wave_batch_len = planned.len();
                if planned.len() >= effective_max_wave_len {
                    break;
                }
            }

            if planned.is_empty() {
                return None;
            }

            Some(PlannedWave {
                items: planned,
                reservations: wave_reservations,
                batch_len: wave_batch_len,
                eligible: wave_eligible,
                lexed: false,
            })
        };

        let mut stashed_wave: Option<PlannedWave> = None;
        let mut ready_wave_output: Option<cadmpeg_asm::brep::incremental::WaveExecutionOutput> =
            None;

        while !sink.done() {
            let wave_eligible = {
                let eng = decoder.engine.borrow();
                eng.is_initialized() && eng.has_no_unapplied()
            } && !wave_refusals_stopped;

            let mut wave = if let Some(mut stashed) = stashed_wave.take() {
                stashed.eligible = wave_eligible;
                stashed
            } else if !walker_exhausted || stashed_item.is_some() {
                let Some(next) = plan_next_wave_meta(
                    &mut walker,
                    &mut undone,
                    &mut ambiguous,
                    &mut rev_tree,
                    &mut revisions,
                    &mut accumulated_delta_slots,
                    &mut stashed_item,
                    &mut walker_exhausted,
                    wave_eligible,
                    wave_refusals_stopped,
                    true,
                ) else {
                    break;
                };
                next
            } else {
                break;
            };

            if !wave.lexed {
                lex_planned_wave(&mut wave, factory.archive, wave_width);
            }

            let PlannedWave {
                items: planned,
                reservations: wave_reservations,
                batch_len: wave_batch_len,
                eligible: wave_eligible,
                lexed: _,
            } = wave;

            // Execute subphase-barriered ASM wave over the clean prefix `planned[..wave_batch_len]`
            // when `>= 2` clean incremental states (or consume the pre-executed wave from Producer).
            let wave_output = if let Some(pre) = ready_wave_output.take() {
                if wave_eligible && wave_batch_len >= 2 {
                    Some(pre)
                } else {
                    decoder
                        .engine
                        .borrow_mut()
                        .rewind_asm(&pre.wave_base_checkpoint, Vec::new());
                    None
                }
            } else if wave_eligible && wave_batch_len >= 2 && wave_width > 1 {
                let wave_changes: Vec<
                    std::sync::Arc<[cadmpeg_asm::brep::incremental::AsmSlotChange]>,
                > = planned[..wave_batch_len]
                    .iter()
                    .map(|p| std::sync::Arc::clone(&p.delta_changes))
                    .collect();
                let source = decoder.unit_source();
                decoder
                    .engine
                    .borrow_mut()
                    .execute_asm_wave(ctx, &wave_changes, &source, wave_width)
                    .ok()
            } else {
                None
            };

            // 2-Stage Producer-Consumer Wave Pipelining: while the calling thread
            // commits Wave `W` (`accept_wave_step_output_consumer`, `retain_and_admit`,
            // `Stepper::state_snapshot`, `CarryStop`), one WorkerPool helper lexes and
            // executes Wave `W+1` (`build_wave_delta_slot_changes` + `execute_asm_wave_detached`)
            // on the detached `AsmIncrementalEngine`.
            let can_pipeline = wave_output.is_some()
                && wave_batch_len == planned.len()
                && (!walker_exhausted || stashed_item.is_some())
                && !sink.done()
                && !wave_refusals_stopped
                && wave_width > 1
                && !is_ledger_pressured();
            let mut next_wave = if can_pipeline {
                plan_next_wave_meta(
                    &mut walker,
                    &mut undone,
                    &mut ambiguous,
                    &mut rev_tree,
                    &mut revisions,
                    &mut accumulated_delta_slots,
                    &mut stashed_item,
                    &mut walker_exhausted,
                    true,
                    false,
                    false,
                )
            } else {
                None
            };

            if let (Some(wave_out), Some(nw)) = (&wave_output, next_wave.as_mut()) {
                if nw.batch_len >= 2 {
                    let detached_asm = decoder.engine.borrow_mut().take_asm();
                    if let Some(asm) = detached_asm {
                        let next_pairs: Vec<Vec<(i64, Option<i64>)>> = nw.items[..nw.batch_len]
                            .iter_mut()
                            .map(|p| std::mem::take(&mut p.step_pairs))
                            .collect();
                        let producer_archive = factory.archive;
                        let producer_bytes = factory.blob.bytes;
                        let producer_header = factory.header;
                        let producer_subtypes = factory.subtypes;
                        let producer_stream = factory.blob.stream;
                        let ctx_cp = ctx.checkpoint();
                        let producer_workers = wave_width
                            .checked_sub(1_usize)
                            .map_or(1_usize, |w| w.max(1_usize));
                        let next_pairs_slot = std::sync::Mutex::new(Some(next_pairs));
                        let next_lexed_slot = std::sync::Mutex::new(None);
                        let asm_slot = std::sync::Mutex::new(Some(asm));
                        let next_out_slot = std::sync::Mutex::new(None);
                        let producer = || {
                            let Some(mut asm) = asm_slot
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .take()
                            else {
                                return;
                            };
                            let Some(next_pairs) = next_pairs_slot
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .take()
                            else {
                                *asm_slot
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(asm);
                                return;
                            };
                            let next_changes = engine::build_wave_delta_slot_changes(
                                &next_pairs,
                                producer_archive,
                                producer_workers,
                            );
                            let producer_carriers =
                                cadmpeg_asm::brep::carriers::StreamCarriers::new(producer_subtypes);
                            let producer_source = engine::UnitSource {
                                bytes: producer_bytes,
                                header: producer_header,
                                carriers: &producer_carriers,
                                stream: producer_stream,
                            };
                            let res = engine::F3dIncrementalDecoder::execute_asm_wave_detached(
                                &mut asm,
                                &ctx_cp,
                                &next_changes,
                                &producer_source,
                                producer_workers,
                            );
                            *next_lexed_slot
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                Some(next_changes);
                            *next_out_slot
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(res);
                            *asm_slot
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(asm);
                        };
                        let consumer_res: Result<CommitOutcome, CodecError> =
                            cadmpeg_core::parallelism::join_pool(1, &producer, || {
                                let mut last_committed_cp =
                                    Some(wave_out.wave_base_checkpoint.clone());
                                let mut pending_unapplied: Vec<i64> = Vec::new();
                                for (step_idx, item) in planned[..wave_batch_len].iter().enumerate()
                                {
                                    if sink.done() {
                                        return Ok(CommitOutcome::Done { last_committed_cp });
                                    }
                                    if item.save_revs && refusals.stopped.is_none() {
                                        sink.revisions_tree(item.state_id, item.rev_tree.clone());
                                    }
                                    let Some(wave_step) = wave_out.steps.get(step_idx) else {
                                        return Ok(CommitOutcome::FallbackAt {
                                            step_idx,
                                            want_idx: 0,
                                            step_accepted: false,
                                            last_committed_cp,
                                            pending_unapplied,
                                            need_abandon: false,
                                            revisions_tree_emitted: true,
                                        });
                                    };
                                    let mut step_accepted = false;
                                    for (want_idx, (want, role)) in
                                        item.wants.iter().zip(&item.roles).enumerate()
                                    {
                                        if let Some(reason) = refusals.next(&item.ambiguous) {
                                            sink.state_snapshot(want, Err(reason));
                                            continue;
                                        }
                                        let prior = sink.release_snapshot(want);
                                        let follows = prior.is_some();
                                        let charge = !role.is_projection();
                                        let mut need_fallback = false;
                                        let mut need_abandon = false;
                                        let snapshot = state_task_snapshot(
                                            ctx,
                                            sink.kept(),
                                            |attempt_ctx| {
                                                if charge
                                                    && decoder.budget.remaining()
                                                        < item.active_slot_count
                                                    && !decoder
                                                        .budget
                                                        .charge_by(item.active_slot_count)
                                                {
                                                    return Ok(Err(WORK_BOUND.to_owned()));
                                                }
                                                let already_accepted = step_accepted;
                                                let accepted = if !already_accepted {
                                                    decoder
                                                        .engine
                                                        .borrow_mut()
                                                        .accept_wave_step_output_consumer(
                                                            attempt_ctx,
                                                            &wave_step.output,
                                                        )
                                                } else if wave_step
                                                    .output
                                                    .trace_totals()
                                                    .apply_to(attempt_ctx)
                                                {
                                                    Ok(())
                                                } else {
                                                    Err(engine::WaveStepAcceptError::ResourceLimit)
                                                };
                                                match accepted {
                                                    Ok(()) => {
                                                        if charge
                                                            && !decoder
                                                                .budget
                                                                .charge_by(item.active_slot_count)
                                                        {
                                                            return Ok(Err(WORK_BOUND.to_owned()));
                                                        }
                                                        step_accepted = true;
                                                        #[cfg(test)]
                                                        engine::note(|obs| obs.units += 1);
                                                        decoder.select_and_retain_incremental(
                                                            attempt_ctx,
                                                            &wave_step.output,
                                                            (held, &head.found, &want.consumed),
                                                            follows,
                                                            already_accepted,
                                                        )
                                                    }
                                                    Err(engine::WaveStepAcceptError::Links(
                                                        reason,
                                                    )) => {
                                                        if charge
                                                            && !decoder
                                                                .budget
                                                                .charge_by(item.active_slot_count)
                                                        {
                                                            return Ok(Err(WORK_BOUND.to_owned()));
                                                        }
                                                        #[cfg(test)]
                                                        engine::note(|obs| obs.link_failures += 1);
                                                        Ok(Err(format!(
                                                            "its record table does not decode: {reason}"
                                                        )))
                                                    }
                                                    Err(
                                                        engine::WaveStepAcceptError::SketchLost(
                                                            reason,
                                                        ),
                                                    ) => {
                                                        if charge
                                                            && !decoder
                                                                .budget
                                                                .charge_by(item.active_slot_count)
                                                        {
                                                            return Ok(Err(WORK_BOUND.to_owned()));
                                                        }
                                                        need_abandon = true;
                                                        #[cfg(test)]
                                                        engine::note(|obs| obs.link_failures += 1);
                                                        Ok(Err(format!(
                                                            "its record table does not decode: {reason}"
                                                        )))
                                                    }
                                                    Err(
                                                        engine::WaveStepAcceptError::ResourceLimit
                                                        | engine::WaveStepAcceptError::NotInitialized,
                                                    ) => {
                                                        need_fallback = true;
                                                        Ok(Err(String::new()))
                                                    }
                                                }
                                            },
                                        );
                                        if let Some(prior) = prior {
                                            sink.restore_snapshot(prior);
                                        }
                                        if need_fallback {
                                            return Ok(CommitOutcome::FallbackAt {
                                                step_idx,
                                                want_idx,
                                                step_accepted,
                                                last_committed_cp,
                                                pending_unapplied,
                                                need_abandon: false,
                                                revisions_tree_emitted: true,
                                            });
                                        }
                                        let records = refusals
                                            .settle(step::StepDisposition::of(snapshot?, *role));
                                        sink.state_snapshot(want, records);
                                        if need_abandon {
                                            pending_unapplied.clear();
                                            let next_want_idx =
                                                want_idx.checked_add(1_usize).ok_or_else(|| {
                                                    CodecError::malformed(
                                                        "stored state want index overflow",
                                                    )
                                                })?;
                                            let (next_step_idx, next_want_idx, revs_emitted) =
                                                if next_want_idx < item.wants.len() {
                                                    (step_idx, next_want_idx, true)
                                                } else {
                                                    let next_step_idx = step_idx
                                                        .checked_add(1_usize)
                                                        .ok_or_else(|| {
                                                            CodecError::malformed(
                                                                "stored state step index overflow",
                                                            )
                                                        })?;
                                                    (next_step_idx, 0_usize, false)
                                                };
                                            return Ok(CommitOutcome::FallbackAt {
                                                step_idx: next_step_idx,
                                                want_idx: next_want_idx,
                                                step_accepted: false,
                                                last_committed_cp: None,
                                                pending_unapplied,
                                                need_abandon: true,
                                                revisions_tree_emitted: revs_emitted,
                                            });
                                        }
                                    }
                                    if step_accepted {
                                        last_committed_cp = Some(wave_step.checkpoint.clone());
                                    } else {
                                        pending_unapplied.extend_from_slice(&item.delta_slots);
                                        let next_step_idx =
                                            step_idx.checked_add(1_usize).ok_or_else(|| {
                                                CodecError::malformed(
                                                    "stored state step index overflow",
                                                )
                                            })?;
                                        return Ok(CommitOutcome::FallbackAt {
                                            step_idx: next_step_idx,
                                            want_idx: 0_usize,
                                            step_accepted: false,
                                            last_committed_cp,
                                            pending_unapplied,
                                            need_abandon: false,
                                            revisions_tree_emitted: false,
                                        });
                                    }
                                    wave_refusals_stopped = refusals.stopped.is_some();
                                }
                                Ok(CommitOutcome::AllCommitted)
                            });

                        if let Some(asm) = asm_slot
                            .into_inner()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                        {
                            decoder.engine.borrow_mut().restore_asm(asm);
                        }
                        if let Some(mut lexed) = next_lexed_slot
                            .into_inner()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                        {
                            for (item, changes) in
                                nw.items[..nw.batch_len].iter_mut().zip(lexed.drain(..))
                            {
                                item.delta_changes = changes;
                            }
                            nw.lexed = nw.batch_len == nw.items.len();
                        } else if let Some(mut pairs) = next_pairs_slot
                            .into_inner()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                        {
                            for (item, p) in
                                nw.items[..nw.batch_len].iter_mut().zip(pairs.drain(..))
                            {
                                item.step_pairs = p;
                            }
                        }
                        let next_res = next_out_slot
                            .into_inner()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let outcome = consumer_res?;
                        match outcome {
                            CommitOutcome::AllCommitted => {
                                if let Some(Ok(next_wave_out)) = next_res {
                                    #[cfg(test)]
                                    engine::F3dIncrementalDecoder::note_wave_completed();
                                    ready_wave_output = Some(next_wave_out);
                                }
                                stashed_wave = next_wave;
                                drop(wave_reservations);
                                continue;
                            }
                            CommitOutcome::Done { last_committed_cp } => {
                                drop(next_res);
                                if let Some(cp) = last_committed_cp {
                                    decoder.engine.borrow_mut().rewind_asm(&cp, Vec::new());
                                }
                                drop(wave_reservations);
                                break;
                            }
                            CommitOutcome::FallbackAt {
                                step_idx,
                                want_idx,
                                step_accepted: init_accepted,
                                mut last_committed_cp,
                                mut pending_unapplied,
                                need_abandon,
                                revisions_tree_emitted,
                            } => {
                                drop(next_res);
                                stashed_wave = next_wave;
                                if need_abandon {
                                    drop(decoder.engine.borrow_mut().abandon());
                                }
                                let mut fall_back_serial =
                                    step_idx >= wave_batch_len || need_abandon;
                                let mut remaining = planned.into_iter().enumerate().skip(step_idx);
                                let mut first_want_start = want_idx;
                                let mut first_revs_emitted = revisions_tree_emitted;
                                let mut carried_accepted = init_accepted;
                                for (idx, item) in &mut remaining {
                                    let want_start = std::mem::take(&mut first_want_start);
                                    let skip_revs = std::mem::take(&mut first_revs_emitted);
                                    if sink.done() {
                                        if let Some(cp) = last_committed_cp.take() {
                                            decoder.engine.borrow_mut().rewind_asm(
                                                &cp,
                                                std::mem::take(&mut pending_unapplied),
                                            );
                                        }
                                        break;
                                    }
                                    if !skip_revs
                                        && want_start == 0
                                        && item.save_revs
                                        && refusals.stopped.is_none()
                                    {
                                        sink.revisions_tree(item.state_id, item.rev_tree.clone());
                                    }
                                    if !fall_back_serial && want_start > 0 {
                                        if let Some(wave_step) = wave_out.steps.get(idx) {
                                            let mut step_accepted = carried_accepted;
                                            for (want, role) in
                                                item.wants.iter().zip(&item.roles).skip(want_start)
                                            {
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
                                            carried_accepted = false;
                                            let still_healthy = {
                                                let eng = decoder.engine.borrow();
                                                eng.is_initialized() && eng.has_no_unapplied()
                                            };
                                            if still_healthy && step_accepted {
                                                last_committed_cp =
                                                    Some(wave_step.checkpoint.clone());
                                            } else {
                                                fall_back_serial = true;
                                                if still_healthy {
                                                    pending_unapplied
                                                        .extend_from_slice(&item.delta_slots);
                                                } else {
                                                    last_committed_cp = None;
                                                }
                                            }
                                            wave_refusals_stopped = refusals.stopped.is_some();
                                            continue;
                                        }
                                        fall_back_serial = true;
                                    } else if !fall_back_serial && want_start == 0 {
                                        fall_back_serial = true;
                                    }
                                    if let Some(cp) = last_committed_cp.take() {
                                        decoder.engine.borrow_mut().rewind_asm(
                                            &cp,
                                            std::mem::take(&mut pending_unapplied),
                                        );
                                    }
                                    decoder.push_delta_slots(&item.delta_slots);
                                    for (wi, (want, role)) in item
                                        .wants
                                        .iter()
                                        .zip(&item.roles)
                                        .enumerate()
                                        .skip(want_start)
                                    {
                                        let read = WantRead { want, role: *role };
                                        let step_versions = if wi == 0 {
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
                                        let records = decoder.step(
                                            ctx,
                                            sink,
                                            (&head, at, read),
                                            &mut refusals,
                                            None,
                                        )?;
                                        sink.state_snapshot(want, records);
                                    }
                                    wave_refusals_stopped = refusals.stopped.is_some();
                                }
                                if let Some(cp) = last_committed_cp.take() {
                                    decoder
                                        .engine
                                        .borrow_mut()
                                        .rewind_asm(&cp, std::mem::take(&mut pending_unapplied));
                                }
                                drop(wave_reservations);
                                continue;
                            }
                        }
                    }
                }
            }
            if stashed_wave.is_none() {
                stashed_wave = next_wave;
            }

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
}

const WORK_BOUND: &str = "the state work bound is reached";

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
    archive: engine::StateArchive<'a>,
    tolerances: &'a Tolerances,
}

impl DecoderFactory<'_> {
    fn make<'b>(
        &'b self,
        budget: &'b WorkBudget,
        seq: u64,
        unit_workers: usize,
    ) -> StateDecoder<'b> {
        let carriers = cadmpeg_asm::brep::carriers::StreamCarriers::new(self.subtypes);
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
            sequence: std::cell::Cell::new(seq),
            unit_workers: unit_workers.max(1),
            #[cfg(test)]
            shadow: std::cell::Cell::new(None),
        }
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
    archive: engine::StateArchive<'a>,
    tolerances: &'a Tolerances,
    budget: &'a WorkBudget,
    engine: std::cell::RefCell<engine::F3dIncrementalDecoder>,
    pending_delta_slots: std::cell::RefCell<Option<Vec<i64>>>,
    sequence: std::cell::Cell<u64>,
    unit_workers: usize,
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
            slots.extend(state.changes.iter().map(|change| change.slot()));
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
            return self.decode_model_head(ctx, versions, held);
        }

        let current = held.current;
        let decoded = match self.brep_hot(ctx, StepVersions::Live(versions), true)? {
            Ok(decoded) => decoded,
            Err(reason) => {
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
                        let found_keys = held.key_bodies(&body_native_keys);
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
                            .retain_or_fresh_incremental(ctx, &out, &kept, false, false, sequence)?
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
                        let found_keys = held.key_bodies(&asm.body_native_keys);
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
                }
            };
        result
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
            return self.decode_model_state(ctx, &cow, held, head, consumed);
        }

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
                Err(
                    engine::WaveStepAcceptError::Links(reason)
                    | engine::WaveStepAcceptError::SketchLost(reason),
                ) => {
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
                    let checkpoint = self.engine.borrow_mut().abandon();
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
                        Err(error) if error.is_fatal() => return Err(error),
                        Err(error) => Err(format!("its record table does not decode: {error}")),
                    }
                }
            }
        } else {
            let decoded = match self.brep_hot(ctx, versions, charge)? {
                Ok(decoded) => decoded,
                Err(reason) => {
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
        let next = sequence.checked_add(1_u64);
        assert!(next.is_some(), "stored state sequence overflow");
        #[cfg(test)]
        if self.shadow.get().is_none() {
            if let Some(next) = next {
                self.sequence.set(next);
            }
        }
        #[cfg(not(test))]
        if let Some(next) = next {
            self.sequence.set(next);
        }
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
                    Err(error) if error.is_fatal() => Err(error),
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
        let asm = out.to_asm_brep();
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
        let mut notes: Vec<Note> = crate::brep::subentity_tag_framing_losses(&brep.asm.attributes)?
            .into_iter()
            .map(|loss| Note::FramingLoss(Box::new(loss)))
            .collect();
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
                };
                records = self.qualify(ctx, records)?;
                let is_live_eligible = !has_subsets && records.records.subds.is_empty();
                record_transfer_eligibility(follows, is_live_eligible);
                Ok(Ok(row_snapshot::RowSnapshot::from_state_records(&records)))
            }
            Err(error) if error.is_fatal() => Err(error),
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
        let mut notes: Vec<Note> = crate::brep::subentity_tag_framing_losses(&brep.asm.attributes)?
            .into_iter()
            .map(|loss| Note::FramingLoss(Box::new(loss)))
            .collect();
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
                };
                Ok(Ok(self.qualify(ctx, records)?))
            }
            Err(error) if error.is_fatal() => Err(error),
            Err(error) => Ok(Err(format!("its records do not transfer: {error}"))),
        }
    }

    fn unit_source(&self) -> engine::UnitSource<'_, '_> {
        engine::UnitSource {
            bytes: self.blob.bytes,
            header: self.header,
            carriers: &self.carriers,
            stream: self.blob.stream,
        }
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
        let mut notes: Vec<Note> = crate::brep::subentity_tag_framing_losses(&brep.asm.attributes)?
            .into_iter()
            .map(|loss| Note::FramingLoss(Box::new(loss)))
            .collect();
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
                };
                Ok(Ok(self.qualify(ctx, records)?))
            }
            Err(error) if error.is_fatal() => Err(error),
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
        Note::FramingLoss(_) => return,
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

#[cfg(test)]
impl StateDecoder<'_> {
    fn decode_model_brep(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &SlotVersions,
    ) -> Result<Result<AsmBrep, String>, CodecError> {
        let Some(table) = self.archive.table(versions) else {
            return Ok(Err("its record table is incomplete".to_owned()));
        };
        let decoded = crate::brep::decode_state_as_model(
            ctx,
            &table,
            self.blob.bytes,
            self.header,
            &self.carriers,
            self.blob.stream,
        );
        self.carriers.end_table();
        match decoded {
            Ok(asm) => Ok(Ok(asm)),
            Err(error) if error.is_fatal() => Err(error),
            Err(error) => Ok(Err(format!("its record table does not decode: {error}"))),
        }
    }

    fn decode_model_head(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &SlotVersions,
        held: &HeadBodies<'_>,
    ) -> Result<Result<(Head, row_snapshot::InitialHeadSnapshot), String>, CodecError> {
        let current = held.current;
        let asm = match self.decode_model_brep(ctx, versions)? {
            Ok(asm) => asm,
            Err(reason) => return Ok(Err(format!("its head is not read ({reason})"))),
        };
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
            return Ok(Err(format!("its head holds no body {body}")));
        }
        let regions = crate::brep::graph_ops::sketch_region_bodies(&asm)
            .iter()
            .map(|body| selector.select(body))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let mut keyed = BTreeMap::new();
        let found = held.key_bodies(&asm.body_native_keys);
        for (key, body) in found {
            keyed.insert(key, selector.select(body)?);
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
                if let Some(body) = unnamed.take(&selector.select(body)?) {
                    working.insert(body, slot);
                }
            }
        }
        let kept: Vec<BodyId> = current
            .iter()
            .filter_map(|body| graph.get(body).cloned())
            .collect();
        Ok(self
            .fresh(ctx, asm, &kept, self.sequence.get())?
            .map(|records| {
                let rows = row_snapshot::RowSnapshot::from_state_records(&records);
                (
                    Head {
                        bodies,
                        consumed: keyed,
                        unnamed,
                        working,
                    },
                    row_snapshot::InitialHeadSnapshot {
                        rows,
                        sequence: records.sequence,
                    },
                )
            }))
    }

    fn decode_model_state(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &SlotVersions,
        held: &HeadBodies<'_>,
        head: &Head,
        consumed: &BTreeSet<u64>,
    ) -> Result<Result<row_snapshot::RequestedSnapshot, String>, CodecError> {
        let asm = match self.decode_model_brep(ctx, versions)? {
            Ok(asm) => asm,
            Err(reason) => return Ok(Err(reason)),
        };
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
        Ok(self
            .fresh(ctx, asm, &kept, self.sequence.get())?
            .map(|records| row_snapshot::RequestedSnapshot::from_state_records(&records)))
    }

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
        let observed = engine::observed();
        let forced = engine::forced();
        let model = run(Decode::Model);
        *self.engine.borrow_mut() = engine_backup.clone();
        *self.pending_delta_slots.borrow_mut() = delta_slots_backup.clone();
        let state = run(Decode::State);
        *self.engine.borrow_mut() = engine_backup;
        *self.pending_delta_slots.borrow_mut() = delta_slots_backup;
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
        let updated =
            cadmpeg_core::decode::unique_index(state.changes.iter().filter_map(|change| {
                match *change {
                    EntityChange::Update { new, .. } => Some((new, ())),
                    _ => None,
                }
            }));
        for &change in &state.changes {
            let slot = match change {
                EntityChange::Insert { new } | EntityChange::Update { new, .. } => new,
                EntityChange::Delete { old } => old,
            };
            if updated.get(&slot) == Some(&None) {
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

const HEAVY_ACTIVE_PARALLEL_MIN_ROWS: usize = 50_000;

fn parallel_wave_plan(
    active_count: i64,
    max_workers: usize,
    row_snapshots: bool,
) -> (usize, Option<usize>) {
    let active_records = usize::try_from(active_count).ok();
    let wave_width = if row_snapshots {
        match active_records {
            Some(n) if n > 10_000 => max_workers.min(12),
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
                mem_budget
                    .checked_div(est_worker_bytes.max(8 << 20))
                    .map_or(1_usize, |w| w.min(wave_cap))
            })
    };
    let min_parallel_wants =
        if row_snapshots && active_records.is_some_and(|n| n > HEAVY_ACTIVE_PARALLEL_MIN_ROWS) {
            Some(2)
        } else {
            wave_width.checked_mul(4).map(|count| count.max(12))
        };
    (wave_width, min_parallel_wants)
}

#[cfg(test)]
mod wave_plan_tests {
    use super::parallel_wave_plan;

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
        assert_eq!(cw50, 12);
        assert_eq!(cmin50, Some(48));

        let (cw100, cmin100) = parallel_wave_plan(100_000, 16, true);
        assert_eq!(cw100, 12);
        assert_eq!(cmin100, Some(2));

        let (cw200, cmin200) = parallel_wave_plan(200_000, 16, true);
        assert_eq!(cw200, 12);
        assert_eq!(cmin200, Some(2));

        let (cw234, cmin234) = parallel_wave_plan(233_831, 16, true);
        assert_eq!(cw234, 12);
        assert_eq!(cmin234, Some(2));

        let (cw299, cmin299) = parallel_wave_plan(299_000, 16, true);
        assert_eq!(cw299, 12);
        assert_eq!(cmin299, Some(2));

        let (cw_one, _) = parallel_wave_plan(299_000, 1, true);
        assert_eq!(cw_one, 1);
    }
}
