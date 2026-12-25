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
use crate::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_asm::history::content::{changes_attributes_only, payload};
use cadmpeg_asm::history::{DeltaStateView, EntityChange, EntityVersionWalker, SlotVersions};
use cadmpeg_asm::sab::Record;

use self::step::{HeadState, Refusals, WantRead};

pub(crate) mod patch;
mod step;
mod table;
#[cfg(test)]
mod tests;

/// The least record work, in table entries, that the stored states of one
/// decode may spend.
// resource-cap: MAX_STATE_WORK = 4
pub(crate) const MAX_STATE_WORK: usize = 1 << 22;

/// The record work, in table entries, that each byte of the model blobs
/// with a history adds to [`MAX_STATE_WORK`].
pub(crate) const STATE_WORK_PER_BYTE: usize = 4;

/// What reads the stored states of the histories of one decode: the
/// tolerances of the decode, and the record-table entries that its stored
/// states may decode together.
pub(crate) struct StateReader {
    tolerances: Tolerances,
    pub(crate) work: WorkBudget,
}

/// Runs `work` as a task of `ctx` and commits its charges to `ctx`. Where
/// a charge of the task reaches a limit of the decode, or `ctx` refuses its
/// charges, the inner error says that `what` does not fit, and `ctx` is
/// unchanged.
pub(crate) fn task<T>(
    ctx: &DecodeContext<'_>,
    what: &str,
    work: impl FnOnce(&DecodeContext<'_>) -> Result<Result<T, String>, CodecError>,
) -> Result<Result<T, String>, CodecError> {
    let arena = DecodeArena::new();
    fitting(what, ctx.try_transaction(&arena, work))
}

/// The outcome of a task, where one that does not fit says so of `what`.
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

/// Runs `work`, whose records last only until the decode has stepped past
/// them, as a task of `ctx`. The task must fit in what `ctx` has left, and
/// `ctx` gets its charges back.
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

/// The read of the record table of one stored state as a [`transient`] task,
/// beside `kept` records of other states.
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

/// Whether `ctx` has room for the `count` records of a state together with
/// `kept` records of other states.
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

/// What a stored state that has no room is refused for.
const RECORD_TABLE: &str = "its record table";

/// The model blob of one ASM history.
pub(crate) struct Blob<'a> {
    pub(crate) bytes: &'a [u8],
    /// The entry name of the blob.
    pub(crate) stream: &'a str,
    pub(crate) width: RefWidth,
    /// The namespace that qualifies the blob's record ids, where the decode
    /// selects several model blobs.
    pub(crate) namespace: Option<&'a str>,
    /// Optional pre-scanned byte offset of the history partition boundary.
    pub(crate) history_boundary: usize,
}

/// The identity that the reads of this module give to a history head whose
/// header stores the identity `0`. The states before that head store higher
/// identities, and this one orders the head after them.
pub(crate) const UNNUMBERED_HEAD: i64 = i64::MAX;

/// The identity by which the reads order a state whose header stores
/// `state_id` and links the node indices `previous_ref` and `next_ref`.
fn ordered_id(state_id: i64, previous_ref: Option<i64>, next_ref: Option<i64>) -> i64 {
    if state_id == 0 && previous_ref.is_none() && next_ref.is_some() {
        UNNUMBERED_HEAD
    } else {
        state_id
    }
}

/// The identity that the header of the state `ordered` stores.
pub(crate) fn stored_id(ordered: i64) -> i64 {
    if ordered == UNNUMBERED_HEAD {
        0
    } else {
        ordered
    }
}

/// One state of a history, with the consumed bodies it keeps.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Want {
    pub(crate) state: i64,
    /// The body-map keys of the consumed bodies of the head that the state
    /// holds.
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

/// Whether the head of the history of `blob` holds the geometry of its state
/// `state`: each entity slot that a later state changes holds a record of
/// equal content in both, where the pointer to the attribute chain is no
/// content, or holds an attribute record or no record in each. `false` where
/// the history or its record archive does not decode, or where one of the
/// later states changes a slot twice.
pub(crate) fn same_geometry_since(
    ctx: &DecodeContext<'_>,
    blob: &Blob<'_>,
    state: i64,
) -> Result<bool, CodecError> {
    compared_since(ctx, blob, state, false, |before, after| {
        before.1.is_some() == before.0.is_some()
            && after.1.is_some() == after.0.is_some()
            && changes_attributes_only(before.1, after.1)
    })
}

/// Whether each state of the history of `blob` after its state `state` holds
/// the records of that state: each entity slot that a later state changes
/// holds a record of the same name and the same fields in all of them, the
/// pointer to the attribute chain and the attribute records included. `false`
/// also where [`compared_since`] compares nothing.
pub(crate) fn same_records_since(
    ctx: &DecodeContext<'_>,
    blob: &Blob<'_>,
    state: i64,
) -> Result<bool, CodecError> {
    compared_since(ctx, blob, state, true, |before, after| {
        matches!(
            (before.1, after.1),
            (Some(before), Some(after))
                if before.name == after.name && payload(before) == payload(after)
        )
    })
}

/// The revision of a slot at one state, if any, and its archived record.
type Held<'r> = (Option<i64>, Option<&'r Record>);

/// Whether `same` holds for each entity slot that a state after `state`
/// changes, between the state `state` and the head, and with `each` also
/// between each state after `state` and the head. `false` where the history or
/// its record archive does not decode, where it stores no state `state`, or
/// where one of the later states changes a slot twice.
fn compared_since(
    ctx: &DecodeContext<'_>,
    blob: &Blob<'_>,
    state: i64,
    each: bool,
    same: impl Fn(Held<'_>, Held<'_>) -> bool,
) -> Result<bool, CodecError> {
    let unbound = task(ctx, "the history and its record archive", |ctx| {
        Ok(super::decode_unbound(
            ctx,
            blob.bytes,
            blob.stream,
            blob.width,
            blob.history_boundary,
            cadmpeg_core::parallelism(),
        )?
        .ok_or_else(|| "the history or its record archive does not decode".to_owned()))
    })?;
    let Ok((states, cached)) = unbound else {
        return Ok(false);
    };
    let archive = &cached.archive;
    let mut walker = EntityVersionWalker::new(&states, cached.active_count, &cached.archived_ids);
    let mut head = FastMap::<i64, Option<i64>>::default();
    // The slots that the state visited last changes. With `each`, every other
    // slot of `head` was compared at its present revision.
    let mut changed = FastSet::default();
    while let Some(index) = walker.next_step() {
        let versions = walker.versions();
        let reached = states[index].state_id == state;
        if reached || each {
            let held =
                |revision: Option<i64>| (revision, revision.and_then(|found| archive.get(found)));
            let kept = |slot: &i64| {
                let head = head.get(slot).copied().flatten();
                same(held(versions.get(*slot)), held(head))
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

/// The records of one stored state.
#[cfg_attr(test, derive(Debug))]
pub(crate) struct StateRecords {
    pub(crate) records: Topology,
    pub(crate) projected_ends: usize,
    /// The native records of the state that its records leave undecoded.
    pub(crate) unknowns: Vec<UnknownRecord>,
    /// What the admission of its records leaves unstated.
    pub(crate) notes: Vec<Note>,
    /// The helix records of the state's graph whose axis the decode states
    /// because they store the zero vector.
    pub(crate) helix_axes_assumed: usize,
    /// The number of the records among those the read decodes, the head
    /// first.
    pub(crate) sequence: u64,
    /// The records that may differ from those decoded before them.
    pub(crate) dirty: Option<patch::Dirty>,
    /// The records of the state decoded right before, that the records do
    /// not take, where the records are built from the records of that
    /// state; its candidates are these records, in order.
    pub(crate) prior: Option<Topology>,
}

#[cfg(test)]
impl StateRecords {
    /// What a state's records state, without how they were decoded.
    fn stated(self) -> (Topology, Vec<UnknownRecord>, Vec<Note>) {
        (self.records, self.unknowns, self.notes)
    }
}

/// The head of one history that a timeline's states use.
pub(crate) struct Read {
    /// The state id of the head.
    pub(crate) head: i64,
    /// The body of the head that each key of the read's consumed keys
    /// selects.
    pub(crate) head_consumed: BTreeMap<u64, BodyId>,
    /// The bodies of the head that are not current, that no consumed key
    /// selects, and that are no sketch region and no working body.
    pub(crate) head_unnamed: BTreeSet<BodyId>,
    /// The working bodies of the head that store a key in no earlier state.
    /// No state keeps them.
    pub(crate) head_working: BTreeSet<BodyId>,
    /// The working bodies of the head that store a key in an earlier state.
    /// No state keeps them.
    pub(crate) head_key_lost: BTreeSet<BodyId>,
    /// Why the want of the head state that keeps no consumed body is not
    /// read, where it is wanted.
    pub(crate) head_unread: Option<String>,
}

/// The revision of each slot of a record table at one state, sorted by slot.
#[derive(Clone)]
pub(crate) struct Revisions(std::sync::Arc<[(i64, i64)]>);

/// Slots of a record table.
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

    /// The number of its slots.
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Its slots whose revision `before` does not hold, and those whose
    /// revision `head` does not hold.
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

/// Result of compacting one state step inside a parallel segment worker.
pub(crate) struct CompactStep {
    pub(crate) outcome: Result<Box<dyn std::any::Any + Send>, String>,
    pub(crate) sequence: u64,
    pub(crate) records: Option<Box<StateRecords>>,
    /// The number of records of the state.
    pub(crate) count: usize,
}

/// Revision comparison input passed to [`StepCompactor::compact_step`].
pub(crate) enum StepRevisions<'a> {
    /// Exact O(delta) diff computed in the segment worker against an identity
    /// head state.
    Delta {
        changed: &'a Slots,
        after: &'a SlotVersions,
        active_count: i64,
    },
}

/// Optional worker-local compactor used during parallel state walks.
pub(crate) trait StepCompactor: Sync {
    fn can_compact(&self, prev: &Want, curr: &Want) -> bool;

    fn compact_step(
        &self,
        restored_prev: Option<&StateRecords>,
        prev_sequence: u64,
        curr: &mut StateRecords,
        revisions: StepRevisions<'_>,
    ) -> CompactStep;
}

/// What takes the records of the head of a history and of its wanted
/// states as the walk reads them.
pub(crate) trait Sink {
    fn revisions(&mut self, _state: i64, _revisions: Revisions) {}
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
    /// Takes the records of the head that the current bodies reach, and
    /// their sequence number.
    fn head(&mut self, records: Topology, sequence: u64);
    /// Takes the full state records of the head so the sink may release them
    /// for the first step.
    fn head_records(&mut self, records: StateRecords) {
        self.head(records.records, records.sequence);
    }
    /// Takes the wanted state `want`, or why it is not read.
    fn state(&mut self, want: &Want, records: Result<StateRecords, String>);
    /// The records of the last state that the sink took, where the sink
    /// needs no more of them than what the records of `want`, the state
    /// read next, do not take.
    fn release(&mut self, _want: &Want) -> Option<StateRecords> {
        None
    }
    /// The number of records of the states that the sink keeps for later
    /// steps.
    fn kept(&self) -> usize {
        0
    }
    /// Takes back the records that [`Sink::release`] gave, where the
    /// records of the state read next do not take them.
    fn restore(&mut self, _records: StateRecords) {}
    /// The sink uses no state after the head that it has not taken.
    fn done(&self) -> bool {
        false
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
    /// Commits a pre-computed compact step produced by [`Self::step_compactor`].
    /// The step into `want` must be the sink's next one: the sink takes any
    /// other `want` as a state that is not read.
    fn commit_compact_step(&mut self, _want: &Want, _step: CompactStep) {}
}

/// The bodies of the head of a history that a read keeps.
pub(crate) struct HeadBodies<'a> {
    /// The identity prefix of the document whose records the state holds.
    pub(crate) prefix: &'a str,
    /// The bodies that the current geometry holds.
    pub(crate) current: &'a BTreeSet<BodyId>,
    /// The body-map keys whose consumed bodies the head holds.
    pub(crate) keys: &'a BTreeSet<u64>,
    /// The states keep the bodies of the head that are not current, that no
    /// key selects, and that are no sketch region and no working body.
    pub(crate) unnamed: bool,
    /// The keys of `keys` whose consumed bodies no timeline item consumes,
    /// which the states keep.
    pub(crate) unconsumed: &'a BTreeSet<u64>,
    /// The keys are zero-based body ordinals of the head's blob.
    pub(crate) ordinal_keys: bool,
    /// A null body key marks no working body.
    pub(crate) null_keys: bool,
}

impl HeadBodies<'_> {
    /// The states keep bodies of the head that its records omit.
    pub(crate) fn projected(&self) -> bool {
        self.unnamed || !self.unconsumed.is_empty()
    }

    /// The head body that each key selects among `body_keys`, or why a key
    /// selects no single body.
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
    /// A reader under `tolerances` whose states may decode `work` table
    /// entries.
    pub(crate) fn new(tolerances: Tolerances, work: usize) -> Self {
        Self {
            tolerances,
            work: WorkBudget::new(work),
        }
    }

    pub(crate) fn with_budget(tolerances: Tolerances, work: WorkBudget) -> Self {
        Self { tolerances, work }
    }

    /// The states `wanted` of the history of `blob`, whose head holds the
    /// bodies `held`. The head and then each wanted state, newest first, go
    /// to `sink`. A want that is not read leaves the wants of earlier states
    /// unread. Where `held` keeps bodies of the head that its records omit, a
    /// want of the head state that keeps no consumed body is the projection
    /// of the head: it does not go to `sink` where the head has no such body, a
    /// failure to read it leaves the earlier wants readable, and its table
    /// charges the work budget once with the head. The outer error is a
    /// decode ceiling. The inner error says why the history gives no states.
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
        let unbound = task(ctx, "the history and its record archive", |ctx| {
            Ok(super::decode_unbound(
                ctx,
                blob.bytes,
                blob.stream,
                blob.width,
                blob.history_boundary,
                max_workers,
            )?
            .ok_or_else(|| "the history or its record archive does not decode".to_owned()))
        })?;
        let (mut states, cached) = match unbound {
            Ok(unbound) => unbound,
            Err(reason) => return Ok(Err(reason)),
        };
        for state in &mut states {
            state.state_id = ordered_id(state.state_id, state.previous_ref, state.next_ref);
        }
        let crate::history_records::CachedRecordArchive {
            archive,
            active_count,
            archived_ids,
            subtypes,
        } = cached;
        let (wave_width, min_parallel_wants) =
            parallel_wave_plan(active_count, max_workers, sink.supports_compaction());
        let run_parallel =
            wave_width > 1 && min_parallel_wants.is_some_and(|min| wanted.len() >= min);
        let factory = DecoderFactory {
            blob,
            prefix,
            header: &header.metadata,
            subtypes: &subtypes,
            archive: &archive,
            tolerances: &self.tolerances,
            frozen_carriers: None,
        };
        if run_parallel {
            return self.read_parallel(
                ctx,
                ParallelInput {
                    states: &states,
                    active_count,
                    archived_ids: &archived_ids,
                    factory,
                },
                (held, wanted),
                sink,
                wave_width,
            );
        }
        let decoder = factory.make(&self.work, 0, max_workers);
        let wanted_states: FastSet<i64> = wanted.iter().map(|want| want.state).collect();
        let mut state_want_counts: FastMap<i64, usize> = FastMap::default();
        for want in wanted {
            *state_want_counts.entry(want.state).or_default() += 1;
        }
        let mut revisions = FastSet::default();
        let mut before_revs: FastMap<i64, Option<i64>> = FastMap::default();
        // The state that `before_revs` holds revisions of.
        let mut anchor = None::<i64>;
        let mut walked = None::<i64>;
        let mut head = None::<Result<HeadState<'_>, String>>;
        let mut refusals = Refusals::default();
        let mut undone = None::<usize>;
        let mut ambiguous = Ambiguous::default();
        let mut walker = EntityVersionWalker::new(&states, active_count, &archived_ids);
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
                decoder.table.borrow_mut().undo(&states[later]);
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
            let mut delta_changed: Option<Slots> = None;
            if let Some(only) = single_delta_want {
                if sink.must_save_revisions(only) {
                    revisions.insert(state_id);
                    sink.revisions(state_id, Revisions::from_slot_versions(versions));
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
                sink.revisions(state_id, Revisions::from_slot_versions(versions));
            }
            if head.is_none() {
                head = Some(decoder.read_head(ctx, sink, &states, (state_id, versions), held)?);
                decoder.carriers.clear();
            }
            let Some(Ok(head)) = &head else {
                continue;
            };
            for read in head.wants(wanted, state_id) {
                let at = (versions, &ambiguous);
                let mut records = decoder.step(ctx, sink, head, at, read, &mut refusals)?;
                if let Some(changed) = delta_changed.take() {
                    // The candidates compare with the state walked before.
                    if walked == anchor {
                        if let (Ok(rec), Some(patch)) =
                            (&mut records, decoder.patch.borrow().as_ref())
                        {
                            if let Some(dirty) = rec.dirty.as_mut() {
                                patch.extend_revised(&changed, dirty);
                            }
                        }
                    }
                    sink.state_with_delta(read.want, records, &changed, versions, active_count);
                } else {
                    sink.state(read.want, records);
                }
            }
            if hands_over {
                walked = Some(state_id);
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

    fn read_parallel(
        &self,
        ctx: &DecodeContext<'_>,
        input: ParallelInput<'_, '_>,
        (held, wanted): (&HeadBodies<'_>, &BTreeSet<Want>),
        sink: &mut dyn Sink,
        workers: usize,
    ) -> Result<Result<Read, String>, CodecError> {
        struct PlannedItem {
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
            want: Want,
            reason: String,
            exhaust_work: bool,
        }
        enum SegmentItemOutcome {
            Full(Result<Box<StateRecords>, String>, Option<(i64, Revisions)>),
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

        let head_unit_workers = (workers / 2).max(1);
        let mut head_decoder = factory.make(&self.work, 0, head_unit_workers);
        let wave_width = workers.max(2);
        let seg_min = 4;
        let seg_size = wanted.len().div_ceil(wave_width).max(seg_min);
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

        if let Some(index) = walker.next_step() {
            let versions = walker.versions();
            undone = Some(index);
            let state_id = states[index].state_id;
            revisions.insert(state_id);
            sink.revisions(state_id, Revisions::from_slot_versions(versions));
            let read = head_decoder.read_head(ctx, sink, states, (state_id, versions), held)?;
            if let Ok(head) = &read {
                for read in head.wants(wanted, state_id) {
                    let at = (versions, &ambiguous);
                    let records = head_decoder.step(ctx, sink, head, at, read, &mut refusals)?;
                    sink.state(read.want, records);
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
        // The plan of a wave runs ahead of the commit of its states.
        let mut plan = Refusals {
            stopped: refusals.stopped.clone(),
            unread: None,
        };

        let run_serial_segment = |seg: &PlannedSegment,
                                  start_versions: &SlotVersions,
                                  warmup: Option<&PlannedWarmup>,
                                  sink: &mut dyn Sink,
                                  refusals: &mut Refusals|
         -> Result<(), CodecError> {
            let serial_decoder = factory.make(&self.work, seg.first_seq, head_unit_workers);
            let mut versions = start_versions.clone();
            for (item_idx, item) in seg.items.iter().enumerate() {
                if sink.done() {
                    break;
                }
                for &later in &item.undo_indices {
                    versions.apply_undo(&states[later]);
                    serial_decoder.table.borrow_mut().undo(&states[later]);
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
                    projection: item.projection,
                };
                let records =
                    serial_decoder.read_state(ctx, sink, &head, &versions, read, released)?;
                if let Err(reason) = &records {
                    refusals.note(reason, item.projection);
                }
                sink.state(&item.want, records);
            }
            Ok(())
        };

        let run_segment = |local_ctx: &DecodeContext<'_>,
                           seg: &PlannedSegment,
                           compactor: Option<&dyn StepCompactor>,
                           drop_last_records: bool,
                           kept: &std::sync::atomic::AtomicUsize|
         -> Option<SegmentOutput> {
            // The states that the sink keeps and those that the segments of a
            // wave hold until their commit fit together in what the decode has
            // left.
            let holds = |state: &StateRecords| {
                let count = state.records.entity_count();
                let before = kept.fetch_add(count, std::sync::atomic::Ordering::Relaxed);
                matches!(fits_beside(local_ctx, before, count), Ok(Ok(())))
            };
            let noop_budget = WorkBudget::new(usize::MAX);
            let local_decoder = factory.make(&noop_budget, seg.first_seq, 1);
            // Release segment version snapshots from the shared wave plan on entry.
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
                    if !first.projection
                        && compactor.is_some_and(|c| c.can_compact(&warmup_want, &first.want))
                    {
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
                } else if warmup_undo.is_some() {
                    !item.projection && prev_state.is_some()
                } else {
                    false
                };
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
                if let Some(prev_rec) = prev_state.take() {
                    *local_decoder.prior.borrow_mut() = Some(prev_rec);
                }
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
                let restored_prev = local_decoder.prior.borrow_mut().take();
                let next_will_compact = i + 1 < seg.items.len()
                    && !item.projection
                    && !seg.items[i + 1].projection
                    && compactor.is_some_and(|c| c.can_compact(&item.want, &seg.items[i + 1].want));
                let multi_use = state_want_counts
                    .get(&item.want.state)
                    .copied()
                    .unwrap_or(0)
                    > 1;
                let need_full_revs =
                    item.needs_revs && (!can_compact_curr || !next_will_compact || multi_use);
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
                                let step_revs = StepRevisions::Delta {
                                    changed: &changed,
                                    after: &versions,
                                    active_count,
                                };
                                let mut step = compactor.compact_step(
                                    restored_prev.as_ref(),
                                    prev_seq,
                                    &mut records,
                                    step_revs,
                                );
                                drop(restored_prev);
                                let step_revs_out = need_full_revs.then(|| {
                                    (item.want.state, Revisions::from_slot_versions(&versions))
                                });
                                if step.outcome.is_ok() {
                                    if next_will_compact {
                                        prev_state = Some(records);
                                    } else {
                                        if i + 1 < seg.items.len() {
                                            prev_state = Some(prior_for_patch(&records));
                                        }
                                        if !(i + 1 == seg.items.len() && drop_last_records) {
                                            if !holds(&records) {
                                                return None;
                                            }
                                            step.records = Some(Box::new(records));
                                        }
                                    }
                                }
                                outcomes.push(SegmentItemOutcome::Compact(step, step_revs_out));
                                continue;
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
                        let item_revs = need_full_revs
                            .then(|| (item.want.state, Revisions::from_slot_versions(&versions)));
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
            if local_ctx.resource_refusal().is_some() {
                return None;
            }
            Some(SegmentOutput { items: outcomes })
        };

        while !sink.done()
            && !fell_back_to_serial
            && (!walker_exhausted || !current_items.is_empty())
        {
            let wave_start_versions = current_start_versions
                .clone()
                .unwrap_or_else(|| walker.versions().clone());
            let mut wave_segments: Vec<PlannedSegment> = Vec::with_capacity(wave_width);
            while wave_segments.len() < wave_width {
                let Some(index) = walker.next_step() else {
                    walker_exhausted = true;
                    break;
                };
                let versions = walker.versions();
                if let Some(later) = undone.replace(index) {
                    ambiguous.undo(&states[later]);
                    pending_undos.push(later);
                }
                let state_id = states[index].state_id;
                let mut item_needs_revs = plan.stopped.is_none()
                    && wanted_states.contains(&state_id)
                    && revisions.insert(state_id);
                for WantRead { want, projection } in head.wants(wanted, state_id) {
                    if let Some(reason) = plan.next(&ambiguous) {
                        post_stop.push(PostStop {
                            want: want.clone(),
                            reason,
                            exhaust_work: false,
                        });
                        continue;
                    }
                    let charge = if projection { 0 } else { versions.len() };
                    if charge > planned_work {
                        plan.note(WORK_BOUND, false);
                        post_stop.push(PostStop {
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
            let compactor = sink.step_compactor(&wave_wants);
            let predicted_full: usize = wave_segments
                .iter()
                .map(|seg| {
                    let mut full = 0_usize;
                    let mut prev_compact_ok = false;
                    for (i, item) in seg.items.iter().enumerate() {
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
                        if !compact {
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
                    let drop_last = s + 1 < wave_segments.len()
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
            let mut wave_aborted = wave_aborted_early;
            for (seg, fork) in wave_segments.iter().zip(forks) {
                if sink.done() {
                    break;
                }
                if !ctx.commit_fork(&fork) {
                    wave_aborted = true;
                    break;
                }
                for (item, outcome) in seg.items.iter().zip(fork.value.items) {
                    if sink.done() {
                        break;
                    }
                    let item_revs = match &outcome {
                        SegmentItemOutcome::Full(_, revs)
                        | SegmentItemOutcome::Compact(_, revs) => revs,
                    };
                    if let Some((sid, revs)) = item_revs {
                        sink.revisions(*sid, revs.clone());
                    }
                    if let Some(reason) = &refusals.stopped {
                        sink.state(&item.want, Err(reason.clone()));
                        continue;
                    }
                    if item.charge != 0 && !self.work.charge_by(item.charge) {
                        refusals.note(WORK_BOUND, false);
                        sink.state(&item.want, Err(WORK_BOUND.to_owned()));
                        continue;
                    }
                    let count = match &outcome {
                        SegmentItemOutcome::Full(Ok(records), _) => {
                            Some(records.records.entity_count())
                        }
                        SegmentItemOutcome::Full(Err(_), _) => None,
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
                                refusals.note(reason, item.projection);
                            }
                            sink.state(&item.want, outcome);
                        }
                        SegmentItemOutcome::Compact(step, _) => {
                            sink.commit_compact_step(&item.want, step);
                        }
                    }
                }
                committed_in_wave += 1;
            }
            if wave_aborted || forks_len < wave_segments.len() {
                let mut replay_versions = wave_start_versions;
                for (s, seg) in wave_segments.iter().enumerate() {
                    if sink.done() {
                        break;
                    }
                    let prev_end_versions = (s >= committed_in_wave && seg.warmup_meta.is_some())
                        .then(|| replay_versions.clone());
                    for &later in &seg.entry_undos {
                        replay_versions.apply_undo(&states[later]);
                    }
                    if s >= committed_in_wave {
                        let seg_warmup = seg.warmup_meta.as_ref().zip(prev_end_versions).map(
                            |((want, seq, undo_to_first), versions)| PlannedWarmup {
                                versions,
                                want: want.clone(),
                                seq: *seq,
                                undo_to_first: undo_to_first.clone(),
                            },
                        );
                        run_serial_segment(
                            seg,
                            &replay_versions,
                            seg_warmup.as_ref(),
                            sink,
                            &mut refusals,
                        )?;
                    }
                    for item in &seg.items {
                        for &later in &item.undo_indices {
                            replay_versions.apply_undo(&states[later]);
                        }
                    }
                }
                if let Some(start_versions) = current_start_versions.take() {
                    if !sink.done() {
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
                            &start_versions,
                            warmup.as_ref(),
                            sink,
                            &mut refusals,
                        )?;
                    }
                }
                fell_back_to_serial = true;
            }
        }

        if fell_back_to_serial && !sink.done() && !walker_exhausted {
            let tail_decoder = factory.make(&self.work, next_seq, head_unit_workers);
            while !sink.done() {
                let Some(index) = walker.next_step() else {
                    break;
                };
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
                    let at = (versions, &ambiguous);
                    let records = tail_decoder.step(ctx, sink, &head, at, read, &mut refusals)?;
                    sink.state(read.want, records);
                }
            }
        }

        if !walker.finish() {
            return Ok(Err("the walk of its states is incomplete".to_owned()));
        }
        for PostStop {
            want,
            reason,
            exhaust_work,
        } in post_stop
        {
            if sink.done() {
                break;
            }
            let reason = match &refusals.stopped {
                Some(stopped) => stopped.clone(),
                None => {
                    if exhaust_work {
                        self.work.exhaust();
                    }
                    refusals.note(&reason, false);
                    reason
                }
            };
            sink.state(&want, Err(reason));
        }

        Ok(Ok(head.into_read(refusals)))
    }
}

/// Why a state is not read where its table exceeds the work left.
const WORK_BOUND: &str = "the state work bound is reached";

struct ParallelInput<'a, 'b> {
    states: &'b [DeltaStateView<'a>],
    active_count: i64,
    archived_ids: &'b [i64],
    factory: DecoderFactory<'b>,
}

/// What the decoders of one history share.
struct DecoderFactory<'a> {
    blob: &'a Blob<'a>,
    prefix: &'a str,
    header: &'a cadmpeg_asm::kernel_header::KernelHeader,
    subtypes: &'a cadmpeg_asm::nurbs::toks::SubtypeTable,
    archive: &'a crate::history_records::archive::HistoricalRecordArchive,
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
            table: std::cell::RefCell::default(),
            patch: std::cell::RefCell::default(),
            prior: std::cell::RefCell::default(),
            sequence: std::cell::Cell::new(seq),
            unit_workers: unit_workers.max(1),
            #[cfg(test)]
            last: std::cell::RefCell::default(),
            #[cfg(test)]
            shadow: std::cell::Cell::new(None),
        }
    }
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

/// The head of a history.
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Head {
    bodies: BTreeSet<BodyId>,
    /// Its body of each consumed body-map key that selects one.
    consumed: BTreeMap<u64, BodyId>,
    /// Its bodies that are not current, that no consumed key selects, and
    /// that are no sketch region and no working body.
    unnamed: BTreeSet<BodyId>,
    /// Its working bodies that are not current, that no consumed key
    /// selects, and that are no sketch region, each with its slot.
    working: BTreeMap<BodyId, i64>,
}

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

/// What decodes the record table of one state of a history.
struct StateDecoder<'a> {
    prefix: &'a str,
    blob: &'a Blob<'a>,
    header: &'a cadmpeg_asm::kernel_header::KernelHeader,
    /// The carriers that the decoded states share.
    carriers: cadmpeg_asm::brep::carriers::StreamCarriers<'a>,
    archive: &'a crate::history_records::archive::HistoricalRecordArchive,
    tolerances: &'a Tolerances,
    budget: &'a WorkBudget,
    /// The record table of the last state the walk decoded.
    table: std::cell::RefCell<table::RecordTable<'a>>,
    /// What the records of the last decoded state leave for the next.
    patch: std::cell::RefCell<Option<patch::Patch>>,
    /// The records of the last decoded state, which the sink gave back for
    /// the records of the state decoded next to take.
    prior: std::cell::RefCell<Option<StateRecords>>,
    /// The sequence number of the next records.
    sequence: std::cell::Cell<u64>,
    /// Maximum nested unit workers for cold or unsplit state decodes.
    unit_workers: usize,
    /// The records of the last decoded state.
    #[cfg(test)]
    last: std::cell::RefCell<Option<Topology>>,
    /// How [`StateDecoder::check_state`] decodes a table, while it runs.
    #[cfg(test)]
    shadow: std::cell::Cell<Option<Decode>>,
}

/// How a test decodes a record table.
#[cfg(test)]
#[derive(Clone, Copy)]
enum Decode {
    /// As the model decode does.
    Model,
    /// As stored states are decoded.
    State,
}

impl StateDecoder<'_> {
    /// The head and the records its current bodies reach, or why it is not
    /// read.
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
            .records(ctx, asm, origins.as_ref(), &kept)?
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

    /// The records of one state: those its current bodies reach, those of
    /// the consumed bodies of `head` that `consumed` or the unconsumed keys
    /// of `held` key, those of the
    /// unnamed bodies of `head` where `held` keeps them, and those of each
    /// body the head does not hold that is no sketch region. Where `charge`
    /// is false, the table is that of the head and does not charge again.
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
        self.records(ctx, asm, origins.as_ref(), &kept)
    }

    /// The id that the body `body` of a decoded graph takes in the model
    /// blob.
    fn qualified(&self, body: &BodyId) -> Result<BodyId, CodecError> {
        let id = match self.blob.namespace {
            Some(namespace) => Brep::qualified_body(crate::ids::ID_FORMAT, namespace, body)?,
            None => body.clone(),
        };
        BodyId::mint(
            id.as_str()
                .replacen("f3d:", &format!("f3d:{}", self.prefix), 1),
        )
        .map_err(CodecError::malformed)
    }

    /// The B-rep graph of the record table `versions` maps to, with the row
    /// of the last graph that each row is where the graph is decoded by
    /// unit. Where `charge` is true, the table charges the work budget.
    fn brep(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &SlotVersions,
        charge: bool,
    ) -> Result<Result<(AsmBrep, Option<Origins>), String>, CodecError> {
        #[cfg(test)]
        let charged = charge && self.shadow.get().is_none();
        #[cfg(not(test))]
        let charged = charge;
        if charged && !self.budget.charge_by(versions.len()) {
            return Ok(Err(WORK_BOUND.to_owned()));
        }
        let mut patched = self.table.borrow_mut();
        let table_delta = patched.records_and_changes(versions, self.archive);
        #[cfg(test)]
        let hashed = versions
            .iter()
            .collect::<crate::history_records::fast_map::FastMap<i64, i64>>();
        #[cfg(test)]
        let fresh = super::history_bodies::materialize_hashed_table(&hashed, self.archive);
        #[cfg(test)]
        assert_eq!(
            table_delta.as_ref().map(|(table, _)| table
                .iter()
                .copied()
                .map(table::Identity::of)
                .collect::<Vec<_>>()),
            fresh
                .as_ref()
                .map(|fresh| fresh.iter().copied().map(table::Identity::of).collect()),
            "a patched record table differs from the table of its revisions"
        );
        #[cfg(test)]
        let (table, delta) = match self.shadow.get() {
            Some(Decode::Model) => match fresh.as_deref() {
                Some(t) => (t, TableDelta::Full),
                None => return Ok(Err("its record table is incomplete".to_owned())),
            },
            _ => match table_delta {
                Some(td) => td,
                None => return Ok(Err("its record table is incomplete".to_owned())),
            },
        };
        #[cfg(not(test))]
        let Some((table, delta)) = table_delta
        else {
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

    /// The graph of `table` decoded by unit from the units of the last
    /// table, on a checkpoint of `ctx`, with its charges committed to
    /// `ctx`; where that fails, refuses or does not fit `ctx`, the graph
    /// decoded whole.
    fn by_unit(
        &self,
        ctx: &DecodeContext<'_>,
        table: &[&cadmpeg_asm::sab::Record],
        delta: TableDelta<'_>,
    ) -> Result<(AsmBrep, Option<Origins>), CodecError> {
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
            .map(|asm| (asm, None));
        }
        let mut patch = self.patch.borrow_mut();
        let units = &mut patch.get_or_insert_with(patch::Patch::default).units;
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
                    format: crate::ids::ID_FORMAT,
                },
                self.unit_workers,
            )
        });
        if let Ok(Decoded { graph, origins }) = decoded {
            match &origins.attributes {
                ArenaOrigins::Identity(_) => {}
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
                }
                ArenaOrigins::Full(vec) => {
                    crate::brep::check_links(
                        graph
                            .attributes
                            .iter()
                            .zip(vec)
                            .filter(|(_, origin)| **origin == NEW)
                            .map(|(attribute, _)| attribute),
                    )?;
                }
            }
            return Ok((graph, Some(origins)));
        }
        *units = StreamUnits::new();
        crate::brep::decode_state(
            ctx,
            table,
            self.blob.bytes,
            self.header,
            &self.carriers,
            self.blob.stream,
        )
        .map(|asm| (asm, None))
    }

    /// The topology records of `asm` that its bodies `kept` reach, with the
    /// ids of the model blob, as the model geometry admits them, and the
    /// native records they leave undecoded. The records are patched from
    /// those of the last decoded state where the patch fits the decode;
    /// otherwise they are decoded fresh. The patched records may take the
    /// records that the sink gave back.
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
                let records = patch.commit(asm, patched);
                *self.patch.borrow_mut() = Some(patch);
                Ok(Ok(records))
            }
            None => self.fresh(ctx, asm, kept, sequence),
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

    /// The records of `asm` that `patch` gives on a checkpoint of `ctx`,
    /// with their charges committed to `ctx`; none where the patch fails,
    /// refuses or does not fit `ctx`, with the records that the sink gave
    /// back as they were.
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

    /// The records of [`Self::records`], decoded fresh.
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
            brep.qualify_ids(ctx, crate::ids::ID_FORMAT, namespace)?;
        }
        let mut scratch = CadIr::empty();
        scratch.tolerances = *self.tolerances;
        let attributes = brep.asm.attributes.len();
        let mut notes = Vec::new();
        let admitted = cadmpeg_asm::brep::transfer::transfer_state_geometry(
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

    /// Rewrites the ids of `records` to those of the document that the scope
    /// reads: a member's `File` definition reads the records of the document
    /// that places the member, whose ids carry the member's prefix.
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

/// `id` with the identity prefix `prefix`, as the records of a state that a
/// scope reads take it.
fn prefixed(prefix: &str, id: &str) -> String {
    id.strip_prefix("f3d:")
        .map_or_else(|| id.to_owned(), |local| format!("f3d:{prefix}{local}"))
}

/// Gives `note` the identity prefix `prefix`.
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

/// Gives the ids of `records`, `unknowns` and `notes` the identity prefix
/// `prefix`.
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
    /// Decodes a table with `decode` as the model decode builds the graph
    /// and as stored states are decoded, each on a checkpoint of `ctx`, and
    /// asserts that both give the same result, charges and refusal.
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
        let table_backup = self.table.borrow().clone();
        let prior = self.prior.take();
        let model = run(Decode::Model);
        *self.table.borrow_mut() = table_backup.clone();
        let patch = self.patch.borrow().clone();
        let state = run(Decode::State);
        *self.table.borrow_mut() = table_backup;
        *self.patch.borrow_mut() = patch;
        *self.prior.borrow_mut() = prior;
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

/// The state id of each `delta_state` of the history of `blob` and the
/// native id of its record, read from the state headers. The key of a head
/// that stores the identity `0` is [`UNNUMBERED_HEAD`].
pub(crate) fn state_ids(blob: &Blob<'_>) -> Option<BTreeMap<i64, String>> {
    let index =
        crate::history_records::framing::HistoryHeaderIndex::read(blob.bytes, blob.width, 0)?;
    Some(ordered_states(&index.history(blob.stream)))
}

/// The native id of the record of each state of `history`, keyed as by
/// [`state_ids`].
pub(crate) fn ordered_states(
    history: &crate::history_records::AsmHistory,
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

/// The slots whose revision a state of a walk does not fix: each slot that
/// the board of a later state updates twice, and that no board between them
/// changes, with the id of that later state.
#[derive(Default)]
struct Ambiguous(BTreeMap<i64, i64>);

impl Ambiguous {
    /// Adds the reversal of the board of `state`, the earliest state undone.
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

    /// The first ambiguous slot, with the state that updates it twice.
    fn first(&self) -> Option<(i64, i64)> {
        self.0.iter().next().map(|(slot, by)| (*slot, *by))
    }
}

/// Whether buffering `predicted_full` non-compacted `StateRecords` across one
/// parallel wave fits inside the wave's full-state memory budget.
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

fn parallel_wave_plan(
    active_count: i64,
    max_workers: usize,
    streaming_compact: bool,
) -> (usize, Option<usize>) {
    let active_records = usize::try_from(active_count).ok();
    let (mem_budget, bytes_per_record): (usize, usize) = if streaming_compact {
        (384 << 20, 1024)
    } else {
        (256 << 20, 4096)
    };
    let wave_width = active_records
        .and_then(|n| n.checked_mul(bytes_per_record))
        .map_or(1, |est_worker_bytes| {
            let wave_cap = if active_records.is_some_and(|n| n > 10_000) {
                max_workers.min(8)
            } else {
                max_workers
            };
            (mem_budget / est_worker_bytes.max(8 << 20)).min(wave_cap)
        });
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
        assert_eq!(cw50, 7);
        assert_eq!(cmin50, Some(28));

        let (cw100, cmin100) = parallel_wave_plan(100_000, 16, true);
        assert_eq!(cw100, 3);
        assert_eq!(cmin100, Some(12));

        let (cw200, cmin200) = parallel_wave_plan(200_000, 16, true);
        assert_eq!(cw200, 1);
        assert_eq!(cmin200, Some(12));

        assert!(full_outcomes_fit(10_000, 1));
        assert!(full_outcomes_fit(10_000, 8));
        assert!(!full_outcomes_fit(200_000, 10));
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
            _revisions: StepRevisions<'_>,
        ) -> CompactStep {
            CompactStep {
                outcome: Ok(Box::new(())),
                sequence: curr.sequence,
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
}
