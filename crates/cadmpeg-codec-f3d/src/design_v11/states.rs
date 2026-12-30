// SPDX-License-Identifier: Apache-2.0
//! The stored states between the features of a Fusion timeline, as
//! evaluations of the root scope (§5.4).
//!
//! The scope tail of a timeline item stores the id of the ASM history state
//! after the item, and the id of the state before it. Each model blob with a
//! history partition stores one chain of states, numbered on a counter of
//! its own. The state of an item lies in the one history that stores its id,
//! or, where several histories store it, in the history that the item's
//! parameter scope binds. The states of the items of one history tile its
//! chain, which the walk follows back from the state after the last item of
//! that history: the state after each item is the state before the next
//! later item of that history. The current state holds the change of the
//! states that a history stores after that of its last item, and a loss
//! names them, unless no later item can hold them and the head of the
//! history equals the current geometry, or unless the head holds the geometry
//! of the state of that item. The state after an item holds, of each history, the state
//! that this walk reaches at the item, with the consumed bodies of the head
//! whose consumer is later in the timeline or that no timeline item
//! consumes, and with the bodies of the head that the current geometry omits
//! and that no body-map pair names (§5.5). A consumed body has the owner of
//! the live bodies that its entity cluster places with it, or of the
//! definition bound to that cluster. A loss names each body that takes the
//! owner of the current bodies of its history, and a state omits one with no
//! owner.
//!
//! The walk takes a joint origin, a grounding, a rigid group, a motion link,
//! a reference image, and a decal as stateless. The current position is the
//! last item that commits a state. A stateless suffix keeps the current
//! position at the scope position and retains the preceding stored state
//! under its feature key (§5.4 Keys). Where a history stores states
//! above the state of its last item and no later item can hold them, the
//! current position is the scope's current position. An
//! item before the current position that is not stateless and whose state
//! the walk places has an evaluation of the state after it, whose base is
//! the state after the next later such item, and `Current` at the scope's
//! current position for the last of them. An item to which the document
//! links scopes that are no features of their own stands after the states that
//! those scopes store: each of them changes its history before the state after
//! the item. An item that
//! stores no state id
//! and creates, moves, or re-owns occurrences changes no history: its
//! evaluation holds the state that each history has at it, and a loss
//! names it. The same holds, without a claim on poses, for an item whose tail
//! stores neither state id and flags no current result, and marks the item
//! neither suppressed nor rolled back. The evaluations before an item that
//! moves occurrences hold the poses that the operation tables state
//! (`state_poses`); where the tables do not state the change of the item, they
//! take the current membership and the current pose of each occurrence that no
//! table states, and a loss names them, unless the item only creates the
//! occurrences that it places. A body removal that stores no state id, and at
//! which the stored states of the histories of its bodies meet, has an
//! evaluation: the state that each history holds at it, without the bodies
//! that it removes. Another item that stores no state id
//! holds members and poses that the walk does not read: it has no
//! evaluation, and a loss names it. An item that makes several components
//! takes the state of each in the history of that component (`owned`).
//! Where one of these states does not read, or lies in a history that the
//! walk stops, the item takes no state of that component, and the history
//! follows the other items that store its states, or stays at its head where
//! none does. Where they leave out states that the walk without them reads,
//! no item takes one.
//! Another item that stores no scope tail, or
//! a `RemoveBody` whose tail stores no state id,
//! and is the one such item between two items of a history whose stored
//! states do not meet takes the gap: its state is the state before the
//! later item, and the state before it is the state of the earlier one. An
//! item whose state id several histories store lies in the one of them that
//! the walk stands at that state in. Two items that change a history and
//! whose parameter scopes bind one of its states lie the same way in that
//! history or in another one that stores the state id and that no other
//! item binds at it; where several of them are compatible, the item keeps
//! the history its parameter scope binds if that history is one of them, and
//! a history that the walk stands at that state in takes precedence over one
//! across a forward gap. A loss names each state so placed. An item whose
//! preceding state id is its state id changes no state of its history. The
//! `Remove` of a component, a mesh import, and the context of a derive that
//! links no scope store no state id and move no occurrence: where they lie in
//! no gap, the evaluation of each holds the state that each history has at it,
//! under the same loss as that of an item that moves occurrences. A loss names
//! each `Remove`, as every state takes the current occurrence membership.
//! Another item whose state the walk does not place has no evaluation, and
//! a loss names it and the assumption that it commits no state. The walk
//! stops a history where the stored states of its items do not meet, with
//! each history that shares a body with it, and goes on in the others. A
//! loss names each feature whose state it leaves unstated, and another the
//! bodies of a stopped history, which the states of the earlier items omit.
//! The state of a history before its first item has no evaluation of its
//! own, and a loss names one that holds a body. Where the evaluation after
//! the item before that first item states it, the loss instead names the
//! earlier evaluations that hold a body of the history, if any: no item is
//! known to make that body. Where that item has no evaluation, the
//! evaluations before it can hold a body that it makes, and the loss of the
//! state before the first item names the history for them.
//!
//! The walk is a task of the decode: where its charges reach a limit of the
//! decode, the scope states no evaluation and a loss names it.

use cadmpeg_ir::topology_arenas;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::BuildHasher;

use cadmpeg_asm::history::{ExecutionAuthority, MemoryLedger, MemoryReservation};
use cadmpeg_core::decode::{
    u64_from_index, AtomicWorkPool, DecodeArena, DecodeContext, DecodeTrace, WorkBudget,
};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::{
    BaseChain, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::ops::shared::JointKind;
use cadmpeg_ir::design::ops::surface::MeshKind;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, PlacedCurve, PlacedSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, Identity, OccurrenceId, ProductDefinitionId, UnknownId};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::{native_record_id, NativeToken};
#[cfg(test)]
use cadmpeg_ir::queries::state_view::ResolvedStateView;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::{ArenaRecord, EntitySchema};
use cadmpeg_ir::{RetainedSourceRecord, SourceFidelity};
use std::rc::Rc;
use std::sync::{
    atomic::{AtomicUsize, Ordering::Relaxed},
    Arc,
};

use crate::container::ContainerScan;
use crate::design::components::HistoryPairOwner;
use crate::geometry_admission::Note;
use crate::history::brep_source::is_history_of_blob;
use crate::history::stored_states::{self, Blob, Read};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::feature::derived_base;
use cadmpeg_f3d_native::records::feature::scope::DesignScopeTailFlags;

use super::records::Records;
use super::Walk as Inputs;
use cadmpeg_f3d_native::ids::{document_prefix, history_prefix};

#[cfg(test)]
mod tests;

mod consumed;
pub(crate) mod memo;
mod owned;
pub(crate) mod steps;
mod unchanged;

use super::output_states::{self, StatedOutputs};
use super::stored::consumed as stored_consumed;
use consumed::{ConsumedTimeline, PlannedWants, RankedWant};
use memo::{
    estimate_walk_bytes, estimate_walk_bytes_with_trace_estimate, ChangeRef,
    CompletedSpeculativeWalk, DeferredDelta, DeferredItem, DeferredScopeProjection, DeferredStep,
    EvaluationHeader, HeadBodiesKey, HistoryWalkKey, HistoryWalkMemo, PendingOutcome,
    ScopeReplayKey, SpeculativeOutcome, StoredChange, StoredSourceMeta, StoredTargetMeta,
    StoredWalk, StoredWalkSteps, WalkArena, WalkId, WorkAccounting, COMMIT_REPLAY_HEADROOM,
    MAX_MANDATORY_CANDIDATE_BYTES,
};
pub(crate) use memo::{MemberOutcome, MemberScanMode, PendingScope, ReplayReceipt};
use steps::{
    Change, CompactChangeDelta, CompactTopologyEdits, Current, CurrentIndex, PartialGlobalHandles,
    Source, StepStop, Stepper, Steps, Target,
};

#[cfg(test)]
thread_local! {
    static SCOPE_CURRENT_INDEX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static UNSTEPPED_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static STATED_BODIES_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
static SPECULATIVE_RESERVATION_DENIALS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static LATER_FORK_EVICTIONS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static WAVE_LAUNCHES: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static MAX_HEAVY_CONCURRENT_SEEN: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
fn reset_perf_counters() {
    SCOPE_CURRENT_INDEX_BUILDS.with(|c| c.set(0));
    UNSTEPPED_SCANS.with(|c| c.set(0));
    STATED_BODIES_BUILDS.with(|c| c.set(0));
}

#[cfg(test)]
fn reset_wave_counters() {
    SPECULATIVE_RESERVATION_DENIALS.store(0, Relaxed);
    LATER_FORK_EVICTIONS.store(0, Relaxed);
    WAVE_LAUNCHES.store(0, Relaxed);
    MAX_HEAVY_CONCURRENT_SEEN.store(0, Relaxed);
}

#[cfg(test)]
fn scope_current_index_builds() -> usize {
    SCOPE_CURRENT_INDEX_BUILDS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn unstepped_scans() -> usize {
    UNSTEPPED_SCANS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn stated_bodies_builds() -> usize {
    STATED_BODIES_BUILDS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn speculative_reservation_denials() -> usize {
    SPECULATIVE_RESERVATION_DENIALS.load(Relaxed)
}

#[cfg(test)]
fn later_fork_evictions() -> usize {
    LATER_FORK_EVICTIONS.load(Relaxed)
}

#[cfg(test)]
fn wave_launches() -> usize {
    WAVE_LAUNCHES.load(Relaxed)
}

#[cfg(test)]
fn max_heavy_concurrent_seen() -> usize {
    MAX_HEAVY_CONCURRENT_SEEN.load(Relaxed)
}

fn active_ledger() -> MemoryLedger {
    crate::archive_pool::active_pool()
        .map_or_else(MemoryLedger::unlimited, |(pool, _)| pool.ledger().clone())
}

pub(crate) fn spill_pending_if_exceeded(held: &mut [(usize, PendingScope)]) -> usize {
    let mut total: usize = held.iter().map(|(_, p)| p.mandatory_bytes()).sum();
    let mut spilled = 0_usize;
    if total <= MAX_MANDATORY_CANDIDATE_BYTES {
        return 0;
    }
    for (_, pending) in held.iter_mut() {
        if total <= MAX_MANDATORY_CANDIDATE_BYTES {
            break;
        }
        let before = pending.mandatory_bytes();
        if pending.spill(false) {
            total -= before.min(total);
            spilled += 1;
        }
    }
    spilled
}

enum CurrentExtent {
    Whole,
    Partial(Box<Topology>),
}

/// Immutable per-scope current-state index built once and reused across Pass 1,
/// Pass 2, and all `owned.settle` retries.
pub(crate) struct ScopeCurrentIndex {
    extent: CurrentExtent,
    owners: BTreeMap<BodyId, ProductDefinitionId>,
    names: BTreeMap<EntityRef, NameEntry>,
    index: CurrentIndex,
}

impl ScopeCurrentIndex {
    fn build(ir: &CadIr, scope: &Scope) -> Result<Self, CodecError> {
        #[cfg(test)]
        SCOPE_CURRENT_INDEX_BUILDS.with(|c| c.set(c.get() + 1));

        let view = ir
            .resolved_current_state_view(&scope.definition, &scope.at)
            .map_err(|error| {
                CodecError::malformed(format_args!(
                    "F3D scope {} has no current state: {error}",
                    scope.definition
                ))
            })?;
        let whole = view.is_whole_extent() && std::ptr::eq(view.records(), &raw const ir.geometry);
        let owners = view.owners().clone();
        let names = view.names().clone();
        let (extent, index) = if whole {
            let index = CurrentIndex::new_whole(&ir.geometry);
            (CurrentExtent::Whole, index)
        } else {
            let handles = PartialGlobalHandles::capture(&view);
            let topology = view.into_records();
            let index = CurrentIndex::new_partial(&topology, handles);
            (CurrentExtent::Partial(Box::new(topology)), index)
        };
        Ok(Self {
            extent,
            owners,
            names,
            index,
        })
    }

    fn view<'a>(&'a self, ir: &'a CadIr) -> ScopeCurrentView<'a> {
        let records = match &self.extent {
            CurrentExtent::Whole => &ir.geometry,
            CurrentExtent::Partial(topology) => topology,
        };
        ScopeCurrentView {
            current: Current::from_index(records, &ir.geometry, &self.index),
            owners: &self.owners,
            names: &self.names,
        }
    }
}

struct ScopeCurrentView<'a> {
    current: Current<'a>,
    owners: &'a BTreeMap<BodyId, ProductDefinitionId>,
    names: &'a BTreeMap<EntityRef, NameEntry>,
}

impl<'a> ScopeCurrentView<'a> {
    #[cfg(test)]
    fn from_resolved(view: &'a ResolvedStateView<'_>) -> Self {
        Self {
            current: Current::from_records_only(view.records()),
            owners: view.owners(),
            names: view.names(),
        }
    }

    fn current(&self) -> &Current<'a> {
        &self.current
    }

    fn owners(&self) -> &'a BTreeMap<BodyId, ProductDefinitionId> {
        self.owners
    }

    fn names(&self) -> &'a BTreeMap<EntityRef, NameEntry> {
        self.names
    }
}

pub(crate) struct Scope {
    pub(crate) definition: ProductDefinitionId,
    pub(super) at: Position,
    pub(super) bodies: BTreeSet<BodyId>,
    pub(super) members: Vec<Member>,
    pub(super) items: BTreeMap<FeatureId, (String, u64)>,
}

#[cfg(test)]
impl Scope {
    pub(crate) fn of_items(
        definition: ProductDefinitionId,
        members: Vec<Member>,
        items: BTreeMap<FeatureId, (String, u64)>,
    ) -> Self {
        Self {
            definition,
            at: Position::After(members.last().expect("a member").clone()),
            bodies: BTreeSet::new(),
            members,
            items,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Tail<'a> {
    pub(crate) state: Option<i64>,
    pub(crate) previous: Option<i64>,
    pub(crate) flags: Option<DesignScopeTailFlags>,
    pub(crate) history: Option<&'a str>,
    pub(crate) linked: &'a [u32],
}

impl Tail<'_> {
    /// Whether the item is active and was never computed: its tail stores no
    /// state id, flags no current result, and marks it neither suppressed nor
    /// rolled back.
    fn uncomputed(&self) -> bool {
        self.state.is_none()
            && self.previous.is_none()
            && self
                .flags
                .is_some_and(|flags| flags.no_result && !flags.rolled_back && !flags.suppressed())
    }
}

pub(crate) type Tails<'a> = HashMap<(&'a str, u64), Tail<'a>>;

#[derive(Default)]
pub(crate) struct Projection {
    pub(crate) carried: Vec<UnknownRecord>,
    pub(crate) projected_ends: usize,
    pub(crate) marks: Vec<super::exactness::Mark>,
    pub(crate) head_consumed: BTreeMap<(String, u64), BodyId>,
    pub(crate) head_working: BTreeSet<BodyId>,
    pub(crate) pose_gap: Option<PoseGap>,
    pub(crate) restated: stored_consumed::Restated,
    /// The features whose changed bodies the stored states give.
    pub(crate) stated_outputs: StatedOutputs,
}

pub(crate) struct PreparedScopeProjection {
    evaluations: Vec<Evaluation>,
    carried: Vec<UnknownRecord>,
    projected_ends: usize,
    losses: Vec<LossNote>,
    head_consumed: BTreeMap<(String, u64), BodyId>,
    head_working: BTreeSet<BodyId>,
    pose_gap: Option<PoseGap>,
    pairs: stored_consumed::PairBodies,
    /// The bodies that are not current, by the feature after which a state can
    /// hold them.
    unbound: BTreeMap<FeatureId, Vec<output_states::Reported>>,
    /// The features whose state after them the walk infers.
    inferred: BTreeSet<FeatureId>,
}

enum PreparedOutcome {
    Projected(PreparedScopeProjection),
    Unread(LossNote),
}

pub(crate) struct PreparedScope {
    outcome: PreparedOutcome,
    #[cfg(test)]
    scope_index: Option<Arc<ScopeCurrentIndex>>,
}

impl PreparedScope {
    fn projected(
        projection: PreparedScopeProjection,
        scope_index: Option<Arc<ScopeCurrentIndex>>,
    ) -> Self {
        #[cfg(not(test))]
        drop(scope_index);
        Self {
            outcome: PreparedOutcome::Projected(projection),
            #[cfg(test)]
            scope_index,
        }
    }

    fn unread(loss: LossNote, scope_index: Option<Arc<ScopeCurrentIndex>>) -> Self {
        #[cfg(not(test))]
        drop(scope_index);
        Self {
            outcome: PreparedOutcome::Unread(loss),
            #[cfg(test)]
            scope_index,
        }
    }

    pub(crate) fn owed(&self) -> Option<u64> {
        match &self.outcome {
            PreparedOutcome::Projected(projection) => attach_bound(&projection.carried),
            PreparedOutcome::Unread(_) => Some(0),
        }
    }

    #[cfg(test)]
    fn scope_index(&self) -> Option<&Arc<ScopeCurrentIndex>> {
        self.scope_index.as_ref()
    }
}

pub(crate) fn prepare_projection(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    records: &Records,
    walk: &Inputs<'_>,
    scope: &Scope,
    tails: &Tails<'_>,
) -> Result<PreparedScope, CodecError> {
    let shared_ids = SharedDocumentIds::new(token);
    let run = (cadmpeg_core::parallelism(), &shared_ids);
    if !owns_states(records, walk.scope_histories, scope) {
        return prepare_projection_with_workers_and_ids(ctx, ir, records, walk, scope, tails, run);
    }
    let pending = match prepare_pending_projection(
        ctx,
        ir,
        records,
        walk,
        (scope, tails),
        run,
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::Standalone,
            member_path: None,
            memo_enabled: true,
            ledger: active_ledger(),
        },
    )? {
        MemberOutcome::Complete(Ok(pending)) => *pending,
        MemberOutcome::Complete(Err(error)) => {
            return Err(CodecError::malformed(error));
        }
        MemberOutcome::ReservationDenied => {
            return Err(CodecError::malformed(
                "global coordinator unexpectedly denied reservation",
            ));
        }
    };
    let settled = add_owned_states_pending(
        ctx,
        ir,
        records,
        walk,
        (scope, tails),
        run,
        (Some(0), pending),
    )?;
    settled.materialize(&ir.geometry, |receipt, scope_index| {
        replay_spilled_pass1(receipt, ir, records, walk, (scope, tails), run, scope_index)
    })
}

struct PackedIdSet {
    bytes: Vec<u8>,
    starts: Vec<usize>,
    slots: Vec<usize>,
    hasher: cadmpeg_ir::identity_hash::FastBuildHasher,
}

impl PackedIdSet {
    fn from_iter<'a>(ids: impl IntoIterator<Item = &'a str>) -> Self {
        let mut bytes = Vec::new();
        let mut starts = vec![0usize];
        let mut count = 0usize;
        for id in ids {
            bytes.extend_from_slice(id.as_bytes());
            starts.push(bytes.len());
            count += 1;
        }
        let cap = count
            .checked_mul(2)
            .and_then(usize::checked_next_power_of_two)
            .map_or(16, |n| n.max(16));
        let mut slots: Vec<usize> = std::iter::repeat_n(0usize, cap).collect();
        let mask = cap - 1;
        let hasher = cadmpeg_ir::identity_hash::FastBuildHasher::default();
        for idx in 0..count {
            let entry = &bytes[starts[idx]..starts[idx + 1]];
            let Some(mut slot) = Self::slot_index(hasher.hash_one(entry), mask) else {
                continue;
            };
            loop {
                let stored = slots[slot];
                if stored == 0 {
                    slots[slot] = idx + 1;
                    break;
                }
                let prev = stored - 1;
                if &bytes[starts[prev]..starts[prev + 1]] == entry {
                    break;
                }
                slot = (slot + 1) & mask;
            }
        }
        Self {
            bytes,
            starts,
            slots,
            hasher,
        }
    }

    fn slot_index(hash: u64, mask: usize) -> Option<usize> {
        let masked = hash & u64::try_from(mask).ok()?;
        usize::try_from(masked).ok()
    }

    fn contains(&self, key: &str) -> bool {
        let Some(mask) = self.slots.len().checked_sub(1) else {
            return false;
        };
        let needle = key.as_bytes();
        let Some(mut slot) = Self::slot_index(self.hasher.hash_one(needle), mask) else {
            return false;
        };
        loop {
            let stored = self.slots[slot];
            if stored == 0 {
                return false;
            }
            let idx = stored - 1;
            if &self.bytes[self.starts[idx]..self.starts[idx + 1]] == needle {
                return true;
            }
            slot = (slot + 1) & mask;
        }
    }
}

pub(crate) struct SharedDocumentIds {
    token: NativeToken,
    native: std::sync::OnceLock<PackedIdSet>,
    document: std::sync::OnceLock<PackedIdSet>,
}

impl SharedDocumentIds {
    pub(crate) fn new(token: NativeToken) -> Self {
        Self {
            token,
            native: std::sync::OnceLock::new(),
            document: std::sync::OnceLock::new(),
        }
    }

    fn native(&self, ir: &CadIr) -> &PackedIdSet {
        self.native.get_or_init(|| native_ids(self.token, ir))
    }

    fn document(&self, ir: &CadIr) -> &PackedIdSet {
        self.document.get_or_init(|| geometry_id_set(&ir.geometry))
    }
}

pub(crate) struct PendingOptions {
    pub(crate) authority: ExecutionAuthority,
    pub(crate) scan_mode: MemberScanMode,
    pub(crate) member_path: Option<String>,
    pub(crate) memo_enabled: bool,
    pub(crate) ledger: MemoryLedger,
}

pub(crate) fn prepare_pending_projection(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    records: &Records,
    walk: &Inputs<'_>,
    (scope, tails): (&Scope, &Tails<'_>),
    run: (usize, &SharedDocumentIds),
    options: PendingOptions,
) -> Result<MemberOutcome, CodecError> {
    let owned = owned::Items::stateless(records);
    let mut scope_index = None;
    let mut arena = WalkArena::new();
    let mut memo = HistoryWalkMemo::new();
    let empty_protected = FastSet::default();
    let mut no_pressure = |_: &mut WalkArena, _: &mut HistoryWalkMemo, _: &FastSet<WalkId>| false;
    let pre_checkpoint = ctx.checkpoint();
    let read = match attempt_deferred(
        ctx,
        (ir, records, walk),
        (scope, tails, &owned),
        run,
        &mut scope_index,
        (&mut arena, &mut memo),
        &mut ReadsConfig {
            authority: options.authority,
            ledger: &options.ledger,
            memo_enabled: options.memo_enabled,
            protected_roots: &empty_protected,
            protected_max_changes: None,
            pass1_spilled: false,
            on_pressure: &mut no_pressure,
        },
    ) {
        Ok((_, read)) => read,
        Err(ReadAbort::ReservationDenied) => return Ok(MemberOutcome::ReservationDenied),
        Err(ReadAbort::Codec(error)) => return Err(error),
    };
    let scope_key = ScopeReplayKey {
        definition: scope.definition.clone(),
        member_path: options.member_path,
    };
    let mut pending = match accept(ctx, &read.outcome) {
        Ok(()) => {
            let receipt = ReplayReceipt::from_projection(
                pre_checkpoint,
                options.scan_mode,
                scope_key,
                &read.projection,
            );
            let mandatory_roots = read.projection.rooted_walks();
            let memo_roots = memo.rooted_walks();
            arena.sweep(&mandatory_roots, &memo_roots);
            PendingScope::new(
                PendingOutcome::Resident {
                    projection: Box::new(read.projection),
                    receipt,
                },
                arena,
                memo,
                scope_index,
                options.ledger,
            )
        }
        Err(reason) => {
            let empty_roots = FastSet::default();
            let memo_roots = memo.rooted_walks();
            arena.sweep(&empty_roots, &memo_roots);
            PendingScope::new(
                PendingOutcome::Unread(F3dLossCode::HistoryStatesUnread.note(format!(
                    "scope {}: the states after its timeline items are not stated: {reason}.",
                    scope.definition
                ))),
                arena,
                memo,
                scope_index,
                options.ledger,
            )
        }
    };
    if options.memo_enabled && pending.mandatory_bytes() > MAX_MANDATORY_CANDIDATE_BYTES {
        pending.spill(false);
    }
    Ok(MemberOutcome::Complete(Ok(Box::new(pending))))
}

pub(crate) fn add_owned_states_pending(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    records: &Records,
    walk: &Inputs<'_>,
    (scope, tails): (&Scope, &Tails<'_>),
    run: (usize, &SharedDocumentIds),
    (owed, mut pending): (Option<u64>, PendingScope),
) -> Result<PendingScope, CodecError> {
    let owned = owned::Items::new(records, walk.scope_histories).within(&scope.items);
    if owned.is_empty() {
        return Ok(pending);
    }
    let scope_key = match &pending.outcome {
        PendingOutcome::Resident { receipt, .. } | PendingOutcome::Spilled(receipt) => {
            receipt.scope_key.clone()
        }
        PendingOutcome::Unread(_) => ScopeReplayKey {
            definition: scope.definition.clone(),
            member_path: None,
        },
    };
    let scan_mode = match &pending.outcome {
        PendingOutcome::Resident { receipt, .. } | PendingOutcome::Spilled(receipt) => {
            receipt.scan_mode
        }
        PendingOutcome::Unread(_) => MemberScanMode::Standalone,
    };
    let mut settled_attempt: Option<DeferredAttempt> = None;
    let settled = owned.settle(|owned_items| {
        let protected_roots = match &pending.outcome {
            PendingOutcome::Resident { projection, .. } => projection.rooted_walks(),
            PendingOutcome::Spilled(_) | PendingOutcome::Unread(_) => FastSet::default(),
        };
        let protected_max_changes = match &pending.outcome {
            PendingOutcome::Resident { projection, .. } => Some(projection.max_change_per_walk()),
            PendingOutcome::Spilled(_) | PendingOutcome::Unread(_) => None,
        };
        let mut spilled_pass1 = false;
        let mut on_pressure = |arena: &mut WalkArena,
                               memo: &mut HistoryWalkMemo,
                               current_out: &FastSet<WalkId>|
         -> bool {
            if spilled_pass1 {
                return false;
            }
            if let PendingOutcome::Resident { .. } = &pending.outcome {
                let placeholder =
                    PendingOutcome::Unread(F3dLossCode::HistoryStatesUnread.note(String::new()));
                if let PendingOutcome::Resident {
                    projection,
                    receipt,
                } = std::mem::replace(&mut pending.outcome, placeholder)
                {
                    drop(projection);
                    // Evict Pass-1-only memo entries and sweep Pass-1-only walks
                    // while strictly preserving already-committed Pass-2 walks (`current_out`).
                    memo.evict_unrooted(current_out, arena);
                    let memo_roots = memo.rooted_walks();
                    arena.sweep(current_out, &memo_roots);
                    pending.outcome = PendingOutcome::Spilled(receipt);
                    spilled_pass1 = true;
                    return true;
                }
            }
            false
        };
        let ledger = pending.ledger.clone();
        let (unread, attempt_out) = match attempt_deferred(
            ctx,
            (ir, records, walk),
            (scope, tails, owned_items),
            run,
            &mut pending.scope_index,
            (&mut pending.arena, &mut pending.memo),
            &mut ReadsConfig {
                authority: ExecutionAuthority::GlobalCoordinator,
                ledger: &ledger,
                memo_enabled: true,
                protected_roots: &protected_roots,
                protected_max_changes: protected_max_changes.as_ref(),
                pass1_spilled: false,
                on_pressure: &mut on_pressure,
            },
        ) {
            Ok(out) => out,
            Err(ReadAbort::Codec(err)) => return Err(err),
            Err(ReadAbort::ReservationDenied) => {
                return Err(CodecError::malformed(
                    "global coordinator unexpectedly denied reservation during owned settle",
                ));
            }
        };
        let new_unread: FastSet<usize> = unread
            .keys()
            .copied()
            .filter(|history| !owned_items.unread.contains_key(history))
            .collect();
        if !new_unread.is_empty() {
            // Failed retry: drop this retry's projection, evict newly unread
            // histories from memo, and sweep all abandoned WalkIds immediately!
            drop(attempt_out);
            pending.memo.evict_histories(&new_unread, &pending.arena);
            let live_mandatory = match &pending.outcome {
                PendingOutcome::Resident { projection, .. } => projection.rooted_walks(),
                PendingOutcome::Spilled(_) | PendingOutcome::Unread(_) => FastSet::default(),
            };
            let memo_roots = pending.memo.rooted_walks();
            pending.arena.sweep(&live_mandatory, &memo_roots);
            settled_attempt = None;
            return Ok((unread, ()));
        }
        settled_attempt = Some(attempt_out);
        Ok((unread, ()))
    })?;
    let Some(read) = settled.and_then(|()| settled_attempt.take()) else {
        let live_mandatory = match &pending.outcome {
            PendingOutcome::Resident { projection, .. } => projection.rooted_walks(),
            PendingOutcome::Spilled(_) | PendingOutcome::Unread(_) => FastSet::default(),
        };
        pending.memo.clear();
        let empty_memo = FastSet::default();
        pending.arena.sweep(&live_mandatory, &empty_memo);
        if !matches!(pending.outcome, PendingOutcome::Spilled(_)) {
            release_unpinned_history_raw(walk.histories);
        }
        return Ok(pending);
    };
    let candidate_ids = read.projection.eval_ids();
    let keeps = pending.keeps_eval_ids(&candidate_ids);
    let fits = owned_states_fit(ctx, &read.projection.carried, owed, read.spare, read.left);
    let pre_checkpoint = ctx.checkpoint();
    if keeps && fits && accept(ctx, &read.outcome).is_ok() {
        let receipt =
            ReplayReceipt::from_projection(pre_checkpoint, scan_mode, scope_key, &read.projection);
        let winning_roots = read.projection.rooted_walks();
        pending.memo.clear();
        let empty_memo = FastSet::default();
        pending.arena.sweep(&winning_roots, &empty_memo);
        pending.outcome = PendingOutcome::Resident {
            projection: Box::new(read.projection),
            receipt,
        };
    } else {
        drop(read);
        let pass1_roots = match &pending.outcome {
            PendingOutcome::Resident { projection, .. } => projection.rooted_walks(),
            PendingOutcome::Spilled(_) | PendingOutcome::Unread(_) => FastSet::default(),
        };
        pending.memo.clear();
        let empty_memo = FastSet::default();
        pending.arena.sweep(&pass1_roots, &empty_memo);
    }
    if !matches!(pending.outcome, PendingOutcome::Spilled(_)) {
        release_unpinned_history_raw(walk.histories);
    }
    Ok(pending)
}

/// Replays a spilled Pass-1 candidate cleanly on `receipt.pre_checkpoint.resume(&arena)`
/// without re-committing its trace to the outer decode context.
pub(crate) fn replay_spilled_pass1(
    receipt: &ReplayReceipt,
    ir: &CadIr,
    records: &Records,
    walk: &Inputs<'_>,
    (scope, tails): (&Scope, &Tails<'_>),
    run: (usize, &SharedDocumentIds),
    scope_index: &mut Option<Arc<ScopeCurrentIndex>>,
) -> Result<PreparedScope, CodecError> {
    let replay_arena = DecodeArena::new();
    let replay_ctx = receipt.pre_checkpoint.resume(&replay_arena);
    let owned = owned::Items::stateless(records);
    let (_, read) = attempt(
        &replay_ctx,
        ir,
        records,
        walk,
        (scope, tails, &owned),
        run,
        scope_index,
    )?;
    // Do NOT commit trace to the outer context — Pass 1 was already committed!
    debug_assert!(
        read.outcome.is_ok(),
        "spilled Pass-1 replay must succeed on pre_checkpoint"
    );
    #[cfg(any(test, debug_assertions))]
    debug_assert!(
        receipt.matches_materialized(&read.projection),
        "spilled Pass-1 replay must match ReplayReceipt"
    );
    Ok(PreparedScope::projected(
        read.projection,
        scope_index.clone(),
    ))
}

pub(crate) fn prepare_projection_with_workers_and_ids(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    records: &Records,
    walk: &Inputs<'_>,
    scope: &Scope,
    tails: &Tails<'_>,
    run: (usize, &SharedDocumentIds),
) -> Result<PreparedScope, CodecError> {
    let owned = owned::Items::stateless(records);
    let mut scope_index = None;
    let (_, read) = attempt(
        ctx,
        ir,
        records,
        walk,
        (scope, tails, &owned),
        run,
        &mut scope_index,
    )?;
    Ok(match accept(ctx, &read.outcome) {
        Ok(()) => PreparedScope::projected(read.projection, scope_index),
        Err(reason) => PreparedScope::unread(
            F3dLossCode::HistoryStatesUnread.note(format!(
                "scope {}: the states after its timeline items are not stated: {reason}.",
                scope.definition
            )),
            scope_index,
        ),
    })
}

pub(crate) fn owns_states(
    records: &Records,
    histories: &HashMap<String, String>,
    scope: &Scope,
) -> bool {
    !owned::Items::new(records, histories)
        .within(&scope.items)
        .is_empty()
}

#[cfg(test)]
pub(crate) fn add_owned_states(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    records: &Records,
    walk: &Inputs<'_>,
    (scope, tails): (&Scope, &Tails<'_>),
    run: (usize, &SharedDocumentIds),
    (owed, prepared): (Option<u64>, PreparedScope),
) -> Result<PreparedScope, CodecError> {
    let owned = owned::Items::new(records, walk.scope_histories).within(&scope.items);
    let mut scope_index = prepared.scope_index.clone();
    let mut out = with_owned(ctx, owned, (owed, prepared), |owned| {
        attempt(
            ctx,
            ir,
            records,
            walk,
            (scope, tails, owned),
            run,
            &mut scope_index,
        )
    })?;
    if out.scope_index.is_none() {
        out.scope_index = scope_index;
    }
    Ok(out)
}

#[cfg(test)]
fn with_owned<'a>(
    ctx: &DecodeContext<'_>,
    owned: owned::Items<'a>,
    (owed, prepared): (Option<u64>, PreparedScope),
    read: impl FnMut(&owned::Items<'a>) -> Result<(BTreeMap<usize, String>, Attempt), CodecError>,
) -> Result<PreparedScope, CodecError> {
    if owned.is_empty() {
        return Ok(prepared);
    }
    let Some(read) = owned.settle(read)? else {
        return Ok(prepared);
    };
    let keeps = match &prepared.outcome {
        PreparedOutcome::Projected(found) => {
            keeps(&found.evaluations, &read.projection.evaluations)
        }
        PreparedOutcome::Unread(_) => true,
    };
    let fits = owned_states_fit(ctx, &read.projection.carried, owed, read.spare, read.left);
    Ok(if keeps && fits && accept(ctx, &read.outcome).is_ok() {
        PreparedScope::projected(read.projection, prepared.scope_index)
    } else {
        prepared
    })
}

#[cfg(test)]
fn keeps(found: &[Evaluation], read: &[Evaluation]) -> bool {
    let stated = read
        .iter()
        .map(|evaluation| evaluation.id.as_str())
        .collect::<HashSet<_>>();
    found
        .iter()
        .all(|evaluation| stated.contains(evaluation.id.as_str()))
}

fn accept(ctx: &DecodeContext<'_>, outcome: &Result<DecodeTrace, String>) -> Result<(), String> {
    match outcome {
        Ok(trace) if ctx.accept_trace(trace) => Ok(()),
        Ok(_) => Err(unfit()),
        Err(reason) => Err(reason.clone()),
    }
}

fn unfit() -> String {
    "the walk does not fit the decode's resource limits left".to_owned()
}

const OWNED_STATES_SHARE: u64 = 8;

const OWNED_STATES_RESERVE: u64 = 8 << 20;

struct Attempt {
    outcome: Result<DecodeTrace, String>,
    #[cfg(test)]
    left: u64,
    #[cfg(test)]
    spare: bool,
    projection: PreparedScopeProjection,
}

struct DeferredAttempt {
    outcome: Result<DecodeTrace, String>,
    left: u64,
    spare: bool,
    projection: DeferredScopeProjection,
}

enum ReadAbort {
    ReservationDenied,
    Codec(CodecError),
}

impl From<CodecError> for ReadAbort {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

#[derive(Clone, Copy)]
struct HistoryInputs<'a, 'b> {
    histories: &'a [History<'b>],
    held: &'a [BTreeSet<BodyId>],
    heads: &'a [Option<i64>],
    consumed: &'a [Consumed],
}

struct ReadsConfig<'a> {
    authority: ExecutionAuthority,
    ledger: &'a MemoryLedger,
    memo_enabled: bool,
    protected_roots: &'a FastSet<WalkId>,
    protected_max_changes: Option<&'a FastMap<WalkId, usize>>,
    pass1_spilled: bool,
    on_pressure: &'a mut dyn FnMut(&mut WalkArena, &mut HistoryWalkMemo, &FastSet<WalkId>) -> bool,
}

struct AttemptCore {
    outcome: Result<DecodeTrace, String>,
    left: u64,
    spare: bool,
    carried: Vec<UnknownRecord>,
    projected_ends: usize,
    losses: Vec<LossNote>,
    head_consumed: BTreeMap<(String, u64), BodyId>,
    head_working: BTreeSet<BodyId>,
    pose_gap: Option<PoseGap>,
    pairs: stored_consumed::PairBodies,
    unbound: BTreeMap<FeatureId, Vec<output_states::Reported>>,
    inferred: BTreeSet<FeatureId>,
}

fn attempt_with<B: WalkBackend>(
    ctx: &DecodeContext<'_>,
    (ir, records, walk): (&CadIr, &Records, &Inputs<'_>),
    (scope, tails, owned): (&Scope, &Tails<'_>, &owned::Items<'_>),
    (workers, shared_ids): (usize, &SharedDocumentIds),
    scope_index: &mut Option<Arc<ScopeCurrentIndex>>,
    ledger: &MemoryLedger,
    backend: &mut B,
) -> Result<(BTreeMap<usize, String>, AttemptCore), ReadAbort> {
    let decode_arena = DecodeArena::new();
    let local = ctx.checkpoint().resume(&decode_arena);
    let mut carried = Vec::new();
    let mut found = Vec::new();
    let mut pose_gap = None;
    let mut head_consumed = BTreeMap::new();
    let mut head_working = BTreeSet::new();
    let mut inferred = BTreeSet::new();
    let mut unread = BTreeMap::new();
    let mut reader = Reader {
        pose_gap: &mut pose_gap,
        workers: workers.max(1),
        projected_ends: 0,
        ctx: &local,
        ir,
        fidelity: walk.fidelity,
        scope,
        tails,
        owned,
        unread: &mut unread,
        pairs: walk.history_owners,
        bindings: &records.design_body_bindings,
        body_states: &records.body_states,
        evidence: unchanged::Evidence::new(records, tails),
        shared_ids,
        digests: DigestCache::with_ledger(ledger, MAX_DIGEST_CACHE_BYTES),
        losses: &mut found,
        head_consumed: &mut head_consumed,
        head_working: &mut head_working,
        inferred: &mut inferred,
    };
    let read = reader.read_with(walk.histories, scope_index, backend, &mut carried);
    let projected_ends = reader.projected_ends;
    let pairs = BodyRows::new(&records.design_body_bindings)
        .iter()
        .filter_map(|((stream, suffix), row)| {
            let body = match row {
                Some(row) => Some(row.body.as_ref().or_else(|| {
                    let key = (row.blob_name().to_owned(), row.asm_body_key);
                    head_consumed.get(&key).filter(|_| row.history_only)
                })?),
                None => None,
            };
            Some(((stream.to_owned(), suffix), body.cloned()))
        })
        .collect::<stored_consumed::PairBodies>();
    let unbound = output_states::unbound(records, scope, tails, &pairs, walk.scope_histories);
    let read = match read {
        Ok(Ok(())) => backend
            .finish_current_base(&local, ir, scope)
            .map(|()| Ok(()))
            .map_err(ReadAbort::Codec),
        other => other,
    };
    let outcome = match read {
        Err(ReadAbort::ReservationDenied) => return Err(ReadAbort::ReservationDenied),
        _ if local.resource_refusal().is_some() => Err(unfit()),
        Err(ReadAbort::Codec(error @ CodecError::Io(_))) => return Err(ReadAbort::Codec(error)),
        Err(ReadAbort::Codec(error)) => Err(error.to_string()),
        Ok(Err(reason)) => Err(reason),
        Ok(Ok(())) => Ok(local.take_trace()),
    };
    let left = local.retained_bytes_available();
    let entities = local.policy().limits.max_entities;
    let spare = local
        .charge_entities(
            entities - entities / OWNED_STATES_SHARE,
            "reserve entities for the steps after the states",
        )
        .is_ok();
    Ok((
        unread,
        AttemptCore {
            outcome,
            left,
            spare,
            carried,
            projected_ends,
            losses: found,
            head_consumed,
            head_working,
            pose_gap,
            pairs,
            unbound,
            inferred,
        },
    ))
}

fn attempt_deferred(
    ctx: &DecodeContext<'_>,
    (ir, records, walk): (&CadIr, &Records, &Inputs<'_>),
    (scope, tails, owned): (&Scope, &Tails<'_>, &owned::Items<'_>),
    (workers, shared_ids): (usize, &SharedDocumentIds),
    scope_index: &mut Option<Arc<ScopeCurrentIndex>>,
    (arena, memo): (&mut WalkArena, &mut HistoryWalkMemo),
    config: &mut ReadsConfig<'_>,
) -> Result<(BTreeMap<usize, String>, DeferredAttempt), ReadAbort> {
    let mut items = Vec::new();
    let mut stated_bodies_set = FastSet::default();
    let ledger = config.ledger;
    let mut backend = DeferredBackend {
        arena,
        memo,
        config,
        items: &mut items,
        stated_bodies: &mut stated_bodies_set,
    };
    let (unread, core) = attempt_with(
        ctx,
        (ir, records, walk),
        (scope, tails, owned),
        (workers, shared_ids),
        scope_index,
        ledger,
        &mut backend,
    )?;
    Ok((
        unread,
        DeferredAttempt {
            outcome: core.outcome,
            left: core.left,
            spare: core.spare,
            projection: DeferredScopeProjection {
                unbound: core.unbound,
                inferred: core.inferred,
                items,
                stated_bodies: stated_bodies_set,
                carried: core.carried,
                projected_ends: core.projected_ends,
                losses: core.losses,
                head_consumed: core.head_consumed,
                head_working: core.head_working,
                pose_gap: core.pose_gap,
                pairs: core.pairs,
            },
        },
    ))
}

fn attempt(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    records: &Records,
    walk: &Inputs<'_>,
    (scope, tails, owned): (&Scope, &Tails<'_>, &owned::Items<'_>),
    (workers, shared_ids): (usize, &SharedDocumentIds),
    scope_index: &mut Option<Arc<ScopeCurrentIndex>>,
) -> Result<(BTreeMap<usize, String>, Attempt), CodecError> {
    let mut evaluations = Vec::new();
    let ledger = active_ledger();
    let mut backend = EagerBackend {
        out: &mut evaluations,
    };
    let (unread, core) = match attempt_with(
        ctx,
        (ir, records, walk),
        (scope, tails, owned),
        (workers, shared_ids),
        scope_index,
        &ledger,
        &mut backend,
    ) {
        Ok(res) => res,
        Err(ReadAbort::Codec(error)) => return Err(error),
        Err(ReadAbort::ReservationDenied) => {
            return Err(CodecError::malformed(
                "eager reads do not reserve memo space",
            ));
        }
    };
    Ok((
        unread,
        Attempt {
            outcome: core.outcome,
            #[cfg(test)]
            left: core.left,
            #[cfg(test)]
            spare: core.spare,
            projection: PreparedScopeProjection {
                evaluations,
                carried: core.carried,
                projected_ends: core.projected_ends,
                losses: core.losses,
                head_consumed: core.head_consumed,
                head_working: core.head_working,
                pose_gap: core.pose_gap,
                pairs: core.pairs,
                unbound: core.unbound,
                inferred: core.inferred,
            },
        },
    ))
}

pub(crate) fn commit_projection(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scope: &Scope,
    prepared: PreparedScope,
    losses: &mut Vec<LossNote>,
) -> Result<Projection, CodecError> {
    match prepared.outcome {
        PreparedOutcome::Projected(PreparedScopeProjection {
            evaluations,
            carried,
            projected_ends,
            losses: found,
            head_consumed,
            head_working,
            pose_gap,
            pairs,
            unbound,
            inferred,
        }) => {
            losses.extend(found);
            ir.design.evaluations.extend(evaluations);
            let restated =
                stored_consumed::restate(ctx, ir, scope, (&pairs, &unbound, &inferred), losses)?;
            let stated_outputs = StatedOutputs::read(ctx, ir, scope, &unbound, &inferred);
            let mut marks = Vec::new();
            super::input_faces::resolve(ctx, ir, scope, &mut marks, losses)?;
            Ok(Projection {
                carried,
                projected_ends,
                marks,
                head_consumed,
                head_working,
                pose_gap,
                restated,
                stated_outputs,
            })
        }
        PreparedOutcome::Unread(loss) => {
            losses.push(loss);
            Ok(Projection::default())
        }
    }
}

fn owned_states_fit(
    ctx: &DecodeContext<'_>,
    carried: &[UnknownRecord],
    owed: Option<u64>,
    spare: bool,
    left: u64,
) -> bool {
    let arena = DecodeArena::new();
    let before = ctx.checkpoint().resume(&arena).retained_bytes_available();
    let reserve = OWNED_STATES_RESERVE.max(before - before / OWNED_STATES_SHARE);
    spare
        && attach_bound(carried)
            .zip(owed)
            .and_then(|(own, owed)| own.checked_add(owed)?.checked_add(reserve))
            .is_some_and(|owing| owing <= left)
}

fn current_base_header(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    scope: &Scope,
    has_target: impl FnOnce(&Evaluated) -> bool,
) -> Result<Option<EvaluationHeader>, CodecError> {
    let Some(feature) = scope.at.feature() else {
        return Ok(None);
    };
    let Ok(configuration) = configuration(ir, &scope.definition) else {
        return Ok(None);
    };
    let Ok(definition) = ir.feature_definition_in(feature, configuration) else {
        return Ok(None);
    };
    let target = Evaluated::State(scope.at.clone());
    if !matches!(
        &definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Stored {
            bodies: Some(bodies),
            ..
        } if !bodies.is_empty()
    ) || ir.is_stateless(feature, configuration).unwrap_or(true)
        || has_target(&target)
    {
        return Ok(None);
    }
    let Some((stream, record)) = scope.items.get(feature) else {
        return Ok(None);
    };
    ctx.charge_entities(1, "project F3D current stored feature state")?;
    Ok(Some(EvaluationHeader {
        id: evaluation_id(stream, *record)?,
        scope: scope.definition.clone(),
        configuration: configuration.cloned(),
        of: target,
        base: StateBase::Current(scope.at.clone()),
        native_ref: None,
    }))
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    (records, walk): (&Records, &Inputs<'_>),
    scope: &Scope,
    tails: &Tails<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Projection, CodecError> {
    let prepared = prepare_projection(ctx, token, ir, records, walk, scope, tails)?;
    commit_projection(ctx, ir, scope, prepared, losses)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Part {
    history: usize,
    state: i64,
    previous: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    NoState,
    Bound {
        history: usize,
        state: i64,
        previous: Option<i64>,
    },
    Owned {
        parts: Vec<Part>,
        open: Option<String>,
    },
    Tailless,
    Unresolved(String),
    Ambiguous {
        state: i64,
        stored: Vec<usize>,
        previous: Option<i64>,
        contested: Option<usize>,
    },
}

impl Kind {
    fn parts(&self) -> impl Iterator<Item = Part> + '_ {
        let (one, several) = match self {
            Kind::Bound {
                history,
                state,
                previous,
            } => (
                Some(Part {
                    history: *history,
                    state: *state,
                    previous: *previous,
                }),
                &[][..],
            ),
            Kind::Owned { parts, .. } => (None, parts.as_slice()),
            _ => (None, &[][..]),
        };
        one.into_iter().chain(several.iter().copied())
    }

    fn unplaced(&self) -> bool {
        matches!(
            self,
            Kind::Tailless
                | Kind::Unresolved(_)
                | Kind::Ambiguous { .. }
                | Kind::Owned { open: Some(_), .. }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    Geometry,
    Inert,
    Frame,
    Assembly,
    Move,
    Removal,
    Outside,
    Context,
    Delete,
    /// A geometry item that was never computed ([`Tail::uncomputed`]).
    Uncomputed,
}

impl Role {
    fn settled(self, stored: Option<bool>) -> Self {
        match (self, stored) {
            (Role::Frame, Some(true)) | (Role::Context, None) => Role::Geometry,
            (Role::Frame, _) => Role::Inert,
            (Role::Context, Some(_)) => Role::Outside,
            _ => self,
        }
    }

    fn moves(self, kind: &Kind) -> bool {
        self == Role::Assembly
            || matches!(
                self,
                Role::Move | Role::Removal | Role::Outside | Role::Uncomputed
            ) && *kind == Kind::NoState
            || matches!(kind, Kind::Owned { .. })
    }
}

const COMPONENT_REMOVE_TYPE: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";

fn role(operation: &FeatureOperation) -> Role {
    match operation {
        FeatureOperation::RigidGroup(_) | FeatureOperation::Decal(_) => Role::Inert,
        FeatureOperation::Joint(joint) if matches!(joint.kind, JointKind::Coupling { .. }) => {
            Role::Inert
        }
        FeatureOperation::Joint(_)
        | FeatureOperation::Place(_)
        | FeatureOperation::PlaceSet(_)
        | FeatureOperation::ComponentPattern(_)
        | FeatureOperation::MirrorComponents(_) => Role::Assembly,
        FeatureOperation::TransformBodies(_) => Role::Move,
        FeatureOperation::DeleteBodies(_) => Role::Delete,
        FeatureOperation::Stored {
            bodies: Some(bodies),
            tessellations,
            ..
        } if bodies.is_empty() && !tessellations.is_empty() => Role::Outside,
        FeatureOperation::Mesh(mesh) if !matches!(mesh.kind, MeshKind::Convert { .. }) => {
            Role::Outside
        }
        // Only the item of a derive record that names no scope is a link
        // without a body.
        FeatureOperation::Stored {
            bodies,
            origin: StoredOrigin::Linked(_),
            ..
        } if bodies.as_ref().is_none_or(Vec::is_empty) => Role::Context,
        FeatureOperation::Unresolved { family, .. } => match family {
            OperationFamily::RigidGroup => Role::Inert,
            OperationFamily::Joint
            | OperationFamily::Place
            | OperationFamily::PlaceSet
            | OperationFamily::ComponentPattern
            | OperationFamily::MirrorComponents => Role::Assembly,
            OperationFamily::TransformBodies => Role::Move,
            OperationFamily::DeleteBodies => Role::Delete,
            OperationFamily::Mesh => Role::Outside,
            _ => Role::Geometry,
        },
        FeatureOperation::Native { kind, .. } => match kind.as_str().strip_prefix("f3d:") {
            Some("Ground" | "MotionLink" | "Canvas") => Role::Inert,
            Some("CoordinateSystem") => Role::Frame,
            Some(
                "NewComponent"
                | "Paste"
                | "CopyPaste"
                | "CutPaste"
                | "BodyToComponent"
                | "Position"
                | "GeometricRelationship",
            ) => Role::Assembly,
            Some(
                "Base Mesh Feature" | "MeshCombine" | "MeshPlaneCut" | "MeshReduce" | "MeshRemesh"
                | "MeshRemove" | "MeshRepair" | "MeshReverseNormals" | "MeshSection"
                | "MeshSeparate" | "MeshShell" | "MeshSmooth",
            ) => Role::Outside,
            Some(kind) if kind.eq_ignore_ascii_case(COMPONENT_REMOVE_TYPE) => Role::Removal,
            Some(kind) if kind.eq_ignore_ascii_case(derived_base::CONTEXT_TYPE_GUID) => {
                Role::Context
            }
            _ => Role::Geometry,
        },
        _ => Role::Geometry,
    }
}

pub(super) fn configuration<'a>(
    ir: &'a CadIr,
    definition: &ProductDefinitionId,
) -> Result<Option<&'a ConfigurationId>, &'static str> {
    if !ir
        .design
        .configurations
        .iter()
        .any(|row| &row.scope == definition)
    {
        return Ok(None);
    }
    ir.design
        .scopes
        .iter()
        .find(|scope| &scope.definition == definition)
        .and_then(|scope| scope.active_configuration.as_ref())
        .map(Some)
        .ok_or("the scope has configurations and no active one")
}

pub(super) fn eligibility(
    ir: &CadIr,
    feature: &FeatureId,
    configuration: Option<&ConfigurationId>,
) -> Result<(bool, Role), CodecError> {
    let reading = |error| {
        CodecError::malformed(format_args!(
            "F3D feature {feature} has no stateless reading: {error}"
        ))
    };
    let stateless = ir.is_stateless(feature, configuration).map_err(reading)?;
    let definition = ir
        .feature_definition_in(feature, configuration)
        .map_err(reading)?;
    let role = role(&definition.operation);
    Ok((stateless || role == Role::Inert, role))
}

/// Whether the feature `feature` places occurrences and creates each of them:
/// none is in `placed`, which holds those that the earlier features of the
/// timeline place and takes those of this one. An insert that keeps members
/// it does not join to occurrences does not state all that it creates, and a
/// cut-and-paste gives an occurrence another owner. The `Remove` of a
/// component, a derive context, and a mesh import place none and move none.
fn creates<'a>(
    ir: &'a CadIr,
    feature: &FeatureId,
    configuration: Option<&ConfigurationId>,
    placed: &mut FastSet<&'a OccurrenceId>,
) -> bool {
    let Ok(definition) = ir.feature_definition_in(feature, configuration) else {
        return false;
    };
    match &definition.operation {
        FeatureOperation::Place(place) => {
            placed.insert(&place.occurrence) && !super::place::is_cut_paste(place)
        }
        FeatureOperation::PlaceSet(set) => {
            let mut created = true;
            for occurrence in &set.occurrences {
                created &= placed.insert(occurrence);
            }
            created && set.native_options.is_empty()
        }
        FeatureOperation::MirrorComponents(mirror) => {
            let mut created = true;
            for result in &mirror.results {
                created &= placed.insert(&result.occurrence);
            }
            created
        }
        operation => matches!(
            role(operation),
            Role::Removal | Role::Outside | Role::Context
        ),
    }
}

#[derive(Debug)]
struct Entry<'a> {
    feature: &'a FeatureId,
    stream: &'a str,
    record: u64,
    position: usize,
    /// The item changes no state: its feature is stateless (§5.4), or its
    /// role is inert.
    stateless: bool,
    moves: Moves,
    role: Role,
    current: bool,
    deleted_in: Option<usize>,
    open: Option<String>,
    kind: Kind,
    state_of: StateOf,
    /// The item does no more to occurrences than to create those that it
    /// places (§6.7, Existence): a state before it holds none of them. An item
    /// that removes an occurrence, or changes none, moves none either.
    creates: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StateOf {
    Item,
    Scope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moves {
    No,
    Yes,
    Holds,
    Removes,
}

impl Moves {
    fn of(role: Role, kind: &Kind, histories: bool) -> Self {
        if !role.moves(kind) {
            Moves::No
        } else if *kind == Kind::NoState && histories {
            Moves::Holds
        } else {
            Moves::Yes
        }
    }
}

impl Entry<'_> {
    fn deletes(&self) -> bool {
        self.role == Role::Delete && self.kind == Kind::NoState
    }

    fn evaluated(&self) -> bool {
        self.state_of == StateOf::Item
            && !self.stateless
            && !self.current
            && (matches!(self.kind, Kind::Bound { .. } | Kind::Owned { .. }) || self.keeps_states())
    }

    fn keeps_states(&self) -> bool {
        matches!(self.moves, Moves::Holds | Moves::Removes)
    }

    fn unstated(&self) -> bool {
        !self.stateless && !self.current && self.kind == Kind::NoState
    }
}

fn collect_linked_items<'t>(
    tails: &Tails<'t>,
    items: &FastSet<(&'t str, u64)>,
    mut holder: impl FnMut(&'t str, u64, u64) -> Option<u64>,
) -> FastMap<(&'t str, u64), u64> {
    let mut found = FastMap::default();
    for &(stream, item) in items {
        let linked = tails
            .get(&(stream, item))
            .map_or(&[][..], |tail| tail.linked);
        for &record in linked {
            let record = u64::from(record);
            if let Some(owner) = holder(stream, item, record) {
                found.insert((stream, record), owner);
            }
        }
    }
    found
}

fn linking_items<'t>(
    tails: &Tails<'t>,
    items: &FastSet<(&'t str, u64)>,
) -> FastMap<(&'t str, u64), u64> {
    collect_linked_items(tails, items, |stream, item, record| {
        (record != item && items.contains(&(stream, record))).then_some(item)
    })
}

fn part_holder<S: std::hash::BuildHasher>(
    tails: &Tails<'_>,
    linking: &HashMap<(&str, u64), u64, S>,
    histories: &[History<'_>],
    (stream, item): (&str, u64),
    record: u64,
) -> u64 {
    let step = |record: u64| {
        let tail = tails.get(&(stream, record))?;
        match bind(histories, tail, tail.state?) {
            Kind::Bound {
                history,
                state,
                previous,
            } => Some((history, state, previous)),
            _ => None,
        }
    };
    let (Some(own), Some((history, state, _))) = (step(item), step(record)) else {
        return item;
    };
    let steps = tails
        .get(&(stream, item))
        .map_or(&[][..], |tail| tail.linked)
        .iter()
        .map(|linked| u64::from(*linked))
        .filter(|linked| linking.get(&(stream, *linked)) == Some(&item))
        .filter_map(|linked| Some((step(linked)?, linked)))
        .chain([(own, item)])
        .filter(|((changed, ..), _)| *changed == history)
        .map(|((_, after, first), holder)| (after, first, holder))
        .collect::<Vec<_>>();
    steps
        .iter()
        .filter(|(_, first, _)| *first < Some(state))
        .max()
        .or_else(|| steps.iter().min())
        .map_or(item, |(.., holder)| *holder)
}

fn part_items<'t>(
    tails: &Tails<'t>,
    items: &FastSet<(&'t str, u64)>,
    linking: &FastMap<(&'t str, u64), u64>,
    histories: &[History<'_>],
) -> FastMap<(&'t str, u64), u64> {
    collect_linked_items(tails, items, |stream, item, record| {
        (!items.contains(&(stream, record)))
            .then(|| part_holder(tails, linking, histories, (stream, item), record))
    })
}

fn linked<S: std::hash::BuildHasher>(
    tails: &Tails<'_>,
    entry: &Entry<'_>,
    items: &FastSet<(&str, u64)>,
    linking: &HashMap<(&str, u64), u64, S>,
    histories: &[History<'_>],
) -> Result<Vec<(u64, Kind)>, String> {
    if entry.stateless {
        return Err("the item is suppressed or changes no state".to_owned());
    }
    if !matches!(entry.kind, Kind::Bound { .. } | Kind::NoState) {
        return Err("the state of the item is not placed by its scope tail".to_owned());
    }
    let item = linking
        .get(&(entry.stream, entry.record))
        .copied()
        .unwrap_or(entry.record);
    let scopes = tails
        .get(&(entry.stream, item))
        .map_or(&[][..], |tail| tail.linked);
    let mut out = Vec::new();
    for &record in scopes {
        let key = (entry.stream, u64::from(record));
        if items.contains(&key) {
            continue;
        }
        let Some(tail) = tails.get(&key) else {
            return Err(format!("the scope {record} is not read"));
        };
        let Some(state) = tail.state else {
            continue;
        };
        if tail.flags.is_some_and(|flags| flags.no_result) {
            return Err(format!(
                "the scope tail of the scope {record} flags state {state} as holding no current result"
            ));
        }
        match bind(histories, tail, state) {
            Kind::Bound {
                previous: Some(previous),
                ..
            } if previous == state => {}
            Kind::Bound { .. }
                if part_holder(tails, linking, histories, (entry.stream, item), key.1)
                    != entry.record => {}
            Kind::Bound { history, state, .. }
                if matches!(
                    entry.kind,
                    Kind::Bound { history: own, state: last, previous: Some(first) }
                        if own == history && first < state && state <= last
                ) => {}
            kind @ Kind::Bound { .. } => out.push((key.1, kind)),
            _ => {
                return Err(format!(
                    "the history that stores state {state} of the scope {record} is not known"
                ))
            }
        }
    }
    Ok(out)
}

fn left_open(
    owned: &owned::Items<'_>,
    tails: &Tails<'_>,
    entry: &Entry<'_>,
    items: &FastSet<(&str, u64)>,
    found: &Result<Vec<(u64, Kind)>, String>,
) -> Option<String> {
    let left = tails
        .get(&(entry.stream, entry.record))?
        .linked
        .iter()
        .map(|record| u64::from(*record))
        .filter(|record| {
            owned.leaves(entry.stream, *record) && !items.contains(&(entry.stream, *record))
        })
        .collect::<Vec<_>>();
    if left.is_empty() {
        return None;
    }
    if let Err(reason) = found {
        return Some(reason.clone());
    }
    left.into_iter()
        .find(|record| {
            tails
                .get(&(entry.stream, *record))
                .is_none_or(|tail| tail.state.is_none())
        })
        .map(|record| format!("the scope {record} stores no history state"))
}

fn parts(mut entry: Entry<'_>, linked: Vec<(u64, Kind)>) -> Vec<Entry<'_>> {
    if linked.is_empty() {
        return vec![entry];
    }
    let own = match entry.kind {
        Kind::Bound { history, .. } => Some(history),
        _ => None,
    };
    let mut bound = linked
        .into_iter()
        .chain(own.map(|_| (entry.record, entry.kind.clone())))
        .filter_map(|(record, kind)| match kind {
            Kind::Bound { history, state, .. } => Some(((history, state), record, kind)),
            _ => None,
        })
        .collect::<Vec<_>>();
    bound.sort_by_key(|(at, ..)| *at);
    let last = bound
        .iter()
        .map(|(at, ..)| *at)
        .rfind(|(history, _)| own.is_none_or(|own| own == *history));
    if let Some((history, state)) = last {
        entry.deleted_in = None;
        entry.kind = Kind::Bound {
            history,
            state,
            previous: Some(state),
        };
        entry.moves = Moves::of(entry.role, &entry.kind, true);
    }
    bound
        .into_iter()
        .map(|(_, record, kind)| Entry {
            record,
            moves: Moves::No,
            deleted_in: None,
            open: None,
            kind,
            state_of: StateOf::Scope,
            creates: false,
            ..entry
        })
        .collect::<Vec<_>>()
        .into_iter()
        .chain([entry])
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
struct Planned {
    entry: usize,
    targets: Vec<Option<i64>>,
}

#[derive(Debug, PartialEq, Eq)]
struct Stop {
    reason: String,
    features: Vec<FeatureId>,
}

#[derive(Debug, PartialEq, Eq)]
struct Plan {
    planned: Vec<Planned>,
    gaps: Vec<Stop>,
    stop: Option<Stop>,
}

fn last_items<'e, H>(
    entries: &'e [Entry<'e>],
    histories: &[H],
) -> Vec<Option<(i64, &'e FeatureId)>> {
    let mut last = vec![None; histories.len()];
    for entry in entries {
        for part in entry.kind.parts() {
            last[part.history] = Some((part.state, entry.feature));
        }
    }
    last
}

fn before(states: &BTreeMap<i64, String>, state: i64, previous: Option<i64>) -> Option<i64> {
    previous
        .filter(|previous| *previous <= state && states.contains_key(previous))
        .or_else(|| states.range(..state).next_back().map(|(found, _)| *found))
}

fn meets(earlier: &[Entry<'_>], history: usize, previous: Option<i64>) -> bool {
    let last = earlier.iter().rev().find_map(|entry| {
        entry
            .kind
            .parts()
            .find(|part| part.history == history)
            .map(|part| part.state)
    });
    match (last, previous) {
        (None, _) => true,
        (Some(last), Some(previous)) => previous >= last,
        (Some(_), None) => false,
    }
}

fn contest(entries: &mut [Entry<'_>], histories: &[History<'_>]) {
    let mut binders = BTreeMap::<(usize, i64), Vec<usize>>::new();
    for (index, entry) in entries.iter().enumerate() {
        for part in entry.kind.parts() {
            if !entry.stateless && part.previous != Some(part.state) {
                binders
                    .entry((part.history, part.state))
                    .or_default()
                    .push(index);
            }
        }
    }
    for ((history, state), items) in &binders {
        if items.len() < 2 || storing(histories, *state) < 2 {
            continue;
        }
        let stored = histories
            .iter()
            .enumerate()
            .filter(|(index, found)| {
                found.states.contains_key(state)
                    && (index == history || !binders.contains_key(&(*index, *state)))
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        for &item in items {
            let Kind::Bound { previous, .. } = entries[item].kind else {
                continue;
            };
            entries[item].kind = Kind::Ambiguous {
                state: *state,
                stored: stored.clone(),
                previous,
                contested: Some(*history),
            };
        }
    }
}

fn storing(histories: &[History<'_>], state: i64) -> usize {
    histories
        .iter()
        .filter(|history| history.states.contains_key(&state))
        .count()
}

fn contested_binding(histories: &[History<'_>], contested: usize, state: i64) -> String {
    format!(
        "its parameter scope binds state {state} of {}, which the parameter scope of another item also binds",
        histories[contested].blob.stream
    )
}

fn resolve(
    entries: &mut [Entry<'_>],
    heads: &[Option<i64>],
    histories: &[History<'_>],
) -> Vec<(usize, String)> {
    let mut at = histories
        .iter()
        .zip(heads)
        .map(|(history, head)| {
            history
                .states
                .keys()
                .rev()
                .find(|state| **state != stored_states::UNNUMBERED_HEAD)
                .copied()
                .or(*head)
        })
        .collect::<Vec<_>>();
    let mut tailless = vec![Vec::<usize>::new(); heads.len()];
    let mut later = vec![None::<usize>; heads.len()];
    let mut stopped = BTreeSet::new();
    let mut placed = BTreeSet::new();
    let mut contending = BTreeSet::new();
    let mut out = Vec::new();
    for index in (0..entries.len()).rev() {
        let entry = &entries[index];
        let shared = match &entry.kind {
            Kind::NoState if entry.deletes() && !entry.stateless => {
                if let Some(history) = entry.deleted_in {
                    tailless[history].push(index);
                }
                None
            }
            Kind::Tailless if !entry.stateless => {
                for found in &mut tailless {
                    found.push(index);
                }
                None
            }
            Kind::Ambiguous {
                state,
                stored,
                previous,
                contested,
            } if !entry.stateless => {
                let mut exact = Vec::new();
                let mut forward = Vec::new();
                let unproven = stored.iter().any(|history| stopped.contains(history));
                for &history in stored {
                    if stopped.contains(&history) {
                        continue;
                    }
                    let Some(upper) = at[history].filter(|upper| upper >= state) else {
                        continue;
                    };
                    let previous = before(&histories[history].states, *state, *previous);
                    if meets(&entries[..index], history, previous) {
                        if upper == *state {
                            exact.push((history, upper, previous));
                        } else if !unproven {
                            forward.push((history, upper, previous));
                        }
                    }
                }
                match (exact.as_slice(), forward.as_slice()) {
                    ([(history, upper, previous)], _) | ([], [(history, upper, previous)]) => {
                        Some((*history, *state, *upper, *previous, false))
                    }
                    _ => contested.and_then(|contested| {
                        let candidates = if exact.is_empty() { &forward } else { &exact };
                        candidates
                            .iter()
                            .find(|(history, ..)| *history == contested)
                            .map(|(history, upper, previous)| {
                                (*history, *state, *upper, *previous, true)
                            })
                    }),
                }
            }
            _ => None,
        };
        if let Some((history, state, upper, previous, kept)) = shared {
            let stream = histories[history].blob.stream;
            let count = storing(histories, state);
            let evidence = if kept {
                format!("several of them are compatible, and no later item lies at that state of {stream}, so it keeps its binding")
            } else if upper == state {
                format!("the items after it leave {stream} at that state")
            } else {
                format!("{stream} is the only compatible history and the walk reaches state {upper} across a forward gap")
            };
            let binding = match &entries[index].kind {
                Kind::Ambiguous {
                    contested: Some(contested),
                    ..
                } => contested_binding(histories, *contested, state),
                _ => "its parameter scope binds none of them".to_owned(),
            };
            out.push((
                index,
                format!(
                    "{count} ASM histories store its state id {state}, {binding}, and {evidence}"
                ),
            ));
            entries[index].kind = Kind::Bound {
                history,
                state,
                previous,
            };
        }
        for Part {
            history,
            state,
            previous,
        } in entries[index].kind.parts().collect::<Vec<_>>()
        {
            if stopped.contains(&history) {
                continue;
            }
            if at[history] != Some(state) {
                let open = tailless[history]
                    .iter()
                    .copied()
                    .filter(|found| !placed.contains(found))
                    .collect::<Vec<_>>();
                if open.len() > 1 && at[history].is_some_and(|gap| gap > state) {
                    contending.extend(open.iter().copied());
                }
                match (at[history], open.as_slice(), later[history]) {
                    (Some(gap), [one], _) if gap > state => {
                        let stream = histories[history].blob.stream;
                        let stores = if entries[*one].deletes() {
                            "a scope tail that stores no state id"
                        } else {
                            "no scope tail"
                        };
                        out.push((
                        *one,
                        match later[history] {
                            Some(next) => format!(
                                "it is the one item with {stores} between feature {} and feature {} of {stream}, whose stored states {state} and {gap} do not meet; its state is the state before feature {}, and the state before it is the state after feature {}",
                                entries[index].feature,
                                entries[next].feature,
                                entries[next].feature,
                                entries[index].feature
                            ),
                            None if heads[history] != Some(gap) => format!(
                                "it is the one item with {stores} after feature {}, the last item of {stream}, whose state {state} is below state {gap}, the last one before the head of identity 0; its state is state {gap}, and the state before it is the state after feature {}",
                                entries[index].feature, entries[index].feature
                            ),
                            None => format!(
                                "it is the one item with {stores} after feature {}, the last item of {stream}, whose state {state} is below the head {gap}; its state is the head, and the state before it is the state after feature {}",
                                entries[index].feature, entries[index].feature
                            ),
                        },
                    ));
                        entries[*one].kind = Kind::Bound {
                            history,
                            state: gap,
                            previous: Some(state),
                        };
                        placed.insert(*one);
                    }
                    (_, _, None) => {}
                    (Some(gap), _, Some(_)) if gap > state => {}
                    (_, _, Some(_)) => {
                        stopped.insert(history);
                        continue;
                    }
                }
            }
            at[history] = previous;
            tailless[history].clear();
            later[history] = Some(index);
        }
    }
    for (index, entry) in entries.iter_mut().enumerate() {
        if entry.kind == Kind::Tailless
            && matches!(entry.role, Role::Removal | Role::Outside)
            && !contending.contains(&index)
        {
            entry.kind = Kind::NoState;
            entry.moves = Moves::of(entry.role, &entry.kind, !histories.is_empty());
        }
    }
    out
}

#[cfg(test)]
fn plan(entries: &[Entry<'_>], heads: &[Option<i64>], names: &[&str]) -> Plan {
    plan_histories(entries, heads, names, &vec![BTreeSet::new(); heads.len()]).0
}

fn plan_histories(
    entries: &[Entry<'_>],
    heads: &[Option<i64>],
    names: &[&str],
    links: &[BTreeSet<usize>],
) -> (Plan, BTreeMap<usize, String>) {
    let assumed = assumed_tails(entries, heads);
    let mut at = last_items(entries, heads)
        .into_iter()
        .zip(heads)
        .zip(&assumed)
        .map(|((last, head), assumed)| match assumed {
            Some(_) => *head,
            None => last.map(|(state, _)| state).or(*head),
        })
        .collect::<Vec<_>>();
    let mut set = vec![0_usize; heads.len()];
    let mut later = vec![None::<&FeatureId>; heads.len()];
    let mut planned = Vec::<Planned>::new();
    let mut gaps = Vec::new();
    let mut stopped = BTreeMap::<usize, String>::new();
    let mut reasons = Vec::new();
    let mut unread = Vec::new();
    for (index, entry) in entries.iter().enumerate().rev() {
        let parts = entry.kind.parts().collect::<Vec<_>>();
        if parts.is_empty() {
            if entry.evaluated() {
                if stopped.is_empty() && at.iter().all(Option::is_some) {
                    planned.push(Planned {
                        entry: index,
                        targets: at.clone(),
                    });
                } else if !stopped.is_empty() {
                    unread.push(entry.feature.clone());
                }
            }
            continue;
        }
        for &Part { history, state, .. } in &parts {
            if stopped.contains_key(&history) {
                continue;
            }
            if let (Some(gap), Some(next)) =
                (at[history].filter(|gap| *gap > state), later[history])
            {
                gaps.push((history, Stop {
                    reason: format!(
                        "no timeline item joins the states of {} after state {state} of feature {} up to state {gap}, which feature {next} stores as the state before it; the first item after feature {} is taken to hold the change of those states",
                        names[history], entry.feature, entry.feature
                    ),
                    features: planned[set[history]..]
                        .iter()
                        .map(|planned| entries[planned.entry].feature.clone())
                        .collect(),
                }));
                at[history] = Some(state);
            }
            if at[history] == Some(state) || assumed[history] == Some(index) {
                continue;
            }
            let reason = format!(
                "feature {} stores state {state} of {}, and the items after it leave that history at {}",
                entry.feature,
                names[history],
                at[history].map_or_else(|| "no state".to_owned(), |state| format!("state {state}"))
            );
            let mut affected = BTreeSet::from([history]);
            let mut open = vec![history];
            while let Some(found) = open.pop() {
                for &linked in &links[found] {
                    if affected.insert(linked) {
                        open.push(linked);
                    }
                }
            }
            let from = set[history];
            let mut removed = Vec::new();
            for (offset, mut item) in (from..).zip(planned.split_off(from)) {
                let entry = &entries[item.entry];
                if entry.keeps_states()
                    || entry
                        .kind
                        .parts()
                        .any(|part| affected.contains(&part.history))
                {
                    unread.push(entry.feature.clone());
                    removed.push(offset);
                } else {
                    for &found in &affected {
                        item.targets[found] = None;
                    }
                    planned.push(item);
                }
            }
            for boundary in &mut set {
                let end = *boundary;
                *boundary -= removed.partition_point(|offset| *offset < end);
            }
            for &found in &affected {
                at[found] = None;
                let why = if found == history {
                    reason.clone()
                } else {
                    format!(
                        "{reason}, and {} shares a body with that history",
                        names[found]
                    )
                };
                stopped.insert(found, why);
            }
            reasons.push(reason);
        }
        if entry.evaluated() {
            if parts.iter().any(|part| stopped.contains_key(&part.history)) {
                unread.push(entry.feature.clone());
            } else {
                planned.push(Planned {
                    entry: index,
                    targets: at.clone(),
                });
            }
        }
        for part in parts {
            if !stopped.contains_key(&part.history) {
                at[part.history] = part.previous;
                set[part.history] = planned.len();
                later[part.history] = Some(entry.feature);
            }
        }
    }
    let gaps = {
        let stated = planned
            .iter()
            .map(|item| (entries[item.entry].feature, &item.targets))
            .collect::<HashMap<_, _>>();
        gaps.into_iter()
            .map(|(history, mut gap)| {
                gap.features.retain(|feature| {
                    stated
                        .get(feature)
                        .is_some_and(|targets| targets[history].is_some())
                });
                gap
            })
            .collect()
    };
    let stop = (!reasons.is_empty()).then(|| Stop {
        reason: reasons.join("; "),
        features: unread,
    });
    (
        Plan {
            planned,
            gaps,
            stop,
        },
        stopped,
    )
}

fn selected_bodies(
    ir: &CadIr,
    feature: &FeatureId,
    configuration: Option<&ConfigurationId>,
) -> Option<usize> {
    let definition = ir.feature_definition_in(feature, configuration).ok()?;
    let FeatureOperation::DeleteBodies(delete) = &definition.operation else {
        return None;
    };
    let Picks::Named(picks) = &delete.bodies.picks else {
        return None;
    };
    Some(picks.as_slice().len())
}

fn mark_removals(
    entries: &mut [Entry<'_>],
    heads: &[Option<i64>],
    others: &[usize],
    consumed: &[Consumed],
    selected: impl Fn(&FeatureId) -> Option<usize>,
    keeps: impl Fn(usize, i64) -> Result<bool, CodecError>,
) -> Result<(), CodecError> {
    let mut compared = BTreeMap::<usize, bool>::new();
    let mut keeps = |history: usize, state: i64| match compared.get(&history) {
        Some(&kept) => Ok(kept),
        None => keeps(history, state).inspect(|&kept| {
            compared.insert(history, kept);
        }),
    };
    let mut removals = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if !entry.deletes() || entry.stateless {
            continue;
        }
        let leaving = consumed
            .iter()
            .map(|consumed| consumed.leaving(entry.position))
            .collect::<Vec<_>>();
        let nodes = leaving.iter().flatten().collect::<BTreeSet<_>>().len();
        let mut removes =
            selected(entry.feature).is_some_and(|selected| selected > 0 && selected <= nodes);
        for (history, (nodes, head)) in leaving.iter().zip(heads).enumerate() {
            removes = removes
                && (nodes.is_empty()
                    || meet_at(entries, index, history, *head, others, &mut keeps)?);
        }
        if removes {
            removals.push(index);
        }
    }
    for index in removals {
        entries[index].moves = Moves::Removes;
    }
    Ok(())
}

fn meet_at(
    entries: &[Entry<'_>],
    at: usize,
    history: usize,
    head: Option<i64>,
    others: &[usize],
    keeps: &mut impl FnMut(usize, i64) -> Result<bool, CodecError>,
) -> Result<bool, CodecError> {
    let bound = |entry: &Entry<'_>| {
        entry
            .kind
            .parts()
            .find(|part| part.history == history)
            .map(|part| (part.state, part.previous))
    };
    let next = (at + 1..entries.len()).find(|&index| bound(&entries[index]).is_some());
    if let Some((state, _)) = entries[..at].iter().rev().find_map(bound) {
        return match next.and_then(|next| bound(&entries[next])) {
            Some((_, previous)) => Ok(previous == Some(state)),
            None => Ok(head == Some(state) || keeps(history, state)?),
        };
    }
    let end = next.unwrap_or(entries.len());
    let unplaced = entries[..end].iter().any(|entry| {
        entry.open.is_some()
            || !entry.stateless
                && match &entry.kind {
                    Kind::Ambiguous { stored, .. } => stored.contains(&history),
                    kind => kind.unplaced(),
                }
    });
    let removal = entries[at + 1..end].iter().any(|entry| {
        entry.deletes() && !entry.stateless && entry.deleted_in.is_none_or(|found| found == history)
    });
    let other = others
        .iter()
        .any(|&other| next.is_none_or(|next| other < entries[next].position));
    Ok(!unplaced && !removal && !other)
}

fn mark_current(entries: &mut [Entry<'_>], heads: &[Option<i64>], others: &[usize], end: usize) {
    let mut last = vec![None; heads.len()];
    for entry in entries.iter() {
        for part in entry.kind.parts() {
            last[part.history] = Some((part.state, entry.position));
        }
    }
    let open = last
        .iter()
        .zip(heads)
        .filter_map(|(last, head)| last.filter(|(state, _)| Some(*state) != *head))
        .map(|(_, position)| position)
        .collect::<Vec<_>>();
    let unplaced =
        |entry: &Entry<'_>| !entry.stateless && (entry.kind.unplaced() || entry.open.is_some());
    let holders = entries
        .iter()
        .filter(|entry| unplaced(entry))
        .map(|entry| entry.position)
        .chain(others.iter().copied())
        .max();
    let at = if open
        .iter()
        .any(|position| holders.is_none_or(|holder| holder < *position))
    {
        Some(end)
    } else {
        entries
            .iter()
            .filter(|entry| {
                !entry.stateless
                    && (matches!(
                        entry.kind,
                        Kind::Bound { .. } | Kind::Owned { .. } | Kind::NoState
                    ) || !open.is_empty() && unplaced(entry))
            })
            .map(|entry| entry.position)
            .chain(others.iter().copied())
            .max()
    };
    let at = at.map(|at| {
        if entries.last().is_some_and(|entry| entry.position > at)
            && entries
                .iter()
                .filter(|entry| entry.position > at)
                .all(|entry| entry.stateless)
        {
            end
        } else {
            at
        }
    });
    for entry in entries {
        entry.current = at.is_none_or(|at| entry.position >= at);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rule {
    Container,
    Cluster,
    Assumed,
}

#[derive(Default)]
struct Consumed {
    placed: BTreeMap<u64, Option<usize>>,
    nodes: BTreeSet<(usize, u64, u64)>,
    scopes: BTreeMap<u64, BTreeSet<(String, u64)>>,
    owners: BTreeMap<u64, (ProductDefinitionId, Rule)>,
    unowned: BTreeSet<u64>,
    pairs: BTreeMap<u64, BTreeSet<String>>,
    ordinal_keys: bool,
    null_keys: bool,
    unlisted_scope: bool,
}

fn design_null_keys(
    ir: &CadIr,
    bindings: &[DesignBodyBinding],
    prefix: &str,
    names: &[&str],
    entries: &[Entry<'_>],
) -> Vec<bool> {
    let bindings = bindings
        .iter()
        .filter_map(|binding| {
            let stream = cadmpeg_f3d_native::ids::native_stream(binding.id())?;
            (document_prefix(stream) == prefix).then_some((stream, binding))
        })
        .collect::<Vec<_>>();
    let named = bindings
        .iter()
        .map(|(stream, binding)| (*stream, binding.entity_suffix))
        .collect::<HashSet<_>>();
    let suffixes = ir
        .design
        .features
        .iter()
        .filter_map(|feature| {
            let suffixes = stored_consumed::suffixes(&feature.definition.operation)?;
            let [suffix] = suffixes[..] else {
                return None;
            };
            Some((&feature.id, suffix))
        })
        .collect::<BTreeMap<_, _>>();
    let mut out = names
        .iter()
        .map(|name| {
            bindings
                .iter()
                .any(|(_, binding)| binding.selector_ordinal && binding.blob_name() == *name)
        })
        .collect::<Vec<_>>();
    for entry in entries {
        let (Kind::Bound { history, .. }, Some(suffix)) =
            (&entry.kind, suffixes.get(entry.feature))
        else {
            continue;
        };
        if !named.contains(&(entry.stream, *suffix)) {
            out[*history] = true;
        }
    }
    out
}

fn history_links<S: std::hash::BuildHasher>(
    bindings: &[DesignBodyBinding],
    prefix: &str,
    names: &[&str],
    entries: &[Entry<'_>],
    parts: &HashMap<(&str, u64), u64, S>,
) -> Vec<BTreeSet<usize>> {
    let mut items = FastMap::<_, BTreeSet<usize>>::default();
    for entry in entries {
        let mut parts = entry.kind.parts().map(|part| part.history).peekable();
        let deleted = entry.deleted_in.filter(|_| parts.peek().is_none());
        items
            .entry((entry.stream, entry.record))
            .or_default()
            .extend(parts.chain(deleted));
    }
    let mut links = vec![BTreeSet::new(); names.len()];
    let mut link = |left: usize, right: usize| {
        if left != right {
            links[left].insert(right);
            links[right].insert(left);
        }
    };
    let mut entities = BTreeMap::new();
    for binding in bindings {
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(binding.id()) else {
            continue;
        };
        if document_prefix(stream) != prefix {
            continue;
        }
        let Some(history) = names.iter().position(|name| *name == binding.blob_name()) else {
            continue;
        };
        let first = *entities
            .entry((stream, binding.entity_suffix))
            .or_insert(history);
        link(first, history);
        for &consumer in &binding.consumers {
            let changed = items
                .get(&(stream, consumer))
                .or_else(|| items.get(&(stream, *parts.get(&(stream, consumer))?)));
            for &found in changed.into_iter().flatten() {
                link(found, history);
            }
        }
    }
    links
}

fn history_owners(
    held: &[BTreeSet<BodyId>],
    current_owners: &BTreeMap<BodyId, ProductDefinitionId>,
) -> Vec<Option<ProductDefinitionId>> {
    held.iter()
        .map(|bodies| {
            let mut found = bodies
                .iter()
                .filter_map(|body| current_owners.get(body))
                .collect::<BTreeSet<_>>()
                .into_iter();
            let owner = found.next();
            owner.filter(|_| found.next().is_none()).cloned()
        })
        .collect()
}

impl Consumed {
    fn pair(&mut self, key: u64, id: String, ordinal: bool) {
        self.ordinal_keys |= ordinal;
        self.pairs.entry(key).or_default().insert(id);
    }

    fn own(
        &mut self,
        pairs: &BTreeMap<u64, HistoryPairOwner>,
        defined: &BTreeSet<&ProductDefinitionId>,
        history: Option<&ProductDefinitionId>,
        current_owners: &BTreeMap<BodyId, ProductDefinitionId>,
    ) {
        for key in self.placed.keys() {
            let pair = pairs.get(key);
            let mut found = pair
                .into_iter()
                .flat_map(|pair| &pair.peers)
                .filter_map(|body| current_owners.get(body))
                .collect::<BTreeSet<_>>()
                .into_iter();
            let owner = match pair
                .and_then(|pair| pair.container_owner.as_ref())
                .filter(|definition| defined.contains(definition))
            {
                Some(owner) => Some((owner, Rule::Container)),
                None => match (found.next(), found.next()) {
                    (Some(owner), None) => Some((owner, Rule::Cluster)),
                    (Some(_), Some(_)) => None,
                    (None, _) => pair
                        .and_then(|pair| pair.definition.as_ref())
                        .filter(|definition| defined.contains(definition))
                        .map(|definition| (definition, Rule::Cluster))
                        .or(history.map(|owner| (owner, Rule::Assumed))),
                },
            };
            match owner {
                Some((owner, rule)) => {
                    self.owners.insert(*key, (owner.clone(), rule));
                }
                None => {
                    self.unowned.insert(*key);
                }
            }
        }
        let unowned = &self.unowned;
        self.placed.retain(|key, _| !unowned.contains(key));
    }

    fn leaving(&self, position: usize) -> BTreeSet<u64> {
        self.nodes
            .iter()
            .filter(|(consumer, key, _)| {
                *consumer == position && self.placed.get(key) == Some(&Some(position))
            })
            .map(|(_, _, node)| *node)
            .collect()
    }

    fn keys(&self) -> BTreeSet<u64> {
        self.placed.keys().chain(&self.unowned).copied().collect()
    }

    fn unconsumed(&self) -> BTreeSet<u64> {
        self.placed
            .iter()
            .filter(|(_, consumer)| consumer.is_none())
            .map(|(key, _)| *key)
            .collect()
    }
}

fn wants(
    entries: &[Entry<'_>],
    planned: &[Planned],
    consumed: &[Consumed],
) -> Result<PlannedWants, CodecError> {
    let timelines = consumed
        .iter()
        .enumerate()
        .map(|(idx, consumed)| {
            let id = u32::try_from(idx).map_err(|_| {
                CodecError::malformed("F3D history count exceeds supported timeline range")
            })?;
            ConsumedTimeline::try_new(id, &consumed.placed)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut cursors = timelines
        .iter()
        .map(ConsumedTimeline::cursor_descending)
        .collect::<Vec<_>>();
    let rows = planned
        .iter()
        .map(|planned| {
            let position = entries[planned.entry].position;
            planned
                .targets
                .iter()
                .zip(&mut cursors)
                .map(|(target, cursor)| {
                    target.map(|state| RankedWant::new(state, cursor.rank_at(position)))
                })
                .collect()
        })
        .collect();
    Ok(PlannedWants { timelines, rows })
}

fn scope_features_loss<'a>(
    definition: &ProductDefinitionId,
    code: F3dLossCode,
    features: impl Iterator<Item = &'a str>,
    prefix: &str,
    suffix: &str,
) -> Option<LossNote> {
    let features = features.collect::<BTreeSet<_>>();
    (!features.is_empty()).then(|| {
        code.note(format!(
            "scope {definition}: {prefix}{}{suffix}",
            join(features)
        ))
    })
}

fn unstated(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    planned: &[Planned],
) -> Option<LossNote> {
    scope_features_loss(
        definition,
        F3dLossCode::HistoryStateUnread,
        entries
            .iter()
            .enumerate()
            .filter(|(index, entry)| {
                entry.unstated() && !planned.iter().any(|planned| planned.entry == *index)
            })
            .map(|(_, entry)| entry.feature.as_str()),
        "the states after features ",
        " are not stated: they store no history state, and the members and poses after them are not read.",
    )
}

fn emitted_planned(planned: &[Planned], entries: &[Entry<'_>], out: &[Evaluation]) -> usize {
    let emitted: FastSet<&FeatureId> = out
        .iter()
        .filter_map(|evaluation| evaluation.of.state()?.feature())
        .collect();
    planned
        .iter()
        .take_while(|item| emitted.contains(entries[item.entry].feature))
        .count()
}

fn holding(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    emitted: &[Planned],
    proof: &unchanged::Proof<'_, '_>,
) -> Option<LossNote> {
    scope_features_loss(
        definition,
        F3dLossCode::HistoryStateHeld,
        emitted
            .iter()
            .filter(|planned| entries[planned.entry].moves == Moves::Holds)
            .filter(|planned| !proof.is_unchanged_at(planned.entry))
            .map(|planned| entries[planned.entry].feature.as_str()),
        "features ",
        " store no history state: the state after each is taken to be the state that each history holds at it, as such an item changes no history.",
    )
}

fn removals_unread(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    emitted: &[Planned],
) -> Option<LossNote> {
    if emitted.is_empty() {
        return None;
    }
    scope_features_loss(
        definition,
        F3dLossCode::HistoryStatePosesAssumed,
        entries
            .iter()
            .filter(|entry| entry.role == Role::Removal && !entry.stateless)
            .map(|entry| entry.feature.as_str()),
        "features ",
        " each remove an occurrence of a component: every state takes the current occurrence membership, so no state shows the item at which a removed occurrence leaves.",
    )
}

fn unresolved(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    histories: &[History<'_>],
) -> Vec<LossNote> {
    entries
        .iter()
        .filter(|entry| !entry.stateless && !entry.current)
        .filter_map(|entry| {
            let reason = match &entry.kind {
                Kind::Unresolved(reason) => reason.clone(),
                Kind::Tailless => entry.open.as_ref().map_or_else(
                    || "its scope tail is not read".to_owned(),
                    |open| format!("no state of a component that it makes is placed: {open}"),
                ),
                Kind::Ambiguous {
                    state, contested, ..
                } => format!(
                    "{} ASM histories store state {state}, {}, and the timeline does not establish a unique history with a consistent state sequence",
                    storing(histories, *state),
                    contested.map_or_else(
                        || "its parameter scope binds none of them".to_owned(),
                        |contested| contested_binding(histories, contested, *state)
                    )
                ),
                Kind::Owned {
                    open: Some(reason), ..
                } => {
                    return Some(F3dLossCode::HistoryStateUnread.note(format!(
                        "scope {definition}: the state after feature {} is not stated for every component that it makes: {reason}. The item takes no state of such a component. The history of the component follows the other items that store its states: it stops where these contradict each other, and it stays at its last state where there are none.",
                        entry.feature
                    )));
                }
                Kind::Bound { .. } | Kind::Owned { open: None, .. } | Kind::NoState => {
                    return None;
                }
            };
            Some(F3dLossCode::HistoryStateUnread.note(format!(
                "scope {definition}: the state after feature {} is not stated: {reason}. The item is taken to commit no history state, and the states of the other items are their own stored states.",
                entry.feature
            )))
        })
        .collect()
}

fn unplaced_links(definition: &ProductDefinitionId, entries: &[Entry<'_>]) -> Vec<LossNote> {
    entries
        .iter()
        .filter(|entry| entry.kind != Kind::Tailless)
        .filter_map(|entry| {
            let reason = entry.open.as_ref()?;
            Some(F3dLossCode::HistoryStateUnread.note(format!(
                "scope {definition}: the states of the scopes that the document links to feature {} are not all stated: {reason}. No timeline item takes such a state. The history that stores it follows the items that store its other states, and it stays at its last state where there are none.",
                entry.feature
            )))
        })
        .collect()
}

fn placed(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    histories: &[History<'_>],
    inferred: &[(usize, String)],
) -> Vec<LossNote> {
    inferred
        .iter()
        .filter_map(|(index, why)| {
            let entry = &entries[*index];
            let Kind::Bound {
                history, state, ..
            } = entry.kind
            else {
                return None;
            };
            Some(F3dLossCode::HistoryStateInferred.note(format!(
                "scope {definition}: the state after feature {} is taken to be state {state} of {}: {why}.",
                entry.feature, histories[history].blob.stream
            )))
        })
        .collect()
}

/// The features of `gaps`, and those of the items `placed`, each an index into
/// `entries`: the walk infers the state after each.
fn inferred_features(
    entries: &[Entry<'_>],
    gaps: &[Stop],
    placed: &[(usize, String)],
) -> BTreeSet<FeatureId> {
    gaps.iter()
        .flat_map(|gap| gap.features.iter().cloned())
        .chain(
            placed
                .iter()
                .map(|(index, _)| entries[*index].feature.clone()),
        )
        .collect()
}

/// The evaluated items of a scope and its items that move, create, or re-own
/// occurrences, each with its timeline position. An item that only creates the
/// occurrences it places is none of them.
#[derive(Debug)]
pub(crate) struct PoseGap {
    definition: ProductDefinitionId,
    movers: Vec<(usize, FeatureId)>,
    evaluated: Vec<(usize, FeatureId)>,
}

impl PoseGap {
    fn new(definition: &ProductDefinitionId, entries: &[Entry<'_>], emitted: &[Planned]) -> Self {
        let item = |entry: &Entry<'_>| (entry.position, entry.feature.clone());
        Self {
            definition: definition.clone(),
            movers: entries
                .iter()
                .filter(|entry| {
                    matches!(entry.moves, Moves::Yes | Moves::Holds)
                        && !entry.stateless
                        && !entry.creates
                        && entry.role != Role::Uncomputed
                })
                .map(item)
                .collect(),
            evaluated: emitted
                .iter()
                .map(|planned| item(&entries[planned.entry]))
                .collect(),
        }
    }

    /// The loss of the evaluations that lie before an item whose change
    /// `reads` does not hold for, if any: they take the current membership,
    /// and the current pose of each occurrence that no table states.
    pub(super) fn loss(&self, reads: impl Fn(&FeatureId) -> bool) -> Option<LossNote> {
        let movers = self
            .movers
            .iter()
            .filter(|(_, feature)| !reads(feature))
            .collect::<Vec<_>>();
        let last = movers.iter().map(|(position, _)| *position).max()?;
        let before = self
            .evaluated
            .iter()
            .filter(|(position, _)| *position < last)
            .collect::<Vec<_>>();
        let first = before.iter().map(|(position, _)| *position).min()?;
        let features = before
            .iter()
            .map(|(_, feature)| feature.as_str())
            .collect::<BTreeSet<_>>();
        let after = movers
            .iter()
            .filter(|(position, _)| *position > first)
            .map(|(_, feature)| feature.as_str())
            .collect::<BTreeSet<_>>();
        Some(F3dLossCode::HistoryStatePosesAssumed.note(format!(
            "scope {}: the states after features {} take the current membership, and the current pose of each occurrence whose earlier poses no operation table states: features {} after them move, create, or re-own occurrences, and the decoder does not read all that they change.",
            self.definition,
            join(features),
            join(after)
        )))
    }

    /// The loss of the evaluations that [`Self::loss`] with `reads` does not
    /// name and that take the current pose of an occurrence whose operation
    /// table is not used. The occurrence exists from the position `from` on, and
    /// `of` names it with the reason. The states after the items `current` are
    /// the current state, which holds that pose.
    pub(super) fn unproven(
        &self,
        (from, of): (usize, &str),
        current: &BTreeSet<&FeatureId>,
        reads: impl Fn(&FeatureId) -> bool,
    ) -> Option<LossNote> {
        let from = self
            .movers
            .iter()
            .filter(|(_, feature)| !reads(feature))
            .map(|(position, _)| *position)
            .fold(from, usize::max);
        let features = self
            .evaluated
            .iter()
            .filter(|(position, feature)| *position >= from && !current.contains(feature))
            .map(|(_, feature)| feature.as_str())
            .collect::<BTreeSet<_>>();
        (!features.is_empty()).then(|| {
            F3dLossCode::HistoryStatePosesAssumed.note(format!(
                "scope {}: the states after features {} take the current pose of each occurrence {of}.",
                self.definition,
                join(features)
            ))
        })
    }
}

fn open_after(entries: &[Entry<'_>], last: usize) -> bool {
    entries[last + 1..].iter().any(|entry| {
        entry.open.is_some()
            || !entry.stateless && (entry.kind == Kind::NoState || entry.kind.unplaced())
    })
}

fn assumed_tails(entries: &[Entry<'_>], heads: &[Option<i64>]) -> Vec<Option<usize>> {
    let mut last = vec![None::<(usize, i64)>; heads.len()];
    for (index, entry) in entries.iter().enumerate() {
        for part in entry.kind.parts() {
            last[part.history] = Some((index, part.state));
        }
    }
    last.into_iter()
        .zip(heads)
        .map(|(last, head)| {
            let (index, state) = last?;
            (head.is_some_and(|head| head > state) && !open_after(entries, index)).then_some(index)
        })
        .collect()
}

fn tails_assumed(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    histories: &[History<'_>],
    held: impl Fn(usize) -> bool,
    mut same: impl FnMut(usize, i64) -> Result<bool, CodecError>,
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = Vec::new();
    for (index, (history, last)) in histories
        .iter()
        .zip(last_items(entries, histories))
        .enumerate()
    {
        let Some((state, feature)) = last else {
            continue;
        };
        let later = history
            .states
            .range((std::ops::Bound::Excluded(state), std::ops::Bound::Unbounded))
            .map(|(later, _)| stored_states::stored_id(*later).to_string())
            .collect::<Vec<_>>();
        if later.is_empty() {
            continue;
        }
        let open = entries
            .iter()
            .position(|entry| entry.feature == feature)
            .is_none_or(|last| open_after(entries, last));
        if !open && held(index) || same(index, state)? {
            continue;
        }
        losses.push(F3dLossCode::HistoryStateTailAssumed.note(format!(
            "scope {definition}: no timeline position joins the states {} of {}, which it stores after state {state} of feature {feature}. They are the states of scopes that the timeline does not list, or of items whose scope tail is not read; the current state is taken to hold their change.",
            later.join(", "),
            history.blob.stream
        )));
    }
    Ok(losses)
}

struct Start {
    entry: usize,
    history: usize,
    state: i64,
}

fn body_starts(
    entries: &[Entry<'_>],
    histories: &[History<'_>],
    body_states: &BTreeSet<String>,
) -> Vec<Start> {
    let mut begun = BTreeSet::new();
    let mut starts = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        for Part {
            history,
            state: after,
            previous,
        } in entry.kind.parts()
        {
            if !begun.insert(history) {
                continue;
            }
            let held = previous.filter(|state| {
                *state != after
                    && histories[history]
                        .states
                        .get(state)
                        .is_some_and(|id| body_states.contains(id))
            });
            starts.extend(held.map(|state| Start {
                entry: index,
                history,
                state,
            }));
        }
    }
    starts
}

fn unstated_starts(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    histories: &[History<'_>],
    starts: &[Start],
) -> Vec<LossNote> {
    starts
        .iter()
        .map(|start| {
            F3dLossCode::HistoryStateUnread.note(format!(
                "scope {definition}: the state before feature {} is not stated: state {} of {} holds a body, and no earlier timeline item has a state of that history.",
                entries[start.entry].feature,
                start.state,
                histories[start.history].blob.stream
            ))
        })
        .collect()
}

struct EarlierStates<'a> {
    features: BTreeSet<&'a str>,
    bodies: BTreeSet<&'a str>,
}

fn earlier_states_with<'a>(
    entries: &'a [Entry<'_>],
    others: &[usize],
    start: &Start,
    space: &str,
    emitted: &[Planned],
    current: &'a BTreeSet<BodyId>,
    visit: impl FnOnce(
        &mut dyn FnMut(&'a Evaluated, &BTreeSet<&'a BodyId>),
        &mut BTreeSet<&'a BodyId>,
        &dyn Fn(&&BodyId) -> bool,
    ),
) -> Option<EarlierStates<'a>> {
    let position = entries[start.entry].position;
    let before = entries[..start.entry].iter().rposition(|entry| {
        entry.state_of == StateOf::Item && !entry.stateless && entry.position < position
    })?;
    let nearest = &entries[before];
    if others
        .iter()
        .any(|other| nearest.position < *other && *other < position)
        || !emitted.iter().any(|planned| {
            planned.entry == before && planned.targets[start.history] == Some(start.state)
        })
    {
        return None;
    }
    let earlier = entries[..start.entry]
        .iter()
        .filter(|entry| entry.position < position)
        .map(|entry| entry.feature)
        .collect::<HashSet<_>>();
    let counted = |body: &&BodyId| {
        body.as_str().starts_with(space) && !cadmpeg_asm::brep::emit::is_saved_free_edge_body(body)
    };
    let mut held = current.iter().filter(counted).collect::<BTreeSet<_>>();
    let mut states = EarlierStates {
        features: BTreeSet::new(),
        bodies: BTreeSet::new(),
    };
    let mut stated = false;
    let mut observe = |of: &'a Evaluated, held: &BTreeSet<&'a BodyId>| {
        let Some(feature) = of.state().and_then(Position::feature) else {
            return;
        };
        if earlier.contains(feature) {
            stated |= feature == nearest.feature;
            if !held.is_empty() {
                states.features.insert(feature.as_str());
                states.bodies.extend(held.iter().map(|body| body.as_str()));
            }
        }
    };
    visit(&mut observe, &mut held, &counted);
    stated.then_some(states)
}

fn earlier_states_deferred<'a>(
    entries: &'a [Entry<'_>],
    others: &[usize],
    start: &Start,
    space: &str,
    emitted: &[Planned],
    (current, items, arena, global): (
        &'a BTreeSet<BodyId>,
        &'a [DeferredItem],
        &'a WalkArena,
        &'a Topology,
    ),
) -> Option<EarlierStates<'a>> {
    earlier_states_with(
        entries,
        others,
        start,
        space,
        emitted,
        current,
        |observe, held, counted| {
            for item in items {
                match item {
                    DeferredItem::Stepped(step) => {
                        for &change_ref in &step.delta.changes {
                            if let Some(delta) = arena.delta_ref(change_ref) {
                                for removed in &delta.removed {
                                    if let RecordRef::Body(body) = removed {
                                        held.remove(body);
                                    }
                                }
                            }
                        }
                        for &change_ref in &step.delta.changes {
                            if let Some(delta) = arena.delta_ref(change_ref) {
                                let inserted = delta
                                    .records
                                    .bodies
                                    .iter()
                                    .map(|edit| &edit.resolve(&global.bodies).id);
                                held.extend(inserted.filter(counted));
                            }
                        }
                        observe(&step.first.of, held);
                        for header in &step.rest {
                            observe(&header.of, held);
                        }
                    }
                    DeferredItem::Empty(header) => observe(&header.of, held),
                }
            }
        },
    )
}

fn emitted_planned_deferred(
    planned: &[Planned],
    entries: &[Entry<'_>],
    items: &[DeferredItem],
) -> usize {
    let mut emitted = FastSet::<&FeatureId>::default();
    for item in items {
        match item {
            DeferredItem::Stepped(step) => {
                let steps = std::iter::once(&step.first).chain(&step.rest);
                emitted.extend(steps.filter_map(|header| header.of.state()?.feature()));
            }
            DeferredItem::Empty(header) => {
                emitted.extend(header.of.state().and_then(Position::feature));
            }
        }
    }
    planned
        .iter()
        .take_while(|item| emitted.contains(entries[item.entry].feature))
        .count()
}

fn held_start(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    histories: &[History<'_>],
    start: &Start,
    states: EarlierStates<'_>,
) -> Option<LossNote> {
    (!states.bodies.is_empty()).then(|| {
        F3dLossCode::HistoryStateInferred.note(format!(
            "scope {definition}: the states after features {} are inferred: they hold the bodies {} of {} after state {}, the state before feature {}, and no timeline item is known to make them.",
            join(states.features),
            join(states.bodies),
            histories[start.history].blob.stream,
            start.state,
            entries[start.entry].feature
        ))
    })
}

fn stop_note(
    definition: &ProductDefinitionId,
    stop: &Stop,
    code: F3dLossCode,
    outcome: &str,
) -> Option<LossNote> {
    let mut features = stop
        .features
        .iter()
        .map(FeatureId::as_str)
        .collect::<Vec<_>>();
    features.sort_unstable();
    features.dedup();
    (!features.is_empty()).then(|| {
        code.note(format!(
            "scope {definition}: the states after features {} are {outcome}: {}.",
            features.join(", "),
            stop.reason
        ))
    })
}

fn bridged(definition: &ProductDefinitionId, gap: &Stop) -> Option<LossNote> {
    stop_note(
        definition,
        gap,
        F3dLossCode::HistoryStateInferred,
        "inferred",
    )
}

fn stopped(definition: &ProductDefinitionId, stop: &Stop) -> Option<LossNote> {
    stop_note(
        definition,
        stop,
        F3dLossCode::HistoryStateUnread,
        "not stated",
    )
}

fn omitted_stop(
    definition: &ProductDefinitionId,
    stream: &str,
    bodies: &BTreeSet<BodyId>,
    reason: &str,
) -> LossNote {
    let omitted = if bodies.is_empty() {
        format!("the states of {stream}, whose head names no body")
    } else {
        format!(
            "the bodies {} of the head of {stream}",
            join(bodies.iter().map(BodyId::as_str))
        )
    };
    F3dLossCode::HistoryStateBodyOmitted.note(format!(
        "scope {definition}: the states after its timeline items omit {omitted}: {reason}."
    ))
}

fn omitted(
    definition: &ProductDefinitionId,
    stream: &str,
    consumed: &Consumed,
    read: &Read,
    owner: Option<&ProductDefinitionId>,
) -> Vec<LossNote> {
    let unowned = consumed
        .unowned
        .iter()
        .filter_map(|key| read.head_consumed.get(key))
        .collect::<BTreeSet<_>>();
    let mut out = Vec::new();
    let mut omit = |bodies: BTreeSet<&BodyId>, reason: &str| {
        if !bodies.is_empty() {
            out.push(F3dLossCode::HistoryStateBodyOmitted.note(format!(
                "scope {definition}: the states after its timeline items omit the bodies {} of the head of {stream}: {reason}.",
                join(bodies.into_iter().map(BodyId::as_str))
            )));
        }
    };
    omit(unowned, "the owner of their body-map pairs is not known");
    let unnamed = match (owner, &read.head_unread) {
        (None, _) => Some("the current bodies of that history have no one owner".to_owned()),
        (Some(_), Some(reason)) => Some(format!("the head state with them is not read ({reason})")),
        (Some(_), None) => None,
    };
    if let Some(reason) = unnamed {
        let named = "no body-map pair of the current model or of a consuming scope names them";
        let key_lost = read.head_key_lost.iter().filter(|_| owner.is_none());
        omit(
            read.head_unnamed.iter().chain(key_lost).collect(),
            &format!("{named}, and {reason}"),
        );
    }
    let unselected = consumed
        .keys()
        .into_iter()
        .filter(|key| !read.head_consumed.contains_key(key))
        .flat_map(|key| consumed.pairs.get(&key).into_iter().flatten())
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    if !unselected.is_empty() {
        out.push(F3dLossCode::HistoryStateBodyOmitted.note(format!(
            "scope {definition}: the states after its timeline items join no body to the body-map pairs {} of {stream}: their keys select no body of its head.",
            join(unselected)
        )));
    }
    if !read.head_working.is_empty() {
        out.push(F3dLossCode::HistoryKernelWorkingBodyOmitted.note(format!(
            "bodies {} in the head of {stream} (scope {definition}) are read as working bodies of the modeling kernel, which are no bodies of the design, and are left out of the states: each stores a null body key, and no body-map pair names it.",
            join(read.head_working.iter().map(BodyId::as_str))
        )));
    }
    out
}

fn unheld(
    definition: &ProductDefinitionId,
    stream: &str,
    consumed: &Consumed,
    read: &Read,
    owner: Option<&ProductDefinitionId>,
    held: &FastSet<&BodyId>,
) -> Option<LossNote> {
    let unnamed = read
        .head_unnamed
        .iter()
        .filter(|_| owner.is_some() && read.head_unread.is_none());
    let key_lost = read.head_key_lost.iter().filter(|_| owner.is_some());
    let bodies = consumed
        .placed
        .iter()
        .filter(|(_, consumer)| consumer.is_none())
        .filter_map(|(key, _)| read.head_consumed.get(key))
        .chain(unnamed)
        .chain(key_lost);
    omitted_from_head(
        (definition, stream),
        bodies,
        held,
        "the current geometry omits them, no timeline item consumes them, and no stated state holds them",
    )
}

fn ended_unheld(
    definition: &ProductDefinitionId,
    stream: &str,
    consumed: &Consumed,
    creating: &BTreeSet<usize>,
    read: &Read,
    held: &FastSet<&BodyId>,
) -> Option<LossNote> {
    let bodies = consumed
        .placed
        .iter()
        .filter(|(_, consumer)| consumer.is_some_and(|consumer| creating.contains(&consumer)))
        .filter_map(|(key, _)| read.head_consumed.get(key));
    omitted_from_head(
        (definition, stream),
        bodies,
        held,
        "a component that a timeline item creates consumes them at that item, and no stated state holds them",
    )
}

fn omitted_from_head<'b>(
    (definition, stream): (&ProductDefinitionId, &str),
    bodies: impl Iterator<Item = &'b BodyId>,
    held: &FastSet<&BodyId>,
    reason: &str,
) -> Option<LossNote> {
    let bodies = bodies
        .filter(|body| !held.contains(body))
        .collect::<BTreeSet<_>>();
    (!bodies.is_empty()).then(|| {
        F3dLossCode::HistoryStateBodyOmitted.note(format!(
            "scope {definition}: the states after its timeline items omit the bodies {} of the head of {stream}: {reason}.",
            join(bodies.into_iter().map(BodyId::as_str))
        ))
    })
}

fn unresolved_consumers(
    definition: &ProductDefinitionId,
    stream: &str,
    consumed: &Consumed,
    read: &Read,
    held: &FastSet<&BodyId>,
) -> Vec<LossNote> {
    let mut kept = BTreeMap::<_, BTreeSet<&BodyId>>::new();
    for (key, scopes) in &consumed.scopes {
        if consumed.placed.get(key) != Some(&None) {
            continue;
        }
        if let Some(body) = read
            .head_consumed
            .get(key)
            .filter(|body| held.contains(body))
        {
            kept.entry(scopes).or_default().insert(body);
        }
    }
    kept.into_iter()
        .map(|(scopes, bodies)| {
            let scopes = scopes
                .iter()
                .map(|(design, record)| format!("record {record} of {design}"))
                .collect::<Vec<_>>();
            F3dLossCode::HistoryStateBodyConsumerUnresolved.note(format!(
                "scope {definition}: the states after its timeline items keep the bodies {} whose removal has no one known timeline item: the head of {stream} holds them, and the consuming scopes {} select them.",
                join(bodies.into_iter().map(BodyId::as_str)),
                join(scopes.iter().map(String::as_str))
            ))
        })
        .collect()
}

fn stated_bodies(evaluations: &[Evaluation]) -> FastSet<&BodyId> {
    #[cfg(test)]
    STATED_BODIES_BUILDS.with(|c| c.set(c.get() + 1));

    evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .flat_map(|content| &content.delta.records.bodies)
        .map(|body| &body.id)
        .collect()
}

type Marks = BTreeMap<(usize, Rule, ProductDefinitionId), BTreeSet<BodyId>>;

fn marked(
    definition: &ProductDefinitionId,
    histories: &[History<'_>],
    marks: &Marks,
) -> Vec<LossNote> {
    marks
        .iter()
        .filter_map(|((history, rule, owner), bodies)| {
            let stream = histories[*history].blob.stream;
            let bodies = join(bodies.iter().map(BodyId::as_str));
            match rule {
                Rule::Container => None,
                Rule::Cluster => Some(F3dLossCode::ComponentBodyOwnerFallback.note(format!(
                    "scope {definition}: the states after its timeline items give the consumed bodies {bodies} of {stream} the owner {owner} that their entity cluster places them in, because their body-map pairs state no Body-container component owner."
                ))),
                Rule::Assumed => Some(F3dLossCode::HistoryStateOwnerAssumed.note(format!(
                    "scope {definition}: the states after its timeline items give the bodies {bodies} of {stream} the owner {owner} of the current bodies of that history; the file states no owner for them."
                ))),
            }
        })
        .collect()
}

fn held<'b>(
    bodies: &'b BTreeSet<BodyId>,
    spaces: &[&str],
) -> (Vec<BTreeSet<BodyId>>, BTreeSet<&'b str>) {
    let mut held = vec![BTreeSet::new(); spaces.len()];
    let mut inherited = BTreeSet::new();
    for body in bodies {
        match spaces
            .iter()
            .position(|space| body.as_str().starts_with(space))
        {
            Some(at) => {
                held[at].insert(body.clone());
            }
            None => {
                inherited.insert(body.as_str());
            }
        }
    }
    (held, inherited)
}

fn inherited_bodies(definition: &ProductDefinitionId, inherited: &BTreeSet<&str>) -> Vec<LossNote> {
    let (members, own): (Vec<&str>, Vec<&str>) = inherited
        .iter()
        .partition(|body| !document_prefix(body).is_empty());
    let mut out = Vec::new();
    if !members.is_empty() {
        out.push(F3dLossCode::HistoryStateMemberBodyInherited.note(format!(
            "scope {definition}: the states after its timeline items hold the current bodies {} as the current geometry does, also before the item that places them: they lie in other documents of the archive.",
            join(members)
        )));
    }
    if !own.is_empty() {
        out.push(F3dLossCode::HistoryStateBodyInherited.note(format!(
            "scope {definition}: the states after its timeline items hold the current bodies {} as the current geometry does, also before the item that makes them: they lie in no model blob with a history, and no timeline item is joined to them.",
            join(own)
        )));
    }
    out
}

fn join<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    items.into_iter().collect::<Vec<_>>().join(", ")
}

enum BlobSource<'s> {
    Bytes(&'s [u8]),
    Owned(std::sync::Arc<[u8]>),
    Deferred(&'s crate::container::BrepSource<'s>),
}

struct HistoryBlob<'s> {
    stream: &'s str,
    width: cadmpeg_asm::kernel_header::RefWidth,
    namespace: Option<&'s str>,
    history_boundary: usize,
    source: BlobSource<'s>,
}

impl HistoryBlob<'_> {
    fn len(&self) -> usize {
        match &self.source {
            BlobSource::Bytes(bytes) => bytes.len(),
            BlobSource::Owned(bytes) => bytes.len(),
            BlobSource::Deferred(source) => source.len(),
        }
    }

    fn with_blob<R>(
        &self,
        f: impl FnOnce(&Blob<'_>) -> Result<R, CodecError>,
    ) -> Result<R, CodecError> {
        match &self.source {
            BlobSource::Bytes(bytes) => f(&Blob {
                bytes,
                stream: self.stream,
                width: self.width,
                namespace: self.namespace,
                history_boundary: self.history_boundary,
            }),
            BlobSource::Owned(bytes) => f(&Blob {
                bytes,
                stream: self.stream,
                width: self.width,
                namespace: self.namespace,
                history_boundary: self.history_boundary,
            }),
            BlobSource::Deferred(source) => source.with_bytes(|bytes| {
                f(&Blob {
                    bytes,
                    stream: self.stream,
                    width: self.width,
                    namespace: self.namespace,
                    history_boundary: self.history_boundary,
                })
            }),
        }
    }
}

struct History<'s> {
    blob: HistoryBlob<'s>,
    name: &'s str,
    space: String,
    states: BTreeMap<i64, String>,
}

struct Chain<'c, 'e> {
    entries: &'c [Entry<'e>],
    planned: &'c [Planned],
    wants: &'c [Vec<Option<RankedWant>>],
    histories: &'c [History<'c>],
    heads: &'c [Option<i64>],

    held: &'c [BTreeSet<BodyId>],
    owners: &'c [Option<ProductDefinitionId>],
    consumed: &'c [Consumed],
    current: &'c ScopeCurrentView<'c>,
}

impl Chain<'_, '_> {
    fn stop(&self, index: usize, reason: String) -> Stop {
        Stop {
            reason,
            features: self.planned[index..]
                .iter()
                .map(|planned| self.entries[planned.entry].feature.clone())
                .collect(),
        }
    }
}

struct Walk {
    read: Read,
    steps: Steps,
}

struct Reader<'r, 'c> {
    workers: usize,
    projected_ends: usize,
    ctx: &'r DecodeContext<'c>,
    ir: &'r CadIr,
    fidelity: &'r SourceFidelity,
    scope: &'r Scope,
    tails: &'r Tails<'r>,
    pose_gap: &'r mut Option<PoseGap>,
    owned: &'r owned::Items<'r>,
    unread: &'r mut BTreeMap<usize, String>,
    pairs: &'r HashMap<String, HistoryPairOwner>,
    bindings: &'r [DesignBodyBinding],
    body_states: &'r BTreeSet<String>,
    evidence: unchanged::Evidence<'r>,
    shared_ids: &'r SharedDocumentIds,
    digests: DigestCache,
    losses: &'r mut Vec<LossNote>,
    head_consumed: &'r mut BTreeMap<(String, u64), BodyId>,
    /// The bodies of the kernel that the states omit.
    head_working: &'r mut BTreeSet<BodyId>,
    /// The features whose state after them the walk infers.
    inferred: &'r mut BTreeSet<FeatureId>,
}

fn contradicted_owned(
    entries: &[Entry<'_>],
    contradicted: &BTreeMap<usize, String>,
) -> BTreeMap<usize, String> {
    entries
        .iter()
        .filter(|entry| matches!(entry.kind, Kind::Owned { .. }))
        .flat_map(|entry| entry.kind.parts())
        .filter_map(|part| Some((part.history, contradicted.get(&part.history)?.clone())))
        .collect()
}

fn unread_owned_with<'a>(
    entries: &[Entry<'_>],
    heads: &[Option<i64>],
    wants: &[Vec<Option<RankedWant>>],
    status: impl Fn(usize) -> Option<Result<Option<Option<&'a str>>, &'a str>>,
) -> BTreeMap<usize, String> {
    let bound = |owned: bool| {
        entries
            .iter()
            .filter(move |entry| matches!(entry.kind, Kind::Owned { .. }) == owned)
            .flat_map(|entry| entry.kind.parts())
            .map(|part| part.history)
            .collect::<BTreeSet<_>>()
    };
    bound(true)
        .difference(&bound(false))
        .filter_map(|&at| {
            let reason = match status(at)? {
                Err(_)
                    if last_items(entries, heads)[at].map(|(state, _)| state) == heads[at]
                        && wants
                            .iter()
                            .all(|wants| wants[at].map(|want| want.state) == heads[at]) =>
                {
                    return None;
                }
                Err(reason) => reason.to_owned(),
                Ok(stop) => stop?
                    .unwrap_or("a step of its walk is not taken")
                    .to_owned(),
            };
            Some((at, reason))
        })
        .collect()
}

#[derive(Clone, Copy)]
enum TargetRef {
    Empty,
    First(WalkId),
    Change(ChangeRef),
}

fn target_meta<'a>(
    arena: &'a WalkArena,
    empty: &'a StoredTargetMeta,
    reference: TargetRef,
) -> &'a StoredTargetMeta {
    match reference {
        TargetRef::Empty => empty,
        TargetRef::First(walk_id) => arena
            .get(walk_id)
            .and_then(|walk| walk.outcome.as_ref().ok())
            .map_or(empty, |steps| &steps.first),
        TargetRef::Change(change_ref) => arena
            .get(change_ref.walk)
            .and_then(|walk| walk.outcome.as_ref().ok())
            .and_then(|steps| steps.changes.get(change_ref.change))
            .and_then(|change| match change {
                StoredChange::Stepped { target, .. } => Some(target),
                StoredChange::Failed(_) => None,
            })
            .unwrap_or(empty),
    }
}

trait WalkBackend {
    type Walks;

    fn read_walks(
        &mut self,
        reader: &Reader<'_, '_>,
        inputs: HistoryInputs<'_, '_>,
        planned_wants: &PlannedWants,
        current: &ScopeCurrentView<'_>,
    ) -> Result<Self::Walks, ReadAbort>;

    fn unread_owned(
        &self,
        walks: &Self::Walks,
        entries: &[Entry<'_>],
        heads: &[Option<i64>],
        wants: &[Vec<Option<RankedWant>>],
    ) -> BTreeMap<usize, String>;

    fn walk_read<'w>(
        &'w self,
        walks: &'w Self::Walks,
        index: usize,
    ) -> Option<&'w stored_states::Read>;

    fn emit(
        &mut self,
        reader: &mut Reader<'_, '_>,
        chain: &Chain<'_, '_>,
        walks: &mut Self::Walks,
        configuration: Option<&ConfigurationId>,
        marks: &mut Marks,
        carried: &mut Vec<UnknownRecord>,
    ) -> Result<(Option<Stop>, Vec<usize>), CodecError>;

    fn after_emit(&mut self, _walks: &Self::Walks, _stopped: bool, _consumed: &[usize]) {}

    fn with_stated_bodies(&self, f: impl FnOnce(&FastSet<&BodyId>));

    fn emitted_planned(&self, planned: &[Planned], entries: &[Entry<'_>]) -> usize;

    fn with_earlier_states(
        &self,
        query: &EarlierStatesQuery<'_>,
        f: impl FnOnce(EarlierStates<'_>),
    );

    fn finish_current_base(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        scope: &Scope,
    ) -> Result<(), CodecError>;
}

struct EagerBackend<'o> {
    out: &'o mut Vec<Evaluation>,
}

impl WalkBackend for EagerBackend<'_> {
    type Walks = Vec<Result<Walk, String>>;

    fn read_walks(
        &mut self,
        reader: &Reader<'_, '_>,
        inputs: HistoryInputs<'_, '_>,
        planned_wants: &PlannedWants,
        current: &ScopeCurrentView<'_>,
    ) -> Result<Self::Walks, ReadAbort> {
        reader
            .reads(
                inputs.histories,
                inputs.held,
                inputs.heads,
                inputs.consumed,
                planned_wants,
                current,
            )
            .map_err(ReadAbort::Codec)
    }

    fn unread_owned(
        &self,
        walks: &Self::Walks,
        entries: &[Entry<'_>],
        heads: &[Option<i64>],
        wants: &[Vec<Option<RankedWant>>],
    ) -> BTreeMap<usize, String> {
        unread_owned_with(entries, heads, wants, |at| {
            Some(match &walks[at] {
                Err(reason) => Err(reason.as_str()),
                Ok(walk) => {
                    Ok(walk
                        .steps
                        .stops_at
                        .map(|stop| match walk.steps.changes.get(stop) {
                            Some(Change::Failed(reason)) => Some(reason.as_str()),
                            _ => None,
                        }))
                }
            })
        })
    }

    fn walk_read<'w>(
        &'w self,
        walks: &'w Self::Walks,
        index: usize,
    ) -> Option<&'w stored_states::Read> {
        walks.get(index)?.as_ref().ok().map(|walk| &walk.read)
    }

    fn emit(
        &mut self,
        reader: &mut Reader<'_, '_>,
        chain: &Chain<'_, '_>,
        walks: &mut Self::Walks,
        configuration: Option<&ConfigurationId>,
        marks: &mut Marks,
        carried: &mut Vec<UnknownRecord>,
    ) -> Result<(Option<Stop>, Vec<usize>), CodecError> {
        let mut backend = EagerEmit::new(walks, chain, self.out);
        let (stop, _) = reader.emit_with(chain, configuration, marks, carried, &mut backend)?;
        Ok((stop, Vec::new()))
    }

    fn with_stated_bodies(&self, f: impl FnOnce(&FastSet<&BodyId>)) {
        let bodies = stated_bodies(self.out);
        f(&bodies);
    }

    fn emitted_planned(&self, planned: &[Planned], entries: &[Entry<'_>]) -> usize {
        emitted_planned(planned, entries, self.out)
    }

    fn with_earlier_states(
        &self,
        query: &EarlierStatesQuery<'_>,
        f: impl FnOnce(EarlierStates<'_>),
    ) {
        let evaluations = &self.out[..];
        if let Some(states) = earlier_states_with(
            query.entries,
            query.others,
            query.start,
            query.space,
            query.emitted,
            query.current,
            |observe, held, counted| {
                for evaluation in evaluations {
                    if let Some(content) = &evaluation.content {
                        for removed in &content.delta.removed {
                            if let RecordRef::Body(body) = removed {
                                held.remove(body);
                            }
                        }
                        let inserted = content.delta.records.bodies.iter().map(|body| &body.id);
                        held.extend(inserted.filter(counted));
                    }
                    observe(&evaluation.of, held);
                }
            },
        ) {
            f(states);
        }
    }

    fn finish_current_base(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        scope: &Scope,
    ) -> Result<(), CodecError> {
        let header = current_base_header(ctx, ir, scope, |target| {
            self.out.iter().any(|evaluation| evaluation.of == *target)
        })?;
        if let Some(header) = header {
            self.out.push(Evaluation {
                configuration: header.configuration,
                content: Some(StateContent {
                    base: header.base,
                    delta: StateDelta::default(),
                }),
                ..Evaluation::new(
                    header.id,
                    header.scope,
                    header.of,
                    EvaluationStatus::Current,
                )
            });
        }
        Ok(())
    }
}

struct DeferredBackend<'o, 'c> {
    arena: &'o mut WalkArena,
    memo: &'o mut HistoryWalkMemo,
    config: &'o mut ReadsConfig<'c>,
    items: &'o mut Vec<DeferredItem>,
    stated_bodies: &'o mut FastSet<BodyId>,
}

impl WalkBackend for DeferredBackend<'_, '_> {
    type Walks = Vec<WalkId>;

    fn read_walks(
        &mut self,
        reader: &Reader<'_, '_>,
        inputs: HistoryInputs<'_, '_>,
        planned_wants: &PlannedWants,
        current: &ScopeCurrentView<'_>,
    ) -> Result<Self::Walks, ReadAbort> {
        reader.reads_into_arena(
            inputs,
            planned_wants,
            current,
            (self.arena, self.memo),
            self.config,
        )
    }

    fn unread_owned(
        &self,
        walks: &Self::Walks,
        entries: &[Entry<'_>],
        heads: &[Option<i64>],
        wants: &[Vec<Option<RankedWant>>],
    ) -> BTreeMap<usize, String> {
        unread_owned_with(entries, heads, wants, |at| {
            Some(match &self.arena.get(walks[at])?.outcome {
                Err(reason) => Err(reason.as_str()),
                Ok(steps) => Ok(steps.stops_at.map(|stop| match steps.changes.get(stop) {
                    Some(StoredChange::Failed(reason)) => Some(reason.as_str()),
                    _ => None,
                })),
            })
        })
    }

    fn walk_read<'w>(
        &'w self,
        walks: &'w Self::Walks,
        index: usize,
    ) -> Option<&'w stored_states::Read> {
        match self.arena.get(*walks.get(index)?)?.outcome.as_ref() {
            Ok(steps) => Some(&steps.read),
            Err(_) => None,
        }
    }

    fn emit(
        &mut self,
        reader: &mut Reader<'_, '_>,
        chain: &Chain<'_, '_>,
        walks: &mut Self::Walks,
        configuration: Option<&ConfigurationId>,
        marks: &mut Marks,
        carried: &mut Vec<UnknownRecord>,
    ) -> Result<(Option<Stop>, Vec<usize>), CodecError> {
        let mut emit = DeferredEmit::new(walks, self.arena, chain, self.items, self.stated_bodies);
        reader.emit_with(chain, configuration, marks, carried, &mut emit)
    }

    fn after_emit(&mut self, walks: &Self::Walks, stopped_emit: bool, consumed_changes: &[usize]) {
        for (at, &walk_id) in walks.iter().enumerate() {
            self.arena.trim_past_stops_at(walk_id);
            let used_here = consumed_changes[at];
            let protected_need = if self.config.pass1_spilled {
                0
            } else {
                self.config
                    .protected_max_changes
                    .and_then(|map| map.get(&walk_id).copied())
                    .unwrap_or(0)
            };
            let min_keep = used_here.max(protected_need);
            if stopped_emit
                && self.arena.get(walk_id).is_some_and(|walk| {
                    walk.outcome
                        .as_ref()
                        .is_ok_and(|steps| steps.changes.len() > min_keep)
                })
            {
                self.memo.remove_walk(walk_id, self.arena);
                self.arena.trim_suffix(walk_id, min_keep);
            }
        }
        #[cfg(test)]
        STATED_BODIES_BUILDS.with(|c| c.set(c.get() + 1));
    }

    fn with_stated_bodies(&self, f: impl FnOnce(&FastSet<&BodyId>)) {
        let refs: FastSet<&BodyId> = self.stated_bodies.iter().collect();
        f(&refs);
    }

    fn emitted_planned(&self, planned: &[Planned], entries: &[Entry<'_>]) -> usize {
        emitted_planned_deferred(planned, entries, self.items)
    }

    fn with_earlier_states(
        &self,
        query: &EarlierStatesQuery<'_>,
        f: impl FnOnce(EarlierStates<'_>),
    ) {
        if let Some(states) = earlier_states_deferred(
            query.entries,
            query.others,
            query.start,
            query.space,
            query.emitted,
            (query.current, &self.items[..], self.arena, query.global),
        ) {
            f(states);
        }
    }

    fn finish_current_base(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        scope: &Scope,
    ) -> Result<(), CodecError> {
        let header = current_base_header(ctx, ir, scope, |target| {
            self.items.iter().any(|item| match item {
                DeferredItem::Stepped(step) => {
                    step.first.of == *target || step.rest.iter().any(|h| h.of == *target)
                }
                DeferredItem::Empty(header) => header.of == *target,
            })
        })?;
        if let Some(header) = header {
            self.items.push(DeferredItem::Empty(header));
        }
        Ok(())
    }
}

struct HeadBodiesContext<'a> {
    prefix: &'a str,
    held: &'a [BTreeSet<BodyId>],
    consumed: &'a [Consumed],
    owners: &'a [Option<ProductDefinitionId>],
    heads: &'a [Option<i64>],
    wants: &'a [Vec<Option<RankedWant>>],
}

impl HeadBodiesContext<'_> {
    fn with<R>(
        &self,
        index: usize,
        f: impl FnOnce(Option<RankedWant>, &stored_states::HeadBodies<'_>, bool, bool) -> R,
    ) -> R {
        let keys = self.consumed[index].keys();
        let unconsumed = self.consumed[index].unconsumed();
        let bodies = stored_states::HeadBodies {
            prefix: self.prefix,
            current: &self.held[index],
            keys: &keys,
            unnamed: self.owners[index].is_some(),
            unconsumed: &unconsumed,
            ordinal_keys: self.consumed[index].ordinal_keys,
            null_keys: self.consumed[index].null_keys,
        };
        let projected = bodies.projected();
        let head = self.heads[index].map(RankedWant::empty);
        let early_skip = !projected
            && !self.consumed[index].unlisted_scope
            && self.wants.iter().all(|wants| wants[index] == head);
        f(head, &bodies, projected, early_skip)
    }
}

impl<'r> Reader<'r, '_> {
    fn read_with<B: WalkBackend>(
        &mut self,
        source: HistorySource<'_>,
        scope_index: &mut Option<Arc<ScopeCurrentIndex>>,
        backend: &mut B,
        carried: &mut Vec<UnknownRecord>,
    ) -> Result<Result<(), String>, ReadAbort> {
        let scope = self.scope;
        let ir = self.ir;
        let configuration = match configuration(ir, &scope.definition) {
            Ok(configuration) => configuration,
            Err(reason) => return Ok(Err(reason.to_owned())),
        };
        let (end, built) = match &scope.at {
            Position::Start(_) => return Ok(Ok(())),
            Position::After(member) => {
                match scope.members.iter().position(|found| found == member) {
                    Some(at) => (at, &scope.members[..=at]),
                    None => {
                        return Ok(Err(
                            "the position of its current state is not read".to_owned()
                        ))
                    }
                }
            }
        };
        let mut histories = match histories(source)? {
            Ok(histories) => histories,
            Err(reason) => return Ok(Err(reason)),
        };
        let prefix = history_prefix(scope.definition.as_str());
        for history in &mut histories {
            for id in history.states.values_mut() {
                if let Some(local) = id.strip_prefix("f3d:") {
                    *id = format!("f3d:{prefix}{local}");
                }
            }
            history.space = format!(
                "f3d:{prefix}{}",
                history.space.strip_prefix("f3d:").unwrap_or(&history.space)
            );
        }
        let current_index = match scope_index {
            Some(existing) => Arc::clone(existing),
            None => {
                let built = Arc::new(ScopeCurrentIndex::build(ir, scope)?);
                *scope_index = Some(Arc::clone(&built));
                built
            }
        };
        let current = current_index.view(ir);
        let spaces = histories
            .iter()
            .map(|history| history.space.as_str())
            .collect::<Vec<_>>();
        let (held, inherited) = held(&scope.bodies, &spaces);
        let mut entries = Vec::new();
        let mut others = Vec::new();
        let items = scope
            .items
            .values()
            .map(|(stream, record)| (stream.as_str(), *record))
            .collect::<FastSet<_>>();
        let linking = linking_items(self.tails, &items);
        let mut placed_by = FastSet::default();
        for (position, member) in built.iter().enumerate() {
            match self.entry(member, position, &histories, configuration)? {
                Some(mut entry) => {
                    entry.creates = creates(self.ir, entry.feature, configuration, &mut placed_by);
                    let linked = linked(self.tails, &entry, &items, &linking, &histories);
                    let left = left_open(self.owned, self.tails, &entry, &items, &linked);
                    entry.open = entry.open.or(left);
                    entries.extend(parts(entry, linked.unwrap_or_default()));
                }
                None if self.stateless(member, configuration) => {}
                None => others.push(position),
            }
        }
        let heads = histories
            .iter()
            .map(|history| history.states.keys().next_back().copied())
            .collect::<Vec<_>>();
        let names = histories
            .iter()
            .map(|history| history.blob.stream)
            .collect::<Vec<_>>();
        contest(&mut entries, &histories);
        let inferred = resolve(&mut entries, &heads, &histories);
        mark_current(&mut entries, &heads, &others, end);
        let owners = history_owners(&held, current.owners());
        let part_items = part_items(self.tails, &items, &linking, &histories);
        let mut consumed = self.consumed(&histories, &owners, &part_items, current.owners());
        mark_removals(
            &mut entries,
            &heads,
            &others,
            &consumed,
            |feature| selected_bodies(ir, feature, configuration),
            |index, state| {
                histories[index]
                    .blob
                    .with_blob(|blob| stored_states::same_records_since(self.ctx, blob, state))
            },
        )?;
        let blobs = histories
            .iter()
            .map(|history| history.name)
            .collect::<Vec<_>>();
        let null_keys = design_null_keys(ir, self.bindings, &prefix, &blobs, &entries);
        for (consumed, null_keys) in consumed.iter_mut().zip(null_keys) {
            consumed.null_keys = null_keys;
        }
        let links = history_links(self.bindings, &prefix, &blobs, &entries, &part_items);
        let (
            Plan {
                planned,
                gaps,
                stop,
            },
            contradicted,
        ) = plan_histories(&entries, &heads, &names, &links);
        let left_out = contradicted_owned(&entries, &contradicted);
        let read_again = left_out
            .keys()
            .any(|history| !self.owned.unread.contains_key(history));
        self.unread.extend(left_out);
        if read_again {
            return Ok(Ok(()));
        }
        self.losses
            .extend(unstated(&scope.definition, &entries, &planned));
        self.losses
            .extend(unresolved(&scope.definition, &entries, &histories));
        self.losses
            .extend(unplaced_links(&scope.definition, &entries));
        self.losses.extend(
            gaps.iter()
                .filter_map(|gap| bridged(&scope.definition, gap))
                .chain(
                    stop.iter()
                        .filter_map(|stop| stopped(&scope.definition, stop)),
                ),
        );
        self.inferred
            .extend(inferred_features(&entries, &gaps, &inferred));
        let starts = body_starts(&entries, &histories, self.body_states);
        let first_start = self.losses.len();
        self.losses.extend(unstated_starts(
            &scope.definition,
            &entries,
            &histories,
            &starts,
        ));
        if planned.is_empty() {
            return Ok(Ok(()));
        }
        self.losses
            .extend(placed(&scope.definition, &entries, &histories, &inferred));
        self.losses
            .extend(inherited_bodies(&scope.definition, &inherited));
        let planned_wants = wants(&entries, &planned, &consumed)?;
        let mut walks = backend.read_walks(
            self,
            HistoryInputs {
                histories: &histories,
                held: &held,
                heads: &heads,
                consumed: &consumed,
            },
            &planned_wants,
            &current,
        )?;
        self.unread
            .extend(backend.unread_owned(&walks, &entries, &heads, &planned_wants.rows));
        let mut seen_head_keys = BTreeSet::new();
        for (index, history) in histories.iter().enumerate() {
            let Some(read) = backend.walk_read(&walks, index) else {
                continue;
            };
            self.head_working.extend(read.head_working.iter().cloned());
            for (&key, body) in &read.head_consumed {
                let entry_key = (history.name.to_owned(), key);
                if seen_head_keys.insert(entry_key.clone()) {
                    self.head_consumed.insert(entry_key, body.clone());
                } else {
                    self.head_consumed.remove(&entry_key);
                }
            }
        }
        let tails = tails_assumed(
            &scope.definition,
            &entries,
            &histories,
            |index| backend.walk_read(&walks, index).is_some(),
            |index, state| {
                histories[index]
                    .blob
                    .with_blob(|blob| stored_states::same_geometry_since(self.ctx, blob, state))
            },
        )?;
        self.losses.extend(tails);
        for (index, ((history, consumed), owner)) in
            histories.iter().zip(&consumed).zip(&owners).enumerate()
        {
            if let Some(read) = backend.walk_read(&walks, index) {
                self.losses.extend(omitted(
                    &scope.definition,
                    history.blob.stream,
                    consumed,
                    read,
                    owner.as_ref(),
                ));
            }
        }
        let chain = Chain {
            entries: &entries,
            planned: &planned,
            wants: &planned_wants.rows,
            histories: &histories,
            heads: &heads,
            held: &held,
            owners: &owners,
            consumed: &consumed,
            current: &current,
        };
        let creating = entries
            .iter()
            .filter(|entry| self.owned.creates(entry.stream, entry.record))
            .map(|entry| entry.position)
            .collect::<BTreeSet<_>>();
        let mut marks = Marks::new();
        let (stop, consumed_changes) =
            backend.emit(self, &chain, &mut walks, configuration, &mut marks, carried)?;
        let stopped_emit = stop.is_some();
        if let Some(stop) = stop {
            self.losses.extend(stopped(&scope.definition, &stop));
        }
        backend.after_emit(&walks, stopped_emit, &consumed_changes);
        backend.with_stated_bodies(|stated_body_refs| {
            for (index, ((history, consumed), owner)) in
                histories.iter().zip(&consumed).zip(&owners).enumerate()
            {
                if let Some(read) = backend.walk_read(&walks, index) {
                    self.losses.extend(unheld(
                        &scope.definition,
                        history.blob.stream,
                        consumed,
                        read,
                        owner.as_ref(),
                        stated_body_refs,
                    ));
                    self.losses.extend(ended_unheld(
                        &scope.definition,
                        history.blob.stream,
                        consumed,
                        &creating,
                        read,
                        stated_body_refs,
                    ));
                    self.losses.extend(unresolved_consumers(
                        &scope.definition,
                        history.blob.stream,
                        consumed,
                        read,
                        stated_body_refs,
                    ));
                }
            }
        });
        self.losses
            .extend(marked(&scope.definition, &histories, &marks));
        let emitted = backend.emitted_planned(&planned, &entries);
        for (&index, reason) in &contradicted {
            if planned[..emitted]
                .iter()
                .all(|item| item.targets[index].is_some())
            {
                continue;
            }
            let mut bodies = held[index].clone();
            if let Some(read) = backend.walk_read(&walks, index) {
                bodies.extend(read.head_consumed.values().cloned());
                bodies.extend(read.head_unnamed.iter().cloned());
                bodies.extend(read.head_key_lost.iter().cloned());
            }
            self.losses.push(omitted_stop(
                &scope.definition,
                histories[index].blob.stream,
                &bodies,
                reason,
            ));
        }
        let pose_gap = PoseGap::new(&scope.definition, &entries, &planned[..emitted]);
        self.losses.extend(pose_gap.loss(|_| false));
        *self.pose_gap = Some(pose_gap);
        self.losses.extend(holding(
            &scope.definition,
            &entries,
            &planned[..emitted],
            &unchanged::Proof::new(
                &entries,
                &histories,
                &inferred,
                (self.tails, &self.evidence),
            ),
        ));
        self.losses.extend(removals_unread(
            &scope.definition,
            &entries,
            &planned[..emitted],
        ));
        for (index, start) in starts.iter().enumerate().rev() {
            let mut replaced = None;
            backend.with_earlier_states(
                &EarlierStatesQuery {
                    entries: &entries,
                    others: &others,
                    start,
                    space: &histories[start.history].space,
                    emitted: &planned[..emitted],
                    current: &scope.bodies,
                    global: &ir.geometry,
                },
                |states| {
                    let named = |feature: &&FeatureId| states.features.contains(feature.as_str());
                    self.inferred
                        .extend(scope.items.keys().filter(named).cloned());
                    replaced = Some(held_start(
                        &scope.definition,
                        &entries,
                        &histories,
                        start,
                        states,
                    ));
                },
            );
            if let Some(outcome) = replaced {
                match outcome {
                    Some(loss) => self.losses[first_start + index] = loss,
                    None => {
                        self.losses.remove(first_start + index);
                    }
                }
            }
        }
        Ok(Ok(()))
    }

    fn stateless(&self, member: &Member, configuration: Option<&ConfigurationId>) -> bool {
        match member {
            Member::Feature(feature) => self
                .ir
                .is_stateless(feature, configuration)
                .unwrap_or(false),
            Member::Container(_) => false,
        }
    }

    /// Whether `feature` makes T-spline bodies. The tail of a computed one can
    /// equal that of an item that was never computed.
    fn is_form(&self, feature: &FeatureId, configuration: Option<&ConfigurationId>) -> bool {
        self.ir
            .feature_definition_in(feature, configuration)
            .is_ok_and(|definition| {
                matches!(
                    definition.operation,
                    FeatureOperation::Form(_)
                        | FeatureOperation::Unresolved {
                            family: OperationFamily::Form,
                            ..
                        }
                )
            })
    }

    fn entry(
        &self,
        member: &'r Member,
        position: usize,
        histories: &[History<'_>],
        configuration: Option<&ConfigurationId>,
    ) -> Result<Option<Entry<'r>>, CodecError> {
        let Member::Feature(feature) = member else {
            return Ok(None);
        };
        let Some((stream, record)) = self.scope.items.get(feature) else {
            return Ok(None);
        };
        let (stateless, role) = eligibility(self.ir, feature, configuration)?;
        let tail = self.tails.get(&(stream.as_str(), *record)).copied();
        let context = role == Role::Context;
        let role = match role.settled(tail.map(|tail| tail.state.is_some())) {
            Role::Geometry
                if !histories.is_empty()
                    && tail.is_some_and(|tail| tail.uncomputed())
                    && !self.is_form(feature, configuration) =>
            {
                Role::Uncomputed
            }
            role => role,
        };
        let stateless = stateless || role == Role::Inert;
        let deleted_in = tail
            .filter(|tail| role == Role::Delete && tail.state.is_none())
            .and_then(|tail| scope_history(histories, &tail, 0..histories.len()));
        let kind = match tail.map(|tail| (tail, tail.state)) {
            _ if document_prefix(stream) != history_prefix(self.scope.definition.as_str()) => {
                Kind::Unresolved("its timeline item lies in another document".to_owned())
            }
            None if matches!(role, Role::Assembly | Role::Inert) => Kind::NoState,
            None => Kind::Tailless,
            Some((_, None)) if context => Kind::Tailless,
            Some((_, None)) => Kind::NoState,
            Some((tail, Some(state))) if tail.flags.is_some_and(|flags| flags.no_result) => {
                Kind::Unresolved(format!(
                    "its scope tail flags state {state} as holding no current result"
                ))
            }
            Some((tail, Some(state))) => bind(histories, &tail, state),
        };
        let owned = self.owned.get(stream, *record).filter(|_| !stateless);
        let kind = match owned {
            Some(owned) => self.owned.kind(kind, owned, histories, self.body_states),
            None => kind,
        };
        let open = owned
            .filter(|_| kind == Kind::Tailless)
            .and_then(|owned| self.owned.unplaced(owned, histories, self.body_states));
        Ok(Some(Entry {
            feature,
            stream: stream.as_str(),
            record: *record,
            position,
            stateless,
            moves: Moves::of(role, &kind, !histories.is_empty()),
            role,
            current: false,
            deleted_in,
            open,
            kind,
            state_of: StateOf::Item,
            creates: false,
        }))
    }

    fn consumed<S: std::hash::BuildHasher>(
        &self,
        histories: &[History<'_>],
        owners: &[Option<ProductDefinitionId>],
        parts: &HashMap<(&str, u64), u64, S>,
        current_owners: &BTreeMap<BodyId, ProductDefinitionId>,
    ) -> Vec<Consumed> {
        let mut out = histories
            .iter()
            .map(|_| Consumed::default())
            .collect::<Vec<_>>();
        let mut keyed = vec![
            BTreeMap::<
                u64,
                (
                    BTreeSet<BodyId>,
                    BTreeSet<&ProductDefinitionId>,
                    BTreeSet<&ProductDefinitionId>,
                ),
            >::new();
            histories.len()
        ];
        let positions = self
            .scope
            .members
            .iter()
            .enumerate()
            .filter_map(|(position, member)| {
                let Member::Feature(feature) = member else {
                    return None;
                };
                let (stream, record) = self.scope.items.get(feature)?;
                Some(((stream.as_str(), *record), position))
            })
            .collect::<cadmpeg_f3d_native::history_records::fast_map::FastMap<_, _>>();
        let mut root_component = None;
        for binding in self.bindings.iter().filter(|binding| binding.history_only) {
            let Some(stream) = cadmpeg_f3d_native::ids::native_stream(binding.id()) else {
                continue;
            };
            if document_prefix(stream) != history_prefix(self.scope.definition.as_str()) {
                continue;
            }
            let Some(at) = histories
                .iter()
                .position(|history| history.name == binding.blob_name())
            else {
                continue;
            };
            let key = binding.asm_body_key;
            out[at].pair(key, binding.id().clone(), binding.selector_ordinal);
            let entry = keyed[at].entry(key).or_default();
            if let Some(pair) = self.pairs.get(binding.id().as_str()) {
                entry.0.extend(pair.peers.iter().cloned());
                entry.1.extend(&pair.definition);
                entry.2.extend(&pair.container_owner);
                root_component = root_component.or(pair.root_component.as_ref());
            }
            if !binding.consumers.is_empty() {
                let scopes = binding.consumers.iter();
                out[at]
                    .scopes
                    .entry(key)
                    .or_default()
                    .extend(scopes.map(|scope| (stream.to_owned(), *scope)));
            }
            let listed = binding.consumers.iter().filter_map(|consumer| {
                positions
                    .get(&(stream, *consumer))
                    .or_else(|| positions.get(&(stream, *parts.get(&(stream, *consumer))?)))
                    .copied()
            });
            out[at].nodes.extend(
                listed
                    .clone()
                    .map(|position| (position, key, binding.entity_suffix)),
            );
            let consumer = listed.min();
            out[at].unlisted_scope |= binding
                .consumers
                .iter()
                .any(|consumer| !positions.contains_key(&(stream, *consumer)));
            let first = out[at].placed.entry(key).or_insert(consumer);
            *first = match (*first, consumer) {
                (Some(first), Some(consumer)) => Some(first.min(consumer)),
                (first, consumer) => first.or(consumer),
            };
        }
        let defined = self
            .ir
            .model
            .product_definitions
            .iter()
            .map(|definition| &definition.id)
            .collect::<BTreeSet<_>>();
        let stated = |definition: &ProductDefinitionId| {
            if root_component == Some(definition) && !defined.contains(definition) {
                self.scope.definition.clone()
            } else {
                definition.clone()
            }
        };
        for ((consumed, keyed), history) in out.iter_mut().zip(keyed).zip(owners) {
            let pairs = keyed
                .into_iter()
                .map(|(key, (peers, definitions, container_owners))| {
                    let mut definitions = definitions.into_iter();
                    let definition = definitions.next().filter(|_| definitions.next().is_none());
                    let mut container_owners = container_owners.into_iter();
                    let container_owner = container_owners
                        .next()
                        .filter(|_| container_owners.next().is_none());
                    (
                        key,
                        HistoryPairOwner {
                            peers,
                            definition: definition.map(stated),
                            container_owner: container_owner.map(stated),
                            root_component: None,
                        },
                    )
                })
                .collect();
            consumed.own(&pairs, &defined, history.as_ref(), current_owners);
        }
        out
    }

    fn reads(
        &self,
        histories: &[History<'_>],
        held: &[BTreeSet<BodyId>],
        heads: &[Option<i64>],
        consumed: &[Consumed],
        planned_wants: &PlannedWants,
        current: &ScopeCurrentView<'_>,
    ) -> Result<Vec<Result<Walk, String>>, CodecError> {
        let ledger = active_ledger();
        let mut arena = WalkArena::new();
        let mut memo = HistoryWalkMemo::new();
        let protected = FastSet::default();
        let mut no_pressure =
            |_: &mut WalkArena, _: &mut HistoryWalkMemo, _: &FastSet<WalkId>| false;
        let walk_ids = match self.reads_into_arena(
            HistoryInputs {
                histories,
                held,
                heads,
                consumed,
            },
            planned_wants,
            current,
            (&mut arena, &mut memo),
            &mut ReadsConfig {
                authority: ExecutionAuthority::GlobalCoordinator,
                ledger: &ledger,
                memo_enabled: false,
                protected_roots: &protected,
                protected_max_changes: None,
                pass1_spilled: false,
                on_pressure: &mut no_pressure,
            },
        ) {
            Ok(ids) => ids,
            Err(ReadAbort::Codec(err)) => return Err(err),
            Err(ReadAbort::ReservationDenied) => {
                return Err(CodecError::malformed(
                    "global coordinator unexpectedly denied reservation",
                ));
            }
        };
        let mut out = Vec::with_capacity(walk_ids.len());
        for walk_id in walk_ids {
            let stored = arena
                .take_walk(walk_id)
                .ok_or_else(|| CodecError::malformed("missing walk slot in arena"))?;
            out.push(
                stored
                    .outcome
                    .map(|steps| steps.into_walk(&self.ir.geometry)),
            );
        }
        Ok(out)
    }

    /// Wave-preserving Four-Phase Multi-History Protocol:
    /// 1. Probe (read-only, zero charges) against [`HistoryWalkMemo`].
    /// 2. Speculate on `misses` in heavy-first + normal waves under
    ///    [`ExecutionAuthority::SpeculativeWorker`], returning
    ///    `Some(SpeculativeOutcome::ReservationDenied)` on nonblocking ledger denial.
    /// 3. Commit in strict `0..histories.len()` order (memo hits omit old `items`
    ///    check; accepted forks use `commit_fork_with_trace`; serial replays use
    ///    deterministic later-fork eviction + `record_trace` + `WorkAccounting`).
    fn reads_into_arena(
        &self,
        inputs: HistoryInputs<'_, '_>,
        planned_wants: &PlannedWants,
        current: &ScopeCurrentView<'_>,
        (arena, memo): (&mut WalkArena, &mut HistoryWalkMemo),
        config: &mut ReadsConfig<'_>,
    ) -> Result<Vec<WalkId>, ReadAbort> {
        const WINDOW: u64 = 64 << 20;
        const HEAVY_BYTES: usize = 4 << 20;
        const SPECULATIVE_LEDGER_BYTES: u64 = 256 << 20;
        const PASS1_TIER2_TRIM_BYTES: u64 = 192 << 20;
        const SPECULATIVE_TRACE_PAD_BYTES: u64 = 512;
        struct WalkAttempt {
            walk: Result<StoredWalkSteps, String>,
            items: Vec<usize>,
            stop: usize,
            cancelled: bool,
        }
        struct OuterGuard<'a>(&'a AtomicUsize);
        impl Drop for OuterGuard<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Relaxed);
            }
        }
        let HistoryInputs {
            histories,
            held,
            heads,
            consumed,
        } = inputs;
        let wants = planned_wants.rows.as_slice();
        let timelines = planned_wants.timelines.as_slice();
        let scaled = histories
            .iter()
            .try_fold(0_usize, |total, history| {
                total.checked_add(history.blob.len())
            })
            .and_then(|bytes| bytes.checked_mul(stored_states::STATE_WORK_PER_BYTE))
            .ok_or_else(|| {
                CodecError::malformed("F3D model blobs with a history exceed the state work range")
            })?;
        let reader = stored_states::StateReader::new(
            self.ir.tolerances,
            stored_states::MAX_STATE_WORK.max(scaled),
        );
        let revision_work = Rc::new(WorkBudget::new(stored_states::MAX_STATE_WORK.max(scaled)));
        let owners = history_owners(held, current.owners());
        let names = current
            .names()
            .keys()
            .map(EntityRef::id)
            .collect::<HashSet<_>>();
        let records = current.current();
        let shared_ids = self.shared_ids;
        let ir = self.ir;
        let fidelity = self.fidelity;
        let digests = &self.digests;
        let prefix = history_prefix(self.scope.definition.as_str());

        let head_bodies = HeadBodiesContext {
            prefix: &prefix,
            held,
            consumed,
            owners: &owners,
            heads,
            wants,
        };

        let build_key = |index: usize, reach: Reach| -> (HistoryWalkKey, Vec<usize>, bool) {
            head_bodies.with(index, |head, bodies, projected, early_skip| {
                let (effective_targets, items) = if early_skip {
                    (Vec::new(), Vec::new())
                } else {
                    reach.targets(head, wants, index, projected)
                };
                let mut physical_wanted: Vec<RankedWant> = wants
                    .iter()
                    .filter_map(|wants| wants[index])
                    .filter(|want| projected || Some(*want) != head)
                    .collect();
                physical_wanted.sort_unstable();
                physical_wanted.dedup();
                let key = HistoryWalkKey {
                    history_index: index,
                    physical_wanted,
                    effective_targets,
                    early_skip,
                    head_bodies: HeadBodiesKey::from_head_bodies(bodies),
                    unlisted_scope: consumed[index].unlisted_scope,
                };
                (key, items, projected)
            })
        };

        let recompute_stop = |outcome: &Result<StoredWalkSteps, String>,
                              live_items: &[usize],
                              index: usize|
         -> Option<usize> {
            let head = heads[index].map(RankedWant::empty);
            match outcome {
                Ok(steps) => steps.stops_at.map(|change| live_items[change]),
                Err(_) => wants.iter().position(|wants| wants[index] != head),
            }
        };

        let read = |ctx: &DecodeContext<'_>,
                    reader: &stored_states::StateReader,
                    revision_work: &Rc<WorkBudget>,
                    index: usize,
                    reach: Reach,
                    shared: Option<&AtomicUsize>,
                    inner_workers: usize|
         -> Result<WalkAttempt, CodecError> {
            let history = &histories[index];
            head_bodies.with(index, |head, bodies, projected, early_skip| {
                if early_skip {
                    return Ok(WalkAttempt {
                        walk: Err("its states are not read".to_owned()),
                        items: Vec::new(),
                        stop: usize::MAX,
                        cancelled: false,
                    });
                }
                let (ranked_targets, items) = reach.targets(head, wants, index, projected);
                let (wanted, targets) = timelines[index].materialize_handoff(
                    wants
                        .iter()
                        .filter_map(|wants| wants[index])
                        .filter(|want| projected || Some(*want) != head),
                    &ranked_targets,
                );
                let mut stepper = Stepper::new(targets, projected, records, &names, &history.space);
                if let Some(shared) = shared {
                    stepper.set_reach(shared, &items);
                }
                stepper.set_revision_budget(revision_work.clone());
                stepper.set_stop(Box::new(CarryStop {
                    ctx,
                    ir,
                    fidelity,
                    shared_ids,
                    carried: FastMap::default(),
                    digests: digests.clone(),
                }));
                let read = history.blob.with_blob(|blob| {
                    reader.read_with_workers(
                        ctx,
                        blob,
                        bodies,
                        &wanted,
                        &mut stepper,
                        inner_workers,
                    )
                })?;
                let cancelled = stepper.cancelled.get();
                let walk = read.and_then(|read| {
                    if Some(read.head) != heads[index] {
                        return Err(format!(
                            "its walk starts at state {}, which is not its latest state",
                            stored_states::stored_id(read.head)
                        ));
                    }
                    if stepper.head_differs() {
                        return Err(
                            "the records of its head differ from the current geometry".to_owned()
                        );
                    }
                    Ok(StoredWalkSteps::from_compact_walk(
                        read,
                        stepper.finish_compact(),
                    ))
                });
                let mut stop = Reach::default();
                stop.walked_stored(&walk, &items, head, wants, index);
                Ok(WalkAttempt {
                    walk,
                    items,
                    stop: stop.0,
                    cancelled,
                })
            })
        };

        let mut out = Vec::with_capacity(histories.len());
        let mut reach = Reach::default();
        let parallel = histories
            .iter()
            .rposition(|history| u64_from_index(history.blob.len()) <= WINDOW)
            .map_or(0, |last| last + 1);
        let workers = self.workers.min(parallel);

        // Reserve COMMIT_REPLAY_HEADROOM under GlobalCoordinator before speculation.
        let headroom_target = if config.authority == ExecutionAuthority::GlobalCoordinator {
            let budget = config.ledger.budget_bytes();
            if budget == u64::MAX || budget >= COMMIT_REPLAY_HEADROOM * 4 {
                COMMIT_REPLAY_HEADROOM
            } else {
                budget / 8
            }
        } else {
            0
        };
        let mut headroom = if headroom_target > 0 {
            config
                .ledger
                .try_reserve(headroom_target)
                .unwrap_or_else(|| MemoryReservation::empty(config.ledger))
        } else {
            MemoryReservation::empty(config.ledger)
        };

        // Step 1 (Probe, read-only, zero charges): partition 0..histories.len() into
        // memo candidates vs misses.
        let mut remaining_heavy = BTreeSet::new();
        let mut remaining_normal = BTreeSet::new();
        for (index, history) in histories.iter().enumerate() {
            let (key, _, _) = build_key(index, reach);
            if memo.contains_key(&key) {
                continue;
            }
            if index < parallel {
                if history.blob.len() >= HEAVY_BYTES {
                    remaining_heavy.insert(index);
                } else {
                    remaining_normal.insert(index);
                }
            }
        }

        let outer_workers = self.workers;
        let active_outer = AtomicUsize::new(0);
        let max_heavy_blob = remaining_heavy
            .iter()
            .map(|&i| histories[i].blob.len())
            .max()
            .unwrap_or(0);
        #[cfg(test)]
        let (heavy_concurrent, heavy_wave_cap) =
            heavy_concurrency_plan(workers, remaining_heavy.len(), max_heavy_blob);
        #[cfg(not(test))]
        let (heavy_concurrent, _) =
            heavy_concurrency_plan(workers, remaining_heavy.len(), max_heavy_blob);
        #[cfg(test)]
        if remaining_heavy.len() >= 2 {
            MAX_HEAVY_CONCURRENT_SEEN.fetch_max(heavy_concurrent, Relaxed);
        }
        let active_pool = crate::archive_pool::active_pool();
        if config.authority == ExecutionAuthority::GlobalCoordinator {
            if let Some((pool, _)) = &active_pool {
                pool.trim_unpinned_tier2(PASS1_TIER2_TRIM_BYTES);
            }
        }
        // Separate transient speculative forks from permanent committed walks and
        // pooled archive residency for the global coordinator so committed Pass-1
        // walks cannot permanently latch `serial_oversized`. Speculative workers
        // share `config.ledger` so nested member waves stay bounded together.
        let spec_budget = config.ledger.budget_bytes().min(SPECULATIVE_LEDGER_BYTES);
        let decoupled_spec_ledger = config.authority == ExecutionAuthority::GlobalCoordinator
            && config.ledger.budget_bytes() >= SPECULATIVE_LEDGER_BYTES;
        let speculative_ledger = if decoupled_spec_ledger {
            MemoryLedger::with_budget(spec_budget)
        } else {
            config.ledger.clone()
        };

        let mut held_heavy: BTreeMap<usize, HeldFork> = BTreeMap::new();
        let mut held_normal: BTreeMap<usize, HeldFork> = BTreeMap::new();
        let mut wave_aborted_by_refusal = false;
        let mut serial_oversized = false;
        let mut first_wave = true;
        let step = (2 * workers.max(1)).clamp(16, 32);

        // Shared post-commit helper (single debit on PendingDebit, zero double-debit on AlreadyDebited).
        let commit_post = |reader: &stored_states::StateReader,
                           revision_work: &Rc<WorkBudget>,
                           reach: &mut Reach,
                           accounting: WorkAccounting,
                           stop: Option<usize>,
                           walk_id: WalkId,
                           key: HistoryWalkKey,
                           cacheable: bool,
                           memo_enabled: bool,
                           arena: &WalkArena,
                           memo: &mut HistoryWalkMemo| {
            if let WorkAccounting::PendingDebit { state, revision } = accounting {
                reader.work.charge_by(state);
                revision_work.charge_by(revision);
            }
            if let Some(stop) = stop {
                reach.0 = reach.0.min(stop);
            }
            if memo_enabled {
                if cacheable {
                    memo.insert(key, walk_id, arena);
                }
            } else if let Some((pool, scope)) = &active_pool {
                if let Some(history) = histories.get(key.history_index) {
                    let raw_key =
                        crate::archive_pool::RawBufferKey::new(scope.as_str(), history.blob.stream);
                    pool.release_raw_if_unpinned(&raw_key);
                }
            }
        };

        // Step 2 + Step 3 loop: commit strictly in 0..histories.len() order, launching
        // speculative waves on remaining misses as needed.
        while out.len() < histories.len() {
            let index = out.len();
            let (key, live_items, _projected) = build_key(index, reach);

            // 1. Live Memo Hit (OMITS `items == live_items` check!).
            if let Some(memo_walk_id) = memo.get(&key) {
                if let Some(stored) = arena.get(memo_walk_id) {
                    let state_work = stored.state_work_used;
                    let rev_work = stored.rev_work_used;
                    if state_work <= reader.work.remaining()
                        && rev_work <= revision_work.remaining()
                        && self.ctx.accept_trace(&stored.trace)
                    {
                        let stop = recompute_stop(&stored.outcome, &live_items, index);
                        held_normal.remove(&index);
                        held_heavy.remove(&index);
                        remaining_normal.remove(&index);
                        remaining_heavy.remove(&index);
                        memo.record_hit();
                        commit_post(
                            &reader,
                            &revision_work,
                            &mut reach,
                            WorkAccounting::PendingDebit {
                                state: state_work,
                                revision: rev_work,
                            },
                            stop,
                            memo_walk_id,
                            key,
                            false,
                            config.memo_enabled,
                            arena,
                            memo,
                        );
                        out.push(memo_walk_id);
                        continue;
                    }
                }
            }

            // 2. Check if a speculative fork is already held for `index`.
            let held_fork = held_normal
                .remove(&index)
                .or_else(|| held_heavy.remove(&index));
            if let Some(fork) = held_fork {
                remaining_normal.remove(&index);
                remaining_heavy.remove(&index);
                match fork.outcome() {
                    SpeculativeOutcome::ReservationDenied => {
                        // Do NOT commit discarded fork's trace!
                        drop(fork);
                    }
                    SpeculativeOutcome::Complete(completed) => {
                        let work_ok = completed.state_work <= reader.work.remaining()
                            && completed.rev_work <= revision_work.remaining();
                        if !completed.cancelled && completed.items == live_items && work_ok {
                            let HeldFork::Stream(stream_fork) = fork;
                            if self.ctx.accept_trace(&stream_fork.trace) {
                                if let SpeculativeOutcome::Complete(completed) = stream_fork.outcome
                                {
                                    let trace = stream_fork.trace;
                                    let CompletedSpeculativeWalk {
                                        walk,
                                        stop,
                                        state_work,
                                        rev_work,
                                        reservation: spec_reservation,
                                        ..
                                    } = *completed;
                                    let actual_bytes = estimate_walk_bytes(&walk, &trace);
                                    drop(spec_reservation);
                                    let reservation = loop {
                                        if let Some(res) = config.ledger.try_reserve(actual_bytes) {
                                            break res;
                                        }
                                        if let Some((pool, _)) = &active_pool {
                                            if pool.evict_unpinned_to_fit(actual_bytes) > 0 {
                                                if let Some(res) =
                                                    config.ledger.try_reserve(actual_bytes)
                                                {
                                                    break res;
                                                }
                                            }
                                        }
                                        if headroom.bytes() > 0 {
                                            headroom.shrink(0);
                                            if let Some(res) =
                                                config.ledger.try_reserve(actual_bytes)
                                            {
                                                break res;
                                            }
                                        }
                                        let current_out: FastSet<WalkId> =
                                            out.iter().copied().collect();
                                        let mut protected = current_out.clone();
                                        if !config.pass1_spilled {
                                            protected
                                                .extend(config.protected_roots.iter().copied());
                                        }
                                        if memo.evict_unrooted(&protected, arena) > 0 {
                                            continue;
                                        }
                                        match config.authority {
                                            ExecutionAuthority::SpeculativeWorker => {
                                                return Err(ReadAbort::ReservationDenied);
                                            }
                                            ExecutionAuthority::GlobalCoordinator => {
                                                if (config.on_pressure)(arena, memo, &current_out) {
                                                    config.pass1_spilled = true;
                                                    if let Some(res) =
                                                        config.ledger.try_reserve(actual_bytes)
                                                    {
                                                        break res;
                                                    }
                                                }
                                                break config
                                                    .ledger
                                                    .reserve_mandatory(actual_bytes);
                                            }
                                        }
                                    };
                                    let cacheable = !trace.is_refused()
                                        && self.ctx.resource_refusal().is_none();
                                    let walk_id = arena.insert(StoredWalk {
                                        outcome: walk,
                                        state_work_used: state_work,
                                        rev_work_used: rev_work,
                                        trace,
                                        reservation,
                                    })?;
                                    memo.record_miss();
                                    commit_post(
                                        &reader,
                                        &revision_work,
                                        &mut reach,
                                        WorkAccounting::PendingDebit {
                                            state: state_work,
                                            revision: rev_work,
                                        },
                                        Some(stop),
                                        walk_id,
                                        key,
                                        cacheable,
                                        config.memo_enabled,
                                        arena,
                                        memo,
                                    );
                                    out.push(walk_id);
                                    continue;
                                }
                            } else {
                                wave_aborted_by_refusal = true;
                            }
                        } else {
                            if !work_ok {
                                wave_aborted_by_refusal = true;
                            }
                            drop(fork);
                        }
                    }
                }
            } else {
                // Recover from a transient single-history pressure spike once
                // in-flight speculative bytes drop back below half the speculative budget.
                if serial_oversized && speculative_ledger.live_bytes() <= spec_budget / 2 {
                    serial_oversized = false;
                }
                // Not held: launch a continuous streaming work-stealing dispatch that
                // prioritizes heavy histories LPT up to `HEAVY_WAVE_RAW_BYTES_CAP` and
                // commits ready contiguous prefix items in strict `0..histories.len()` order
                // while workers immediately steal the next eligible history without barriers.
                let pending_misses = remaining_normal.len() + remaining_heavy.len();
                let in_pending =
                    remaining_normal.contains(&index) || remaining_heavy.contains(&index);
                if in_pending
                    && !serial_oversized
                    && !wave_aborted_by_refusal
                    && workers > 1
                    && pending_misses > 1
                {
                    if headroom_target > 0 && headroom.bytes() < headroom_target {
                        // discarded-value: best-effort headroom reservation before speculative wave; falls back under pressure.
                        let _ = headroom.resize(headroom_target);
                    }
                    let lookahead = if first_wave {
                        first_wave = false;
                        workers
                    } else {
                        step
                    };
                    let mut heavy_queue: Vec<usize> = remaining_heavy.iter().copied().collect();
                    heavy_queue
                        .sort_unstable_by_key(|&i| (std::cmp::Reverse(histories[i].blob.len()), i));
                    #[cfg(test)]
                    let tranche_cap = if !heavy_queue.is_empty() && remaining_normal.is_empty() {
                        heavy_wave_cap.max(1)
                    } else {
                        lookahead.max(1)
                    };
                    let normal_queue: BTreeSet<usize> = remaining_normal.iter().copied().collect();
                    let dispatch = std::sync::Mutex::new(StreamDispatch {
                        heavy_queue,
                        normal_queue,
                        completed: BTreeMap::new(),
                        running_heavy: 0,
                        running_heavy_raw: 0,
                        normal_inflight_weight: 0,
                        active_workers: 0,
                        live_helpers: 0,
                        started_helpers: 0,
                        next_commit: index,
                        lookahead,
                        #[cfg(test)]
                        tranche_claimed: 0,
                        #[cfg(test)]
                        tranche_cap,
                        stop: false,
                    });
                    let state_cv = std::sync::Condvar::new();
                    let work_rem = reader.work.remaining();
                    let rev_rem = revision_work.remaining();
                    let shared = AtomicUsize::new(reach.0);
                    let state_pool = Arc::new(AtomicWorkPool::new(work_rem, workers));
                    let revision_pool = Arc::new(AtomicWorkPool::new(rev_rem, workers));
                    let origin_checkpoint = self.ctx.checkpoint();
                    let spec_ledger = &speculative_ledger;
                    let pool_helpers = if workers > 1 { workers.abs_diff(1) } else { 0 }
                        .min(cadmpeg_core::parallelism::available_helpers());
                    let active_pool_ref = active_pool.as_ref();
                    if pool_helpers == 0 {
                        remaining_normal.remove(&index);
                        remaining_heavy.remove(&index);
                    } else {
                        #[cfg(test)]
                        WAVE_LAUNCHES.fetch_add(1, Relaxed);

                        let worker_loop = || {
                            {
                                let mut st = dispatch
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                st.started_helpers += 1;
                                st.live_helpers += 1;
                            }
                            state_cv.notify_all();
                            let _helper_guard = HelperGuard {
                                dispatch: &dispatch,
                                cv: &state_cv,
                            };
                            loop {
                                let claimed = {
                                    let mut st = dispatch
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    st.claim(histories, heavy_concurrent, outer_workers)
                                };
                                let Some(claimed) = claimed else {
                                    return;
                                };
                                #[cfg(test)]
                                if claimed.new_tranche {
                                    WAVE_LAUNCHES.fetch_add(1, Relaxed);
                                }
                                let result = crate::archive_pool::with_optional_active_pool(
                                    active_pool_ref,
                                    || {
                                        active_outer.fetch_add(1, Relaxed);
                                        let _guard = OuterGuard(&active_outer);
                                        let local_arena = DecodeArena::new();
                                        let local = origin_checkpoint.resume(&local_arena);
                                        let local_reader = stored_states::StateReader::with_budget(
                                            ir.tolerances,
                                            WorkBudget::drawing_from(&state_pool, work_rem),
                                        );
                                        let local_revision = Rc::new(WorkBudget::drawing_from(
                                            &revision_pool,
                                            rev_rem,
                                        ));
                                        let attempt = read(
                                            &local,
                                            &local_reader,
                                            &local_revision,
                                            claimed.index,
                                            Reach(shared.load(Relaxed)),
                                            Some(&shared),
                                            claimed.item_workers,
                                        )
                                        .ok()?;
                                        let trace = local.take_trace();
                                        if trace.is_refused()
                                            || local.resource_refusal().is_some()
                                            || local_reader.work.exhausted()
                                            || local_revision.exhausted()
                                        {
                                            return None;
                                        }
                                        let stored_walk = attempt.walk;
                                        let est_bytes = estimate_walk_bytes_with_trace_estimate(
                                            &stored_walk,
                                            SPECULATIVE_TRACE_PAD_BYTES,
                                        );
                                        let reservation = match spec_ledger.try_reserve(est_bytes) {
                                            Some(res) => res,
                                            None => {
                                                let retried = if decoupled_spec_ledger {
                                                    None
                                                } else {
                                                    if let Some((pool, _)) = active_pool_ref {
                                                        pool.evict_unpinned_to_fit(est_bytes);
                                                    }
                                                    spec_ledger.try_reserve(est_bytes)
                                                };
                                                match retried {
                                                    Some(res) => res,
                                                    None => {
                                                        drop(stored_walk);
                                                        #[cfg(test)]
                                                        SPECULATIVE_RESERVATION_DENIALS
                                                            .fetch_add(1, Relaxed);
                                                        return Some(CompletedStreamFork {
                                                    outcome: SpeculativeOutcome::ReservationDenied,
                                                    trace,
                                                });
                                                    }
                                                }
                                            }
                                        };
                                        if !attempt.cancelled {
                                            shared.fetch_min(attempt.stop, Relaxed);
                                        }
                                        Some(CompletedStreamFork {
                                            outcome: SpeculativeOutcome::Complete(Box::new(
                                                CompletedSpeculativeWalk {
                                                    walk: stored_walk,
                                                    items: attempt.items,
                                                    stop: attempt.stop,
                                                    state_work: local_reader.work.consumed(),
                                                    rev_work: local_revision.consumed(),
                                                    cancelled: attempt.cancelled,
                                                    reservation,
                                                },
                                            )),
                                            trace,
                                        })
                                    },
                                );
                                {
                                    let mut st = dispatch
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    st.completed.insert(claimed.index, result);
                                    if claimed.is_heavy {
                                        st.running_heavy = st.running_heavy.abs_diff(1);
                                        st.running_heavy_raw =
                                            st.running_heavy_raw.abs_diff(claimed.blob_bytes);
                                    } else {
                                        st.normal_inflight_weight =
                                            st.normal_inflight_weight.abs_diff(claimed.blob_bytes);
                                    }
                                    st.active_workers = st.active_workers.abs_diff(1);
                                }
                                state_cv.notify_all();
                            }
                        };

                        let mut stream_abort: Option<ReadAbort> = None;
                        cadmpeg_core::parallelism::join_pool(pool_helpers, &worker_loop, || {
                            loop {
                                // 1. Drain any ready contiguous prefix items while workers steal more.
                                let mut drained_any = false;
                                while out.len() < histories.len() && stream_abort.is_none() {
                                    let cur_idx = out.len();
                                    let (cur_key, cur_live_items, _) = build_key(cur_idx, reach);

                                    // Live Memo Hit commits immediately without waiting on workers.
                                    if let Some(memo_walk_id) = memo.get(&cur_key) {
                                        if let Some(stored) = arena.get(memo_walk_id) {
                                            let state_work = stored.state_work_used;
                                            let rev_work = stored.rev_work_used;
                                            if state_work <= reader.work.remaining()
                                                && rev_work <= revision_work.remaining()
                                                && self.ctx.accept_trace(&stored.trace)
                                            {
                                                let stop = recompute_stop(
                                                    &stored.outcome,
                                                    &cur_live_items,
                                                    cur_idx,
                                                );
                                                held_normal.remove(&cur_idx);
                                                held_heavy.remove(&cur_idx);
                                                remaining_normal.remove(&cur_idx);
                                                remaining_heavy.remove(&cur_idx);
                                                memo.record_hit();
                                                commit_post(
                                                    &reader,
                                                    &revision_work,
                                                    &mut reach,
                                                    WorkAccounting::PendingDebit {
                                                        state: state_work,
                                                        revision: rev_work,
                                                    },
                                                    stop,
                                                    memo_walk_id,
                                                    cur_key,
                                                    false,
                                                    config.memo_enabled,
                                                    arena,
                                                    memo,
                                                );
                                                out.push(memo_walk_id);
                                                let mut st = dispatch.lock().unwrap_or_else(
                                                    std::sync::PoisonError::into_inner,
                                                );
                                                st.next_commit = out.len();
                                                drained_any = true;
                                                continue;
                                            }
                                        }
                                    }

                                    let ready = {
                                        let mut st = dispatch
                                            .lock()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                                        st.completed.remove(&cur_idx)
                                    };
                                    let Some(ready_opt) = ready else {
                                        break;
                                    };
                                    remaining_normal.remove(&cur_idx);
                                    remaining_heavy.remove(&cur_idx);
                                    drained_any = true;
                                    let Some(stream_fork) = ready_opt else {
                                        wave_aborted_by_refusal = true;
                                        let mut st = dispatch
                                            .lock()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                                        st.stop = true;
                                        break;
                                    };
                                    match stream_fork.outcome {
                                        SpeculativeOutcome::ReservationDenied => {
                                            drop(stream_fork);
                                            let mut st = dispatch
                                                .lock()
                                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                                            st.stop = true;
                                            break;
                                        }
                                        SpeculativeOutcome::Complete(completed) => {
                                            let work_ok = completed.state_work
                                                <= reader.work.remaining()
                                                && completed.rev_work <= revision_work.remaining();
                                            if !completed.cancelled
                                                && completed.items == cur_live_items
                                                && work_ok
                                                && self.ctx.accept_trace(&stream_fork.trace)
                                            {
                                                let trace = stream_fork.trace;
                                                let CompletedSpeculativeWalk {
                                                    walk,
                                                    stop,
                                                    state_work,
                                                    rev_work,
                                                    reservation: spec_reservation,
                                                    ..
                                                } = *completed;
                                                let actual_bytes =
                                                    estimate_walk_bytes(&walk, &trace);
                                                // Immediately release speculative reservation upon commit!
                                                drop(spec_reservation);
                                                let reservation = loop {
                                                    if let Some(res) =
                                                        config.ledger.try_reserve(actual_bytes)
                                                    {
                                                        break res;
                                                    }
                                                    if let Some((pool, _)) = &active_pool {
                                                        if pool.evict_unpinned_to_fit(actual_bytes)
                                                            > 0
                                                        {
                                                            if let Some(res) = config
                                                                .ledger
                                                                .try_reserve(actual_bytes)
                                                            {
                                                                break res;
                                                            }
                                                        }
                                                    }
                                                    if headroom.bytes() > 0 {
                                                        headroom.shrink(0);
                                                        if let Some(res) =
                                                            config.ledger.try_reserve(actual_bytes)
                                                        {
                                                            break res;
                                                        }
                                                    }
                                                    let current_out: FastSet<WalkId> =
                                                        out.iter().copied().collect();
                                                    let mut protected = current_out.clone();
                                                    if !config.pass1_spilled {
                                                        protected.extend(
                                                            config.protected_roots.iter().copied(),
                                                        );
                                                    }
                                                    if memo.evict_unrooted(&protected, arena) > 0 {
                                                        continue;
                                                    }
                                                    match config.authority {
                                                        ExecutionAuthority::SpeculativeWorker => {
                                                            stream_abort =
                                                                Some(ReadAbort::ReservationDenied);
                                                            break config
                                                                .ledger
                                                                .reserve_mandatory(0);
                                                        }
                                                        ExecutionAuthority::GlobalCoordinator => {
                                                            if (config.on_pressure)(
                                                                arena,
                                                                memo,
                                                                &current_out,
                                                            ) {
                                                                config.pass1_spilled = true;
                                                                if let Some(res) = config
                                                                    .ledger
                                                                    .try_reserve(actual_bytes)
                                                                {
                                                                    break res;
                                                                }
                                                            }
                                                            break config
                                                                .ledger
                                                                .reserve_mandatory(actual_bytes);
                                                        }
                                                    }
                                                };
                                                if stream_abort.is_some() {
                                                    let mut st = dispatch.lock().unwrap_or_else(
                                                        std::sync::PoisonError::into_inner,
                                                    );
                                                    st.stop = true;
                                                    break;
                                                }
                                                let cacheable = !trace.is_refused()
                                                    && self.ctx.resource_refusal().is_none();
                                                match arena.insert(StoredWalk {
                                                    outcome: walk,
                                                    state_work_used: state_work,
                                                    rev_work_used: rev_work,
                                                    trace,
                                                    reservation,
                                                }) {
                                                    Ok(walk_id) => {
                                                        memo.record_miss();
                                                        commit_post(
                                                            &reader,
                                                            &revision_work,
                                                            &mut reach,
                                                            WorkAccounting::PendingDebit {
                                                                state: state_work,
                                                                revision: rev_work,
                                                            },
                                                            Some(stop),
                                                            walk_id,
                                                            cur_key,
                                                            cacheable,
                                                            config.memo_enabled,
                                                            arena,
                                                            memo,
                                                        );
                                                        out.push(walk_id);
                                                        let mut st =
                                                            dispatch.lock().unwrap_or_else(
                                                                std::sync::PoisonError::into_inner,
                                                            );
                                                        st.next_commit = out.len();
                                                    }
                                                    Err(err) => {
                                                        stream_abort = Some(err.into());
                                                        let mut st =
                                                            dispatch.lock().unwrap_or_else(
                                                                std::sync::PoisonError::into_inner,
                                                            );
                                                        st.stop = true;
                                                        break;
                                                    }
                                                }
                                            } else {
                                                if !work_ok
                                                    || (!completed.cancelled
                                                        && completed.items == cur_live_items)
                                                {
                                                    wave_aborted_by_refusal = true;
                                                }
                                                drop(completed);
                                                let mut st = dispatch.lock().unwrap_or_else(
                                                    std::sync::PoisonError::into_inner,
                                                );
                                                st.stop = true;
                                                break;
                                            }
                                        }
                                    }
                                }

                                // 2. Wait for running/starting helpers or finish once all helpers exit.
                                let st = dispatch
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                let mut st = st;
                                if stream_abort.is_some() {
                                    st.stop = true;
                                }
                                if st.live_helpers == 0 && st.active_workers == 0 {
                                    if st.started_helpers == 0
                                        && st.completed.is_empty()
                                        && !st.stop
                                    {
                                        // Wait briefly for spawned pool helpers to wake up before falling back.
                                        let (_guard, timeout) = state_cv
                                            .wait_timeout(st, std::time::Duration::from_millis(20))
                                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                                        if timeout.timed_out() {
                                            break;
                                        }
                                        continue;
                                    }
                                    break;
                                }
                                if !drained_any && !st.completed.contains_key(&out.len()) {
                                    let _guard = state_cv
                                        .wait(st)
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                }
                            }
                        });

                        let final_dispatch = dispatch
                            .into_inner()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let mut had_any_completed = false;
                        for (idx, ready_opt) in final_dispatch.completed {
                            had_any_completed = true;
                            if idx < out.len() {
                                continue;
                            }
                            if let Some(stream_fork) = ready_opt {
                                remaining_normal.remove(&idx);
                                remaining_heavy.remove(&idx);
                                if histories[idx].blob.len() >= HEAVY_BYTES {
                                    held_heavy.insert(idx, HeldFork::Stream(stream_fork));
                                } else {
                                    held_normal.insert(idx, HeldFork::Stream(stream_fork));
                                }
                            } else {
                                wave_aborted_by_refusal = true;
                            }
                        }
                        if let Some(abort) = stream_abort {
                            return Err(abort);
                        }
                        if !had_any_completed
                            && out.len() == index
                            && !held_normal.contains_key(&index)
                            && !held_heavy.contains_key(&index)
                        {
                            // Pool gave 0 helpers or nothing was claimable; fall through to serial replay.
                            remaining_normal.remove(&index);
                            remaining_heavy.remove(&index);
                        } else {
                            continue;
                        }
                    }
                }
                remaining_normal.remove(&index);
                remaining_heavy.remove(&index);
            }

            // 3. Single-index serial replay (`ReservationDenied`, cancelled, 1T,
            //    single-history scope, or rejected fork) inside `record_trace` -> AlreadyDebited!
            let is_heavy = histories[index].blob.len() >= HEAVY_BYTES;
            let fallback_workers = if is_heavy {
                self.workers
            } else if serial_oversized {
                1
            } else if workers <= 1 || wave_aborted_by_refusal {
                self.workers
            } else {
                1
            };
            let state_before = reader.work.consumed();
            let rev_before = revision_work.consumed();
            let (rerun_result, trace) = self.ctx.record_trace(|| {
                read(
                    self.ctx,
                    &reader,
                    &revision_work,
                    index,
                    Reach(reach.0),
                    None,
                    fallback_workers,
                )
            });
            let rerun = rerun_result?;
            let state_after = reader.work.consumed();
            let rev_after = revision_work.consumed();
            let state_used = state_after - state_before.min(state_after);
            let rev_used = rev_after - rev_before.min(rev_after);
            let stored_outcome = rerun.walk;
            let needed_bytes = estimate_walk_bytes(&stored_outcome, &trace);

            // Reserve ledger bytes with pool trim and deterministic later-fork eviction ladder.
            let reservation = loop {
                if let Some(res) = config.ledger.try_reserve(needed_bytes) {
                    break res;
                }
                if let Some((pool, _)) = &active_pool {
                    if pool.evict_unpinned_to_fit(needed_bytes) > 0 {
                        if let Some(res) = config.ledger.try_reserve(needed_bytes) {
                            break res;
                        }
                    }
                }
                if headroom.bytes() > 0 {
                    headroom.shrink(0);
                    if let Some(res) = config.ledger.try_reserve(needed_bytes) {
                        break res;
                    }
                }
                if config.ledger.budget_bytes() < SPECULATIVE_LEDGER_BYTES
                    || speculative_ledger.live_bytes() > spec_budget / 2
                {
                    if let Some((evicted_idx, evicted_fork)) = held_normal.pop_last() {
                        drop(evicted_fork);
                        #[cfg(test)]
                        LATER_FORK_EVICTIONS.fetch_add(1, Relaxed);
                        if evicted_idx > index && evicted_idx < parallel {
                            remaining_normal.insert(evicted_idx);
                        }
                        continue;
                    }
                    if let Some((evicted_idx, evicted_fork)) = held_heavy.pop_last() {
                        drop(evicted_fork);
                        #[cfg(test)]
                        LATER_FORK_EVICTIONS.fetch_add(1, Relaxed);
                        if evicted_idx > index && evicted_idx < parallel {
                            remaining_heavy.insert(evicted_idx);
                        }
                        continue;
                    }
                }
                let current_out: FastSet<WalkId> = out.iter().copied().collect();
                let mut protected = current_out.clone();
                if !config.pass1_spilled {
                    protected.extend(config.protected_roots.iter().copied());
                }
                if memo.evict_unrooted(&protected, arena) > 0 {
                    continue;
                }
                match config.authority {
                    ExecutionAuthority::SpeculativeWorker => {
                        return Err(ReadAbort::ReservationDenied);
                    }
                    ExecutionAuthority::GlobalCoordinator => {
                        if (config.on_pressure)(arena, memo, &current_out) {
                            config.pass1_spilled = true;
                            if let Some(res) = config.ledger.try_reserve(needed_bytes) {
                                break res;
                            }
                        }
                        let reservation = config.ledger.reserve_mandatory(needed_bytes);
                        if config.ledger.budget_bytes() != u64::MAX
                            && (needed_bytes > (spec_budget / 4) * 3
                                || speculative_ledger.live_bytes() > (spec_budget / 4) * 3)
                        {
                            serial_oversized = true;
                        }
                        break reservation;
                    }
                }
            };

            let exhausted = reader.work.exhausted() || revision_work.exhausted();
            let had_unrecorded_rejection = self.ctx.resource_refusal().is_some()
                || matches!(
                    &stored_outcome,
                    Err(reason)
                        if reason.contains("does not fit the decode's resource limits left")
                            && trace.additive_charges() == Some(([0, 0, 0], 0))
                );
            let cacheable =
                !rerun.cancelled && !exhausted && !trace.is_refused() && !had_unrecorded_rejection;
            let walk_id = arena.insert(StoredWalk {
                outcome: stored_outcome,
                state_work_used: state_used,
                rev_work_used: rev_used,
                trace,
                reservation,
            })?;
            memo.record_miss();
            commit_post(
                &reader,
                &revision_work,
                &mut reach,
                WorkAccounting::AlreadyDebited {
                    state: state_used,
                    revision: rev_used,
                },
                Some(rerun.stop),
                walk_id,
                key,
                cacheable,
                config.memo_enabled,
                arena,
                memo,
            );
            out.push(walk_id);
        }
        Ok(out)
    }
}

fn build_consumed_map<'o, 'h>(
    owners: &'o Consumed,
    head_consumed: &'h BTreeMap<u64, BodyId>,
) -> FastMap<&'h BodyId, &'o (ProductDefinitionId, Rule)> {
    let mut map = FastMap::with_capacity_and_hasher(
        owners.owners.len().min(head_consumed.len()),
        std::hash::BuildHasherDefault::default(),
    );
    for (key, owner) in &owners.owners {
        if let Some(value) = head_consumed.get(key) {
            map.insert(value, owner);
        }
    }
    map
}

fn entry_native_ref(entry: &Entry<'_>, histories: &[History<'_>]) -> Option<Identity> {
    let mut parts = entry.kind.parts();
    match (parts.next(), parts.next()) {
        (Some(part), None) => histories[part.history]
            .states
            .get(&part.state)
            .cloned()
            .and_then(native_record_id),
        _ => None,
    }
}

struct FinishContext<'a> {
    unstepped: &'a BTreeSet<&'a str>,
    named: &'a mut BTreeSet<EntityRef>,
    current: &'a ScopeCurrentView<'a>,
    delta_id: &'a EvaluationId,
    global: &'a Topology,
    entry: &'a Entry<'a>,
    inerts: Vec<&'a Entry<'a>>,
    histories: &'a [History<'a>],
    scope: &'a Scope,
    configuration: Option<&'a ConfigurationId>,
    bases: &'a mut BaseChain,
}

struct EarlierStatesQuery<'a> {
    entries: &'a [Entry<'a>],
    others: &'a [usize],
    start: &'a Start,
    space: &'a str,
    emitted: &'a [Planned],
    current: &'a BTreeSet<BodyId>,
    global: &'a Topology,
}

trait EmitBackend {
    type Step;
    type Carry;

    fn cursors(&self) -> Vec<usize> {
        Vec::new()
    }

    fn begin_step(&self) -> Self::Step;

    fn remove_owner(step: &mut Self::Step, body: BodyId);

    fn insert_owner(step: &mut Self::Step, body: BodyId, owner: ProductDefinitionId);

    fn skip_history(&self, at: usize, target: Option<RankedWant>, headed: bool) -> bool;

    fn advance_history(
        &mut self,
        at: usize,
        target: Option<RankedWant>,
        stream: &str,
        name: &str,
        step: &mut Self::Step,
        diff: impl FnOnce(
            &mut Self::Step,
            &FastMap<&BodyId, &(ProductDefinitionId, Rule)>,
            &[BodyId],
            &[BodyId],
        ) -> bool,
    ) -> Result<(), String>;

    fn carry_step(
        &self,
        reader: &Reader<'_, '_>,
        step: &mut Self::Step,
        carrying: &mut Carrying<'_, '_>,
    ) -> Result<Result<Self::Carry, String>, CodecError>;

    fn entity_count(&self, step: &Self::Step) -> u64;

    fn finish_step(
        &mut self,
        reader: &mut Reader<'_, '_>,
        step: Self::Step,
        carry: Self::Carry,
        fin: FinishContext<'_>,
    ) -> Result<(), CodecError>;
}

struct DeferredStepState {
    change_refs: Vec<ChangeRef>,
    owners: BTreeMap<BodyId, Option<ProductDefinitionId>>,
    names: BTreeMap<EntityRef, Option<NameEntry>>,
    source_refs: Vec<TargetRef>,
}

struct DeferredEmit<'a, 'c> {
    walk_ids: &'a [WalkId],
    arena: &'a WalkArena,
    empty_target: StoredTargetMeta,
    cursors: Vec<usize>,
    previous: Vec<(Option<RankedWant>, TargetRef)>,
    unnamed: Vec<bool>,
    consumed: Vec<FastMap<&'a BodyId, &'c (ProductDefinitionId, Rule)>>,
    walk_ok: Vec<bool>,
    items_out: &'a mut Vec<DeferredItem>,
    stated_bodies_out: &'a mut FastSet<BodyId>,
}

impl<'a, 'c> DeferredEmit<'a, 'c> {
    fn new(
        walk_ids: &'a [WalkId],
        arena: &'a WalkArena,
        chain: &Chain<'c, '_>,
        items_out: &'a mut Vec<DeferredItem>,
        stated_bodies_out: &'a mut FastSet<BodyId>,
    ) -> Self {
        let mut previous = Vec::with_capacity(walk_ids.len());
        let mut unnamed = Vec::with_capacity(walk_ids.len());
        let mut consumed = Vec::with_capacity(walk_ids.len());
        let mut walk_ok = Vec::with_capacity(walk_ids.len());
        for ((&walk_id, head), owners) in walk_ids.iter().zip(chain.heads).zip(chain.consumed) {
            let target = head.map(RankedWant::empty);
            match arena.get(walk_id).map(|w| &w.outcome) {
                Some(Ok(steps)) => {
                    walk_ok.push(true);
                    previous.push((target, TargetRef::First(walk_id)));
                    unnamed.push(steps.unnamed);
                    consumed.push(build_consumed_map(owners, &steps.read.head_consumed));
                }
                _ => {
                    walk_ok.push(false);
                    previous.push((target, TargetRef::Empty));
                    unnamed.push(false);
                    consumed.push(FastMap::default());
                }
            }
        }
        Self {
            walk_ids,
            arena,
            empty_target: StoredTargetMeta::default(),
            cursors: vec![0; walk_ids.len()],
            previous,
            unnamed,
            consumed,
            walk_ok,
            items_out,
            stated_bodies_out,
        }
    }
}

impl EmitBackend for DeferredEmit<'_, '_> {
    type Step = DeferredStepState;
    type Carry = FastMap<String, UnknownId>;

    fn cursors(&self) -> Vec<usize> {
        self.cursors.clone()
    }

    fn begin_step(&self) -> Self::Step {
        DeferredStepState {
            change_refs: Vec::new(),
            owners: BTreeMap::new(),
            names: BTreeMap::new(),
            source_refs: Vec::new(),
        }
    }

    fn remove_owner(step: &mut Self::Step, body: BodyId) {
        step.owners.insert(body, None);
    }

    fn insert_owner(step: &mut Self::Step, body: BodyId, owner: ProductDefinitionId) {
        step.owners.insert(body, Some(owner));
    }

    fn skip_history(&self, at: usize, target: Option<RankedWant>, headed: bool) -> bool {
        self.previous[at].0 == target && !self.unnamed[at] && (!headed || self.walk_ok[at])
    }

    fn advance_history(
        &mut self,
        at: usize,
        target: Option<RankedWant>,
        stream: &str,
        name: &str,
        step: &mut Self::Step,
        diff: impl FnOnce(
            &mut Self::Step,
            &FastMap<&BodyId, &(ProductDefinitionId, Rule)>,
            &[BodyId],
            &[BodyId],
        ) -> bool,
    ) -> Result<(), String> {
        let walk_id = self.walk_ids[at];
        let steps = match self.arena.get(walk_id).map(|w| &w.outcome) {
            Some(Ok(steps)) => steps,
            Some(Err(reason)) => return Err(format!("the history of {stream}: {reason}")),
            None => return Err(format!("the history of {stream} is not read")),
        };
        let change_idx = self.cursors[at];
        let next_ref = match steps.changes.get(change_idx) {
            Some(StoredChange::Stepped { delta, .. }) => {
                let change_ref = ChangeRef {
                    walk: walk_id,
                    change: change_idx,
                };
                self.cursors[at] += 1;
                if delta.is_some() {
                    step.change_refs.push(change_ref);
                }
                TargetRef::Change(change_ref)
            }
            Some(StoredChange::Failed(reason)) => {
                self.cursors[at] += 1;
                return Err(format!("state {name} of {stream}: {reason}"));
            }
            None => return Err(format!("state {name} of {stream} is not read")),
        };
        let before_meta = target_meta(self.arena, &self.empty_target, self.previous[at].1);
        let next_meta = target_meta(self.arena, &self.empty_target, next_ref);
        if next_meta.source.is_some() {
            step.source_refs.push(next_ref);
        }
        diff(
            step,
            &self.consumed[at],
            &before_meta.bodies,
            &next_meta.bodies,
        );
        self.previous[at] = (target, next_ref);
        self.unnamed[at] = false;
        Ok(())
    }

    fn carry_step(
        &self,
        reader: &Reader<'_, '_>,
        step: &mut Self::Step,
        carrying: &mut Carrying<'_, '_>,
    ) -> Result<Result<Self::Carry, String>, CodecError> {
        let sources = step
            .source_refs
            .iter()
            .filter_map(|&tref| {
                target_meta(self.arena, &self.empty_target, tref)
                    .source
                    .as_ref()
            })
            .collect::<Vec<_>>();
        reader.carry_deferred(self.arena, &step.change_refs, &sources, carrying)
    }

    fn entity_count(&self, step: &Self::Step) -> u64 {
        let mut record_count = 1_usize;
        for &change_ref in &step.change_refs {
            if let Some(delta) = self.arena.delta_ref(change_ref) {
                record_count += delta.records.len() + delta.removed.len();
            }
        }
        u64_from_index(record_count)
    }

    fn finish_step(
        &mut self,
        reader: &mut Reader<'_, '_>,
        mut step: Self::Step,
        rewrites: Self::Carry,
        fin: FinishContext<'_>,
    ) -> Result<(), CodecError> {
        let sources = step
            .source_refs
            .iter()
            .filter_map(|&tref| {
                target_meta(self.arena, &self.empty_target, tref)
                    .source
                    .as_ref()
            })
            .collect::<Vec<_>>();
        if !fin.current.names().is_empty() {
            let holds = |id: &str| {
                fin.unstepped.contains(id)
                    || self.previous.iter().any(|(_, tref)| {
                        target_meta(self.arena, &self.empty_target, *tref)
                            .named
                            .contains(id)
                    })
            };
            reader.names_deferred(
                (self.arena, &step.change_refs, fin.global),
                (&mut step.names, fin.named),
                fin.current,
                &holds,
                fin.delta_id,
            );
        }
        reader.notes_deferred(
            (self.arena, &step.change_refs, fin.global),
            &rewrites,
            fin.current.current(),
            &sources,
            fin.delta_id,
        )?;
        reader.projected_ends += sources
            .iter()
            .map(|source| source.projected_ends)
            .sum::<usize>();
        for &change_ref in &step.change_refs {
            if let Some(delta) = self.arena.delta_ref(change_ref) {
                self.stated_bodies_out.extend(
                    delta
                        .records
                        .bodies
                        .iter()
                        .map(|edit| edit.resolve(&fin.global.bodies).id.clone()),
                );
            }
        }
        let native_ref = entry_native_ref(fin.entry, fin.histories);
        let forwarded = fin.inerts.into_iter().map(|inert| (inert, None));
        let mut headers = Vec::with_capacity(forwarded.len() + 1);
        for (stated, native_ref) in forwarded.chain([(fin.entry, native_ref)]) {
            let id = evaluation_id(stated.stream, stated.record)?;
            headers.push(EvaluationHeader {
                id: id.clone(),
                scope: fin.scope.definition.clone(),
                configuration: fin.configuration.cloned(),
                of: Evaluated::State(Position::After(Member::Feature(stated.feature.clone()))),
                base: fin.bases.link(id)?,
                native_ref,
            });
        }
        let mut headers_iter = headers.into_iter();
        if let Some(first) = headers_iter.next() {
            self.items_out.push(DeferredItem::Stepped(DeferredStep {
                first,
                rest: headers_iter.collect(),
                delta: DeferredDelta {
                    changes: step.change_refs,
                    owners: step.owners,
                    names: step.names,
                    unknown_rewrites: rewrites,
                },
            }));
        }
        Ok(())
    }
}

struct EagerStepState {
    delta: StateDelta,
    source_indices: Vec<usize>,
}

struct EagerEmit<'a, 'c> {
    changes: Vec<Result<std::collections::VecDeque<Change>, &'a str>>,
    previous: Vec<(Option<RankedWant>, Target)>,
    unnamed: Vec<bool>,
    consumed: Vec<FastMap<&'a BodyId, &'c (ProductDefinitionId, Rule)>>,
    out: &'a mut Vec<Evaluation>,
}

impl<'a, 'c> EagerEmit<'a, 'c> {
    fn new(
        reads: &'a mut [Result<Walk, String>],
        chain: &Chain<'c, '_>,
        out: &'a mut Vec<Evaluation>,
    ) -> Self {
        let mut changes = Vec::with_capacity(reads.len());
        let mut previous = Vec::with_capacity(reads.len());
        let mut unnamed = Vec::with_capacity(reads.len());
        let mut consumed = Vec::with_capacity(reads.len());
        for ((read, head), owners) in reads.iter_mut().zip(chain.heads).zip(chain.consumed) {
            let target = head.map(RankedWant::empty);
            match read {
                Ok(walk) => {
                    changes.push(Ok(std::collections::VecDeque::from(std::mem::take(
                        &mut walk.steps.changes,
                    ))));
                    previous.push((target, std::mem::take(&mut walk.steps.first)));
                    unnamed.push(walk.steps.unnamed);
                    consumed.push(build_consumed_map(owners, &walk.read.head_consumed));
                }
                Err(reason) => {
                    changes.push(Err(reason.as_str()));
                    previous.push((target, Target::default()));
                    unnamed.push(false);
                    consumed.push(FastMap::default());
                }
            }
        }
        Self {
            changes,
            previous,
            unnamed,
            consumed,
            out,
        }
    }
}

impl EmitBackend for EagerEmit<'_, '_> {
    type Step = EagerStepState;
    type Carry = ();

    fn begin_step(&self) -> Self::Step {
        EagerStepState {
            delta: StateDelta::default(),
            source_indices: Vec::new(),
        }
    }

    fn remove_owner(step: &mut Self::Step, body: BodyId) {
        step.delta.owners.insert(body, None);
    }

    fn insert_owner(step: &mut Self::Step, body: BodyId, owner: ProductDefinitionId) {
        step.delta.owners.insert(body, Some(owner));
    }

    fn skip_history(&self, at: usize, target: Option<RankedWant>, headed: bool) -> bool {
        self.previous[at].0 == target && !self.unnamed[at] && (!headed || self.changes[at].is_ok())
    }

    fn advance_history(
        &mut self,
        at: usize,
        target: Option<RankedWant>,
        stream: &str,
        name: &str,
        step: &mut Self::Step,
        diff: impl FnOnce(
            &mut Self::Step,
            &FastMap<&BodyId, &(ProductDefinitionId, Rule)>,
            &[BodyId],
            &[BodyId],
        ) -> bool,
    ) -> Result<(), String> {
        let steps = match &mut self.changes[at] {
            Ok(steps) => steps,
            Err(reason) => return Err(format!("the history of {stream}: {reason}")),
        };
        let next = match steps.pop_front() {
            Some(Change::Stepped(mut change, next)) => {
                merge(&mut step.delta, &mut change);
                next
            }
            Some(Change::Failed(reason)) => {
                return Err(format!("state {name} of {stream}: {reason}"))
            }
            None => return Err(format!("state {name} of {stream} is not read")),
        };
        if next.source.is_some() {
            step.source_indices.push(at);
        }
        diff(
            step,
            &self.consumed[at],
            &self.previous[at].1.bodies,
            &next.bodies,
        );
        self.previous[at] = (target, next);
        self.unnamed[at] = false;
        Ok(())
    }

    fn carry_step(
        &self,
        reader: &Reader<'_, '_>,
        step: &mut Self::Step,
        carrying: &mut Carrying<'_, '_>,
    ) -> Result<Result<Self::Carry, String>, CodecError> {
        let sources = step
            .source_indices
            .iter()
            .filter_map(|&at| self.previous[at].1.source.as_ref())
            .collect::<Vec<_>>();
        reader.carry(&mut step.delta, &sources, carrying)
    }

    fn entity_count(&self, step: &Self::Step) -> u64 {
        u64_from_index(len(&step.delta.records) + step.delta.removed.len() + 1)
    }

    fn finish_step(
        &mut self,
        reader: &mut Reader<'_, '_>,
        mut step: Self::Step,
        (): Self::Carry,
        fin: FinishContext<'_>,
    ) -> Result<(), CodecError> {
        let sources = step
            .source_indices
            .iter()
            .filter_map(|&at| self.previous[at].1.source.as_ref())
            .collect::<Vec<_>>();
        if !fin.current.names().is_empty() {
            let holds = |id: &str| {
                fin.unstepped.contains(id)
                    || self
                        .previous
                        .iter()
                        .any(|(_, target)| target.named.contains(id))
            };
            reader.names(
                &mut step.delta,
                fin.named,
                fin.current,
                &holds,
                fin.delta_id,
            );
        }
        reader.notes(
            &step.delta.records,
            fin.current.current(),
            &sources,
            fin.delta_id,
        );
        sort(&mut step.delta.records);
        reader.projected_ends += sources
            .iter()
            .map(|source| source.projected_ends)
            .sum::<usize>();
        let native_ref = entry_native_ref(fin.entry, fin.histories);
        let forwarded = fin.inerts.into_iter().map(|inert| (inert, None));
        for (stated, native_ref) in forwarded.chain([(fin.entry, native_ref)]) {
            let id = evaluation_id(stated.stream, stated.record)?;
            self.out.push(Evaluation {
                configuration: fin.configuration.cloned(),
                content: Some(StateContent {
                    base: fin.bases.link(id.clone())?,
                    delta: std::mem::take(&mut step.delta),
                }),
                native_ref,
                ..Evaluation::new(
                    id,
                    fin.scope.definition.clone(),
                    Evaluated::State(Position::After(Member::Feature(stated.feature.clone()))),
                    EvaluationStatus::Current,
                )
            });
        }
        Ok(())
    }
}

impl Reader<'_, '_> {
    fn emit_with<E: EmitBackend>(
        &mut self,
        chain: &Chain<'_, '_>,
        configuration: Option<&ConfigurationId>,
        marks: &mut Marks,
        carried: &mut Vec<UnknownRecord>,
        backend: &mut E,
    ) -> Result<(Option<Stop>, Vec<usize>), CodecError> {
        let scope = self.scope;
        let current = chain.current;
        let unstepped = if current.names().is_empty() {
            BTreeSet::new()
        } else {
            #[cfg(test)]
            UNSTEPPED_SCANS.with(|c| c.set(c.get() + 1));

            current
                .current()
                .sorted_ids()
                .filter(|id| {
                    !chain
                        .histories
                        .iter()
                        .any(|history| id.starts_with(&history.space))
                })
                .collect::<BTreeSet<_>>()
        };
        let mut entries = current
            .owners()
            .iter()
            .filter(|(_, owner)| **owner != scope.definition)
            .map(|(body, owner)| (body.clone(), owner.clone()))
            .collect::<BTreeMap<_, _>>();
        let mut named = current.names().keys().cloned().collect::<BTreeSet<_>>();
        let mut carrying = Carrying::new(self.ir, carried, self.shared_ids, self.digests.clone());
        let limits = &self.ctx.policy().limits;
        let mut bases = BaseChain::new(StateBase::Current(scope.at.clone()), 0, limits);
        let mut prev_position: Option<usize> = chain
            .entries
            .iter()
            .filter(|candidate| candidate.current)
            .map(|candidate| candidate.position)
            .min();
        let mut owed = 0_u64;
        let headed = assumed_tails(chain.entries, chain.heads);
        let mut inert_entries: Vec<(usize, usize)> = chain
            .entries
            .iter()
            .enumerate()
            .filter(|(_, candidate)| {
                candidate.role == Role::Inert
                    && !candidate.current
                    && candidate.kind == Kind::NoState
                    && self.ir.is_stateless(candidate.feature, configuration) == Ok(false)
            })
            .map(|(entry_idx, candidate)| (candidate.position, entry_idx))
            .collect();
        inert_entries.sort_by_key(|&(pos, entry_idx)| (pos, std::cmp::Reverse(entry_idx)));
        let mut after_scratch = FastSet::default();
        let mut earlier_scratch = FastSet::default();
        for (index, planned) in chain.planned.iter().enumerate() {
            let entry = &chain.entries[planned.entry];
            let inerts: Vec<_> = match prev_position {
                Some(upper) if !inert_entries.is_empty() => {
                    let start = inert_entries.partition_point(|&(pos, _)| pos <= entry.position);
                    let end = inert_entries.partition_point(|&(pos, _)| pos < upper);
                    inert_entries[start..end]
                        .iter()
                        .rev()
                        .map(|&(_, entry_idx)| &chain.entries[entry_idx])
                        .collect()
                }
                _ => Vec::new(),
            };
            if bases.room() <= u64_from_index(inerts.len()) {
                return Ok((
                    Some(chain.stop(
                        index,
                        format!(
                            "the state chain ceiling {} is reached",
                            limits.max_state_chain_depth
                        ),
                    )),
                    backend.cursors(),
                ));
            }
            let mut step = backend.begin_step();
            let mut marking = Vec::new();
            for (at, target) in chain.wants[index].iter().enumerate() {
                if backend.skip_history(at, *target, headed[at].is_some()) {
                    continue;
                }
                let history = &chain.histories[at];
                let name = target.as_ref().map_or_else(
                    || "empty".to_owned(),
                    |target| stored_states::stored_id(target.state).to_string(),
                );
                let mut owner_error = None;
                let advanced = backend.advance_history(
                    at,
                    *target,
                    history.blob.stream,
                    &name,
                    &mut step,
                    |step, consumed, before, next| {
                        after_scratch.clear();
                        after_scratch.extend(next.iter().cloned());
                        for body in before.iter().filter(|body| !after_scratch.contains(*body)) {
                            if entries.remove(body).is_some() {
                                E::remove_owner(step, body.clone());
                            }
                        }
                        earlier_scratch.clear();
                        earlier_scratch.extend(before.iter().cloned());
                        for body in next.iter().filter(|body| !earlier_scratch.contains(*body)) {
                            let owner = if chain.held[at].contains(body) {
                                current.owners().get(body).map(|owner| (owner, None))
                            } else if let Some((owner, rule)) = consumed.get(body) {
                                Some((owner, (*rule != Rule::Container).then_some(*rule)))
                            } else {
                                chain.owners[at]
                                    .as_ref()
                                    .map(|owner| (owner, Some(Rule::Assumed)))
                            };
                            let Some((owner, rule)) = owner else {
                                owner_error = Some(format!(
                                    "the owner of body {body} of {} is not known",
                                    history.blob.stream
                                ));
                                return false;
                            };
                            if let Some(rule) = rule {
                                marking.push(((at, rule, owner.clone()), body.clone()));
                            }
                            if *owner != scope.definition {
                                E::insert_owner(step, body.clone(), owner.clone());
                                entries.insert(body.clone(), owner.clone());
                            }
                        }
                        true
                    },
                );
                if let Err(reason) = advanced {
                    return Ok((Some(chain.stop(index, reason)), backend.cursors()));
                }
                if let Some(reason) = owner_error {
                    return Ok((Some(chain.stop(index, reason)), backend.cursors()));
                }
            }
            let held = carrying.carried.len();
            let carry_result = match backend.carry_step(self, &mut step, &mut carrying)? {
                Ok(rewrites) => rewrites,
                Err(reason) => return Ok((Some(chain.stop(index, reason)), backend.cursors())),
            };
            let owing =
                attach_bound(&carrying.carried[held..]).and_then(|cost| owed.checked_add(cost));
            match owing.filter(|owing| {
                let remaining = self.ctx.retained_allowance();
                self.ctx.observe_retained_allowance(remaining, *owing);
                *owing <= remaining
            }) {
                Some(owing) => owed = owing,
                None => {
                    carrying.carried.truncate(held);
                    return Ok((
                        Some(
                            chain.stop(
                                index,
                                "its native records do not fit the retained-byte allowance left"
                                    .to_owned(),
                            ),
                        ),
                        backend.cursors(),
                    ));
                }
            }
            let count = backend.entity_count(&step);
            if let Err(reason) = stored_states::task(self.ctx, "the evaluation", |ctx| {
                ctx.charge_entities(count, "project F3D v11 history states")
                    .map(Ok)
            })? {
                carrying.carried.truncate(held);
                return Ok((Some(chain.stop(index, reason)), backend.cursors()));
            }
            let delta_owner = inerts.first().copied().unwrap_or(entry);
            let delta_id = evaluation_id(delta_owner.stream, delta_owner.record)?;
            backend.finish_step(
                self,
                step,
                carry_result,
                FinishContext {
                    unstepped: &unstepped,
                    named: &mut named,
                    current,
                    delta_id: &delta_id,
                    global: &carrying.ir.geometry,
                    entry,
                    inerts,
                    histories: chain.histories,
                    scope,
                    configuration,
                    bases: &mut bases,
                },
            )?;
            for (key, body) in marking {
                marks.entry(key).or_default().insert(body);
            }
            prev_position = Some(entry.position);
        }
        Ok((None, backend.cursors()))
    }

    /// Pushes the loss of each admission note of `sources` whose record
    /// `records` states from the state, where the current geometry holds
    /// no equal record, keyed by the evaluation `evaluation` (§3.2). Where
    /// `records` states such a helix curve, pushes one loss for each source
    /// whose decode states helix axes.
    fn notes(
        &mut self,
        records: &Topology,
        current: &Current<'_>,
        sources: &[&Source],
        evaluation: &EvaluationId,
    ) {
        let helices = records
            .procedural_curves
            .iter()
            .filter(|curve| matches!(curve.definition(), ProceduralCurveDefinition::Helix(_)))
            .map(|curve| curve.id.as_str())
            .collect::<HashSet<_>>();
        if !helices.is_empty() && !stated(records, current, &helices).is_empty() {
            for source in sources
                .iter()
                .filter(|source| source.helix_axes_assumed > 0)
            {
                self.losses.push(F3dLossCode::HelixAxisAssumed.note(format!(
                    "{evaluation}: {} helix curve record(s) of the stored state store the zero vector as the axis; each curve keeps its stored center, major, minor and pitch vectors, apex factor and interval, and its axis is stated as the unit vector of the stored major x minor.",
                    source.helix_axes_assumed
                )));
            }
        }
        let noted = sources
            .iter()
            .flat_map(|source| &source.notes)
            .map(Note::record)
            .collect::<HashSet<_>>();
        if noted.is_empty() {
            return;
        }
        let stated = stated(records, current, &noted);
        for note in sources.iter().flat_map(|source| &source.notes) {
            if stated.contains(note.record()) || matches!(note, Note::LineEndpointOffCarrier { .. })
            {
                self.losses
                    .push(note.loss(&format!("{evaluation} {}", note.record())));
            }
        }
    }

    fn carry_referenced_unknowns(
        &self,
        refs: BTreeSet<String>,
        held: &FastMap<&str, &UnknownRecord>,
        carrying: &mut Carrying<'_, '_>,
    ) -> Result<FastMap<String, UnknownId>, String> {
        let mut additions = Vec::new();
        let mut rewrites = FastMap::<String, UnknownId>::default();
        let ir = carrying.ir;
        let native = carrying.shared_ids.native(ir);
        let document = carrying.shared_ids.document(ir);
        let positions = &carrying.positions;
        let carried = &*carrying.carried;
        let digests = &mut carrying.digests;
        for id in refs {
            let unknown = held[id.as_str()];
            let Some(plan) = decide_carry(
                &id,
                unknown,
                self.fidelity,
                digests,
                |key| native.contains(key),
                |key| positions.get(key).map(|&index| &carried[index]),
            )?
            else {
                continue;
            };
            if let Some(candidate_id) = plan.rewrite {
                rewrites.insert(id, candidate_id);
            }
            let Some(record) = plan.record else {
                continue;
            };
            for link in record.links() {
                if !(document.contains(link.as_str())
                    || native.contains(link.as_str())
                    || self.fidelity.retained_record(link).is_some())
                {
                    return Err(format!(
                        "its native record {} links {link}, which the document does not hold",
                        record.id()
                    ));
                }
            }
            additions.push(record);
        }
        for unknown in additions {
            carrying
                .positions
                .entry(unknown.id().as_str().to_owned())
                .or_insert(carrying.carried.len());
            carrying.carried.push(unknown);
        }
        Ok(rewrites)
    }

    fn carry(
        &self,
        delta: &mut StateDelta,
        sources: &[&Source],
        carrying: &mut Carrying<'_, '_>,
    ) -> Result<Result<(), String>, CodecError> {
        let held = sources
            .iter()
            .flat_map(|source| &source.unknowns)
            .map(|unknown| (unknown.id().as_str(), unknown))
            .collect::<FastMap<_, _>>();
        if held.is_empty() {
            return Ok(Ok(()));
        }
        let refs = referenced_unknowns(self.ctx, &delta.records, &held)?;
        let rewrites = match self.carry_referenced_unknowns(refs, &held, carrying) {
            Ok(rewrites) => rewrites,
            Err(reason) => return Ok(Err(reason)),
        };
        if !rewrites.is_empty() {
            let lookup: FastMap<&str, UnknownId> = rewrites
                .iter()
                .map(|(k, v)| (k.as_str(), v.clone()))
                .collect();
            rewrite_unknown_references(&mut delta.records, &lookup)?;
        }
        Ok(Ok(()))
    }

    fn notes_deferred(
        &mut self,
        (arena, change_refs, global_geometry): (&WalkArena, &[ChangeRef], &Topology),
        rewrites: &FastMap<String, UnknownId>,
        current: &Current<'_>,
        sources: &[&StoredSourceMeta],
        evaluation: &EvaluationId,
    ) -> Result<(), CodecError> {
        let mut helices = HashSet::<&str>::new();
        for &change_ref in change_refs {
            if let Some(delta) = arena.delta_ref(change_ref) {
                for edit in &delta.records.procedural_curves {
                    let curve = edit.resolve(&global_geometry.procedural_curves);
                    if matches!(curve.definition(), ProceduralCurveDefinition::Helix(_)) {
                        helices.insert(curve.id.as_str());
                    }
                }
            }
        }
        if !helices.is_empty() {
            let mut has_stated_helix = false;
            for &change_ref in change_refs {
                if let Some(delta) = arena.delta_ref(change_ref) {
                    if !current
                        .stated_compact(&delta.records, global_geometry, &helices)
                        .is_empty()
                    {
                        has_stated_helix = true;
                        break;
                    }
                }
            }
            if has_stated_helix {
                for source in sources
                    .iter()
                    .filter(|source| source.helix_axes_assumed > 0)
                {
                    self.losses.push(F3dLossCode::HelixAxisAssumed.note(format!(
                        "{evaluation}: {} helix curve record(s) of the stored state store the zero vector as the axis; each curve keeps its stored center, major, minor and pitch vectors, apex factor and interval, and its axis is stated as the unit vector of the stored major x minor.",
                        source.helix_axes_assumed
                    )));
                }
            }
        }
        let noted = sources
            .iter()
            .flat_map(|source| &source.notes)
            .map(Note::record)
            .collect::<HashSet<_>>();
        if noted.is_empty() {
            return Ok(());
        }
        let mut stated_ids = FastSet::<String>::default();
        if rewrites.is_empty() {
            for &change_ref in change_refs {
                if let Some(delta) = arena.delta_ref(change_ref) {
                    for id in current.stated_compact(&delta.records, global_geometry, &noted) {
                        stated_ids.insert(id.to_owned());
                    }
                }
            }
        } else {
            let lookup: FastMap<&str, UnknownId> = rewrites
                .iter()
                .map(|(k, v)| (k.as_str(), v.clone()))
                .collect();
            for &change_ref in change_refs {
                if let Some(delta) = arena.delta_ref(change_ref) {
                    let mut cloned = delta.records.to_topology(global_geometry);
                    rewrite_unknown_references(&mut cloned, &lookup)?;
                    for id in stated(&cloned, current, &noted) {
                        stated_ids.insert(id.to_owned());
                    }
                }
            }
        }
        for note in sources.iter().flat_map(|source| &source.notes) {
            if stated_ids.contains(note.record())
                || matches!(note, Note::LineEndpointOffCarrier { .. })
            {
                self.losses
                    .push(note.loss(&format!("{evaluation} {}", note.record())));
            }
        }
        Ok(())
    }

    fn carry_deferred(
        &self,
        arena: &WalkArena,
        change_refs: &[ChangeRef],
        sources: &[&StoredSourceMeta],
        carrying: &mut Carrying<'_, '_>,
    ) -> Result<Result<FastMap<String, UnknownId>, String>, CodecError> {
        let held = sources
            .iter()
            .flat_map(|source| &source.unknowns)
            .map(|unknown| (unknown.id().as_str(), unknown))
            .collect::<FastMap<_, _>>();
        if held.is_empty() {
            return Ok(Ok(FastMap::default()));
        }
        let refs = collect_deferred_refs(
            self.ctx,
            arena,
            change_refs,
            sources.len(),
            &carrying.ir.geometry,
            &held,
        )?;
        Ok(self.carry_referenced_unknowns(refs, &held, carrying))
    }

    fn apply_names(
        &mut self,
        changed: &[&str],
        names_delta: &mut BTreeMap<EntityRef, Option<NameEntry>>,
        named: &mut BTreeSet<EntityRef>,
        current: &ScopeCurrentView<'_>,
        holds: &dyn Fn(&str) -> bool,
        evaluation: &EvaluationId,
    ) {
        for (entity, entry) in current.names() {
            let held = holds(entity.id());
            if held && !named.contains(entity) {
                names_delta.insert(entity.clone(), Some(entry.clone()));
                named.insert(entity.clone());
            } else if !held && named.remove(entity) {
                names_delta.insert(entity.clone(), None);
            }
            if held && changed.binary_search(&entity.id()).is_ok() {
                self.losses.push(F3dLossCode::HistoryStateNameInherited.note(format!(
                    "evaluation {evaluation}: {} keeps its current name, and the state changes its record.",
                    entity.id()
                )));
            }
        }
    }

    fn names_deferred(
        &mut self,
        (arena, change_refs, global_geometry): (&WalkArena, &[ChangeRef], &Topology),
        (names_delta, named): (
            &mut BTreeMap<EntityRef, Option<NameEntry>>,
            &mut BTreeSet<EntityRef>,
        ),
        current: &ScopeCurrentView<'_>,
        holds: &dyn Fn(&str) -> bool,
        evaluation: &EvaluationId,
    ) {
        if current.names().is_empty() {
            return;
        }
        let mut changed = Vec::new();
        for &change_ref in change_refs {
            if let Some(delta) = arena.delta_ref(change_ref) {
                (&delta.records, global_geometry).for_each_id(|id| changed.push(id));
            }
        }
        changed.sort_unstable();
        changed.dedup();
        self.apply_names(&changed, names_delta, named, current, holds, evaluation);
    }

    fn names(
        &mut self,
        delta: &mut StateDelta,
        named: &mut BTreeSet<EntityRef>,
        current: &ScopeCurrentView<'_>,
        holds: &dyn Fn(&str) -> bool,
        evaluation: &EvaluationId,
    ) {
        if current.names().is_empty() {
            return;
        }
        let changed = sorted_topology_ids(&delta.records);
        self.apply_names(
            &changed,
            &mut delta.names,
            named,
            current,
            holds,
            evaluation,
        );
    }
}

struct Carrying<'r, 'c> {
    ir: &'r CadIr,
    carried: &'c mut Vec<UnknownRecord>,
    positions: FastMap<String, usize>,
    shared_ids: &'r SharedDocumentIds,
    digests: DigestCache,
}

impl<'r, 'c> Carrying<'r, 'c> {
    fn new(
        ir: &'r CadIr,
        carried: &'c mut Vec<UnknownRecord>,
        shared_ids: &'r SharedDocumentIds,
        digests: DigestCache,
    ) -> Self {
        let mut positions = FastMap::with_capacity_and_hasher(
            carried.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for (at, unknown) in carried.iter().enumerate() {
            positions
                .entry(unknown.id().as_str().to_owned())
                .or_insert(at);
        }
        Self {
            ir,
            carried,
            positions,
            shared_ids,
            digests,
        }
    }
}

fn native_ids(token: NativeToken, ir: &CadIr) -> PackedIdSet {
    PackedIdSet::from_iter(
        ir.native
            .own(token)
            .and_then(|namespace| namespace.arenas().get("unknowns"))
            .into_iter()
            .flatten()
            .map(cadmpeg_ir::native::NativeRecord::id),
    )
}

fn geometry_id_set(topology: &Topology) -> PackedIdSet {
    let mut ids = Vec::new();
    topology.for_each_id(|id| ids.push(id));
    PackedIdSet::from_iter(ids)
}

const DIGEST_CACHE_ENTRY_MAX_BYTES: usize = 64 * 1024;
// resource-cap: MAX_DIGEST_CACHE_BYTES = N
const MAX_DIGEST_CACHE_BYTES: usize = 16 << 20;

const RETAIN_SMBH_HISTORIES_LIMIT: usize = 4;
const RETAIN_SMBH_BYTES_LIMIT: usize = 48 << 20;

type DigestMap = FastMap<String, (u64, Vec<u8>, String)>;

fn fast_payload_hash(bytes: &[u8]) -> u64 {
    use std::hash::{BuildHasher, Hasher};

    let mut hasher = cadmpeg_ir::identity_hash::FastBuildHasher::default().build_hasher();
    hasher.write_usize(bytes.len());
    if bytes.len() <= 64 {
        hasher.write(bytes);
    } else {
        let tail = bytes.len() - 8;
        hasher.write(&bytes[..8]);
        hasher.write(&bytes[tail / 4..tail / 4 + 8]);
        hasher.write(&bytes[tail / 2..tail / 2 + 8]);
        hasher.write(&bytes[(tail / 4) * 3..(tail / 4) * 3 + 8]);
        hasher.write(&bytes[tail..]);
    }
    hasher.finish()
}

struct DigestCacheState {
    by_id: DigestMap,
    reservation: MemoryReservation,
}

struct DigestCacheInner {
    state: std::sync::Mutex<DigestCacheState>,
    cap_bytes: usize,
    total_bytes: AtomicUsize,
}

#[derive(Clone)]
struct DigestCache {
    inner: Arc<DigestCacheInner>,
}

impl Default for DigestCache {
    fn default() -> Self {
        Self::with_cap(MAX_DIGEST_CACHE_BYTES)
    }
}

fn digest_entry_bytes(id_len: usize, payload_len: usize, digest_len: usize) -> Option<usize> {
    id_len.checked_add(payload_len)?.checked_add(digest_len)
}

impl DigestCache {
    fn with_cap(cap_bytes: usize) -> Self {
        let ledger = MemoryLedger::unlimited();
        Self::with_ledger(&ledger, cap_bytes)
    }

    fn with_ledger(ledger: &MemoryLedger, cap_bytes: usize) -> Self {
        Self {
            inner: Arc::new(DigestCacheInner {
                state: std::sync::Mutex::new(DigestCacheState {
                    by_id: FastMap::default(),
                    reservation: MemoryReservation::empty(ledger),
                }),
                cap_bytes,
                total_bytes: AtomicUsize::new(0),
            }),
        }
    }

    #[cfg(test)]
    fn total_bytes(&self) -> usize {
        self.inner.total_bytes.load(Relaxed)
    }

    #[cfg(test)]
    fn reserved_bytes(&self) -> u64 {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .reservation
            .bytes()
    }

    fn sha256_hex(&mut self, id: &str, bytes: &[u8]) -> String {
        if bytes.len() > DIGEST_CACHE_ENTRY_MAX_BYTES || bytes.len() > self.inner.cap_bytes {
            return cadmpeg_ir::hash::sha256_hex(bytes);
        }
        let fast_hash = fast_payload_hash(bytes);
        {
            let guard = self
                .inner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((cached_hash, cached_bytes, digest)) = guard.by_id.get(id) {
                if cached_bytes.len() == bytes.len()
                    && *cached_hash == fast_hash
                    && cached_bytes.as_slice() == bytes
                {
                    return digest.clone();
                }
            }
        }
        let digest = cadmpeg_ir::hash::sha256_hex(bytes);
        let Some(entry_bytes) = digest_entry_bytes(id.len(), bytes.len(), digest.len()) else {
            return digest;
        };
        if entry_bytes > self.inner.cap_bytes {
            return digest;
        }
        let mut guard = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let current_total = self.inner.total_bytes.load(Relaxed);
        if let Some((existing_hash, existing_bytes, existing_digest)) = guard.by_id.get(id) {
            if existing_bytes.len() == bytes.len()
                && *existing_hash == fast_hash
                && existing_bytes.as_slice() == bytes
            {
                return existing_digest.clone();
            }
            let old_bytes =
                digest_entry_bytes(id.len(), existing_bytes.len(), existing_digest.len())
                    .unwrap_or(0);
            if let Some(next_total) = current_total
                .checked_sub(old_bytes)
                .and_then(|base| base.checked_add(entry_bytes))
            {
                if next_total <= self.inner.cap_bytes
                    && guard.reservation.resize(u64_from_index(next_total))
                {
                    guard
                        .by_id
                        .insert(id.to_owned(), (fast_hash, bytes.to_vec(), digest.clone()));
                    self.inner.total_bytes.store(next_total, Relaxed);
                }
            }
        } else if let Some(next_total) = current_total
            .checked_add(entry_bytes)
            .filter(|&next| next <= self.inner.cap_bytes)
        {
            if guard.reservation.resize(u64_from_index(next_total)) {
                guard
                    .by_id
                    .insert(id.to_owned(), (fast_hash, bytes.to_vec(), digest.clone()));
                self.inner.total_bytes.store(next_total, Relaxed);
            }
        }
        digest
    }
}

fn rewrite_solved_surface_unknown(
    geom: &mut SolvedSurfaceGeometry,
    rewrites: &FastMap<&str, UnknownId>,
) -> Result<(), CodecError> {
    match geom {
        SolvedSurfaceGeometry::Unknown {
            record: Some(record),
        } => {
            if let Some(target) = rewrites.get(record.as_str()) {
                *record = target.clone();
            }
        }
        SolvedSurfaceGeometry::Transformed(placed)
            if solved_surface_has_unknown_rewrite(placed.basis(), rewrites) =>
        {
            let mut basis = placed.basis().clone();
            rewrite_solved_surface_unknown(&mut basis, rewrites)?;
            *placed = PlacedSurface::try_new(Box::new(basis), *placed.transform())
                .map_err(CodecError::malformed)?;
        }
        _ => {}
    }
    Ok(())
}

fn solved_surface_has_unknown_rewrite(
    geom: &SolvedSurfaceGeometry,
    rewrites: &FastMap<&str, UnknownId>,
) -> bool {
    match geom {
        SolvedSurfaceGeometry::Unknown {
            record: Some(record),
        } => rewrites.contains_key(record.as_str()),
        SolvedSurfaceGeometry::Transformed(placed) => {
            solved_surface_has_unknown_rewrite(placed.basis(), rewrites)
        }
        _ => false,
    }
}

fn rewrite_solved_curve_unknown(
    geom: &mut SolvedCurveGeometry,
    rewrites: &FastMap<&str, UnknownId>,
) -> Result<(), CodecError> {
    match geom {
        SolvedCurveGeometry::Unknown {
            record: Some(record),
        } => {
            if let Some(target) = rewrites.get(record.as_str()) {
                *record = target.clone();
            }
        }
        SolvedCurveGeometry::Transformed(placed)
            if solved_curve_has_unknown_rewrite(placed.basis(), rewrites) =>
        {
            let mut basis = placed.basis().clone();
            rewrite_solved_curve_unknown(&mut basis, rewrites)?;
            *placed = PlacedCurve::try_new(Box::new(basis), *placed.transform())
                .map_err(CodecError::malformed)?;
        }
        _ => {}
    }
    Ok(())
}

fn solved_curve_has_unknown_rewrite(
    geom: &SolvedCurveGeometry,
    rewrites: &FastMap<&str, UnknownId>,
) -> bool {
    match geom {
        SolvedCurveGeometry::Unknown {
            record: Some(record),
        } => rewrites.contains_key(record.as_str()),
        SolvedCurveGeometry::Transformed(placed) => {
            solved_curve_has_unknown_rewrite(placed.basis(), rewrites)
        }
        _ => false,
    }
}

fn rewrite_unknown_references(
    records: &mut Topology,
    rewrites: &FastMap<&str, UnknownId>,
) -> Result<(), CodecError> {
    if rewrites.is_empty() {
        return Ok(());
    }
    for surface in &mut records.surfaces {
        match &mut surface.geometry {
            SurfaceGeometry::Solved(geom)
            | SurfaceGeometry::Procedural {
                cache: Some(geom), ..
            } => rewrite_solved_surface_unknown(geom, rewrites)?,
            SurfaceGeometry::Procedural { cache: None, .. } => {}
        }
    }
    for curve in &mut records.curves {
        match &mut curve.geometry {
            CurveGeometry::Solved(geom)
            | CurveGeometry::Procedural {
                cache: Some(geom), ..
            } => rewrite_solved_curve_unknown(geom, rewrites)?,
            CurveGeometry::Procedural { cache: None, .. } => {}
        }
    }
    for surface in &mut records.procedural_surfaces {
        surface.edit_definition(|def| {
            if let ProceduralSurfaceDefinition::Unknown {
                record: Some(record),
                ..
            } = def
            {
                if let Some(target) = rewrites.get(record.as_str()) {
                    *record = target.clone();
                }
            }
        });
    }
    for curve in &mut records.procedural_curves {
        curve.edit_definition(|def| {
            if let ProceduralCurveDefinition::Unknown {
                record: Some(record),
                ..
            } = def
            {
                if let Some(target) = rewrites.get(record.as_str()) {
                    *record = target.clone();
                }
            }
        });
    }
    Ok(())
}

trait CarrierRecordView {
    fn try_visit_carrier_references(
        &self,
        ctx: &DecodeContext<'_>,
        f: &mut impl FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError>;
}

impl CarrierRecordView for Topology {
    fn try_visit_carrier_references(
        &self,
        ctx: &DecodeContext<'_>,
        f: &mut impl FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        macro_rules! visit {
            ($($field:ident),*) => {$(
                for record in &self.$field {
                    record.visit_references(ctx, f)?;
                }
            )*};
        }
        visit!(
            surfaces,
            curves,
            pcurves,
            procedural_surfaces,
            procedural_curves
        );
        Ok(())
    }
}

impl CarrierRecordView for (&CompactTopologyEdits, &Topology) {
    fn try_visit_carrier_references(
        &self,
        ctx: &DecodeContext<'_>,
        f: &mut impl FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let (edits, global_geometry) = *self;
        macro_rules! visit {
            ($($field:ident),*) => {$(
                for edit in &edits.$field {
                    edit.resolve(&global_geometry.$field).visit_references(ctx, f)?;
                }
            )*};
        }
        visit!(
            surfaces,
            curves,
            pcurves,
            procedural_surfaces,
            procedural_curves
        );
        Ok(())
    }
}

fn referenced_unknowns<V: CarrierRecordView>(
    ctx: &DecodeContext<'_>,
    view: &V,
    held: &FastMap<&str, &UnknownRecord>,
) -> Result<BTreeSet<String>, CodecError> {
    let mut referenced = BTreeSet::new();
    view.try_visit_carrier_references(ctx, &mut |target| {
        if held.contains_key(target) {
            referenced.insert(target.to_owned());
        }
        Ok(())
    })?;
    Ok(referenced)
}

struct CarryPlan {
    rewrite: Option<UnknownId>,
    record: Option<UnknownRecord>,
}

fn collect_deferred_refs(
    ctx: &DecodeContext<'_>,
    arena: &WalkArena,
    change_refs: &[ChangeRef],
    source_count: usize,
    global_geometry: &Topology,
    held: &FastMap<&str, &UnknownRecord>,
) -> Result<BTreeSet<String>, CodecError> {
    let mut refs = BTreeSet::new();
    for &change_ref in change_refs {
        if let Some(delta) = arena.delta_ref(change_ref) {
            if source_count == 1 {
                if let Some(cached) = &delta.referenced {
                    refs.extend(cached.iter().cloned());
                    continue;
                }
            }
            refs.extend(referenced_unknowns(
                ctx,
                &(&delta.records, global_geometry),
                held,
            )?);
        }
    }
    Ok(refs)
}

fn decide_carry<'a>(
    id: &str,
    unknown: &UnknownRecord,
    fidelity: &SourceFidelity,
    digests: &mut DigestCache,
    is_native: impl Fn(&str) -> bool,
    lookup: impl Fn(&str) -> Option<&'a UnknownRecord>,
) -> Result<Option<CarryPlan>, String> {
    match resolve_carry_id(id, unknown, fidelity, digests, is_native, lookup) {
        CarryChoice::Reuse => Ok(None),
        CarryChoice::Keep => Ok(Some(CarryPlan {
            rewrite: None,
            record: Some(unknown.clone()),
        })),
        CarryChoice::Rewrite(candidate_id, needs_add) => {
            let record = needs_add.then(|| {
                let mut renamed = unknown.clone();
                renamed.set_id(candidate_id.clone());
                renamed
            });
            Ok(Some(CarryPlan {
                rewrite: Some(candidate_id),
                record,
            }))
        }
        CarryChoice::Conflict(reason) => Err(reason),
    }
}

struct CarryStop<'r, 'c, 'task> {
    ctx: &'task DecodeContext<'c>,
    ir: &'r CadIr,
    fidelity: &'r SourceFidelity,
    shared_ids: &'r SharedDocumentIds,
    carried: FastMap<String, UnknownRecord>,
    digests: DigestCache,
}

impl StepStop for CarryStop<'_, '_, '_> {
    fn stops(&mut self, change: &mut CompactChangeDelta, source: &Source) -> bool {
        let held = source
            .unknowns
            .iter()
            .map(|unknown| (unknown.id().as_str(), unknown))
            .collect::<FastMap<_, _>>();
        if held.is_empty() {
            return false;
        }
        let Ok(referenced) =
            referenced_unknowns(self.ctx, &(&change.records, &self.ir.geometry), &held)
        else {
            return false;
        };
        change.referenced = Some(referenced.iter().cloned().collect());
        let native = self.shared_ids.native(self.ir);
        for id in referenced {
            let unknown = held[id.as_str()];
            match decide_carry(
                &id,
                unknown,
                self.fidelity,
                &mut self.digests,
                |key| native.contains(key),
                |key| self.carried.get(key),
            ) {
                Ok(None | Some(CarryPlan { record: None, .. })) => {}
                Ok(Some(CarryPlan {
                    record: Some(record),
                    ..
                })) => {
                    self.carried.insert(record.id().as_str().to_owned(), record);
                }
                Err(_) => return true,
            }
        }
        false
    }
}

#[derive(Clone, Copy)]
struct Reach(usize);

impl Default for Reach {
    fn default() -> Self {
        Self(usize::MAX)
    }
}

impl Reach {
    fn targets(
        self,
        head: Option<RankedWant>,
        wants: &[Vec<Option<RankedWant>>],
        at: usize,
        unnamed: bool,
    ) -> (Vec<Option<RankedWant>>, Vec<usize>) {
        let (mut targets, mut items) = targets(head, wants, at, unnamed);
        items.truncate(items.partition_point(|item| *item <= self.0));
        targets.truncate(items.len() + 1);
        (targets, items)
    }

    #[cfg(test)]
    fn walked(
        &mut self,
        walk: &Result<Walk, String>,
        items: &[usize],
        head: Option<RankedWant>,
        wants: &[Vec<Option<RankedWant>>],
        at: usize,
    ) {
        let stop = match walk {
            Ok(walk) => walk.steps.stops_at.map(|change| items[change]),
            Err(_) => wants.iter().position(|wants| wants[at] != head),
        };
        if let Some(stop) = stop {
            self.0 = self.0.min(stop);
        }
    }

    fn walked_stored(
        &mut self,
        walk: &Result<StoredWalkSteps, String>,
        items: &[usize],
        head: Option<RankedWant>,
        wants: &[Vec<Option<RankedWant>>],
        at: usize,
    ) {
        let stop = match walk {
            Ok(steps) => steps.stops_at.map(|change| items[change]),
            Err(_) => wants.iter().position(|wants| wants[at] != head),
        };
        if let Some(stop) = stop {
            self.0 = self.0.min(stop);
        }
    }
}

fn targets(
    head: Option<RankedWant>,
    wants: &[Vec<Option<RankedWant>>],
    at: usize,
    unnamed: bool,
) -> (Vec<Option<RankedWant>>, Vec<usize>) {
    let mut out = vec![head];
    let mut items = Vec::new();
    if unnamed && head.is_some() && wants.first().is_some_and(|wants| wants[at] == head) {
        out.push(head);
        items.push(0);
    }
    for (item, wants) in wants.iter().enumerate() {
        if out.last() != Some(&wants[at]) {
            out.push(wants[at]);
            items.push(item);
        }
    }
    (out, items)
}

fn merge(delta: &mut StateDelta, change: &mut StateDelta) {
    fn append<T>(into: &mut Vec<T>, from: &mut Vec<T>) {
        if into.is_empty() {
            *into = std::mem::take(from);
        } else {
            into.append(from);
        }
    }
    macro_rules! extend {
        ($($field:ident $arm:ident),*) => {
            $(append(&mut delta.records.$field, &mut change.records.$field);)*
        };
    }
    topology_arenas!(extend);
    append(&mut delta.removed, &mut change.removed);
}

pub(crate) fn attach_bound(records: &[UnknownRecord]) -> Option<u64> {
    let text = |length: usize| u64_from_index(length).checked_mul(6);
    records.iter().try_fold(0_u64, |total, record| {
        let id = text(record.id().as_str().len())?.checked_add(32)?;
        let links = record.links().iter().try_fold(0_u64, |sum, link| {
            sum.checked_add(text(link.len())?)?.checked_add(3)
        })?;
        total.checked_add(id)?.checked_add(links)
    })
}

fn same_bytes(retained: &RetainedSourceRecord, unknown: &UnknownRecord) -> bool {
    match (retained.data(), unknown.data()) {
        (Some(retained), Some(unknown)) => retained == unknown,
        (None, Some(unknown)) => retained.sha256() == cadmpeg_ir::hash::sha256_hex(unknown),
        (_, None) => false,
    }
}

enum CarryChoice {
    Reuse,
    Keep,
    Rewrite(cadmpeg_ir::ids::UnknownId, bool),
    Conflict(String),
}

fn resolve_carry_id<'a>(
    id: &str,
    unknown: &UnknownRecord,
    fidelity: &SourceFidelity,
    digests: &mut DigestCache,
    mut native: impl FnMut(&str) -> bool,
    carried: impl Fn(&str) -> Option<&'a UnknownRecord>,
) -> CarryChoice {
    let reason = if let Some(retained) = fidelity.retained_record(id) {
        if same_bytes(retained, unknown) {
            return CarryChoice::Reuse;
        }
        format!("its native record {id} differs from the document's record {id}")
    } else if native(id) {
        return CarryChoice::Conflict(format!(
            "the document holds its native record {id} without its bytes"
        ));
    } else if let Some(earlier) = carried(id) {
        if earlier.data().is_some() && earlier.data() == unknown.data() {
            return CarryChoice::Reuse;
        }
        format!("two states hold the native record {id} with different bytes")
    } else {
        return CarryChoice::Keep;
    };
    let Some(bytes) = unknown.data() else {
        return CarryChoice::Conflict(reason);
    };
    let digest = digests.sha256_hex(id, bytes);
    for len in [16_usize, 64_usize] {
        let Some(candidate_id) = content_qualified_id(id, &digest, len) else {
            break;
        };
        let key = candidate_id.as_str();
        if let Some(retained) = fidelity.retained_record(key) {
            if same_bytes(retained, unknown) {
                return CarryChoice::Rewrite(candidate_id, false);
            }
            continue;
        }
        if native(key) {
            continue;
        }
        if let Some(earlier) = carried(key) {
            if earlier.data().is_some() && earlier.data() == Some(bytes) {
                return CarryChoice::Rewrite(candidate_id, false);
            }
            continue;
        }
        return CarryChoice::Rewrite(candidate_id, true);
    }
    CarryChoice::Conflict(reason)
}

fn content_qualified_id(id: &str, digest: &str, len: usize) -> Option<cadmpeg_ir::ids::UnknownId> {
    cadmpeg_ir::ids::UnknownId::mint(format!("{id}.s{}", &digest[..len])).ok()
}

fn scope_history(
    histories: &[History<'_>],
    tail: &Tail<'_>,
    mut candidates: impl Iterator<Item = usize>,
) -> Option<usize> {
    let bound = tail.history?;
    candidates.find(|index| is_history_of_blob(bound, histories[*index].name))
}

fn bind(histories: &[History<'_>], tail: &Tail<'_>, state: i64) -> Kind {
    let stored = histories
        .iter()
        .enumerate()
        .filter(|(_, history)| history.states.contains_key(&state))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let history = match stored.as_slice() {
        [] if state == 0
            && histories.iter().any(|history| {
                history
                    .states
                    .contains_key(&stored_states::UNNUMBERED_HEAD)
            }) =>
        {
            return Kind::Unresolved(
                "it stores the state id 0, which is the identity of a history head that no item is taken to commit"
                    .to_owned(),
            )
        }
        [] => return Kind::Unresolved(format!("the file stores no state {state}")),
        [one] => Some(*one),
        _ => scope_history(histories, tail, stored.iter().copied()),
    };
    let Some(history) = history else {
        return Kind::Ambiguous {
            state,
            stored,
            previous: tail.previous,
            contested: None,
        };
    };
    Kind::Bound {
        history,
        state,
        previous: before(&histories[history].states, state, tail.previous),
    }
}

const HEAVY_WS_BUDGET: u64 = 640 << 20;
const HEAVY_WAVE_RAW_BYTES_CAP: u64 = 52 << 20;
const LARGE_HEAVY_BLOB_BYTES: usize = 32 << 20;
const EXTREME_HEAVY_BLOB_BYTES: usize = 128 << 20;

fn heavy_concurrency_plan(
    workers: usize,
    heavy_count: usize,
    max_heavy_blob: usize,
) -> (usize, usize) {
    if workers <= 1 || heavy_count < 2 {
        return (1, 1);
    }
    let ws_cap = if max_heavy_blob >= EXTREME_HEAVY_BLOB_BYTES {
        1
    } else {
        let (min_cap, max_cap) = if max_heavy_blob >= LARGE_HEAVY_BLOB_BYTES {
            (1, 4)
        } else {
            (2, 8)
        };
        u64_from_index(max_heavy_blob)
            .checked_mul(7)
            .map(|ws| (ws / 2).max(64 << 20))
            .and_then(|est_ws| usize::try_from(HEAVY_WS_BUDGET / est_ws).ok())
            .map_or(1, |n| n.clamp(min_cap, max_cap))
    };
    let heavy_concurrent = (workers / 2).clamp(2, 4).min(workers).min(ws_cap);
    let heavy_wave_cap = heavy_concurrent;
    (heavy_concurrent, heavy_wave_cap)
}

#[cfg(test)]
fn heavy_inner_workers_for(outer_workers: usize, active_heavy: usize) -> usize {
    if outer_workers <= 1 {
        return 1;
    }
    (outer_workers / active_heavy.max(1))
        .clamp(2, 6)
        .min(outer_workers)
}

fn dynamic_heavy_inner_workers(outer_workers: usize, active_outer: usize) -> usize {
    if outer_workers <= 1 {
        return 1;
    }
    (outer_workers / active_outer.max(1)).clamp(2, outer_workers)
}

const STREAM_NORMAL_WINDOW: u64 = 16 << 20;

struct CompletedStreamFork {
    outcome: SpeculativeOutcome,
    trace: DecodeTrace,
}

enum HeldFork {
    Stream(CompletedStreamFork),
}

impl HeldFork {
    fn outcome(&self) -> &SpeculativeOutcome {
        match self {
            Self::Stream(fork) => &fork.outcome,
        }
    }
}

struct StreamDispatch {
    heavy_queue: Vec<usize>,
    normal_queue: BTreeSet<usize>,
    completed: BTreeMap<usize, Option<CompletedStreamFork>>,
    running_heavy: usize,
    running_heavy_raw: u64,
    normal_inflight_weight: u64,
    active_workers: usize,
    live_helpers: usize,
    started_helpers: usize,
    next_commit: usize,
    lookahead: usize,
    #[cfg(test)]
    tranche_claimed: usize,
    #[cfg(test)]
    tranche_cap: usize,
    stop: bool,
}

struct ClaimedItem {
    index: usize,
    is_heavy: bool,
    blob_bytes: u64,
    item_workers: usize,
    #[cfg(test)]
    new_tranche: bool,
}

struct HelperGuard<'a> {
    dispatch: &'a std::sync::Mutex<StreamDispatch>,
    cv: &'a std::sync::Condvar,
}

impl Drop for HelperGuard<'_> {
    fn drop(&mut self) {
        let mut st = self
            .dispatch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        st.live_helpers = st.live_helpers.abs_diff(1);
        drop(st);
        self.cv.notify_all();
    }
}

impl StreamDispatch {
    fn claim(
        &mut self,
        histories: &[History<'_>],
        heavy_concurrent: usize,
        outer_workers: usize,
    ) -> Option<ClaimedItem> {
        if self.stop {
            return None;
        }
        // 1. Prioritize heavy histories LPT up to `heavy_concurrent` and
        //    `HEAVY_WAVE_RAW_BYTES_CAP`.
        if self.running_heavy < heavy_concurrent && !self.heavy_queue.is_empty() {
            let pick_pos = self.heavy_queue.iter().position(|&idx| {
                let blob_bytes = u64_from_index(histories[idx].blob.len());
                self.running_heavy == 0
                    || self
                        .running_heavy_raw
                        .checked_add(blob_bytes)
                        .is_some_and(|next| next <= HEAVY_WAVE_RAW_BYTES_CAP)
            });
            if let Some(pos) = pick_pos {
                let index = self.heavy_queue.remove(pos);
                let blob_bytes = u64_from_index(histories[index].blob.len());
                let next_raw = if self.running_heavy == 0 {
                    blob_bytes
                } else {
                    let Some(sum) = self.running_heavy_raw.checked_add(blob_bytes) else {
                        self.heavy_queue.insert(pos, index);
                        return None;
                    };
                    sum
                };
                self.running_heavy += 1;
                self.running_heavy_raw = next_raw;
                self.active_workers += 1;
                // Estimate how many heavy histories can run concurrently right now
                // so inner workers never oversubscribe (`F3`).
                let mut fit_heavy = self.running_heavy;
                let mut fit_raw = self.running_heavy_raw;
                for &cand in &self.heavy_queue {
                    if fit_heavy >= heavy_concurrent {
                        break;
                    }
                    let cb = u64_from_index(histories[cand].blob.len());
                    if let Some(next_raw) = fit_raw.checked_add(cb) {
                        if next_raw <= HEAVY_WAVE_RAW_BYTES_CAP {
                            fit_heavy += 1;
                            fit_raw = next_raw;
                        }
                    }
                }
                let item_workers = dynamic_heavy_inner_workers(outer_workers, fit_heavy.max(1));
                #[cfg(test)]
                let new_tranche = {
                    let crossed = self.tranche_claimed > 0
                        && self.tranche_claimed.is_multiple_of(self.tranche_cap.max(1));
                    self.tranche_claimed += 1;
                    crossed
                };
                return Some(ClaimedItem {
                    index,
                    is_heavy: true,
                    blob_bytes,
                    item_workers,
                    #[cfg(test)]
                    new_tranche,
                });
            }
        }
        // 2. Claim lowest-index normal history within lookahead window and STREAM_NORMAL_WINDOW.
        if let Some(&cand) = self.normal_queue.iter().next() {
            let blob_bytes = u64_from_index(histories[cand].blob.len());
            let within_lookahead = self
                .next_commit
                .checked_add(self.lookahead)
                .is_none_or(|end| cand < end);
            let next_weight = if self.normal_inflight_weight == 0 {
                Some(blob_bytes)
            } else {
                self.normal_inflight_weight
                    .checked_add(blob_bytes)
                    .filter(|&next| next <= STREAM_NORMAL_WINDOW)
            };
            if within_lookahead {
                if let Some(next_weight) = next_weight {
                    self.normal_queue.remove(&cand);
                    self.normal_inflight_weight = next_weight;
                    self.active_workers += 1;
                    let item_workers = if self.active_workers < outer_workers
                        && self.heavy_queue.is_empty()
                        && self.normal_queue.is_empty()
                    {
                        (outer_workers / self.active_workers.max(1)).clamp(1, 4)
                    } else {
                        1
                    };
                    #[cfg(test)]
                    let new_tranche = {
                        let crossed = self.tranche_claimed > 0
                            && self.tranche_claimed.is_multiple_of(self.tranche_cap.max(1));
                        self.tranche_claimed += 1;
                        crossed
                    };
                    return Some(ClaimedItem {
                        index: cand,
                        is_heavy: false,
                        blob_bytes,
                        item_workers,
                        #[cfg(test)]
                        new_tranche,
                    });
                }
            }
        }
        None
    }
}

fn release_unpinned_history_raw(source: HistorySource<'_>) {
    let Some((pool, scope)) = crate::archive_pool::active_pool() else {
        return;
    };
    match source {
        HistorySource::Standalone(Ok(held)) => {
            for entry in &held.entries {
                let raw_key =
                    crate::archive_pool::RawBufferKey::new(scope.as_str(), entry.stream.as_str());
                pool.release_raw_if_unpinned(&raw_key);
            }
        }
        HistorySource::Standalone(Err(_)) => {}
        HistorySource::Member(scan) => {
            for brep in crate::container::history_breps(scan) {
                let raw_key =
                    crate::archive_pool::RawBufferKey::new(scope.as_str(), brep.name.as_str());
                pool.release_raw_if_unpinned(&raw_key);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum HistorySource<'a> {
    Member(&'a ContainerScan<'a>),
    Standalone(&'a Result<HistoryBreps<'a>, CodecError>),
}

#[derive(Default)]
pub(crate) struct HistoryBreps<'a> {
    qualified: bool,
    entries: Vec<HistoryBrep<'a>>,
    state_ids: FastMap<String, BTreeMap<i64, String>>,
}

struct HistoryBrep<'a> {
    stream: String,
    width: cadmpeg_asm::kernel_header::RefWidth,
    history_boundary: usize,
    source: crate::container::BrepSource<'a>,
}

impl<'a> HistoryBreps<'a> {
    pub(crate) fn from_scan(
        scan: &ContainerScan<'_>,
        breps: &std::collections::BTreeMap<String, crate::container::BrepSource<'a>>,
        records: &Records,
    ) -> Result<Self, CodecError> {
        let (qualified, selected) = selected_brep_meta(scan)?;
        let mut entries = Vec::with_capacity(selected.len());
        for (stream, width, history_boundary) in selected {
            let source = breps
                .get(stream)
                .ok_or_else(|| CodecError::malformed(format_args!("entry {stream} not found")))?
                .clone();
            entries.push(HistoryBrep {
                stream: stream.to_owned(),
                width,
                history_boundary,
                source,
            });
        }
        let state_ids = records
            .histories
            .iter()
            .filter_map(|history| {
                Some((
                    crate::history::history_stream(&history.id)?,
                    stored_states::ordered_states(history),
                ))
            })
            .collect();
        Ok(Self {
            qualified,
            entries,
            state_ids,
        })
    }
}

type SelectedBrepMeta<'a> = (
    bool,
    Vec<(&'a str, cadmpeg_asm::kernel_header::RefWidth, usize)>,
);

fn selected_brep_meta<'a>(scan: &'a ContainerScan<'_>) -> Result<SelectedBrepMeta<'a>, CodecError> {
    let selection = crate::design::decode::body::design_model_selection(scan)?;
    let qualified = selection.blob_names.len() > 1;
    let mut out = Vec::new();
    for facts in crate::container::history_breps(scan) {
        let basename = facts.name.rsplit('/').next().unwrap_or(&facts.name);
        if selection.blob_names.iter().any(|name| name == basename) {
            out.push((
                facts.name.as_str(),
                facts
                    .kernel
                    .as_ref()
                    .and_then(crate::container::KernelFraming::asm_header)
                    .map_or(cadmpeg_asm::kernel_header::RefWidth::Eight, |header| {
                        header.width
                    }),
                facts.history_boundary.unwrap_or(0),
            ));
        }
    }
    Ok((qualified, out))
}

fn selected_blobs<'a>(scan: &'a ContainerScan<'_>) -> Result<(bool, Vec<Blob<'a>>), CodecError> {
    let (qualified, meta) = selected_brep_meta(scan)?;
    let mut out = Vec::with_capacity(meta.len());
    for (stream, width, history_boundary) in meta {
        out.push(Blob {
            bytes: scan.entry_bytes(stream)?,
            stream,
            width,
            namespace: None,
            history_boundary,
        });
    }
    Ok((qualified, out))
}

fn histories(source: HistorySource<'_>) -> Result<Result<Vec<History<'_>>, String>, CodecError> {
    let mut known = None;
    let (qualified, mut blobs) = match source {
        HistorySource::Member(scan) => {
            let (qualified, blobs) = selected_blobs(scan)?;
            (
                qualified,
                blobs
                    .into_iter()
                    .map(|blob| HistoryBlob {
                        stream: blob.stream,
                        width: blob.width,
                        namespace: blob.namespace,
                        history_boundary: blob.history_boundary,
                        source: BlobSource::Bytes(blob.bytes),
                    })
                    .collect::<Vec<_>>(),
            )
        }
        HistorySource::Standalone(Err(error)) => return Ok(Err(error.to_string())),
        HistorySource::Standalone(Ok(held)) => {
            known = Some(&held.state_ids);
            (
                held.qualified,
                held.entries
                    .iter()
                    .map(|entry| HistoryBlob {
                        stream: &entry.stream,
                        width: entry.width,
                        namespace: None,
                        history_boundary: entry.history_boundary,
                        source: match &entry.source {
                            crate::container::BrepSource::Borrowed(bytes) => {
                                BlobSource::Bytes(bytes)
                            }
                            deferred @ crate::container::BrepSource::Deferred(_) => {
                                BlobSource::Deferred(deferred)
                            }
                        },
                    })
                    .collect(),
            )
        }
    };
    let total_blob_bytes: Option<usize> = blobs
        .iter()
        .try_fold(0_usize, |acc, blob| acc.checked_add(blob.len()));
    if blobs.len() <= RETAIN_SMBH_HISTORIES_LIMIT
        && total_blob_bytes.is_some_and(|total| total <= RETAIN_SMBH_BYTES_LIMIT)
    {
        for blob in &mut blobs {
            if let BlobSource::Deferred(deferred) = blob.source {
                if let Ok(owned) =
                    deferred.with_bytes(|bytes| Ok(std::sync::Arc::<[u8]>::from(bytes)))
                {
                    blob.source = BlobSource::Owned(owned);
                }
            }
        }
    }
    let active_pool = crate::archive_pool::active_pool();
    let ids = Schedule::default().map(blobs.len(), |at| {
        crate::archive_pool::with_optional_active_pool(active_pool.as_ref(), || {
            let blob = &blobs[at];
            if let Some(states) = known.and_then(|ids| ids.get(blob.stream)) {
                return Some(states.clone());
            }
            blob.with_blob(|b| Ok(stored_states::state_ids(b)))
                .ok()
                .flatten()
        })
    });
    let mut out = Vec::new();
    for (mut blob, states) in blobs.into_iter().zip(ids) {
        let basename = blob.stream.rsplit('/').next().unwrap_or(blob.stream);
        if qualified {
            let Some(namespace) = crate::brep::brep_identity_namespace(blob.stream) else {
                return Ok(Err(format!(
                    "the model blob {} has no namespace",
                    blob.stream
                )));
            };
            blob.namespace = Some(namespace);
        }
        let Some(states) = states else {
            return Ok(Err(format!(
                "the history of the model blob {} does not decode",
                blob.stream
            )));
        };
        let space = match blob.namespace {
            Some(namespace) => format!("f3d:brep/{namespace}/"),
            None => "f3d:brep:".to_owned(),
        };
        out.push(History {
            blob,
            name: basename,
            space,
            states,
        });
    }
    Ok(Ok(out))
}

fn evaluation_id(stream: &str, record: u64) -> Result<EvaluationId, CodecError> {
    Identity::new(format!("{stream}:evaluation#after-{record}"))
        .map(EvaluationId::from)
        .map_err(CodecError::malformed)
}

pub(super) trait TopologyIdView<'a> {
    fn for_each_id(self, f: impl FnMut(&'a str));
}

impl<'a> TopologyIdView<'a> for &'a Topology {
    fn for_each_id(self, mut f: impl FnMut(&'a str)) {
        macro_rules! run {
            ($($field:ident $arm:ident),*) => {
                $(for record in &self.$field { f(record.record_identity()); })*
            };
        }
        topology_arenas!(run);
    }
}

impl<'a> TopologyIdView<'a> for (&'a CompactTopologyEdits, &'a Topology) {
    fn for_each_id(self, mut f: impl FnMut(&'a str)) {
        let (edits, global) = self;
        macro_rules! run {
            ($($field:ident $arm:ident),*) => {
                $(for edit in &edits.$field { f(edit.resolve(&global.$field).record_identity()); })*
            };
        }
        topology_arenas!(run);
    }
}

pub(super) fn sorted_topology_ids<'a>(view: impl TopologyIdView<'a>) -> Vec<&'a str> {
    let mut found = Vec::new();
    view.for_each_id(|id| found.push(id));
    found.sort_unstable();
    found.dedup();
    found
}

fn len(topology: &Topology) -> usize {
    let mut count = 0;
    macro_rules! add {
        ($($field:ident $arm:ident),*) => {
            $(count += topology.$field.len();)*
        };
    }
    topology_arenas!(add);
    count
}

fn stated<'t>(
    delta: &'t Topology,
    current: &Current<'_>,
    noted: &HashSet<&str>,
) -> HashSet<&'t str> {
    current.stated(delta, noted)
}

fn sort(topology: &mut Topology) {
    macro_rules! order {
        ($($field:ident $arm:ident),*) => {
            $(topology.$field.sort_by(|left, right| {
                left.record_identity().cmp(right.record_identity())
            });)*
        };
    }
    topology_arenas!(order);
}

#[cfg(test)]
mod streaming_tests {
    use super::*;

    #[test]
    fn dynamic_heavy_inner_workers_scales_solo_straggler_without_oversubscribing() {
        assert_eq!(dynamic_heavy_inner_workers(1, 1), 1);
        assert_eq!(dynamic_heavy_inner_workers(16, 1), 16);
        assert_eq!(dynamic_heavy_inner_workers(16, 2), 8);
        assert_eq!(dynamic_heavy_inner_workers(16, 3), 5);
        assert_eq!(dynamic_heavy_inner_workers(16, 4), 4);
        assert_eq!(dynamic_heavy_inner_workers(16, 10), 2);
        assert_eq!(dynamic_heavy_inner_workers(2, 1), 2);
        assert_eq!(dynamic_heavy_inner_workers(2, 4), 2);
        // Product of active outer heavy workers and per-item inner workers never exceeds outer_workers (when active <= outer_workers / 2).
        for active in 1..=8 {
            assert!(active * dynamic_heavy_inner_workers(16, active) <= 16);
        }
    }
}
