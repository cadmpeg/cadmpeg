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
//! limits left refuse is not read, and the decode goes on.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, Rollback, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::unknown::UnknownRecord;

use cadmpeg_asm::brep::units::{Decoded, Origins, Source, StreamUnits, NEW};
use cadmpeg_asm::brep::AsmBrep;

use crate::brep::Brep;
use crate::geometry_admission::{self, Note};
use crate::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_asm::history::{DeltaStateView, EntityChange};

pub(crate) mod patch;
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
    match ctx.try_transaction(&arena, work) {
        Ok(out) => Ok(out),
        Err(Rollback::Failed(error)) => Err(error),
        Err(Rollback::Unfit) => Ok(Err(format!(
            "{what} does not fit the decode's resource limits left"
        ))),
    }
}

/// The model blob of one ASM history.
pub(crate) struct Blob<'a> {
    pub(crate) bytes: &'a [u8],
    /// The entry name of the blob.
    pub(crate) stream: &'a str,
    pub(crate) width: RefWidth,
    /// The namespace that qualifies the blob's record ids, where the decode
    /// selects several model blobs.
    pub(crate) namespace: Option<&'a str>,
}

/// One state of a history, with the consumed bodies it keeps.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Want {
    pub(crate) state: i64,
    /// The body-map keys of the consumed bodies of the head that the state
    /// holds.
    pub(crate) consumed: BTreeSet<u64>,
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
    /// selects, and that are no sketch region.
    pub(crate) head_unnamed: BTreeSet<BodyId>,
    /// Why the want of the head state that keeps no consumed body is not
    /// read, where it is wanted.
    pub(crate) head_unread: Option<String>,
}

/// The revision of each slot of a record table at one state, sorted by slot.
#[derive(Clone)]
pub(crate) struct Revisions(std::sync::Arc<[(i64, i64)]>);

/// Slots of a record table.
#[derive(Default)]
pub(crate) struct Slots(FastSet<i64>);

impl Revisions {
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
    pub(crate) fn contains(&self, slot: i64) -> bool {
        self.0.contains(&slot)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Result of compacting one state step inside a parallel segment worker.
pub(crate) struct CompactStep {
    pub(crate) outcome: Result<Box<dyn std::any::Any + Send>, String>,
    pub(crate) sequence: u64,
    pub(crate) records: Option<Box<StateRecords>>,
}

/// Optional worker-local compactor used during parallel state walks.
pub(crate) trait StepCompactor: Sync {
    fn can_compact(&self, prev: &Want, curr: &Want) -> bool;

    fn compact_step(
        &self,
        restored_prev: Option<&StateRecords>,
        prev_sequence: u64,
        curr: &mut StateRecords,
        before_revs: Option<&Revisions>,
        after_revs: Option<&Revisions>,
        head_revs: Option<&Revisions>,
    ) -> CompactStep;
}

/// What takes the records of the head of a history and of its wanted
/// states as the walk reads them.
pub(crate) trait Sink {
    fn revisions(&mut self, _state: i64, _revisions: Revisions) {}
    /// Takes the records of the head that the current bodies reach, and
    /// their sequence number.
    fn head(&mut self, records: Topology, sequence: u64);
    /// Takes the wanted state `want`, or why it is not read.
    fn state(&mut self, want: &Want, records: Result<StateRecords, String>);
    /// The records of the last state that the sink took, where the sink
    /// needs no more of them than what the records of `want`, the state
    /// read next, do not take.
    fn release(&mut self, _want: &Want) -> Option<StateRecords> {
        None
    }
    /// Takes back the records that [`Sink::release`] gave, where the
    /// records of the state read next do not take them.
    fn restore(&mut self, _records: StateRecords) {}
    /// The sink uses no state after the head that it has not taken.
    fn done(&self) -> bool {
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
    /// key selects, and that are no sketch region.
    pub(crate) unnamed: bool,
    /// The keys of `keys` whose consumed bodies no timeline item consumes,
    /// which the states keep.
    pub(crate) unconsumed: &'a BTreeSet<u64>,
}

impl HeadBodies<'_> {
    /// The states keep bodies of the head that its records omit.
    pub(crate) fn projected(&self) -> bool {
        self.unnamed || !self.unconsumed.is_empty()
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
            Ok(
                super::decode_unbound(ctx, blob.bytes, blob.stream, blob.width)?
                    .ok_or_else(|| "the history or its record archive does not decode".to_owned()),
            )
        })?;
        let (states, cached) = match unbound {
            Ok(unbound) => unbound,
            Err(reason) => return Ok(Err(reason)),
        };
        let crate::history_records::CachedRecordArchive {
            archive,
            active_count,
            archived_ids,
            subtypes,
        } = cached;
        let decoder = StateDecoder {
            blob,
            prefix,
            header: &header.metadata,
            carriers: cadmpeg_asm::brep::carriers::StreamCarriers::new(&subtypes),
            archive: &archive,
            tolerances: &self.tolerances,
            budget: &self.work,
            table: std::cell::RefCell::default(),
            patch: std::cell::RefCell::default(),
            prior: std::cell::RefCell::default(),
            sequence: std::cell::Cell::new(0),
            #[cfg(test)]
            last: std::cell::RefCell::default(),
            #[cfg(test)]
            shadow: std::cell::Cell::new(None),
        };
        let active_records = usize::try_from(active_count).unwrap_or(0);
        let mem_budget: usize = 1024 << 20;
        let wave_cap = if active_records > 10_000 {
            max_workers.min(8)
        } else {
            max_workers
        };
        let wave_width = match active_records.checked_mul(4096) {
            Some(bytes) => (mem_budget / bytes.max(8 << 20)).min(wave_cap),
            None => 1,
        };
        if wave_width > 1 && wanted.len() >= 8 {
            return self.read_parallel(
                ctx,
                &ParallelInput {
                    states: &states,
                    active_count,
                    archived_ids: &archived_ids,
                    subtypes: &subtypes,
                },
                (&decoder, held, wanted),
                sink,
                wave_width,
            );
        }
        let wanted_states: FastSet<i64> = wanted.iter().map(|want| want.state).collect();
        let mut revisions = FastSet::default();
        let mut head = None::<Result<(i64, Head), String>>;
        let mut stopped = None::<String>;
        let mut failure = None::<CodecError>;
        let mut undone = None::<usize>;
        let mut unread = None::<String>;
        let mut ambiguous = Ambiguous::default();
        let complete = super::walk_entity_versions_hashed(
            &states,
            active_count,
            &archived_ids,
            |index, versions| {
                if failure.is_some() || (head.is_some() && sink.done()) {
                    return;
                }
                if let Some(later) = undone.replace(index) {
                    ambiguous.undo(&states[later]);
                    decoder.table.borrow_mut().undo(&states[later]);
                }
                let state_id = states[index].state_id;
                if (head.is_none() || wanted_states.contains(&state_id))
                    && !revisions.contains(&state_id)
                {
                    if !self.work.charge_by(versions.len()) {
                        let reason = "the state revision work bound is reached".to_owned();
                        if head.is_none() {
                            head = Some(Err(reason));
                        } else {
                            stopped = Some(reason.clone());
                            for want in wanted.iter().filter(|want| want.state == state_id) {
                                sink.state(want, Err(reason.clone()));
                            }
                        }
                        return;
                    }
                    revisions.insert(state_id);
                    sink.revisions(
                        state_id,
                        versions
                            .iter()
                            .map(|(&slot, &revision)| (slot, revision))
                            .collect(),
                    );
                }
                if head.is_none() {
                    match task(ctx, "its head", |ctx| {
                        #[cfg(test)]
                        decoder.check_state(ctx, |ctx| {
                            Ok(decoder
                                .head(ctx, versions, held)?
                                .map(|(head, records)| (head, records.stated())))
                        });
                        decoder.head(ctx, versions, held)
                    }) {
                        Ok(found) => {
                            head = Some(found.map(|(found, records)| {
                                sink.head(records.records, records.sequence);
                                (state_id, found)
                            }));
                        }
                        Err(error) => {
                            failure = Some(error);
                            return;
                        }
                    }
                }
                let Some(Ok((head_id, found))) = &head else {
                    return;
                };
                let at_head = held.projected() && state_id == *head_id;
                let keeps_unnamed = held.unnamed && !found.unnamed.is_empty();
                let keeps_unconsumed = held
                    .unconsumed
                    .iter()
                    .any(|key| found.consumed.contains_key(key));
                let plain = at_head && !(keeps_unnamed || keeps_unconsumed);
                for want in wanted
                    .iter()
                    .filter(|want| want.state == state_id)
                    .filter(|want| !(plain && want.consumed.is_empty()))
                {
                    if let Some(reason) = &stopped {
                        sink.state(want, Err(reason.clone()));
                        continue;
                    }
                    if let Some((slot, by)) = ambiguous.first() {
                        let reason = format!("slot {slot} is updated twice by state {by}");
                        stopped = Some(format!("a later state is not read ({reason})"));
                        sink.state(want, Err(reason));
                        continue;
                    }
                    let projection = at_head && want.consumed.is_empty();
                    *decoder.prior.borrow_mut() = sink.release(want);
                    let decoded = task(ctx, "its record table", |ctx| {
                        #[cfg(test)]
                        decoder.check_state(ctx, |ctx| {
                            Ok(decoder
                                .state(ctx, versions, held, found, &want.consumed, !projection)?
                                .map(StateRecords::stated))
                        });
                        decoder.state(ctx, versions, held, found, &want.consumed, !projection)
                    });
                    if let Some(prior) = decoder.prior.take() {
                        sink.restore(prior);
                    }
                    match decoded {
                        Ok(records) => {
                            match (&records, projection) {
                                (Err(reason), false) => {
                                    stopped = Some(format!("a later state is not read ({reason})"));
                                }
                                (Err(reason), true) => unread = Some(reason.clone()),
                                (Ok(_), _) => {}
                            }
                            sink.state(want, records);
                        }
                        Err(error) => {
                            failure = Some(error);
                            return;
                        }
                    }
                }
            },
        );
        if let Some(error) = failure {
            return Err(error);
        }
        if !complete {
            return Ok(Err("the walk of its states is incomplete".to_owned()));
        }
        match head {
            Some(Ok((head, found))) => Ok(Ok(Read {
                head,
                head_consumed: found.consumed,
                head_unnamed: found.unnamed,
                head_unread: unread,
            })),
            Some(Err(reason)) => Ok(Err(reason)),
            None => Ok(Err("the history stores no state".to_owned())),
        }
    }

    fn read_parallel<'a>(
        &self,
        ctx: &DecodeContext<'_>,
        input: &ParallelInput<'a, '_>,
        (decoder, held, wanted): (&StateDecoder<'a>, &HeadBodies<'_>, &BTreeSet<Want>),
        sink: &mut dyn Sink,
        workers: usize,
    ) -> Result<Result<Read, String>, CodecError> {
        struct PlannedItem {
            undo_indices: Vec<usize>,
            want: Want,
            projection: bool,
            charge: usize,
            revs: Option<(i64, Revisions)>,
        }
        struct PlannedSegment {
            start_versions: crate::history_records::fast_map::FastMap<i64, i64>,
            first_seq: u64,
            items: Vec<PlannedItem>,
        }
        enum PostStop {
            RevExhausted {
                want: Want,
                reason: String,
            },
            State {
                want: Want,
                revs: Option<(i64, Revisions)>,
                reason: String,
                projection: bool,
                exhaust_work: bool,
            },
        }
        enum SegmentItemOutcome {
            Full(Result<Box<StateRecords>, String>),
            Compact(CompactStep),
        }
        struct SegmentOutput {
            items: Vec<SegmentItemOutcome>,
        }
        let &ParallelInput {
            states,
            active_count,
            archived_ids,
            subtypes,
        } = input;
        let blob = decoder.blob;
        let header = decoder.header;
        let archive = decoder.archive;

        let head_decoder = StateDecoder {
            blob,
            prefix: held.prefix,
            header,
            carriers: cadmpeg_asm::brep::carriers::StreamCarriers::new(subtypes),
            archive,
            tolerances: &self.tolerances,
            budget: &self.work,
            table: std::cell::RefCell::default(),
            patch: std::cell::RefCell::default(),
            prior: std::cell::RefCell::default(),
            sequence: std::cell::Cell::new(0),
            #[cfg(test)]
            last: std::cell::RefCell::default(),
            #[cfg(test)]
            shadow: std::cell::Cell::new(None),
        };
        let wave_width = workers.max(2);
        let seg_size = (wanted.len() / (2 * wave_width)).clamp(4, 16);
        let mut in_parallel = false;
        let wanted_states: FastSet<i64> = wanted.iter().map(|want| want.state).collect();
        let mut revisions = FastSet::default();
        let mut state_revs_map: FastMap<i64, Revisions> = FastMap::default();
        let mut head = None::<Result<(i64, Head), String>>;
        let mut stopped = None::<String>;
        let mut failure = None::<CodecError>;
        let mut undone = None::<usize>;
        let mut unread = None::<String>;
        let mut ambiguous = Ambiguous::default();
        let mut planned_work = self.work.remaining();
        let mut next_seq = 0u64;
        let mut pending_undos = Vec::new();
        let mut segments: Vec<PlannedSegment> = Vec::new();
        let mut current_start_versions =
            None::<crate::history_records::fast_map::FastMap<i64, i64>>;
        let mut current_items: Vec<PlannedItem> = Vec::new();
        let mut current_first_seq = 0u64;
        let mut post_stop: Vec<PostStop> = Vec::new();
        let mut stop_emitting = false;

        let complete = super::walk_entity_versions_hashed(
            states,
            active_count,
            archived_ids,
            |index, versions| {
                if failure.is_some() || stop_emitting || (head.is_some() && sink.done()) {
                    return;
                }
                if !in_parallel && matches!(head, Some(Ok(_))) {
                    in_parallel = true;
                }
                if let Some(later) = undone.replace(index) {
                    ambiguous.undo(&states[later]);
                    if in_parallel {
                        pending_undos.push(later);
                    } else {
                        head_decoder.table.borrow_mut().undo(&states[later]);
                    }
                }
                let state_id = states[index].state_id;
                let mut state_revs = None::<(i64, Revisions)>;
                let mut item_revs = None::<(i64, Revisions)>;
                let needs_revs = (head.is_none() || wanted_states.contains(&state_id))
                    && !revisions.contains(&state_id);
                if needs_revs {
                    if planned_work < versions.len() {
                        let reason = "the state revision work bound is reached".to_owned();
                        if head.is_none() {
                            head = Some(Err(reason));
                        } else {
                            stopped = Some(reason.clone());
                            for want in wanted.iter().filter(|want| want.state == state_id) {
                                post_stop.push(PostStop::RevExhausted {
                                    want: want.clone(),
                                    reason: reason.clone(),
                                });
                            }
                            stop_emitting = true;
                        }
                        return;
                    }
                    planned_work -= versions.len();
                    revisions.insert(state_id);
                    let revs: Revisions = versions
                        .iter()
                        .map(|(&slot, &revision)| (slot, revision))
                        .collect();
                    state_revs_map.insert(state_id, revs.clone());
                    if in_parallel {
                        state_revs = Some((state_id, revs.clone()));
                        item_revs = Some((state_id, revs));
                    } else {
                        self.work.charge_by(revs.len());
                        sink.revisions(state_id, revs);
                    }
                }
                let is_head_step = head.is_none();
                if is_head_step {
                    match task(ctx, "its head", |ctx| {
                        head_decoder.head(ctx, versions, held)
                    }) {
                        Ok(found) => {
                            head = Some(found.map(|(found, records)| {
                                sink.head(records.records, records.sequence);
                                next_seq = head_decoder.sequence.get();
                                (state_id, found)
                            }));
                        }
                        Err(error) => {
                            failure = Some(error);
                            return;
                        }
                    }
                    planned_work = self.work.remaining();
                }
                let Some(Ok((head_id, found))) = &head else {
                    return;
                };
                let at_head = held.projected() && state_id == *head_id;
                let keeps_unnamed = held.unnamed && !found.unnamed.is_empty();
                let keeps_unconsumed = held
                    .unconsumed
                    .iter()
                    .any(|key| found.consumed.contains_key(key));
                let plain = at_head && !(keeps_unnamed || keeps_unconsumed);
                for want in wanted
                    .iter()
                    .filter(|want| want.state == state_id)
                    .filter(|want| !(plain && want.consumed.is_empty()))
                {
                    if !in_parallel {
                        if let Some(reason) = &stopped {
                            sink.state(want, Err(reason.clone()));
                            continue;
                        }
                        if let Some((slot, by)) = ambiguous.first() {
                            let reason = format!("slot {slot} is updated twice by state {by}");
                            stopped = Some(format!("a later state is not read ({reason})"));
                            sink.state(want, Err(reason));
                            continue;
                        }
                        let projection = at_head && want.consumed.is_empty();
                        if !is_head_step {
                            let charge = if projection { 0 } else { versions.len() };
                            if charge > planned_work {
                                let reason = "the state work bound is reached".to_owned();
                                if projection {
                                    unread = Some(reason.clone());
                                } else {
                                    stopped = Some(format!("a later state is not read ({reason})"));
                                }
                                sink.state(want, Err(reason));
                                continue;
                            }
                        }
                        *head_decoder.prior.borrow_mut() = sink.release(want);
                        let mut records = task(ctx, "its record table", |attempt| {
                            head_decoder.state(
                                attempt,
                                versions,
                                held,
                                found,
                                &want.consumed,
                                !projection,
                            )
                        });
                        if let Some(prior) = head_decoder.prior.take() {
                            sink.restore(prior);
                        }
                        planned_work = self.work.remaining();
                        next_seq = head_decoder.sequence.get();
                        match records {
                            Ok(ref mut rec) => {
                                if matches!((&*rec, projection), (Err(_), false)) {
                                    if let Err(reason) = rec {
                                        stopped =
                                            Some(format!("a later state is not read ({reason})"));
                                    }
                                } else if matches!((&*rec, projection), (Err(_), true)) {
                                    if let Err(reason) = rec {
                                        unread = Some(reason.clone());
                                    }
                                }
                                sink.state(want, std::mem::replace(rec, Err(String::new())));
                            }
                            Err(error) => {
                                failure = Some(error);
                                return;
                            }
                        }
                        continue;
                    }
                    if let Some(reason) = &stopped {
                        post_stop.push(PostStop::State {
                            want: want.clone(),
                            revs: state_revs.take(),
                            reason: reason.clone(),
                            projection: at_head && want.consumed.is_empty(),
                            exhaust_work: false,
                        });
                        continue;
                    }
                    if let Some((slot, by)) = ambiguous.first() {
                        let reason = format!("slot {slot} is updated twice by state {by}");
                        stopped = Some(format!("a later state is not read ({reason})"));
                        post_stop.push(PostStop::State {
                            want: want.clone(),
                            revs: state_revs.take(),
                            reason,
                            projection: at_head && want.consumed.is_empty(),
                            exhaust_work: false,
                        });
                        continue;
                    }
                    let projection = at_head && want.consumed.is_empty();
                    let charge = if projection { 0 } else { versions.len() };
                    if charge > planned_work {
                        let reason = "the state work bound is reached".to_owned();
                        if projection {
                            unread = Some(reason.clone());
                        } else {
                            stopped = Some(format!("a later state is not read ({reason})"));
                        }
                        post_stop.push(PostStop::State {
                            want: want.clone(),
                            revs: state_revs.take(),
                            reason,
                            projection,
                            exhaust_work: true,
                        });
                        continue;
                    }
                    planned_work -= charge;
                    let undo_indices = if current_items.is_empty() {
                        current_start_versions = Some(versions.clone());
                        current_first_seq = next_seq;
                        pending_undos.clear();
                        Vec::new()
                    } else {
                        std::mem::take(&mut pending_undos)
                    };
                    next_seq += 1;
                    current_items.push(PlannedItem {
                        undo_indices,
                        want: want.clone(),
                        projection,
                        charge,
                        revs: item_revs.take(),
                    });
                    if current_items.len() >= seg_size {
                        if let Some(start_versions) = current_start_versions.take() {
                            segments.push(PlannedSegment {
                                start_versions,
                                first_seq: current_first_seq,
                                items: std::mem::take(&mut current_items),
                            });
                        }
                    }
                }
            },
        );
        if let Some(start_versions) = current_start_versions.take() {
            segments.push(PlannedSegment {
                start_versions,
                first_seq: current_first_seq,
                items: std::mem::take(&mut current_items),
            });
        }
        if let Some(error) = failure {
            return Err(error);
        }
        if !complete {
            return Ok(Err("the walk of its states is incomplete".to_owned()));
        }
        let Some(Ok((head_id, ref found))) = head else {
            return match head {
                Some(Err(reason)) => Ok(Err(reason)),
                _ => Ok(Err("the history stores no state".to_owned())),
            };
        };

        let head_revs = state_revs_map.get(&head_id).cloned();
        let tolerances = &self.tolerances;
        let run_segment = |local_ctx: &DecodeContext<'_>,
                           seg: &PlannedSegment,
                           compactor: Option<&dyn StepCompactor>,
                           state_revs_map: &FastMap<i64, Revisions>|
         -> Option<SegmentOutput> {
            let noop_budget = WorkBudget::new(usize::MAX);
            let local_decoder = StateDecoder {
                blob,
                prefix: held.prefix,
                header,
                carriers: cadmpeg_asm::brep::carriers::StreamCarriers::new(subtypes),
                archive,
                tolerances,
                budget: &noop_budget,
                table: std::cell::RefCell::default(),
                patch: std::cell::RefCell::default(),
                prior: std::cell::RefCell::default(),
                sequence: std::cell::Cell::new(seg.first_seq),
                #[cfg(test)]
                last: std::cell::RefCell::default(),
                #[cfg(test)]
                shadow: std::cell::Cell::new(None),
            };
            let mut versions = seg.start_versions.clone();
            let mut outcomes: Vec<SegmentItemOutcome> = Vec::with_capacity(seg.items.len());
            let mut seg_stopped: Option<String> = None;
            let mut prev_state: Option<StateRecords> = None;
            for i in 0..seg.items.len() {
                let item = &seg.items[i];
                if let Some(reason) = &seg_stopped {
                    prev_state = None;
                    outcomes.push(SegmentItemOutcome::Full(Err(reason.clone())));
                    continue;
                }
                for &later in &item.undo_indices {
                    undo_versions(&mut versions, &states[later]);
                    local_decoder.table.borrow_mut().undo(&states[later]);
                }
                let can_compact_curr = i > 0
                    && !seg.items[i - 1].projection
                    && !item.projection
                    && prev_state.is_some()
                    && compactor.is_some_and(|c| c.can_compact(&seg.items[i - 1].want, &item.want));
                let prev_seq = prev_state.as_ref().map_or(0, |prev| prev.sequence);
                if let Some(prev_rec) = prev_state.take() {
                    *local_decoder.prior.borrow_mut() = Some(prev_rec);
                }
                let decoded = task(local_ctx, "its record table", |attempt| {
                    local_decoder.state(attempt, &versions, held, found, &item.want.consumed, false)
                });
                let restored_prev = local_decoder.prior.borrow_mut().take();
                let next_will_compact = i + 1 < seg.items.len()
                    && !item.projection
                    && !seg.items[i + 1].projection
                    && compactor.is_some_and(|c| c.can_compact(&item.want, &seg.items[i + 1].want));
                match decoded {
                    Ok(Ok(mut records)) => {
                        if can_compact_curr {
                            if let Some(compactor) = compactor {
                                let before_revs = state_revs_map.get(&seg.items[i - 1].want.state);
                                let after_revs = state_revs_map.get(&item.want.state);
                                let mut step = compactor.compact_step(
                                    restored_prev.as_ref(),
                                    prev_seq,
                                    &mut records,
                                    before_revs,
                                    after_revs,
                                    head_revs.as_ref(),
                                );
                                drop(restored_prev);
                                if step.outcome.is_ok() {
                                    if next_will_compact {
                                        prev_state = Some(records);
                                    } else {
                                        if i + 1 < seg.items.len() {
                                            prev_state = Some(prior_for_patch(&records));
                                        }
                                        step.records = Some(Box::new(records));
                                    }
                                }
                                outcomes.push(SegmentItemOutcome::Compact(step));
                                continue;
                            }
                        }
                        drop(restored_prev);
                        records.prior = None;
                        if i + 1 < seg.items.len() {
                            prev_state = Some(prior_for_patch(&records));
                        }
                        outcomes.push(SegmentItemOutcome::Full(Ok(Box::new(records))));
                    }
                    Ok(Err(reason)) => {
                        drop(restored_prev);
                        if !item.projection {
                            seg_stopped = Some(format!("a later state is not read ({reason})"));
                        }
                        outcomes.push(SegmentItemOutcome::Full(Err(reason)));
                    }
                    Err(_) => return None,
                }
            }
            if local_ctx.resource_refusal().is_some() {
                return None;
            }
            Some(SegmentOutput { items: outcomes })
        };

        let mut committed_segments = 0usize;
        let mut commit_stopped = None::<String>;
        if !segments.is_empty() && !sink.done() {
            let mut last_segment_by_state: FastMap<i64, usize> = FastMap::default();
            for (seg_idx, seg) in segments.iter().enumerate() {
                for item in &seg.items {
                    last_segment_by_state.insert(item.want.state, seg_idx);
                }
            }
            let walk_wants: Vec<&Want> = segments
                .iter()
                .flat_map(|seg| seg.items.iter().map(|item| &item.want))
                .collect();
            for (wave_idx, wave) in segments.chunks(wave_width).enumerate() {
                if sink.done() {
                    break;
                }
                let wave_base = wave_idx * wave_width;
                let compactor = sink.step_compactor(&walk_wants);
                let forks = ctx.fork_each(wave_width, wave, |local, seg| {
                    run_segment(local, seg, compactor.as_deref(), &state_revs_map)
                });
                drop(compactor);
                let forks_len = forks.len();
                let mut wave_aborted = false;
                for (offset_in_wave, (seg, fork)) in wave.iter().zip(forks).enumerate() {
                    if sink.done() {
                        break;
                    }
                    if !ctx.commit_fork(&fork) {
                        wave_aborted = true;
                        break;
                    }
                    let seg_idx = wave_base + offset_in_wave;
                    for (item, outcome) in seg.items.iter().zip(fork.value.items) {
                        if sink.done() {
                            break;
                        }
                        if let Some((sid, revs)) = &item.revs {
                            if !self.work.charge_by(revs.len()) {
                                sink.state(
                                    &item.want,
                                    Err("the state revision work bound is reached".to_owned()),
                                );
                                commit_stopped =
                                    Some("the state revision work bound is reached".to_owned());
                                break;
                            }
                            sink.revisions(*sid, revs.clone());
                        }
                        if let Some(reason) = &commit_stopped {
                            sink.state(&item.want, Err(reason.clone()));
                            continue;
                        }
                        if item.charge != 0 && !self.work.charge_by(item.charge) {
                            let reason = "the state work bound is reached".to_owned();
                            if item.projection {
                                unread = Some(reason.clone());
                            } else {
                                commit_stopped =
                                    Some(format!("a later state is not read ({reason})"));
                            }
                            sink.state(&item.want, Err(reason));
                            continue;
                        }
                        match outcome {
                            SegmentItemOutcome::Full(outcome) => {
                                let outcome = outcome.map(|records| *records);
                                match (&outcome, item.projection) {
                                    (Err(reason), false) => {
                                        commit_stopped =
                                            Some(format!("a later state is not read ({reason})"));
                                    }
                                    (Err(reason), true) => unread = Some(reason.clone()),
                                    (Ok(_), _) => {}
                                }
                                sink.state(&item.want, outcome);
                            }
                            SegmentItemOutcome::Compact(step) => {
                                sink.commit_compact_step(&item.want, step);
                            }
                        }
                    }
                    for item in &seg.items {
                        if last_segment_by_state.get(&item.want.state) == Some(&seg_idx) {
                            state_revs_map.remove(&item.want.state);
                        }
                    }
                    committed_segments += 1;
                }
                if wave_aborted || forks_len < wave.len() || sink.done() {
                    break;
                }
            }
        }
        // Deterministic serial fallback for any uncommitted suffix segment.
        for seg in segments.iter().skip(committed_segments) {
            if sink.done() {
                break;
            }
            let serial_decoder = StateDecoder {
                blob,
                prefix: held.prefix,
                header,
                carriers: cadmpeg_asm::brep::carriers::StreamCarriers::new(subtypes),
                archive,
                tolerances,
                budget: &self.work,
                table: std::cell::RefCell::default(),
                patch: std::cell::RefCell::default(),
                prior: std::cell::RefCell::default(),
                sequence: std::cell::Cell::new(seg.first_seq),
                #[cfg(test)]
                last: std::cell::RefCell::default(),
                #[cfg(test)]
                shadow: std::cell::Cell::new(None),
            };
            let mut versions = seg.start_versions.clone();
            for item in &seg.items {
                if sink.done() {
                    break;
                }
                if let Some((sid, revs)) = &item.revs {
                    if !self.work.charge_by(revs.len()) {
                        let reason = "the state revision work bound is reached".to_owned();
                        commit_stopped = Some(reason.clone());
                        sink.state(&item.want, Err(reason));
                        break;
                    }
                    sink.revisions(*sid, revs.clone());
                }
                if let Some(reason) = &commit_stopped {
                    sink.state(&item.want, Err(reason.clone()));
                    continue;
                }
                for &later in &item.undo_indices {
                    undo_versions(&mut versions, &states[later]);
                    serial_decoder.table.borrow_mut().undo(&states[later]);
                }
                *serial_decoder.prior.borrow_mut() = sink.release(&item.want);
                let decoded = task(ctx, "its record table", |attempt| {
                    serial_decoder.state(
                        attempt,
                        &versions,
                        held,
                        found,
                        &item.want.consumed,
                        !item.projection,
                    )
                });
                if let Some(prior) = serial_decoder.prior.take() {
                    sink.restore(prior);
                }
                let records = decoded?;
                if item.projection {
                    if let Err(reason) = &records {
                        unread = Some(reason.clone());
                    }
                } else if let Err(reason) = &records {
                    commit_stopped = Some(format!("a later state is not read ({reason})"));
                }
                sink.state(&item.want, records);
            }
        }
        if !sink.done() {
            for stopped_item in post_stop {
                if sink.done() {
                    break;
                }
                match stopped_item {
                    PostStop::RevExhausted { want, reason } => {
                        self.work.exhaust();
                        sink.state(&want, Err(reason));
                        break;
                    }
                    PostStop::State {
                        want,
                        revs,
                        reason,
                        projection,
                        exhaust_work,
                    } => {
                        if let Some((sid, revs)) = revs {
                            if !self.work.charge_by(revs.len()) {
                                sink.state(
                                    &want,
                                    Err("the state revision work bound is reached".to_owned()),
                                );
                                break;
                            }
                            sink.revisions(sid, revs);
                        }
                        if let Some(reason) = &commit_stopped {
                            sink.state(&want, Err(reason.clone()));
                            continue;
                        }
                        if exhaust_work {
                            self.work.exhaust();
                        }
                        if projection {
                            unread = Some(reason.clone());
                        } else {
                            commit_stopped = Some(format!("a later state is not read ({reason})"));
                        }
                        sink.state(&want, Err(reason));
                    }
                }
            }
        }

        match head {
            Some(Ok((head, found))) => Ok(Ok(Read {
                head,
                head_consumed: found.consumed,
                head_unnamed: found.unnamed,
                head_unread: unread,
            })),
            Some(Err(reason)) => Ok(Err(reason)),
            None => Ok(Err("the history stores no state".to_owned())),
        }
    }
}

struct ParallelInput<'a, 'b> {
    states: &'b [DeltaStateView<'a>],
    active_count: i64,
    archived_ids: &'b [i64],
    subtypes: &'b cadmpeg_asm::nurbs::toks::SubtypeTable,
}

fn undo_versions(
    versions: &mut crate::history_records::fast_map::FastMap<i64, i64>,
    state: &DeltaStateView<'_>,
) {
    for change in &state.changes {
        match *change {
            EntityChange::Update { old, new } => {
                versions.insert(new, old);
            }
            EntityChange::Insert { new } => {
                versions.remove(&new);
            }
            EntityChange::Delete { old } => {
                versions.insert(old, old);
            }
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
    /// that are no sketch region.
    unnamed: BTreeSet<BodyId>,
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
        versions: &crate::history_records::fast_map::FastMap<i64, i64>,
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
        for key in held.keys {
            match crate::brep::resolve_body_selector(asm.body_native_keys.iter(), *key) {
                Ok(Some(body)) => {
                    keyed.insert(*key, self.qualified(body)?);
                }
                Ok(None) => {}
                Err(error) => {
                    return Ok(Err(format!("its head does not select key {key}: {error}")))
                }
            }
        }
        let selected = keyed.values().collect::<BTreeSet<_>>();
        let unnamed = bodies
            .iter()
            .filter(|body| {
                !(current.contains(*body) || selected.contains(body) || regions.contains(*body))
            })
            .cloned()
            .collect();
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
        versions: &crate::history_records::fast_map::FastMap<i64, i64>,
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
        versions: &crate::history_records::fast_map::FastMap<i64, i64>,
        charge: bool,
    ) -> Result<Result<(AsmBrep, Option<Origins>), String>, CodecError> {
        #[cfg(test)]
        let charged = charge && self.shadow.get().is_none();
        #[cfg(not(test))]
        let charged = charge;
        if charged && !self.budget.charge_by(versions.len()) {
            return Ok(Err("the state work bound is reached".to_owned()));
        }
        let mut patched = self.table.borrow_mut();
        let table = patched.records(versions, self.archive);
        #[cfg(test)]
        let fresh = super::history_bodies::materialize_hashed_table(versions, self.archive);
        #[cfg(test)]
        assert_eq!(
            table.map(|table| table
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
        let table = match self.shadow.get() {
            Some(Decode::Model) => fresh.as_deref(),
            _ => table,
        };
        let Some(table) = table else {
            return Ok(Err("its record table is incomplete".to_owned()));
        };
        let decoded = self.by_unit(ctx, table);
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
            units.decode(
                attempt,
                table,
                Source {
                    bytes: self.blob.bytes,
                    header: Some(self.header),
                    carriers: &self.carriers,
                    stream: self.blob.stream,
                    format: crate::ids::ID_FORMAT,
                },
            )
        });
        if let Ok(Decoded { graph, origins }) = decoded {
            crate::brep::check_links(
                graph
                    .attributes
                    .iter()
                    .zip(&origins.attributes)
                    .filter(|(_, origin)| **origin == NEW)
                    .map(|(attribute, _)| attribute),
            )?;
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
        let prior = self.prior.take();
        let model = run(Decode::Model);
        let patch = self.patch.borrow().clone();
        let state = run(Decode::State);
        *self.patch.borrow_mut() = patch;
        *self.prior.borrow_mut() = prior;
        assert_eq!(
            model, state,
            "a stored state decodes unlike the model decode"
        );
    }
}

/// The state id of each `delta_state` of the history of `blob` and the
/// native id of its record, read from the state headers.
pub(crate) fn state_ids(blob: &Blob<'_>) -> Option<BTreeMap<i64, String>> {
    let history = super::decode_header_index(blob.bytes, blob.stream, blob.width)?;
    Some(
        history
            .states()
            .iter()
            .map(|state| (state.state_id, state.id.clone()))
            .collect(),
    )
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
