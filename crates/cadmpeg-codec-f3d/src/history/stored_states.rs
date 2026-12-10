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
use cadmpeg_core::decode::{DecodeArena, DecodeCheckpoint, DecodeContext, DecodeTrace, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::unknown::UnknownRecord;

use cadmpeg_asm::brep::carriers::StreamCarriers;
use cadmpeg_asm::brep::units::{Decoded, Origins, Source, StreamUnits, NEW};
use cadmpeg_asm::brep::AsmBrep;

use super::binding::{FastMap, FastSet};
use crate::brep::Brep;
use crate::decode::geometry_admission::{self, Note};
use crate::history_records::{AsmDeltaState, AsmEntityChangeKind};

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
    work: WorkBudget,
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
    let local = ctx.checkpoint().resume(&arena);
    let out = work(&local);
    let unfit = || {
        Ok(Err(format!(
            "{what} does not fit the decode's resource limits left"
        )))
    };
    if local.resource_refusal().is_some() {
        return unfit();
    }
    let out = out?;
    if !ctx.accept_trace(&local.take_trace()) {
        return unfit();
    }
    Ok(out)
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
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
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

/// The revision of each slot of a record table at one state.
pub(crate) struct Revisions(FastMap<i64, i64>);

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
        let (mut changed, mut historical) = (Slots::default(), Slots::default());
        for (slot, revision) in &self.0 {
            if before.and_then(|table| table.0.get(slot)) != Some(revision) {
                changed.0.insert(*slot);
            }
            if head.and_then(|table| table.0.get(slot)) != Some(revision) {
                historical.0.insert(*slot);
            }
        }
        (changed, historical)
    }
}

impl FromIterator<(i64, i64)> for Revisions {
    fn from_iter<I: IntoIterator<Item = (i64, i64)>>(revisions: I) -> Self {
        Self(revisions.into_iter().collect())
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

/// The states of one history and its record archive, with the carriers
/// that the decodes of its record tables share.
pub(crate) struct Loaded {
    states: Vec<AsmDeltaState>,
    archive: super::HistoricalRecordArchive,
    active_count: i64,
    /// The revision ids of the archived records, in order.
    archived_ids: Vec<i64>,
    carriers: StreamCarriers,
}

impl Loaded {
    /// The states and record archive of the history of `blob`, as a task
    /// of `ctx`, or why they are not read.
    fn decode(
        ctx: &DecodeContext<'_>,
        blob: &Blob<'_>,
        header: &cadmpeg_asm::kernel_header::KernelHeader,
    ) -> Result<Result<Self, String>, CodecError> {
        let unbound = task(ctx, "the history and its record archive", |ctx| {
            Ok(
                super::decode_unbound(ctx, blob.bytes, blob.stream, blob.width)?
                    .ok_or_else(|| "the history or its record archive does not decode".to_owned()),
            )
        })?;
        let (states, archive) = match unbound {
            Ok(unbound) => unbound,
            Err(reason) => return Ok(Err(reason)),
        };
        let Some(active_count) = super::archived_active_record_count(&states)?
            .or_else(|| super::insert_only_active_record_count(&states))
            .and_then(|count| i64::try_from(count).ok())
        else {
            return Ok(Err("the active record count is not stated".to_owned()));
        };
        let archived_ids = states
            .iter()
            .flat_map(|state| &state.records)
            .filter_map(|record| record.revision_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let subtypes =
            super::history_bodies::archive_subtypes(&archive, header.save_format_version);
        Ok(Ok(Self {
            states,
            archive,
            active_count,
            archived_ids,
            carriers: StreamCarriers::new(subtypes),
        }))
    }
}

/// The states of one history and its head, decoded on a checkpoint ahead of
/// the walk that reads them, with the resource operations of their decode.
pub(crate) struct Prefetched {
    loaded: Loaded,
    /// The operations of the decode of `loaded`.
    trace: DecodeTrace,
    /// The head, where its decode completes without a refusal.
    head: Option<EarlyHead>,
}

/// The head of a history decoded ahead of its walk.
struct EarlyHead {
    /// The number of slots of its record table.
    slots: usize,
    /// The operations of its decode, which charges no work budget.
    trace: DecodeTrace,
    found: Result<(Head, StateRecords), String>,
    progress: Progress,
}

/// Decodes the states of the history of `blob` and its head, as
/// [`StateReader::read`] does first, on `checkpoint` and under
/// `tolerances`, where they decode without a refusal or an error. The walk
/// takes them where its context accepts their operations, and decodes them
/// again otherwise, so what it reads is what it reads without them.
pub(crate) fn prefetch(
    checkpoint: &DecodeCheckpoint,
    tolerances: &Tolerances,
    blob: &Blob<'_>,
    held: &HeadBodies<'_>,
) -> Option<Prefetched> {
    let header = cadmpeg_asm::asm_header::parse(blob.bytes)?;
    let arena = DecodeArena::new();
    let ctx = checkpoint.resume(&arena);
    let loaded = Loaded::decode(&ctx, blob, &header.metadata).ok()?.ok()?;
    if ctx.resource_refusal().is_some() {
        return None;
    }
    let trace = ctx.take_trace();
    // The walk visits the head first, with each active slot at its own
    // revision.
    let versions = (0..loaded.active_count)
        .map(|slot| (slot, slot))
        .collect::<super::binding::FastMap<_, _>>();
    let head = {
        let arena = DecodeArena::new();
        let ctx = ctx.checkpoint().resume(&arena);
        let unbounded = WorkBudget::new(usize::MAX);
        let decoder = StateDecoder::new(
            blob,
            held.prefix,
            &header.metadata,
            (&loaded.archive, &loaded.carriers),
            tolerances,
            &unbounded,
        );
        #[cfg(test)]
        decoder.check_state(&ctx, |ctx| {
            Ok(decoder
                .head(ctx, &versions, held, false)?
                .map(|(head, records)| (head, records.stated())))
        });
        let found = decoder.head(&ctx, &versions, held, false);
        match found {
            Ok(found) if ctx.resource_refusal().is_none() => Some(EarlyHead {
                slots: versions.len(),
                trace: ctx.take_trace(),
                found,
                progress: decoder.progress(),
            }),
            _ => None,
        }
    };
    Some(Prefetched {
        loaded,
        trace,
        head,
    })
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

    /// The states `wanted` of the history of `blob`, whose head holds the
    /// bodies `held`. The head and then each wanted state, newest first, go
    /// to `sink`. A want that is not read leaves the wants of earlier states
    /// unread. Where `held` keeps bodies of the head that its records omit, a
    /// want of the head state that keeps no consumed body is the projection
    /// of the head: it does not go to `sink` where the head has no such body, a
    /// failure to read it leaves the earlier wants readable, and its table
    /// charges the work budget once with the head. The outer error is a
    /// decode ceiling. The inner error says why the history gives no states.
    pub(crate) fn read(
        &self,
        ctx: &DecodeContext<'_>,
        blob: &Blob<'_>,
        held: &HeadBodies<'_>,
        wanted: &BTreeSet<Want>,
        sink: &mut dyn Sink,
        prefetched: Option<Prefetched>,
    ) -> Result<Result<Read, String>, CodecError> {
        let prefix = held.prefix;
        let Some(header) = cadmpeg_asm::asm_header::parse(blob.bytes) else {
            return Ok(Err("the blob has no ASM header".to_owned()));
        };
        let (loaded, mut early) = match prefetched {
            Some(prefetched) if ctx.accept_trace(&prefetched.trace) => {
                (prefetched.loaded, prefetched.head)
            }
            _ => match Loaded::decode(ctx, blob, &header.metadata)? {
                Ok(loaded) => (loaded, None),
                Err(reason) => return Ok(Err(reason)),
            },
        };
        let Loaded {
            states,
            archive,
            active_count,
            archived_ids,
            carriers,
        } = &loaded;
        let (states, active_count) = (states.as_slice(), *active_count);
        let decoder = StateDecoder::new(
            blob,
            prefix,
            &header.metadata,
            (archive, carriers),
            &self.tolerances,
            &self.work,
        );
        let mut revisions = BTreeSet::new();
        let mut head = None::<Result<(i64, Head), String>>;
        let mut stopped = None::<String>;
        let mut failure = None::<CodecError>;
        let mut undone = None::<usize>;
        let mut unread = None::<String>;
        let mut ambiguous = Ambiguous::default();
        let complete = super::walk_entity_versions_hashed(
            states,
            active_count,
            archived_ids,
            |index, versions| {
                if failure.is_some() || (head.is_some() && sink.done()) {
                    return;
                }
                if let Some(later) = undone.replace(index) {
                    ambiguous.undo(&states[later]);
                    decoder.table.borrow_mut().undo(&states[later]);
                }
                let state_id = states[index].state_id;
                if (head.is_none() || wanted.iter().any(|want| want.state == state_id))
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
                    let found = match early.take() {
                        // The head charges the work budget first, before
                        // its table decodes.
                        Some(early)
                            if early.slots == versions.len()
                                && self.work.charge_by(versions.len()) =>
                        {
                            if ctx.accept_trace(&early.trace) {
                                decoder.resume(early.progress);
                                Ok(early.found)
                            } else {
                                decoder.read_head(ctx, versions, held, false)
                            }
                        }
                        _ => decoder.read_head(ctx, versions, held, true),
                    };
                    match found {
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
    carriers: &'a StreamCarriers,
    archive: &'a super::HistoricalRecordArchive,
    tolerances: &'a Tolerances,
    budget: &'a WorkBudget,
    /// The record table of the last state the walk decoded.
    table: std::cell::RefCell<table::RecordTable>,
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

/// What the decodes of a history leave for the next record table.
#[derive(Default)]
struct Progress {
    table: table::RecordTable,
    patch: Option<patch::Patch>,
    sequence: u64,
    #[cfg(test)]
    last: Option<Topology>,
}

impl<'a> StateDecoder<'a> {
    /// A decoder of the record tables of `blob` that has decoded none.
    fn new(
        blob: &'a Blob<'a>,
        prefix: &'a str,
        header: &'a cadmpeg_asm::kernel_header::KernelHeader,
        (archive, carriers): (&'a super::HistoricalRecordArchive, &'a StreamCarriers),
        tolerances: &'a Tolerances,
        budget: &'a WorkBudget,
    ) -> Self {
        Self {
            blob,
            prefix,
            header,
            carriers,
            archive,
            tolerances,
            budget,
            table: std::cell::RefCell::default(),
            patch: std::cell::RefCell::default(),
            prior: std::cell::RefCell::default(),
            sequence: std::cell::Cell::new(0),
            #[cfg(test)]
            last: std::cell::RefCell::default(),
            #[cfg(test)]
            shadow: std::cell::Cell::new(None),
        }
    }

    /// Takes up the decodes that `progress` left, as if this decoder had
    /// made them.
    fn resume(&self, progress: Progress) {
        *self.table.borrow_mut() = progress.table;
        *self.patch.borrow_mut() = progress.patch;
        self.sequence.set(progress.sequence);
        #[cfg(test)]
        {
            *self.last.borrow_mut() = progress.last;
        }
    }

    /// What its decodes leave for the next record table.
    fn progress(self) -> Progress {
        Progress {
            table: self.table.into_inner(),
            patch: self.patch.into_inner(),
            sequence: self.sequence.get(),
            #[cfg(test)]
            last: self.last.into_inner(),
        }
    }

    /// The head of [`Self::head`] as a task of `ctx`.
    fn read_head(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &super::binding::FastMap<i64, i64>,
        held: &HeadBodies<'_>,
        charge: bool,
    ) -> Result<Result<(Head, StateRecords), String>, CodecError> {
        task(ctx, "its head", |ctx| {
            #[cfg(test)]
            self.check_state(ctx, |ctx| {
                Ok(self
                    .head(ctx, versions, held, charge)?
                    .map(|(head, records)| (head, records.stated())))
            });
            self.head(ctx, versions, held, charge)
        })
    }
}

impl StateDecoder<'_> {
    /// The head and the records its current bodies reach, or why it is not
    /// read. Where `charge` is true, its table charges the work budget.
    fn head(
        &self,
        ctx: &DecodeContext<'_>,
        versions: &super::binding::FastMap<i64, i64>,
        held: &HeadBodies<'_>,
        charge: bool,
    ) -> Result<Result<(Head, StateRecords), String>, CodecError> {
        let current = held.current;
        let (asm, origins) = match self.brep(ctx, versions, charge)? {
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
        versions: &super::binding::FastMap<i64, i64>,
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
        versions: &super::binding::FastMap<i64, i64>,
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
            table.map(|table| table.iter().map(table::Identity::of).collect::<Vec<_>>()),
            fresh
                .as_ref()
                .map(|fresh| fresh.iter().map(table::Identity::of).collect()),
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
        table: &[cadmpeg_asm::sab::Record],
    ) -> Result<(AsmBrep, Option<Origins>), CodecError> {
        #[cfg(test)]
        if let Some(Decode::Model) = self.shadow.get() {
            return crate::brep::decode_state_as_model(
                ctx,
                table,
                self.blob.bytes,
                self.header,
                self.carriers,
                self.blob.stream,
            )
            .map(|asm| (asm, None));
        }
        let mut patch = self.patch.borrow_mut();
        let units = &mut patch.get_or_insert_with(patch::Patch::default).units;
        let arena = DecodeArena::new();
        let attempt = ctx.checkpoint().resume(&arena);
        let decoded = units.decode(
            &attempt,
            table,
            Source {
                bytes: self.blob.bytes,
                header: Some(self.header),
                carriers: self.carriers,
                stream: self.blob.stream,
                format: crate::ids::ID_FORMAT,
            },
        );
        if let Ok(decoded) = decoded {
            if attempt.resource_refusal().is_none() && ctx.accept_trace(&attempt.take_trace()) {
                let Decoded { graph, origins } = decoded;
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
        }
        *units = StreamUnits::new();
        crate::brep::decode_state(
            ctx,
            table,
            self.blob.bytes,
            self.header,
            self.carriers,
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
        let attempt = ctx.checkpoint().resume(&arena);
        let patched = patch
            .records(&attempt, self, asm, origins, kept, sequence)
            .ok()?;
        if attempt.resource_refusal().is_none() && ctx.accept_trace(&attempt.take_trace()) {
            return Some(patched);
        }
        if let Some(records) = patched.restore() {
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
        let remainder = cadmpeg_asm::brep::transfer::transfer_into_ir(
            ctx,
            &mut scratch,
            cadmpeg_ir::codec_id!("f3d"),
            brep.asm,
        )
        .map(|(_, remainder)| remainder);
        let mut notes = Vec::new();
        let admitted = remainder.and_then(|remainder| {
            geometry_admission::admit_noted(ctx, &mut scratch, &mut notes)
                .map(|projected| (remainder.unknowns, projected))
        });
        match admitted {
            Ok((unknowns, projected_ends)) => {
                let records = StateRecords {
                    records: scratch.geometry,
                    projected_ends,
                    unknowns,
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
    fn undo(&mut self, state: &AsmDeltaState) {
        let mut updated = BTreeSet::new();
        let mut twice = BTreeSet::new();
        for change in state
            .bulletin_boards
            .iter()
            .flat_map(|board| &board.changes)
        {
            if let AsmEntityChangeKind::Update { new, .. } = change.kind {
                if !updated.insert(new) {
                    twice.insert(new);
                }
            }
        }
        for change in state
            .bulletin_boards
            .iter()
            .flat_map(|board| &board.changes)
        {
            let slot = match change.kind {
                AsmEntityChangeKind::Insert { new } | AsmEntityChangeKind::Update { new, .. } => {
                    new
                }
                AsmEntityChangeKind::Delete { old } => old,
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
