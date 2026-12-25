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
//! names it. The evaluations before it hold the poses that the operation
//! tables state (`state_poses`); where the tables do not state the change of
//! the item, they take the current membership and the current pose of each
//! occurrence that no table states, and a loss names them, unless the item
//! only creates the occurrences that it places. A body removal that stores no
//! state id, and at which the stored states of the histories of its bodies
//! meet, has an evaluation: the state that each history holds at it, without
//! the bodies that it removes. Another item that stores no state id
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

use cadmpeg_core::decode::{
    u64_from_index, AtomicWorkPool, DecodeArena, DecodeContext, DecodeTrace, ForkOptions,
    WorkBudget,
};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::edit::state_view::ResolvedStateView;
use cadmpeg_ir::design::evaluation::{
    BaseChain, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::ops::shared::JointKind;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, PlacedCurve, PlacedSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, Identity, OccurrenceId, ProductDefinitionId, UnknownId};
use cadmpeg_ir::native::{native_record_id, NativeToken};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::{ArenaRecord, EntitySchema};
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{RetainedSourceRecord, SourceFidelity};
use std::rc::Rc;
use std::sync::{
    atomic::{AtomicUsize, Ordering::Relaxed},
    Arc,
};

use crate::container::ContainerScan;
use crate::design::components::HistoryPairOwner;
use crate::geometry_admission::Note;
use crate::history::face_resolution::historical_brep_source;
use crate::history::stored_states::{self, Blob, Read, Want};
use crate::history_records::fast_map::{FastMap, FastSet};
use crate::loss::F3dLossCode;
use crate::records::bodies::DesignBodyBinding;
use crate::records::feature::derived_base;
use crate::records::feature::scope::DesignScopeTailFlags;

use super::records::Records;
use super::Walk as Inputs;
use crate::ids::document_prefix;

#[cfg(test)]
mod tests;

mod owned;
pub(crate) mod steps;

use super::stored::consumed;
use steps::{Change, Current, Source, StepStop, Stepper, Steps, Target};

/// The root scope whose stored states are read.
pub(crate) struct Scope {
    pub(crate) definition: ProductDefinitionId,
    /// The position of its current state.
    pub(super) at: Position,
    /// The bodies of its current state.
    pub(super) bodies: BTreeSet<BodyId>,
    /// The members of its first timeline.
    pub(super) members: Vec<Member>,
    /// The stream and scope record of the item of each feature.
    pub(super) items: BTreeMap<FeatureId, (String, u64)>,
}

#[cfg(test)]
impl Scope {
    /// The scope of `definition` with the timeline `members`, whose current
    /// state is after the last member and holds no body.
    pub(super) fn of_items(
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

/// The state fields of the scope tail of one timeline item.
#[derive(Clone, Copy)]
pub(crate) struct Tail<'a> {
    /// The id of the history state after the item.
    pub(crate) state: Option<i64>,
    /// The id of the history state before the item.
    pub(crate) previous: Option<i64>,
    pub(crate) flags: Option<DesignScopeTailFlags>,
    /// The ASM history that the item's parameter scope binds.
    pub(crate) history: Option<&'a str>,
    /// The records of the scopes that the document links to the item.
    pub(crate) linked: &'a [u32],
}

/// The scope tails of the timeline items, keyed by stream and record index.
pub(crate) type Tails<'a> = HashMap<(&'a str, u64), Tail<'a>>;

#[derive(Default)]
pub(crate) struct Projection {
    pub(crate) carried: Vec<UnknownRecord>,
    pub(crate) projected_ends: usize,
    pub(crate) marks: Vec<super::exactness::Mark>,
    pub(crate) head_consumed: BTreeMap<(String, u64), BodyId>,
    pub(crate) pose_gap: Option<PoseGap>,
    /// The Base Features whose bodies the stored states give.
    pub(crate) restated: consumed::Restated,
}

pub(crate) struct PreparedScopeProjection {
    evaluations: Vec<Evaluation>,
    carried: Vec<UnknownRecord>,
    projected_ends: usize,
    losses: Vec<LossNote>,
    head_consumed: BTreeMap<(String, u64), BodyId>,
    pose_gap: Option<PoseGap>,
    pairs: consumed::PairBodies,
}

pub(crate) enum PreparedScope {
    Projected(PreparedScopeProjection),
    Unread(LossNote),
}

impl PreparedScope {
    /// A bound of the retained bytes that the document is charged for the
    /// native records of the states, or `None` where it exceeds `u64`.
    pub(crate) fn owed(&self) -> Option<u64> {
        match self {
            PreparedScope::Projected(projection) => attach_bound(&projection.carried),
            PreparedScope::Unread(_) => Some(0),
        }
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
    let prepared =
        prepare_projection_with_workers_and_ids(ctx, ir, records, walk, scope, tails, run)?;
    add_owned_states(
        ctx,
        ir,
        records,
        walk,
        (scope, tails),
        run,
        (Some(0), prepared),
    )
}

/// Compact byte-packed exact string set with no lifetime link to the source
/// [`CadIr`], built lazily once across concurrent projection waves.
struct PackedIdSet {
    bytes: Vec<u8>,
    starts: Vec<usize>,
    slots: Vec<usize>,
    hasher: cadmpeg_ir::index::FastBuildHasher,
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
        let hasher = cadmpeg_ir::index::FastBuildHasher::default();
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

/// Shared lazy id sets for the document's native unknown records and geometry
/// records so concurrent projection workers index the document at most once.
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

/// The states of `scope` that its items commit by their own scope tails. The
/// states that items take from the scopes they own are not among them
/// ([`add_owned_states`]).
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
    let (_, read) = attempt(ctx, ir, records, walk, scope, (tails, &owned), run)?;
    Ok(match accept(ctx, &read.outcome) {
        Ok(()) => PreparedScope::Projected(read.projection),
        Err(reason) => PreparedScope::Unread(F3dLossCode::HistoryStatesUnread.note(format!(
            "scope {}: the states after its timeline items are not stated: {reason}.",
            scope.definition
        ))),
    })
}

/// Whether an item of `scope` takes states from scopes it owns, which bind
/// `histories`.
pub(crate) fn owns_states(
    records: &Records,
    histories: &HashMap<String, String>,
    scope: &Scope,
) -> bool {
    !owned::Items::new(records, histories)
        .within(&scope.items)
        .is_empty()
}

/// `prepared`, the states of `scope` that its items commit by their own scope
/// tails, or in its place the states of a walk in which the items also take
/// the states of the scopes they own. `ctx` holds the charges of `prepared`,
/// and the decode owes it `owed` more retained bytes for the native records
/// of the states of other scopes.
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
    with_owned(ctx, owned, (owed, prepared), |owned| {
        attempt(ctx, ir, records, walk, scope, (tails, owned), run)
    })
}

/// `prepared`, or in its place the projection that `read` gives with the
/// states `owned`, where it leaves out no state of `prepared` and `ctx` can
/// pay for it and for `owed` and keeps a reserve for the later steps
/// ([`OWNED_STATES_SHARE`], [`OWNED_STATES_RESERVE`]).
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
    let keeps = match &prepared {
        PreparedScope::Projected(found) => keeps(&found.evaluations, &read.projection.evaluations),
        PreparedScope::Unread(_) => true,
    };
    let arena = DecodeArena::new();
    let before = ctx.checkpoint().resume(&arena).retained_bytes_available();
    let reserve = OWNED_STATES_RESERVE.max(before - before / OWNED_STATES_SHARE);
    let fits = read.spare
        && attach_bound(&read.projection.carried)
            .zip(owed)
            .and_then(|(own, owed)| own.checked_add(owed)?.checked_add(reserve))
            .is_some_and(|owing| owing <= read.left);
    Ok(if keeps && fits && accept(ctx, &read.outcome).is_ok() {
        PreparedScope::Projected(read.projection)
    } else {
        prepared
    })
}

/// Whether each evaluation of `found` has one of the same item in `read`.
fn keeps(found: &[Evaluation], read: &[Evaluation]) -> bool {
    let stated = read
        .iter()
        .map(|evaluation| evaluation.id.as_str())
        .collect::<HashSet<_>>();
    found
        .iter()
        .all(|evaluation| stated.contains(evaluation.id.as_str()))
}

/// Takes the charges of a walk into `ctx`, or says why it states no state.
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

/// A decode takes the owned states only while it has charged no more than one
/// part in this number of its entity limit, and only where they charge no more
/// than one part in this number of the retained bytes left. The steps after
/// them charge the states of the later members of an archive, one entity for
/// each evaluation, Base Feature and derive source at most, and the text of
/// the native records of the states.
const OWNED_STATES_SHARE: u64 = 8;

/// The retained bytes that a decode has left at least where it takes the owned
/// states, for the native record text that the steps after them charge.
const OWNED_STATES_RESERVE: u64 = 8 << 20;

/// One walk of a scope, whose charges the decode has not taken.
struct Attempt {
    /// The charges of the walk, or why it states no state.
    outcome: Result<DecodeTrace, String>,
    /// The retained bytes that the decode can still afford after the walk.
    left: u64,
    /// The entities charged after the walk are at most one part in
    /// [`OWNED_STATES_SHARE`] of their limit.
    spare: bool,
    projection: PreparedScopeProjection,
}

/// Walks the stored states of `scope`, where its items take the states
/// `owned` of the scopes they own. Returns also why a history that owned
/// states bind is not read, by index.
fn attempt(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    records: &Records,
    walk: &Inputs<'_>,
    scope: &Scope,
    (tails, owned): (&Tails<'_>, &owned::Items<'_>),
    (workers, shared_ids): (usize, &SharedDocumentIds),
) -> Result<(BTreeMap<usize, String>, Attempt), CodecError> {
    let arena = DecodeArena::new();
    let local = ctx.checkpoint().resume(&arena);
    let mut evaluations = Vec::new();
    let mut carried = Vec::new();
    let mut found = Vec::new();
    let mut pose_gap = None;
    let mut head_consumed = BTreeMap::new();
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
        shared_ids,
        digests: DigestCache::default(),
        losses: &mut found,
        head_consumed: &mut head_consumed,
    };
    let read = reader.read(walk.histories, &mut evaluations, &mut carried);
    let projected_ends = reader.projected_ends;
    let mut pairs = consumed::PairBodies::new();
    for binding in &records.design_body_bindings {
        let body = binding.body.as_ref().or_else(|| {
            let key = (binding.blob_name().to_owned(), binding.asm_body_key);
            head_consumed.get(&key).filter(|_| binding.history_only)
        });
        if let (Some(body), Some(stream)) = (body, crate::ids::native_stream(binding.id())) {
            consumed::pair(&mut pairs, stream, binding.entity_suffix, body);
        }
    }
    let read = match read {
        Ok(Ok(())) => current_base(&local, ir, scope, &mut evaluations).map(|()| Ok(())),
        other => other,
    };
    let outcome = match read {
        _ if local.resource_refusal().is_some() => Err(unfit()),
        Err(error @ CodecError::Io(_)) => return Err(error),
        Err(error) => Err(error.to_string()),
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
        Attempt {
            outcome,
            left,
            spare,
            projection: PreparedScopeProjection {
                evaluations,
                carried,
                projected_ends,
                losses: found,
                head_consumed,
                pose_gap,
                pairs,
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
    match prepared {
        PreparedScope::Projected(PreparedScopeProjection {
            evaluations,
            carried,
            projected_ends,
            losses: found,
            head_consumed,
            pose_gap,
            pairs,
        }) => {
            losses.extend(found);
            ir.design.evaluations.extend(evaluations);
            let restated = consumed::restate(ctx, ir, scope, &pairs, losses)?;
            let mut marks = Vec::new();
            super::input_faces::resolve(ctx, ir, scope, &mut marks, losses)?;
            Ok(Projection {
                carried,
                projected_ends,
                marks,
                head_consumed,
                pose_gap,
                restated,
            })
        }
        PreparedScope::Unread(loss) => {
            losses.push(loss);
            Ok(Projection::default())
        }
    }
}

fn current_base(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    scope: &Scope,
    out: &mut Vec<Evaluation>,
) -> Result<(), CodecError> {
    let Position::After(Member::Feature(feature)) = &scope.at else {
        return Ok(());
    };
    let Ok(configuration) = configuration(ir, &scope.definition) else {
        return Ok(());
    };
    let Ok(definition) = ir.feature_definition_in(feature, configuration) else {
        return Ok(());
    };
    if !matches!(
        &definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Stored {
            bodies: Some(bodies),
            ..
        } if !bodies.is_empty()
    ) || ir.is_stateless(feature, configuration).unwrap_or(true)
        || out
            .iter()
            .any(|evaluation| evaluation.of == Evaluated::State(scope.at.clone()))
    {
        return Ok(());
    }
    let Some((stream, record)) = scope.items.get(feature) else {
        return Ok(());
    };
    ctx.charge_entities(1, "project F3D current stored feature state")?;
    out.push(Evaluation {
        id: evaluation_id(stream, *record)?,
        scope: scope.definition.clone(),
        configuration: configuration.cloned(),
        of: Evaluated::State(scope.at.clone()),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Current(scope.at.clone()),
            delta: StateDelta::default(),
        }),
        native_ref: None,
    });
    Ok(())
}

/// Pushes to `ir` the evaluations of the stored states of `scope`, read from
/// `records` and `walk`, and to `losses` a note for each state it does not
/// state. Returns the native records that the evaluations reference and the
/// document does not hold, the number of line endpoints projected in their
/// stored snapshots, and the exactness of the input faces it resolves.
/// The walk runs as a task of `ctx`: where it fails, or its charges reach a
/// limit of the decode, `ir` and `ctx` are unchanged and one loss names the
/// scope.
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

/// The identity prefix of the records of the document whose stored
/// histories the scope of `definition` reads: the archive member's own
/// prefix where `definition` is that member's `File` definition, which is a
/// record of the document that places the member, and else the document of
/// `definition`.
fn history_prefix(definition: &str) -> String {
    match crate::ids::member_definition_key(definition) {
        Some(key) => format!("{key}@"),
        None => document_prefix(definition).to_owned(),
    }
}

/// The state `state` of history `history` after a timeline item, and the
/// state `previous` of that history before the item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Part {
    history: usize,
    state: i64,
    previous: Option<i64>,
}

/// Where the state after a timeline item lies.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    /// The item stores no state id.
    NoState,
    /// The state `state` of history `history`, whose state before the item
    /// is `previous`.
    Bound {
        history: usize,
        state: i64,
        previous: Option<i64>,
    },
    /// The item makes several components, and the state after it lies in
    /// the history of each: `parts`, one for each history. `open` is why the
    /// state of another component is not placed.
    Owned {
        parts: Vec<Part>,
        open: Option<String>,
    },
    /// The item's parameter scope stores no tail.
    Tailless,
    /// The state id is not placed in one history, for this reason.
    Unresolved(String),
    /// The histories `stored` store the state id `state` and can hold the
    /// item, and the parameter scope binds none of them, or binds the history
    /// `contested` whose state `state` the parameter scope of another item
    /// also binds. `previous` is the preceding state id of the scope tail.
    Ambiguous {
        state: i64,
        stored: Vec<usize>,
        previous: Option<i64>,
        contested: Option<usize>,
    },
}

impl Kind {
    /// The state of each history that the item commits.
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

    /// The item can commit a state that the walk does not place.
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

/// What the operation of a timeline item changes in a state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// The geometry, or what it changes is not known.
    Geometry,
    /// Nothing: a joint origin, a grounding, a rigid group, a motion link, a
    /// reference image, or a decal.
    Inert,
    /// Nothing where the item stores no state id, and what that state changes
    /// where it stores one: a coordinate system.
    Frame,
    /// The poses, existence, or owners of occurrences: a joint, an insert,
    /// a new component, a paste, a component transfer, a capture position,
    /// or a component pattern or mirror. Its ASM history state is null.
    Assembly,
    /// The bodies that it moves, or the occurrences where it stores no
    /// state id.
    Move,
    /// The existence of an occurrence: the `Remove` of a component. Its ASM
    /// history state is null.
    Removal,
    /// Neither an ASM history nor an occurrence, where the item stores no
    /// state id: a mesh import.
    Outside,
    /// Nothing where the tail of the item links no scope, and what the linked
    /// scope changes where it links one: the context of a derive.
    Context,
    /// The bodies that it deletes: a `RemoveBody`. Its scope tail can store
    /// no state id although the history of the deleted bodies stores the
    /// state after it.
    Delete,
}

impl Role {
    /// The role of an item, where `stored` says whether its tail stores a
    /// state id, and is `None` where the item has no read tail.
    fn settled(self, stored: Option<bool>) -> Self {
        match (self, stored) {
            (Role::Frame, Some(true)) | (Role::Context, None) => Role::Geometry,
            (Role::Frame, _) => Role::Inert,
            (Role::Context, Some(_)) => Role::Outside,
            _ => self,
        }
    }

    /// An item of this role whose state lies at `kind` changes occurrences or
    /// records outside the ASM histories, and stores no history state of that
    /// change.
    fn moves(self, kind: &Kind) -> bool {
        self == Role::Assembly
            || matches!(self, Role::Move | Role::Removal | Role::Outside) && *kind == Kind::NoState
            || matches!(kind, Kind::Owned { .. })
    }
}

/// The type of the `Remove` of a component. The native kind of an item with no
/// parameter scope is its record type.
const COMPONENT_REMOVE_TYPE: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";

/// What the operation `operation` of a v11 timeline item changes.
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
        FeatureOperation::Unresolved { family, .. } => match family {
            OperationFamily::RigidGroup => Role::Inert,
            OperationFamily::Joint
            | OperationFamily::Place
            | OperationFamily::PlaceSet
            | OperationFamily::ComponentPattern
            | OperationFamily::MirrorComponents => Role::Assembly,
            OperationFamily::TransformBodies => Role::Move,
            OperationFamily::DeleteBodies => Role::Delete,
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
            Some("Base Mesh Feature") => Role::Outside,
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
        operation => matches!(
            role(operation),
            Role::Removal | Role::Outside | Role::Context
        ),
    }
}

/// A built timeline item of a feature of the root document.
#[derive(Debug)]
struct Entry<'a> {
    feature: &'a FeatureId,
    stream: &'a str,
    record: u64,
    /// The index of its member in the timeline.
    position: usize,
    /// The item changes no state: its feature is stateless (§5.4), or its
    /// role is inert.
    stateless: bool,
    /// What the item does to occurrences.
    moves: Moves,
    /// What the operation of the item changes.
    role: Role,
    /// The state after the item is the current state: it is at or after the
    /// current position.
    current: bool,
    /// The history whose bodies the item deletes, where its parameter scope
    /// binds one and the item stores no state id.
    deleted_in: Option<usize>,
    /// Why no state of the components that the item makes is placed, where
    /// the item owns scopes and stores no tail, or why the state of a scope
    /// that another item leaves to this one is not placed ([`left_open`]).
    open: Option<String>,
    kind: Kind,
    /// Whose state `kind` gives.
    state_of: StateOf,
    /// The item does no more to occurrences than to create those that it
    /// places (§6.7, Existence): a state before it holds none of them. An item
    /// that removes an occurrence, or changes none, moves none either.
    creates: bool,
}

/// Whose state an entry holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StateOf {
    /// The timeline item.
    Item,
    /// One scope of an item of several scopes, whose own entry is a later
    /// one: the state advances its history and has no evaluation.
    Scope,
}

/// What a timeline item does to occurrences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moves {
    /// It stores a history state, or changes no occurrence.
    No,
    /// It moves, creates, or re-owns occurrences, and stores no history
    /// state of that change.
    Yes,
    /// As `Yes`, for an item with no state id, in a scope with histories: it leaves
    /// each history at the state the walk stands at.
    Holds,
    /// It changes no occurrence. It removes bodies, stores no state id, and
    /// leaves each history at the state the walk stands at.
    Removes,
}

impl Moves {
    /// What an item of `role` whose state lies at `kind` changes of the
    /// occurrences, in a scope that has histories when `histories` holds.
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
    /// The item deletes bodies and stores no state id: the one such item
    /// after the last item of a history can hold a state that the history
    /// stores above it.
    fn deletes(&self) -> bool {
        self.role == Role::Delete && self.kind == Kind::NoState
    }

    /// The item has an evaluation of the state after it.
    fn evaluated(&self) -> bool {
        self.state_of == StateOf::Item
            && !self.stateless
            && !self.current
            && (matches!(self.kind, Kind::Bound { .. } | Kind::Owned { .. }) || self.keeps_states())
    }

    /// The item stores no state id, and its evaluation holds the state of
    /// every history at it.
    fn keeps_states(&self) -> bool {
        matches!(self.moves, Moves::Holds | Moves::Removes)
    }

    /// The item changes a state that the walk does not read.
    fn unstated(&self) -> bool {
        !self.stateless && !self.current && self.kind == Kind::NoState
    }
}

/// The item to which the document links each other of the `items`.
fn linking_items<'t>(
    tails: &Tails<'t>,
    items: &FastSet<(&'t str, u64)>,
) -> HashMap<(&'t str, u64), u64> {
    let mut linking = HashMap::new();
    for &(stream, item) in items {
        let linked = tails
            .get(&(stream, item))
            .map_or(&[][..], |tail| tail.linked);
        for &record in linked {
            let record = u64::from(record);
            if record != item && items.contains(&(stream, record)) {
                linking.insert((stream, record), item);
            }
        }
    }
    linking
}

/// The one of the item `item` of `stream` and the features that `linking` gives
/// it that holds the linked scope `record`, a part of the item: the last one
/// that changes the history of the scope from a state below that of the scope,
/// or the first one that changes this history. The item holds a scope whose
/// history none of them changes, and each scope where it stores no state.
fn part_holder(
    tails: &Tails<'_>,
    linking: &HashMap<(&str, u64), u64>,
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

/// The one of the `items` that holds each scope that the document links to an
/// item and that is none of them ([`part_holder`]).
fn part_items<'t>(
    tails: &Tails<'t>,
    items: &FastSet<(&'t str, u64)>,
    linking: &HashMap<(&'t str, u64), u64>,
    histories: &[History<'_>],
) -> HashMap<(&'t str, u64), u64> {
    let mut parts = HashMap::new();
    for &(stream, item) in items {
        let linked = tails
            .get(&(stream, item))
            .map_or(&[][..], |tail| tail.linked);
        for &record in linked {
            let record = u64::from(record);
            if !items.contains(&(stream, record)) {
                let holder = part_holder(tails, linking, histories, (stream, item), record);
                parts.insert((stream, record), holder);
            }
        }
    }
    parts
}

/// The state of each scope that the document links to the item `entry`,
/// which is none of the `items` of the timeline, and that changes its
/// history, by record, or why they are not placed: one of those states does
/// not lie in one of `histories`, or the item takes none. Where `linking`
/// gives other items that the document links to the same item, one of them can
/// hold a scope ([`part_holder`]). A state that the step of `entry` holds, as the step
/// of a hole holds that of its thread, is none of its own.
fn linked(
    tails: &Tails<'_>,
    entry: &Entry<'_>,
    items: &FastSet<(&str, u64)>,
    linking: &HashMap<(&str, u64), u64>,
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

/// Why `found`, the states of the linked scopes of `entry` ([`linked`]),
/// leaves out one of a scope that an item of `owned` leaves to `entry` and that
/// is none of the `items`.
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

/// The entries of the item `entry` whose linked scopes, by record, store
/// their own states: one part for each scope, in the order of the states of
/// each history, and then the item, which stands at the last state of its
/// history. An item whose own scope stores no state id stands in the last
/// history of `linked`. `linked` holds only states that lie in one history.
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

/// An item with an evaluation, and the state of each history after it.
#[derive(Debug, PartialEq, Eq)]
struct Planned {
    entry: usize,
    targets: Vec<Option<i64>>,
}

/// Why the walk leaves the states after some features unstated, and those
/// features.
#[derive(Debug, PartialEq, Eq)]
struct Stop {
    reason: String,
    features: Vec<FeatureId>,
}

/// The items with evaluations, latest first, the gaps that the items between
/// two items of a history take, and where the walk stops.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    planned: Vec<Planned>,
    gaps: Vec<Stop>,
    stop: Option<Stop>,
}

/// The state after the last item of each of `histories` that
/// `entries` bind, by index, with that item.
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

/// The stored state of `states` before the state `state` of an item whose
/// scope tail stores the preceding state id `previous`. An item whose
/// preceding state id is its state id changes no state of the history: the
/// state before it is its state.
fn before(states: &BTreeMap<i64, String>, state: i64, previous: Option<i64>) -> Option<i64> {
    previous
        .filter(|previous| *previous <= state && states.contains_key(previous))
        .or_else(|| states.range(..state).next_back().map(|(found, _)| *found))
}

/// Whether the state `previous` before an item can follow the last item of
/// `earlier` bound to the history `history`: where there is such an item,
/// `previous` is a state that is not below the state of that item.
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

/// Releases the binding of each item of `entries` whose parameter scope binds
/// a state of one of `histories` that the parameter scope of another item
/// binds, where both items change that history and several histories store
/// that state. Each such item then lies in
/// one of the histories that store its state id and that no other item binds
/// at that state, or in the history its parameter scope binds.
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

/// The number of `histories` that store the state `state`.
fn storing(histories: &[History<'_>], state: i64) -> usize {
    histories
        .iter()
        .filter(|history| history.states.contains_key(&state))
        .count()
}

/// Why an item whose parameter scope binds the state `state` of the history
/// `contested` of `histories`, which another item also binds, lies in none of
/// them by that binding.
fn contested_binding(histories: &[History<'_>], contested: usize, state: i64) -> String {
    format!(
        "its parameter scope binds state {state} of {}, which the parameter scope of another item also binds",
        histories[contested].blob.stream
    )
}

/// Binds to one of `histories`, whose heads are `heads`, the state of each
/// item of `entries` that its scope tail does not place, walking latest
/// first from the last state of each history: its head, or the state before
/// a head of identity `0`. An item with no scope tail that is the one such
/// item between two items of a history whose stored states do not meet, or
/// between the last item of a history and a last state above its state,
/// takes that gap. An item whose state id several histories store takes a unique
/// compatible history. A later cursor at the item's state takes precedence
/// over a forward gap, also for an item whose contested binding keeps its
/// history. The walk
/// goes on past a gap that no single such item takes, and stops a history
/// where the state before a later item of it is below the state of an earlier
/// one, or is none. Where a stopped history stores the state id of an item,
/// the item takes another history only where the walk stands at that state
/// there. An item with no scope tail that lies in no gap, and that removes an
/// occurrence or changes no history, stores no state id. Several items with no
/// scope tail in one gap keep it: one of them can store the state of the gap.
/// Returns each item so bound, by index, with why.
fn resolve(
    entries: &mut [Entry<'_>],
    heads: &[Option<i64>],
    histories: &[History<'_>],
) -> Vec<(usize, String)> {
    // An item stores the identity of the state that it commits, so a head
    // without one is the state of no item.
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
                // The state can be that of a stopped history, so a forward
                // gap in another one proves nothing.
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

/// The states after `entries`, walking back through the histories named
/// `names` from the state after the last item of each, or from its head in
/// `heads` where no item stores one of its states. Where the state of an
/// item of a history is below the state before the next item of that
/// history, the items between the two take the state before the later item
/// in that history, and the walk goes on from the earlier item's state. It
/// stops a history where the state before the later item is below the earlier
/// item's state, or is none, and goes on in the others.
#[cfg(test)]
fn plan(entries: &[Entry<'_>], heads: &[Option<i64>], names: &[&str]) -> Plan {
    plan_histories(entries, heads, names, &vec![BTreeSet::new(); heads.len()]).0
}

/// The plan of the walk, where a history stops with each history that `links`
/// joins to it, directly or through others, and why the walk stops each
/// history that it stops, by index.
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
            // The items since this history last advanced have no state of it.
            // One of an affected history, or that holds the state of every
            // history, has no evaluation.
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
    // A gap names only the features that still state its history.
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

/// The number of bodies that the body removal `feature` selects, where it
/// lists them.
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

/// Marks each item of `entries` that stores no state id and removes a body
/// of `consumed`, where the stored states show that it changes none of the
/// histories of its bodies, whose heads are `heads`, and where each body that
/// it selects leaves the states at it. `others` holds the positions of the
/// members that have no entry and can change a state. `selected` gives the
/// number of bodies that an item selects, where it is known. `keeps` says
/// whether each state of a history after one of its states holds the records
/// of that state.
fn mark_removals(
    entries: &mut [Entry<'_>],
    heads: &[Option<i64>],
    others: &[usize],
    consumed: &[Consumed],
    selected: impl Fn(&FeatureId) -> Option<usize>,
    keeps: impl Fn(usize, i64) -> Result<bool, CodecError>,
) -> Result<(), CodecError> {
    // Each history is compared from its last item alone.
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

/// Whether the stored states show that the item `at` of `entries` leaves the
/// history `history` with the head `head` at the state before the next item of
/// that history, or at the head where none is after it. The state after the
/// last item of the history before `at` is then that state, or, where none is
/// after `at`, one whose records each later state holds, as `keeps` says of a
/// history and one of its states. Where no item of the history is before `at`,
/// no item before the next one can be the unread maker of a state: none has an
/// unplaced state, none is at a position of `others`, and no further such
/// removal is after `at`.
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

/// Marks the items of `entries` whose state is the current state: the item
/// at the current position and the items after it. The current position is
/// the last item that commits a state, or the member at the last position of
/// `others` where that is later; every item is current where none commits
/// one. An item is taken to commit no state where it is stateless, or where
/// the walk does not place its state and every history's head is the state
/// of its last item. Where a history's head is above the state of its last
/// item and no item after that one leaves its state unplaced, the current
/// position is `end`, the scope's current position. A stateless suffix also
/// keeps the current position at `end` to retain the preceding feature key.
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

/// How a body of a state takes an owner that the file does not state for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rule {
    /// The owner proven by the body's `BodyPresentation` terminal Body-container
    /// back-reference chain.
    Container,
    /// The owner that its entity cluster gives it, as for a live body with no
    /// Body-container owner.
    Cluster,
    /// The one owner of the current bodies of its history, which the file
    /// does not state for it.
    Assumed,
}

/// The consumed bodies of the head of one history.
#[derive(Default)]
struct Consumed {
    /// The timeline index of the first consumer of each body, by body-map
    /// key, or `None` where no timeline item consumes it.
    placed: BTreeMap<u64, Option<usize>>,
    /// The timeline index of each consumer of a body, with the key of the body
    /// and the entity suffix of the body browser node that the consumer names.
    nodes: BTreeSet<(usize, u64, u64)>,
    /// The Design stream and record index of the consuming scopes that select
    /// each body, by key.
    scopes: BTreeMap<u64, BTreeSet<(String, u64)>>,
    /// The owner of each placed body, and how it takes it, by key.
    owners: BTreeMap<u64, (ProductDefinitionId, Rule)>,
    /// The keys of the consumed bodies whose owner is not known.
    unowned: BTreeSet<u64>,
    /// The ids of the body-map pairs of each key.
    pairs: BTreeMap<u64, BTreeSet<String>>,
    /// The keys are zero-based body ordinals of the history's blob.
    ordinal_keys: bool,
    /// A body of the head that stores a null key can be a body of the Design
    /// ([`design_null_keys`]).
    null_keys: bool,
    /// A scope that is no timeline item selects one of the bodies.
    unlisted_scope: bool,
}

/// For each of the histories whose blobs have the basenames `names`, by
/// index, whether a body that stores a null key can be a body of the Design:
/// the body maps of the document `prefix` select the bodies of the blob by
/// ordinal, or an item of `entries` whose state lies in the history is a Base
/// Feature with one body entity suffix that no body-map pair names.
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
            let stream = crate::ids::native_stream(binding.id())?;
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
            let suffixes = consumed::suffixes(&feature.definition.operation)?;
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

/// For each of the histories whose blobs have the basenames `names`, by
/// index, the histories that share a body with it: an item of `entries` whose
/// state lies in one consumes a body of the other, or one entity suffix
/// occurs in the body maps of both. `prefix` is that of the document of the
/// scope. A scope of `parts` with no entry of its own consumes for the item
/// that holds it.
///
/// The cluster peers of a body-map pair give its body an owner from the
/// current state and join no states, so they link no histories.
fn history_links(
    bindings: &[DesignBodyBinding],
    prefix: &str,
    names: &[&str],
    entries: &[Entry<'_>],
    parts: &HashMap<(&str, u64), u64>,
) -> Vec<BTreeSet<usize>> {
    let mut items = HashMap::<_, BTreeSet<usize>>::new();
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
        let Some(stream) = crate::ids::native_stream(binding.id()) else {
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

/// The one owner of the current bodies of each history in `held`, if any.
fn history_owners(
    held: &[BTreeSet<BodyId>],
    current: &ResolvedStateView<'_>,
) -> Vec<Option<ProductDefinitionId>> {
    held.iter()
        .map(|bodies| {
            let mut found = bodies
                .iter()
                .filter_map(|body| current.owners().get(body))
                .collect::<BTreeSet<_>>()
                .into_iter();
            let owner = found.next();
            owner.filter(|_| found.next().is_none()).cloned()
        })
        .collect()
}

impl Consumed {
    /// Records the history-only body-map pair `id` of `key`, whose selector
    /// is a body ordinal when `ordinal`.
    fn pair(&mut self, key: u64, id: String, ordinal: bool) {
        self.ordinal_keys |= ordinal;
        self.pairs.entry(key).or_default().insert(id);
    }

    /// Gives each placed body the one owner in `current` of the live bodies
    /// that `pairs` places with it, by key. Where `current` holds none of
    /// them, it takes the definition that `pairs` binds to its entity
    /// cluster where `defined` holds it, and else the owner `history` of the
    /// current bodies of its history. A placed body with no such owner
    /// becomes unowned.
    fn own(
        &mut self,
        pairs: &BTreeMap<u64, HistoryPairOwner>,
        defined: &BTreeSet<&ProductDefinitionId>,
        history: Option<&ProductDefinitionId>,
        current: &ResolvedStateView<'_>,
    ) {
        for key in self.placed.keys() {
            let pair = pairs.get(key);
            let mut found = pair
                .into_iter()
                .flat_map(|pair| &pair.peers)
                .filter_map(|body| current.owners().get(body))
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

    /// The entity suffixes of the body browser nodes whose bodies leave the
    /// states at the item at the timeline index `position`.
    fn leaving(&self, position: usize) -> BTreeSet<u64> {
        self.nodes
            .iter()
            .filter(|(consumer, key, _)| {
                *consumer == position && self.placed.get(key) == Some(&Some(position))
            })
            .map(|(_, _, node)| *node)
            .collect()
    }

    /// The keys of every consumed body of the head.
    fn keys(&self) -> BTreeSet<u64> {
        self.placed.keys().chain(&self.unowned).copied().collect()
    }

    /// The keys of the consumed bodies that no timeline item consumes.
    fn unconsumed(&self) -> BTreeSet<u64> {
        self.placed
            .iter()
            .filter(|(_, consumer)| consumer.is_none())
            .map(|(key, _)| *key)
            .collect()
    }
}

/// The state of each history after each item of `planned`, with the
/// consumed bodies whose consumer is later in the timeline. The states keep
/// the consumed bodies that no item consumes through the read of their
/// history.
fn wants(
    entries: &[Entry<'_>],
    planned: &[Planned],
    consumed: &[Consumed],
) -> Vec<Vec<Option<Want>>> {
    planned
        .iter()
        .map(|planned| {
            let position = entries[planned.entry].position;
            planned
                .targets
                .iter()
                .zip(consumed)
                .map(|(target, consumed)| {
                    target.map(|state| Want {
                        state,
                        consumed: consumed
                            .placed
                            .iter()
                            .filter(|(_, consumer)| {
                                consumer.is_some_and(|consumer| consumer > position)
                            })
                            .map(|(key, _)| *key)
                            .collect(),
                    })
                })
                .collect()
        })
        .collect()
}

/// The loss of the items of `entries` that change a state the walk does not
/// read, if any: the items with no evaluation in `planned` that store no
/// history state.
fn unstated(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    planned: &[Planned],
) -> Option<LossNote> {
    let features = entries
        .iter()
        .enumerate()
        .filter(|(index, entry)| {
            entry.unstated() && !planned.iter().any(|planned| planned.entry == *index)
        })
        .map(|(_, entry)| entry)
        .map(|entry| entry.feature.as_str())
        .collect::<BTreeSet<_>>();
    (!features.is_empty()).then(|| {
        F3dLossCode::HistoryStateUnread.note(format!(
            "scope {definition}: the states after features {} are not stated: they store no history state, and the members and poses after them are not read.",
            join(features)
        ))
    })
}

/// How many leading entries of `planned` have an emitted evaluation in `out`.
/// Forwarding evaluations emitted for non-stateless inert items do not belong
/// to `planned`, so `out.len()` can exceed `planned.len()`.
fn emitted_planned(planned: &[Planned], entries: &[Entry<'_>], out: &[Evaluation]) -> usize {
    let emitted: HashSet<&FeatureId> = out
        .iter()
        .filter_map(|evaluation| match &evaluation.of {
            Evaluated::State(Position::After(Member::Feature(feature))) => Some(feature),
            _ => None,
        })
        .collect();
    planned
        .iter()
        .take_while(|item| emitted.contains(entries[item.entry].feature))
        .count()
}

/// The loss of the items of `emitted` that store no history state and
/// create, move, or re-own occurrences, if any: the walk gives each the
/// state that every history holds at it.
fn holding(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    emitted: &[Planned],
) -> Option<LossNote> {
    let features = emitted
        .iter()
        .map(|planned| &entries[planned.entry])
        .filter(|entry| entry.moves == Moves::Holds)
        .map(|entry| entry.feature.as_str())
        .collect::<BTreeSet<_>>();
    (!features.is_empty()).then(|| {
        F3dLossCode::HistoryStateHeld.note(format!(
            "scope {definition}: features {} store no history state: the state after each is taken to be the state that each history holds at it, as such an item changes no history.",
            join(features)
        ))
    })
}

/// The loss of the items of `entries` that remove an occurrence, if any, where
/// `emitted` states a state: each state takes the current occurrences.
fn removals_unread(
    definition: &ProductDefinitionId,
    entries: &[Entry<'_>],
    emitted: &[Planned],
) -> Option<LossNote> {
    let features = entries
        .iter()
        .filter(|entry| entry.role == Role::Removal && !entry.stateless)
        .map(|entry| entry.feature.as_str())
        .collect::<BTreeSet<_>>();
    (!features.is_empty() && !emitted.is_empty()).then(|| {
        F3dLossCode::HistoryStatePosesAssumed.note(format!(
            "scope {definition}: features {} each remove an occurrence of a component: every state takes the current occurrence membership, so no state shows the item at which a removed occurrence leaves.",
            join(features)
        ))
    })
}

/// One loss for each item of `entries` before the current position whose
/// state the walk does not place. The walk takes such an item to commit no
/// state, and the check between the items of each history gives up the
/// states between two of them whose stored states do not meet.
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

/// One loss for each item of `entries` that links a scope which another item
/// leaves to it and whose state is not placed, also where the item is
/// suppressed or its state is the current one.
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

/// One loss for each item of `inferred`, an index into `entries` with why
/// the walk bound its state to a history of `histories`.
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

/// The evaluated items of a scope and its items that move, create, or re-own
/// occurrences, each with its timeline position. An item that only creates the
/// occurrences it places is none of them: its position states that no earlier
/// state holds them, and it moves no other occurrence.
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

/// Whether an item after `entries[last]` that changes a state lies unplaced,
/// or a scope that is linked to such an item, which can be suppressed.
fn open_after(entries: &[Entry<'_>], last: usize) -> bool {
    entries[last + 1..].iter().any(|entry| {
        entry.open.is_some()
            || !entry.stateless && (entry.kind == Kind::NoState || entry.kind.unplaced())
    })
}

/// The index in `entries` of the last item of each history whose head `heads`
/// is above its state, where no later item that changes a state lies
/// unplaced: no timeline item can hold the states above, so the head is the
/// state after that item.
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

/// The loss of the states that each of `histories` stores after the state
/// of its last item in `entries`, which the walk takes the current state to
/// hold, with the index of the history. Where no later item that changes a
/// state lies unplaced after that item, no timeline item can hold the
/// states, and `held` says whether the head of the history equals the
/// current geometry: the stored head then is the state after the last item,
/// and the states between are the steps of that item, so no loss names them.
/// Nor does one where `same` says that the head of the history holds the
/// geometry of the state of its last item: no geometry then depends on what
/// holds the states.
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

/// The state before the first item of `entries` in one history.
struct Start {
    /// The index of the item in the entries.
    entry: usize,
    history: usize,
    state: i64,
}

/// The state before the first item of `entries` that each of `histories`
/// binds, where that state is one of `body_states`.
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

/// One loss for each state of `starts`, in their order.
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

/// What the states of the timeline items before the first item of a history
/// hold of that history.
struct EarlierStates<'a> {
    /// The features before that item whose evaluation, of the state after the
    /// feature, holds one of `bodies`.
    features: BTreeSet<&'a str>,
    /// The bodies of the history that these states hold.
    bodies: BTreeSet<&'a str>,
}

/// The states of `evaluations`, those of the items of `emitted` and of the
/// inert items between them, before the item of `start`, where they state the
/// state of `start`. `space` is the record space of its history. The evaluation
/// after the nearest earlier item that changes a state is that state, unless
/// one of `others`, the positions of the members with no entry, lies between.
/// `current` holds the current bodies. The bodies of saved free edges are not
/// counted: they are no bodies of the history.
fn earlier_states<'a>(
    entries: &'a [Entry<'_>],
    others: &[usize],
    start: &Start,
    space: &str,
    emitted: &[Planned],
    (current, evaluations): (&'a BTreeSet<BodyId>, &'a [Evaluation]),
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
        let Evaluated::State(Position::After(Member::Feature(feature))) = &evaluation.of else {
            continue;
        };
        if earlier.contains(feature) {
            stated |= feature == nearest.feature;
            if !held.is_empty() {
                states.features.insert(feature.as_str());
                states.bodies.extend(held.iter().map(|body| body.as_str()));
            }
        }
    }
    stated.then_some(states)
}

/// The loss of the bodies that `states`, the states before the item of
/// `start`, hold of its history, if any: no timeline item is known to make
/// them.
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

/// The loss of `code` for the states after the features of `stop`, which are
/// `outcome`, if `stop` names a feature.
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

/// The loss of the states that the items of `gap` take across a gap of a
/// history, if any.
fn bridged(definition: &ProductDefinitionId, gap: &Stop) -> Option<LossNote> {
    stop_note(
        definition,
        gap,
        F3dLossCode::HistoryStateInferred,
        "inferred",
    )
}

/// The loss of the states that `stop` leaves unstated, if any.
fn stopped(definition: &ProductDefinitionId, stop: &Stop) -> Option<LossNote> {
    stop_note(
        definition,
        stop,
        F3dLossCode::HistoryStateUnread,
        "not stated",
    )
}

/// The loss of what the states of the earlier items omit of the history
/// `stream`, which the walk stops for `reason`: the `bodies` of its head, or,
/// where the head names none, its states.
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

/// The losses of the bodies of the head of the history `stream` that the
/// states omit: the consumed bodies whose owner is not known, and, where
/// `owner` is `None`, the bodies that no body-map pair names and the working
/// bodies that store a key in an earlier state; of the body-map pairs whose
/// keys select no body of the head; and of the other working bodies.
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

/// The loss of the hidden bodies of the head of the history `stream` that
/// no state of `evaluations` holds, if any: the consumed bodies that no
/// timeline item consumes, and, where `owner` is known, the working bodies
/// that store a key in an earlier state and, where the head state with them
/// is read, the bodies that no body-map pair names.
fn unheld(
    definition: &ProductDefinitionId,
    stream: &str,
    consumed: &Consumed,
    read: &Read,
    owner: Option<&ProductDefinitionId>,
    evaluations: &[Evaluation],
) -> Option<LossNote> {
    let held = stated_bodies(evaluations);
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
        .chain(key_lost)
        .filter(|body| !held.contains(body))
        .collect::<BTreeSet<_>>();
    (!bodies.is_empty()).then(|| {
        F3dLossCode::HistoryStateBodyOmitted.note(format!(
            "scope {definition}: the states after its timeline items omit the bodies {} of the head of {stream}: the current geometry omits them, no timeline item consumes them, and no stated state holds them.",
            join(bodies.into_iter().map(BodyId::as_str))
        ))
    })
}

/// The loss of the bodies of the head of the history `stream` that an item at
/// one of `creating` consumes and that no state of `evaluations` holds, if
/// any: the item can make such a body too, and then no item stands between.
fn ended_unheld(
    definition: &ProductDefinitionId,
    stream: &str,
    consumed: &Consumed,
    creating: &BTreeSet<usize>,
    read: &Read,
    evaluations: &[Evaluation],
) -> Option<LossNote> {
    let held = stated_bodies(evaluations);
    let bodies = consumed
        .placed
        .iter()
        .filter(|(_, consumer)| consumer.is_some_and(|consumer| creating.contains(&consumer)))
        .filter_map(|(key, _)| read.head_consumed.get(key))
        .filter(|body| !held.contains(body))
        .collect::<BTreeSet<_>>();
    (!bodies.is_empty()).then(|| {
        F3dLossCode::HistoryStateBodyOmitted.note(format!(
            "scope {definition}: the states after its timeline items omit the bodies {} of the head of {stream}: a component that a timeline item creates consumes them at that item, and no stated state holds them.",
            join(bodies.into_iter().map(BodyId::as_str))
        ))
    })
}

/// The losses of the bodies of the head of the history `stream` that the
/// states of `evaluations` hold although consuming scopes select them, one
/// for each set of scopes: no timeline item is known to own these scopes.
fn unresolved_consumers(
    definition: &ProductDefinitionId,
    stream: &str,
    consumed: &Consumed,
    read: &Read,
    evaluations: &[Evaluation],
) -> Vec<LossNote> {
    let held = stated_bodies(evaluations);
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

/// The bodies that the states of `evaluations` insert.
fn stated_bodies(evaluations: &[Evaluation]) -> HashSet<&BodyId> {
    evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .flat_map(|content| &content.delta.records.bodies)
        .map(|body| &body.id)
        .collect()
}

/// The bodies that the states give an owner the file does not state for
/// them, by history index, rule, and owner.
type Marks = BTreeMap<(usize, Rule, ProductDefinitionId), BTreeSet<BodyId>>;

/// The losses of `marks`.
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

/// The current bodies of each history, whose record space is the entry of
/// `spaces` at its index, and the current bodies in no history.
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

/// The losses of the current bodies `inherited` of the scope `definition`,
/// which lie in no history of its document: those of the other documents of
/// its archive, and the others.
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

/// `items`, separated by commas.
fn join<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    items.into_iter().collect::<Vec<_>>().join(", ")
}

/// Source bytes for one model blob with a history partition.
enum BlobSource<'s> {
    Bytes(&'s [u8]),
    Owned(std::sync::Arc<[u8]>),
    Deferred(&'s crate::container::BrepSource<'s>),
}

/// Metadata and on-demand byte source for one history-bearing model blob.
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

/// One model blob with a history partition.
struct History<'s> {
    blob: HistoryBlob<'s>,
    /// The basename of the blob.
    name: &'s str,
    /// The prefix of the record ids of the blob.
    space: String,
    /// The native id of each stored state, by state id. The head has the
    /// highest key.
    states: BTreeMap<i64, String>,
}

/// The items of a timeline, their states, and the stored states read.
struct Chain<'c, 'e> {
    entries: &'c [Entry<'e>],
    planned: &'c [Planned],
    wants: &'c [Vec<Option<Want>>],
    histories: &'c [History<'c>],
    heads: &'c [Option<i64>],

    /// The current bodies of each history.
    held: &'c [BTreeSet<BodyId>],
    /// The one owner of the current bodies of each history, if any.
    owners: &'c [Option<ProductDefinitionId>],
    consumed: &'c [Consumed],
    current: &'c ResolvedStateView<'c>,
}

impl Chain<'_, '_> {
    /// The stop at the item `index` of the plan, which leaves its state and
    /// the states of the earlier items unstated.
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

/// The head of one history and its steps along the plan.
struct Walk {
    read: Read,
    steps: Steps,
}

/// What reads the stored states of one scope.
struct Reader<'r, 'c> {
    workers: usize,
    projected_ends: usize,
    ctx: &'r DecodeContext<'c>,
    ir: &'r CadIr,
    fidelity: &'r SourceFidelity,
    scope: &'r Scope,
    tails: &'r Tails<'r>,
    pose_gap: &'r mut Option<PoseGap>,
    /// The states of the scopes that the timeline items own.
    owned: &'r owned::Items<'r>,
    /// Why a history that owned states bind is not read, by index.
    unread: &'r mut BTreeMap<usize, String>,
    /// The owner that the component-ownership rule gives each history-only
    /// body-map pair, by pair id.
    pairs: &'r HashMap<String, HistoryPairOwner>,
    bindings: &'r [DesignBodyBinding],
    /// The native ids of the states that hold a body.
    body_states: &'r BTreeSet<String>,
    shared_ids: &'r SharedDocumentIds,
    digests: DigestCache,
    losses: &'r mut Vec<LossNote>,
    /// Unique `(blob_name, asm_body_key)` to qualified `BodyId` resolved from
    /// history heads.
    head_consumed: &'r mut BTreeMap<(String, u64), BodyId>,
}

/// Those of the histories `contradicted`, by index, in which an item of
/// `entries` takes an owned state, with why the walk stops them.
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

/// The histories that only the owned states of items of `entries` bind and
/// whose walk in `reads` fails, by index, with why.
fn unread_owned(
    entries: &[Entry<'_>],
    reads: &[Result<Walk, String>],
    heads: &[Option<i64>],
    wants: &[Vec<Option<Want>>],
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
            let reason = match &reads[at] {
                // The current geometry holds each state that the plan wants.
                Err(_)
                    if last_items(entries, heads)[at].map(|(state, _)| state) == heads[at]
                        && wants.iter().all(|wants| {
                            wants[at].as_ref().map(|want| want.state) == heads[at]
                        }) =>
                {
                    return None;
                }
                Err(reason) => reason.clone(),
                Ok(walk) => {
                    let stop = walk.steps.stops_at?;
                    match walk.steps.changes.get(stop) {
                        Some(Change::Failed(reason)) => reason.clone(),
                        _ => "a step of its walk is not taken".to_owned(),
                    }
                }
            };
            Some((at, reason))
        })
        .collect()
}

impl<'r> Reader<'r, '_> {
    /// Pushes to `out` the evaluations of the scope's stored states, and to
    /// `carried` the native records they reference that the document does
    /// not hold. The inner error says why no state of the scope is stated.
    fn read(
        &mut self,
        source: HistorySource<'_>,
        out: &mut Vec<Evaluation>,
        carried: &mut Vec<UnknownRecord>,
    ) -> Result<Result<(), String>, CodecError> {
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
        let current = ir
            .resolved_current_state_view(&scope.definition, &scope.at)
            .map_err(|error| {
                CodecError::malformed(format_args!(
                    "F3D scope {} has no current state: {error}",
                    scope.definition
                ))
            })?;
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
        let owners = history_owners(&held, &current);
        let part_items = part_items(self.tails, &items, &linking, &histories);
        let mut consumed = self.consumed(&histories, &owners, &part_items, &current);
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
        let wants = wants(&entries, &planned, &consumed);
        let mut reads = self.reads(&histories, &held, &heads, &consumed, &wants, &current)?;
        self.unread
            .extend(unread_owned(&entries, &reads, &heads, &wants));
        let mut seen_head_keys = BTreeSet::new();
        for (history, read) in histories.iter().zip(&reads) {
            let Ok(walk) = read else { continue };
            for (&key, body) in &walk.read.head_consumed {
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
            |index| reads[index].is_ok(),
            |index, state| {
                histories[index]
                    .blob
                    .with_blob(|blob| stored_states::same_geometry_since(self.ctx, blob, state))
            },
        )?;
        self.losses.extend(tails);
        for (((history, consumed), read), owner) in
            histories.iter().zip(&consumed).zip(&reads).zip(&owners)
        {
            if let Ok(walk) = read {
                self.losses.extend(omitted(
                    &scope.definition,
                    history.blob.stream,
                    consumed,
                    &walk.read,
                    owner.as_ref(),
                ));
            }
        }
        let chain = Chain {
            entries: &entries,
            planned: &planned,
            wants: &wants,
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
        let stop = self.emit(&chain, &mut reads, configuration, &mut marks, out, carried)?;
        if let Some(stop) = stop {
            self.losses.extend(stopped(&scope.definition, &stop));
        }
        for (((history, consumed), read), owner) in
            histories.iter().zip(&consumed).zip(&reads).zip(&owners)
        {
            if let Ok(walk) = read {
                self.losses.extend(unheld(
                    &scope.definition,
                    history.blob.stream,
                    consumed,
                    &walk.read,
                    owner.as_ref(),
                    out,
                ));
                self.losses.extend(ended_unheld(
                    &scope.definition,
                    history.blob.stream,
                    consumed,
                    &creating,
                    &walk.read,
                    out,
                ));
                self.losses.extend(unresolved_consumers(
                    &scope.definition,
                    history.blob.stream,
                    consumed,
                    &walk.read,
                    out,
                ));
            }
        }
        self.losses
            .extend(marked(&scope.definition, &histories, &marks));
        let emitted = emitted_planned(&planned, &entries, out);
        for (&index, reason) in &contradicted {
            if planned[..emitted]
                .iter()
                .all(|item| item.targets[index].is_some())
            {
                continue;
            }
            let mut bodies = held[index].clone();
            if let Ok(walk) = &reads[index] {
                bodies.extend(walk.read.head_consumed.values().cloned());
                bodies.extend(walk.read.head_unnamed.iter().cloned());
                bodies.extend(walk.read.head_key_lost.iter().cloned());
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
        self.losses
            .extend(holding(&scope.definition, &entries, &planned[..emitted]));
        self.losses.extend(removals_unread(
            &scope.definition,
            &entries,
            &planned[..emitted],
        ));
        for (index, start) in starts.iter().enumerate().rev() {
            let Some(states) = earlier_states(
                &entries,
                &others,
                start,
                &histories[start.history].space,
                &planned[..emitted],
                (&scope.bodies, &out[..]),
            ) else {
                continue;
            };
            match held_start(&scope.definition, &entries, &histories, start, states) {
                Some(loss) => self.losses[first_start + index] = loss,
                None => {
                    self.losses.remove(first_start + index);
                }
            }
        }
        Ok(Ok(()))
    }

    /// Whether `member`, which has no entry, changes no state: a feature
    /// that is stateless in `configuration`. A container, or a feature with
    /// no stateless reading, is taken to change one.
    fn stateless(&self, member: &Member, configuration: Option<&ConfigurationId>) -> bool {
        match member {
            Member::Feature(feature) => self
                .ir
                .is_stateless(feature, configuration)
                .unwrap_or(false),
            Member::Container(_) => false,
        }
    }

    /// The entry of a member that is a feature of the root document.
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
        let role = role.settled(tail.map(|tail| tail.state.is_some()));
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

    /// The consumed bodies of the head of each of `histories`: the
    /// history-only bodies of the root document's body maps that name its
    /// blob, with their owners in `current`, where `owners` holds the one
    /// owner of the current bodies of each history. A scope of `parts` consumes
    /// at the item that holds it. The model states a root
    /// component that holds no current body as the root definition of the
    /// scope, which then owns the bodies of that component.
    fn consumed(
        &self,
        histories: &[History<'_>],
        owners: &[Option<ProductDefinitionId>],
        parts: &HashMap<(&str, u64), u64>,
        current: &ResolvedStateView<'_>,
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
            .collect::<crate::history_records::fast_map::FastMap<_, _>>();
        let mut root_component = None;
        for binding in self.bindings.iter().filter(|binding| binding.history_only) {
            let Some(stream) = crate::ids::native_stream(binding.id()) else {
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
            consumed.own(&pairs, &defined, history.as_ref(), current);
        }
        out
    }

    /// The head of each of `histories` and its steps into the states that
    /// `wants` names, or why they are not read.
    fn reads(
        &self,
        histories: &[History<'_>],
        held: &[BTreeSet<BodyId>],
        heads: &[Option<i64>],
        consumed: &[Consumed],
        wants: &[Vec<Option<Want>>],
        current: &ResolvedStateView<'_>,
    ) -> Result<Vec<Result<Walk, String>>, CodecError> {
        const WINDOW: u64 = 64 << 20;
        const NORMAL_WINDOW: u64 = 16 << 20;
        const HEAVY_BYTES: usize = 4 << 20;
        struct Attempt {
            walk: Result<Walk, String>,
            items: Vec<usize>,
            stop: usize,
            cancelled: bool,
        }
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
        let owners = history_owners(held, current);
        let names = current
            .names()
            .keys()
            .map(EntityRef::id)
            .collect::<HashSet<_>>();
        let records = Current::new(current.records());
        let shared_ids = self.shared_ids;
        let ir = self.ir;
        let fidelity = self.fidelity;
        let digests = &self.digests;
        let prefix = history_prefix(self.scope.definition.as_str());
        let read = |ctx: &DecodeContext<'_>,
                    reader: &stored_states::StateReader,
                    revision_work: &Rc<WorkBudget>,
                    index: usize,
                    reach: Reach,
                    shared: Option<&AtomicUsize>,
                    inner_workers: usize|
         -> Result<Attempt, CodecError> {
            let history = &histories[index];
            let head = heads[index].map(|state| Want {
                state,
                consumed: BTreeSet::new(),
            });
            let keys = consumed[index].keys();
            let unconsumed = consumed[index].unconsumed();
            let bodies = stored_states::HeadBodies {
                prefix: &prefix,
                current: &held[index],
                keys: &keys,
                unnamed: owners[index].is_some(),
                unconsumed: &unconsumed,
                ordinal_keys: consumed[index].ordinal_keys,
                null_keys: consumed[index].null_keys,
            };
            let projected = bodies.projected();
            if !projected
                && !consumed[index].unlisted_scope
                && wants.iter().all(|wants| wants[index] == head)
            {
                return Ok(Attempt {
                    walk: Err("its states are not read".to_owned()),
                    items: Vec::new(),
                    stop: usize::MAX,
                    cancelled: false,
                });
            }
            let wanted = wants
                .iter()
                .filter_map(|wants| wants[index].clone())
                .filter(|want| projected || Some(want) != head.as_ref())
                .collect();
            let (targets, items) = reach.targets(head.as_ref(), wants, index, projected);
            let mut stepper = Stepper::new(targets, projected, &records, &names, &history.space);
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
                reader.read_with_workers(ctx, blob, &bodies, &wanted, &mut stepper, inner_workers)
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
                Ok(Walk {
                    read,
                    steps: stepper.finish(),
                })
            });
            let mut stop = Reach::default();
            stop.walked(&walk, &items, head.as_ref(), wants, index);
            Ok(Attempt {
                walk,
                items,
                stop: stop.0,
                cancelled,
            })
        };
        let mut out = Vec::with_capacity(histories.len());
        let mut reach = Reach::default();
        // A trailing stream larger than the light window needs the
        // committed prefix's exact reach. Otherwise a shortened timeline
        // can force a second walk of the entire stream.
        let parallel = histories
            .iter()
            .rposition(|history| u64_from_index(history.blob.len()) <= WINDOW)
            .map_or(0, |last| last + 1);
        let workers = self.workers.min(parallel);
        if workers > 1 {
            struct OuterGuard<'a>(&'a AtomicUsize);
            impl Drop for OuterGuard<'_> {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Relaxed);
                }
            }
            let outer_workers = self.workers;
            let active_outer = AtomicUsize::new(0);
            let mut options = ForkOptions {
                workers,
                max_inflight_weight: Some(NORMAL_WINDOW),
            }
            .with_heavy_weight(u64_from_index(HEAVY_BYTES));

            let mut heavy_indices = Vec::new();
            let mut normal_indices = Vec::new();
            for (i, history) in histories.iter().enumerate().take(parallel) {
                if history.blob.len() >= HEAVY_BYTES {
                    heavy_indices.push(i);
                } else {
                    normal_indices.push(i);
                }
            }
            let heavy_total_bytes: usize =
                heavy_indices.iter().map(|&i| histories[i].blob.len()).sum();
            let heavy_concurrent = if heavy_indices.len() >= 2 && heavy_total_bytes <= (64 << 20) {
                2
            } else {
                1
            };
            options.max_heavy_concurrent = heavy_concurrent;
            let heavy_inner_workers = (outer_workers / heavy_concurrent).max(1);
            let use_heavy_first = !heavy_indices.is_empty() && !normal_indices.is_empty();

            if use_heavy_first {
                // Run heavy histories first while `out` holds no accumulated normal walks,
                // then drain normal waves and commit everything in canonical `0..parallel` order.
                heavy_indices.sort_unstable_by(|&a, &b| {
                    histories[b].blob.len().cmp(&histories[a].blob.len())
                });
                let heavy_work = reader.work.remaining();
                let heavy_revisions = revision_work.remaining();
                let heavy_state_pool = Arc::new(AtomicWorkPool::new(heavy_work, workers));
                let heavy_revision_pool = Arc::new(AtomicWorkPool::new(heavy_revisions, workers));
                let heavy_shared = AtomicUsize::new(reach.0);
                let heavy_forks = self.ctx.fork_each_with(
                    options,
                    &heavy_indices,
                    |&index| u64_from_index(histories[index].blob.len()),
                    |ctx, &index| {
                        active_outer.fetch_add(1, Relaxed);
                        let _guard = OuterGuard(&active_outer);
                        let reader = stored_states::StateReader::with_budget(
                            ir.tolerances,
                            WorkBudget::drawing_from(&heavy_state_pool, heavy_work),
                        );
                        let revision = Rc::new(WorkBudget::drawing_from(
                            &heavy_revision_pool,
                            heavy_revisions,
                        ));
                        let result = read(
                            ctx,
                            &reader,
                            &revision,
                            index,
                            Reach(heavy_shared.load(Relaxed)),
                            Some(&heavy_shared),
                            heavy_inner_workers,
                        )
                        .ok()?;
                        if reader.work.exhausted() || revision.exhausted() {
                            return None;
                        }
                        Some((result, reader.work.consumed(), revision.consumed()))
                    },
                );
                let mut heavy_pending = BTreeMap::new();
                for (&index, fork) in heavy_indices.iter().zip(heavy_forks) {
                    heavy_pending.insert(index, fork);
                }
                let heavy_set: BTreeSet<usize> = heavy_indices.iter().copied().collect();
                let mut normal_pending = std::collections::VecDeque::new();
                let mut normal_pos = 0_usize;
                let step = (2 * workers).clamp(16, 32);
                let mut first_wave = true;
                'heavy_first_waves: while out.len() < parallel {
                    let wave_cap = if first_wave {
                        first_wave = false;
                        workers
                    } else {
                        step
                    };
                    let wave_end = (normal_pos + wave_cap).min(normal_indices.len());
                    let wave_slice = &normal_indices[normal_pos..wave_end];
                    let complete = if wave_slice.is_empty() {
                        true
                    } else {
                        let shared = AtomicUsize::new(reach.0);
                        let work = reader.work.remaining();
                        let revisions = revision_work.remaining();
                        let state_pool = Arc::new(AtomicWorkPool::new(work, workers));
                        let revision_pool = Arc::new(AtomicWorkPool::new(revisions, workers));
                        let forks = self.ctx.fork_each_with(
                            options,
                            wave_slice,
                            |&index| u64_from_index(histories[index].blob.len()),
                            |ctx, &index| {
                                active_outer.fetch_add(1, Relaxed);
                                let _guard = OuterGuard(&active_outer);
                                let reader = stored_states::StateReader::with_budget(
                                    ir.tolerances,
                                    WorkBudget::drawing_from(&state_pool, work),
                                );
                                let revision =
                                    Rc::new(WorkBudget::drawing_from(&revision_pool, revisions));
                                let active = active_outer.load(Relaxed).max(1);
                                let item_workers =
                                    if active < outer_workers && wave_slice.len() < outer_workers {
                                        (outer_workers / active).clamp(1, 4)
                                    } else {
                                        1
                                    };
                                let result = read(
                                    ctx,
                                    &reader,
                                    &revision,
                                    index,
                                    Reach(shared.load(Relaxed)),
                                    Some(&shared),
                                    item_workers,
                                )
                                .ok()?;
                                if reader.work.exhausted() || revision.exhausted() {
                                    return None;
                                }
                                if !result.cancelled {
                                    shared.fetch_min(result.stop, Relaxed);
                                }
                                Some((result, reader.work.consumed(), revision.consumed()))
                            },
                        );
                        let done = forks.len() == wave_slice.len();
                        for (&index, fork) in wave_slice.iter().zip(forks) {
                            normal_pending.push_back((index, fork));
                        }
                        normal_pos = wave_end;
                        done
                    };
                    while out.len() < parallel {
                        let index = out.len();
                        let fork = if heavy_set.contains(&index) {
                            let Some(fork) = heavy_pending.remove(&index) else {
                                break 'heavy_first_waves;
                            };
                            fork
                        } else if normal_pending.front().is_some_and(|(i, _)| *i == index) {
                            let Some((_, fork)) = normal_pending.pop_front() else {
                                break 'heavy_first_waves;
                            };
                            fork
                        } else {
                            break;
                        };
                        let (attempt, state, revision) = &fork.value;
                        let head = heads[index].map(|state| Want {
                            state,
                            consumed: BTreeSet::new(),
                        });
                        let projected =
                            owners[index].is_some() || !consumed[index].unconsumed().is_empty();
                        if attempt.cancelled
                            || attempt.items
                                != reach.targets(head.as_ref(), wants, index, projected).1
                        {
                            let fallback_workers = if heavy_set.contains(&index) {
                                self.workers
                            } else {
                                1
                            };
                            let rerun = read(
                                self.ctx,
                                &reader,
                                &revision_work,
                                index,
                                Reach(reach.0),
                                None,
                                fallback_workers,
                            )?;
                            reach.0 = reach.0.min(rerun.stop);
                            out.push(rerun.walk);
                            continue;
                        }
                        if *state > reader.work.remaining()
                            || *revision > revision_work.remaining()
                            || !self.ctx.commit_fork(&fork)
                        {
                            break 'heavy_first_waves;
                        }
                        reader.work.charge_by(*state);
                        revision_work.charge_by(*revision);
                        reach.0 = reach.0.min(attempt.stop);
                        out.push(fork.value.0.walk);
                    }
                    if !complete {
                        break;
                    }
                }
            } else {
                let indices = (0..parallel).collect::<Vec<_>>();
                let mut wave_ends = vec![workers.min(parallel)];
                let step = (2 * workers).clamp(16, 32);
                let mut next = workers;
                while next < parallel {
                    next = (next + step).min(parallel);
                    wave_ends.push(next);
                }
                'waves: for end in wave_ends {
                    let end = end.min(parallel);
                    let start = out.len();
                    if end <= start {
                        continue;
                    }
                    let shared = AtomicUsize::new(reach.0);
                    let work = reader.work.remaining();
                    let revisions = revision_work.remaining();
                    let state_pool = Arc::new(AtomicWorkPool::new(work, workers));
                    let revision_pool = Arc::new(AtomicWorkPool::new(revisions, workers));
                    let forks = self.ctx.fork_each_with(
                        options,
                        &indices[start..end],
                        |&index| u64_from_index(histories[index].blob.len()),
                        |ctx, &index| {
                            active_outer.fetch_add(1, Relaxed);
                            let _guard = OuterGuard(&active_outer);
                            let reader = stored_states::StateReader::with_budget(
                                ir.tolerances,
                                WorkBudget::drawing_from(&state_pool, work),
                            );
                            let revision =
                                Rc::new(WorkBudget::drawing_from(&revision_pool, revisions));
                            let active = active_outer.load(Relaxed).max(1);
                            let item_workers = if histories[index].blob.len() >= HEAVY_BYTES {
                                heavy_inner_workers
                            } else if active < outer_workers && end - start < outer_workers {
                                (outer_workers / active).clamp(1, 4)
                            } else {
                                1
                            };
                            let result = read(
                                ctx,
                                &reader,
                                &revision,
                                index,
                                Reach(shared.load(Relaxed)),
                                Some(&shared),
                                item_workers,
                            )
                            .ok()?;
                            if reader.work.exhausted() || revision.exhausted() {
                                return None;
                            }
                            if !result.cancelled {
                                shared.fetch_min(result.stop, Relaxed);
                            }
                            Some((result, reader.work.consumed(), revision.consumed()))
                        },
                    );
                    let complete = forks.len() == end - start;
                    for fork in forks {
                        let index = out.len();
                        let (attempt, state, revision) = &fork.value;
                        let head = heads[index].map(|state| Want {
                            state,
                            consumed: BTreeSet::new(),
                        });
                        let projected =
                            owners[index].is_some() || !consumed[index].unconsumed().is_empty();
                        // The item indices identify the exact prefix of this history's target sequence.
                        if attempt.cancelled
                            || attempt.items
                                != reach.targets(head.as_ref(), wants, index, projected).1
                        {
                            let fallback_workers = if histories[index].blob.len() >= HEAVY_BYTES {
                                self.workers
                            } else {
                                1
                            };
                            let rerun = read(
                                self.ctx,
                                &reader,
                                &revision_work,
                                index,
                                Reach(reach.0),
                                None,
                                fallback_workers,
                            )?;
                            reach.0 = reach.0.min(rerun.stop);
                            out.push(rerun.walk);
                            continue;
                        }
                        if *state > reader.work.remaining()
                            || *revision > revision_work.remaining()
                            || !self.ctx.commit_fork(&fork)
                        {
                            break 'waves;
                        }
                        reader.work.charge_by(*state);
                        revision_work.charge_by(*revision);
                        reach.0 = reach.0.min(attempt.stop);
                        out.push(fork.value.0.walk);
                    }
                    if !complete {
                        break;
                    }
                }
            }
        }
        for index in out.len()..histories.len() {
            let attempt = read(
                self.ctx,
                &reader,
                &revision_work,
                index,
                Reach(reach.0),
                None,
                self.workers,
            )?;
            reach.0 = reach.0.min(attempt.stop);
            out.push(attempt.walk);
        }
        Ok(out)
    }

    /// Pushes to `out` the evaluation of the state after each item of the
    /// plan, latest first, each based on the one before it, and to `marks`
    /// each body that takes an owner the file does not state for it. The
    /// chain stops before an evaluation whose native records, with those of
    /// the evaluations after it, can cost more retained bytes to attach to
    /// the document than the allowance left, and before an evaluation whose
    /// records exceed the entity limit left. Returns where the chain stops.
    fn emit(
        &mut self,
        chain: &Chain<'_, '_>,
        reads: &mut [Result<Walk, String>],
        configuration: Option<&ConfigurationId>,
        marks: &mut Marks,
        out: &mut Vec<Evaluation>,
        carried: &mut Vec<UnknownRecord>,
    ) -> Result<Option<Stop>, CodecError> {
        let scope = self.scope;
        let current = chain.current;
        let mut changes = Vec::with_capacity(reads.len());
        let mut previous = Vec::with_capacity(reads.len());
        let mut unnamed = Vec::with_capacity(reads.len());
        let mut consumed = Vec::with_capacity(reads.len());
        for ((read, head), owners) in reads.iter_mut().zip(chain.heads).zip(chain.consumed) {
            let target = head.map(|state| Want {
                state,
                consumed: BTreeSet::new(),
            });
            match read {
                Ok(walk) => {
                    changes.push(Ok(std::collections::VecDeque::from(std::mem::take(
                        &mut walk.steps.changes,
                    ))));
                    previous.push((target, std::mem::take(&mut walk.steps.first)));
                    unnamed.push(walk.steps.unnamed);
                    consumed.push({
                        let mut map =
                            crate::history_records::fast_map::FastMap::with_capacity_and_hasher(
                                owners.owners.len().min(walk.read.head_consumed.len()),
                                std::hash::BuildHasherDefault::default(),
                            );
                        for (key, owner) in &owners.owners {
                            if let Some(value) = walk.read.head_consumed.get(key) {
                                map.insert(value, owner);
                            }
                        }
                        map
                    });
                }
                Err(reason) => {
                    changes.push(Err(reason.as_str()));
                    previous.push((target, Target::default()));
                    unnamed.push(false);
                    consumed.push(crate::history_records::fast_map::FastMap::default());
                }
            }
        }
        let unstepped = ids(current.records())
            .into_iter()
            .filter(|id| {
                !chain
                    .histories
                    .iter()
                    .any(|history| id.starts_with(&history.space))
            })
            .collect::<BTreeSet<_>>();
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
        for (index, planned) in chain.planned.iter().enumerate() {
            let entry = &chain.entries[planned.entry];
            // Inert items that CADIR does not treat as stateless (RigidGroup, Ground,
            // MotionLink, Canvas) carry no ASM state change of their own, yet a
            // downstream feature anchored at Input stops at them when they have no
            // evaluation. Forward the preceding entry's state through each such
            // non-current, non-suppressed inert item strictly between this entry and
            // the previously emitted (later) entry so the delta lands at the highest
            // inert item and every lower item down to `entry` shares that state.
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
                return Ok(Some(chain.stop(
                    index,
                    format!(
                        "the state chain ceiling {} is reached",
                        limits.max_state_chain_depth
                    ),
                )));
            }
            let mut delta = StateDelta::default();
            let mut source_indices = Vec::<usize>::new();
            let mut marking = Vec::new();
            for (at, target) in chain.wants[index].iter().enumerate() {
                if previous[at].0 == *target
                    && !unnamed[at]
                    && (headed[at].is_none() || changes[at].is_ok())
                {
                    continue;
                }
                let history = &chain.histories[at];
                let steps = match &mut changes[at] {
                    Ok(steps) => steps,
                    Err(reason) => {
                        return Ok(Some(chain.stop(
                            index,
                            format!("the history of {}: {reason}", history.blob.stream),
                        )))
                    }
                };
                let name = target.as_ref().map_or_else(
                    || "empty".to_owned(),
                    |target| stored_states::stored_id(target.state).to_string(),
                );
                let next = match steps.pop_front() {
                    Some(Change::Stepped(mut change, next)) => {
                        merge(&mut delta, &mut change);
                        next
                    }
                    Some(Change::Failed(reason)) => {
                        return Ok(Some(chain.stop(
                            index,
                            format!("state {name} of {}: {reason}", history.blob.stream),
                        )))
                    }
                    None => {
                        return Ok(Some(chain.stop(
                            index,
                            format!("state {name} of {} is not read", history.blob.stream),
                        )))
                    }
                };
                if next.source.is_some() {
                    source_indices.push(at);
                }
                let before = &previous[at].1;
                let after = next
                    .bodies
                    .iter()
                    .collect::<crate::history_records::fast_map::FastSet<_>>();
                for body in before.bodies.iter().filter(|body| !after.contains(body)) {
                    if entries.remove(body).is_some() {
                        delta.owners.insert(body.clone(), None);
                    }
                }
                let earlier = before
                    .bodies
                    .iter()
                    .collect::<crate::history_records::fast_map::FastSet<_>>();
                for body in next.bodies.iter().filter(|body| !earlier.contains(body)) {
                    let owner = if chain.held[at].contains(body) {
                        current.owners().get(body).map(|owner| (owner, None))
                    } else if let Some((owner, rule)) = consumed[at].get(body) {
                        Some((owner, (*rule != Rule::Container).then_some(*rule)))
                    } else {
                        chain.owners[at]
                            .as_ref()
                            .map(|owner| (owner, Some(Rule::Assumed)))
                    };
                    let Some((owner, rule)) = owner else {
                        return Ok(Some(chain.stop(
                            index,
                            format!(
                                "the owner of body {body} of {} is not known",
                                history.blob.stream
                            ),
                        )));
                    };
                    if let Some(rule) = rule {
                        marking.push(((at, rule, owner.clone()), body.clone()));
                    }
                    if *owner != scope.definition {
                        delta.owners.insert(body.clone(), Some(owner.clone()));
                        entries.insert(body.clone(), owner.clone());
                    }
                }
                previous[at] = (target.clone(), next);
                unnamed[at] = false;
            }
            let sources = source_indices
                .iter()
                .filter_map(|&at| previous[at].1.source.as_ref())
                .collect::<Vec<_>>();
            let held = carrying.carried.len();
            if let Err(reason) = self.carry(&mut delta, &sources, &mut carrying)? {
                return Ok(Some(chain.stop(index, reason)));
            }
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
                    return Ok(Some(chain.stop(
                        index,
                        "its native records do not fit the retained-byte allowance left".to_owned(),
                    )));
                }
            }
            let count = u64_from_index(len(&delta.records) + delta.removed.len() + 1);
            if let Err(reason) = stored_states::task(self.ctx, "the evaluation", |ctx| {
                ctx.charge_entities(count, "project F3D v11 history states")
                    .map(Ok)
            })? {
                carrying.carried.truncate(held);
                return Ok(Some(chain.stop(index, reason)));
            }
            let delta_owner = inerts.first().copied().unwrap_or(entry);
            let delta_id = evaluation_id(delta_owner.stream, delta_owner.record)?;
            if !current.names().is_empty() {
                let holds = |id: &str| {
                    unstepped.contains(id)
                        || previous.iter().any(|(_, target)| target.named.contains(id))
                };
                self.names(&mut delta, &mut named, current, &holds, &delta_id);
            }
            self.notes(&delta.records, current.records(), &sources, &delta_id);
            sort(&mut delta.records);
            self.projected_ends += sources
                .iter()
                .map(|source| source.projected_ends)
                .sum::<usize>();
            let mut parts = entry.kind.parts();
            let entry_native_ref = match (parts.next(), parts.next()) {
                (Some(part), None) => chain.histories[part.history]
                    .states
                    .get(&part.state)
                    .cloned()
                    .and_then(native_record_id),
                _ => None,
            };
            let forwarded = inerts.into_iter().map(|inert| (inert, None));
            for (stated, native_ref) in forwarded.chain([(entry, entry_native_ref)]) {
                let id = evaluation_id(stated.stream, stated.record)?;
                out.push(Evaluation {
                    id: id.clone(),
                    scope: scope.definition.clone(),
                    configuration: configuration.cloned(),
                    of: Evaluated::State(Position::After(Member::Feature(stated.feature.clone()))),
                    status: EvaluationStatus::Current,
                    content: Some(StateContent {
                        base: bases.link(id)?,
                        delta: std::mem::take(&mut delta),
                    }),
                    native_ref,
                });
            }
            for (key, body) in marking {
                marks.entry(key).or_default().insert(body);
            }
            prev_position = Some(entry.position);
        }
        Ok(None)
    }

    /// Pushes the loss of each admission note of `sources` whose record
    /// `records` states from the state, where the current geometry holds
    /// no equal record, keyed by the evaluation `evaluation` (§3.2). Where
    /// `records` states such a helix curve, pushes one loss for each source
    /// whose decode states helix axes.
    fn notes(
        &mut self,
        records: &Topology,
        current: &Topology,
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

    /// Adds to the records `carrying` carries each native record of
    /// `sources` that a record of `delta` references and that neither the
    /// document nor `carrying` holds. When a historical state stores different
    /// bytes under an existing record id (as when an ASM history overwrites an
    /// undecoded spline slot in place), the historical copy is carried under a
    /// deterministic content-qualified id and references to it inside
    /// `delta.records` are rewritten to match. The inner error names a native
    /// record whose conflict cannot be disambiguated or whose links are absent.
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
        let mut additions = Vec::new();
        let mut rewrites = FastMap::<String, UnknownId>::default();
        let ir = carrying.ir;
        let native = carrying.shared_ids.native(ir);
        let positions = &carrying.positions;
        let carried = &*carrying.carried;
        let digests = &mut carrying.digests;
        for id in referenced(self.ctx, &delta.records, &held)? {
            let unknown = held[id.as_str()];
            let record = match resolve_carry_id(
                &id,
                unknown,
                self.fidelity,
                digests,
                |key| native.contains(key),
                |key| positions.get(key).map(|&index| &carried[index]),
            ) {
                CarryChoice::Reuse => continue,
                CarryChoice::Keep => unknown.clone(),
                CarryChoice::Rewrite(candidate_id, needs_add) => {
                    rewrites.insert(id.clone(), candidate_id.clone());
                    if !needs_add {
                        continue;
                    }
                    let mut renamed = unknown.clone();
                    renamed.set_id(candidate_id);
                    renamed
                }
                CarryChoice::Conflict(reason) => return Ok(Err(reason)),
            };
            for link in record.links() {
                let document = carrying.shared_ids.document(ir);
                if !(document.contains(link.as_str())
                    || native.contains(link.as_str())
                    || self.fidelity.retained_record(link).is_some())
                {
                    return Ok(Err(format!(
                        "its native record {} links {link}, which the document does not hold",
                        record.id()
                    )));
                }
            }
            additions.push(record);
        }
        if !rewrites.is_empty() {
            let lookup: FastMap<&str, UnknownId> = rewrites
                .iter()
                .map(|(k, v)| (k.as_str(), v.clone()))
                .collect();
            rewrite_unknown_references(&mut delta.records, &lookup)?;
        }
        for unknown in additions {
            carrying
                .positions
                .entry(unknown.id().as_str().to_owned())
                .or_insert(carrying.carried.len());
            carrying.carried.push(unknown);
        }
        Ok(Ok(()))
    }

    /// Sets in `delta` the current name of each entity that the state holds
    /// and its base does not name, and removes the name of each entity that
    /// the base names and the state does not hold. A loss names each named
    /// entity whose record the state changes.
    fn names(
        &mut self,
        delta: &mut StateDelta,
        named: &mut BTreeSet<EntityRef>,
        current: &ResolvedStateView<'_>,
        holds: &dyn Fn(&str) -> bool,
        evaluation: &EvaluationId,
    ) {
        if current.names().is_empty() {
            return;
        }
        let changed = ids(&delta.records);
        for (entity, entry) in current.names() {
            let held = holds(entity.id());
            if held && !named.contains(entity) {
                delta.names.insert(entity.clone(), Some(entry.clone()));
                named.insert(entity.clone());
            } else if !held && named.remove(entity) {
                delta.names.insert(entity.clone(), None);
            }
            if held && changed.contains(entity.id()) {
                self.losses.push(F3dLossCode::HistoryStateNameInherited.note(format!(
                    "evaluation {evaluation}: {} keeps its current name, and the state changes its record.",
                    entity.id()
                )));
            }
        }
    }
}

/// The native records that the evaluations carry, and the ids of the
/// document that a carried record is checked against, each read once.
struct Carrying<'r, 'c> {
    ir: &'r CadIr,
    carried: &'c mut Vec<UnknownRecord>,
    /// The position in `carried` of the first record with each id.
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

/// The ids of the document's native unknown records.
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

/// The record ids of `topology` packed for shared membership checks.
fn geometry_id_set(topology: &Topology) -> PackedIdSet {
    let mut ids = Vec::new();
    macro_rules! collect {
        ($($field:ident $arm:ident),*) => {
            $(ids.extend(topology.$field.iter().map(ArenaRecord::record_identity));)*
        };
    }
    topology_arenas!(collect);
    PackedIdSet::from_iter(ids)
}

const DIGEST_CACHE_MAX_BYTES: usize = 64 * 1024;

const RETAIN_SMBH_HISTORIES_LIMIT: usize = 4;
const RETAIN_SMBH_BYTES_LIMIT: usize = 48 << 20;

type DigestMap = FastMap<String, (Vec<u8>, String)>;

#[derive(Clone, Default)]
struct DigestCache {
    by_id: Arc<std::sync::Mutex<DigestMap>>,
}

impl DigestCache {
    fn sha256_hex(&mut self, id: &str, bytes: &[u8]) -> String {
        if bytes.len() <= DIGEST_CACHE_MAX_BYTES {
            {
                let guard = self
                    .by_id
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some((cached_bytes, digest)) = guard.get(id) {
                    if cached_bytes.as_slice() == bytes {
                        return digest.clone();
                    }
                }
            }
            let digest = cadmpeg_ir::hash::sha256_hex(bytes);
            let mut guard = self
                .by_id
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(id.to_owned(), (bytes.to_vec(), digest.clone()));
            return digest;
        }
        cadmpeg_ir::hash::sha256_hex(bytes)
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

/// Rewrites only `UnknownId` reference fields in `records`, matching
/// `Topology::rewrite_identities` without visiting unrelated arenas.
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

/// The ids of `held` that a record of `records` references (restricted to
/// the five arenas that can hold an `UnknownId`).
fn referenced(
    ctx: &DecodeContext<'_>,
    records: &Topology,
    held: &FastMap<&str, &UnknownRecord>,
) -> Result<BTreeSet<String>, CodecError> {
    let mut referenced = BTreeSet::new();
    macro_rules! visit {
        ($($field:ident),*) => {$(
            for record in &records.$field {
                record.visit_references(ctx, &mut |target| {
                    if held.contains_key(target) {
                        referenced.insert(target.to_owned());
                    }
                    Ok(())
                })?;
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
    Ok(referenced)
}

/// The checks of [`Reader::carry`] on the native records that the steps of
/// one history reference, against the document and against the records
/// that the earlier steps of the history carry.
struct CarryStop<'r, 'c, 'task> {
    ctx: &'task DecodeContext<'c>,
    ir: &'r CadIr,
    fidelity: &'r SourceFidelity,
    shared_ids: &'r SharedDocumentIds,
    /// The first record with each id that an earlier step carries.
    carried: FastMap<String, UnknownRecord>,
    digests: DigestCache,
}

impl StepStop for CarryStop<'_, '_, '_> {
    fn stops(&mut self, change: &StateDelta, source: &Source) -> bool {
        let held = source
            .unknowns
            .iter()
            .map(|unknown| (unknown.id().as_str(), unknown))
            .collect::<FastMap<_, _>>();
        if held.is_empty() {
            return false;
        }
        let Ok(referenced) = referenced(self.ctx, &change.records, &held) else {
            return false;
        };
        for id in referenced {
            let unknown = held[id.as_str()];
            match resolve_carry_id(
                &id,
                unknown,
                self.fidelity,
                &mut self.digests,
                |key| self.shared_ids.native(self.ir).contains(key),
                |key| self.carried.get(key),
            ) {
                CarryChoice::Reuse => {}
                CarryChoice::Keep => {
                    self.carried.insert(id, unknown.clone());
                }
                CarryChoice::Rewrite(candidate_id, needs_add) => {
                    if needs_add {
                        let mut renamed = unknown.clone();
                        renamed.set_id(candidate_id.clone());
                        self.carried
                            .insert(candidate_id.as_str().to_owned(), renamed);
                    }
                }
                CarryChoice::Conflict(_) => return true,
            }
        }
        false
    }
}

/// The last plan item whose evaluation the chain can reach, as the walks
/// so far show it.
struct Reach(usize);

impl Default for Reach {
    fn default() -> Self {
        Self(usize::MAX)
    }
}

impl Reach {
    /// The [`targets`] of the history `at` that the evaluations the chain
    /// can reach step into, with their plan items.
    fn targets(
        &self,
        head: Option<&Want>,
        wants: &[Vec<Option<Want>>],
        at: usize,
        unnamed: bool,
    ) -> (Vec<Option<Want>>, Vec<usize>) {
        let (mut targets, mut items) = targets(head.cloned(), wants, at, unnamed);
        items.truncate(items.partition_point(|item| *item <= self.0));
        targets.truncate(items.len() + 1);
        (targets, items)
    }

    /// Takes the plan item at which the chain stops for `walk`, the walk of
    /// the history `at` along the targets of `items`: the item of the change
    /// the walk shows the evaluations stop at, or for a history that is not
    /// walked, the first item that steps it.
    fn walked(
        &mut self,
        walk: &Result<Walk, String>,
        items: &[usize],
        head: Option<&Want>,
        wants: &[Vec<Option<Want>>],
        at: usize,
    ) {
        let stop = match walk {
            Ok(walk) => walk.steps.stops_at.map(|change| items[change]),
            Err(_) => wants.iter().position(|wants| wants[at].as_ref() != head),
        };
        if let Some(stop) = stop {
            self.0 = self.0.min(stop);
        }
    }
}

/// The targets that the plan steps the history `at` through: `head`, then
/// each state of `wants` that differs from the one before it. Where the
/// states keep the `unnamed` bodies of the head and the first want is the
/// head, that want is a target of its own. With them, the index of the
/// plan item whose evaluation takes the step into each later target.
fn targets(
    head: Option<Want>,
    wants: &[Vec<Option<Want>>],
    at: usize,
    unnamed: bool,
) -> (Vec<Option<Want>>, Vec<usize>) {
    let mut out = vec![head.clone()];
    let mut items = Vec::new();
    if unnamed && head.is_some() && wants.first().is_some_and(|wants| wants[at] == head) {
        out.push(head);
        items.push(0);
    }
    for (item, wants) in wants.iter().enumerate() {
        if out.last() != Some(&wants[at]) {
            out.push(wants[at].clone());
            items.push(item);
        }
    }
    (out, items)
}

/// Adds the records and removals of `change` to `delta`.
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

/// A bound of the retained bytes that attaching `records` to a document
/// charges: the compact JSON text of each record's id and links, with each
/// character escaped to at most six bytes.
/// `None` where the bound exceeds `u64`.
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
    /// An identical record is already present under `id`.
    Reuse,
    /// `id` is free; carry `unknown` unchanged.
    Keep,
    /// Carry `unknown` under a content-qualified id (adding it only when the
    /// boolean is `true`) and rewrite references inside `delta.records`.
    Rewrite(cadmpeg_ir::ids::UnknownId, bool),
    /// The conflict cannot be resolved without losing record identity or bytes.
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

/// Where the state `state` after the item with scope tail `tail` lies among
/// `histories`.
/// The one of `candidates` that the parameter scope of `tail` binds.
fn scope_history(
    histories: &[History<'_>],
    tail: &Tail<'_>,
    candidates: impl Iterator<Item = usize> + Clone,
) -> Option<usize> {
    let source = tail.history.and_then(historical_brep_source)?;
    candidates
        .clone()
        .find(|index| histories[*index].name.strip_prefix("BREP.") == Some(source))
        .or_else(|| {
            let mut matching = candidates.filter(|index| {
                histories[*index]
                    .name
                    .strip_prefix("BREP.")
                    .is_some_and(|name| {
                        crate::ids::encoded_identity_key_component_matches(source, name)
                    })
            });
            let first = matching.next()?;
            matching.next().is_none().then_some(first)
        })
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

/// A member is walked while its archive is open. A standalone document
/// can release the design streams before the first walk.
#[derive(Clone, Copy)]
pub(crate) enum HistorySource<'a> {
    Member(&'a ContainerScan<'a>),
    Standalone(&'a Result<HistoryBreps<'a>, CodecError>),
}

#[derive(Default)]
pub(crate) struct HistoryBreps<'a> {
    qualified: bool,
    entries: Vec<HistoryBrep<'a>>,
    state_ids: HashMap<String, BTreeMap<i64, String>>,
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

/// The model blobs of the document that hold a history partition. The inner
/// error says why one of them is not read.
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
    let ids = Schedule::default().map(blobs.len(), |at| {
        let blob = &blobs[at];
        if let Some(states) = known.and_then(|ids| ids.get(blob.stream)) {
            return Some(states.clone());
        }
        blob.with_blob(|b| Ok(stored_states::state_ids(b)))
            .ok()
            .flatten()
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

/// The evaluation of the state after the timeline item whose scope record is
/// `record` in `stream`.
fn evaluation_id(stream: &str, record: u64) -> Result<EvaluationId, CodecError> {
    Identity::new(format!("{stream}:evaluation#after-{record}"))
        .map(EvaluationId::from)
        .map_err(CodecError::malformed)
}

/// The record ids of `topology` that begin with `space`, or all of them.
fn ids(topology: &Topology) -> BTreeSet<&str> {
    let mut found = BTreeSet::new();
    macro_rules! collect {
        ($($field:ident $arm:ident),*) => {
            $(found.extend(topology.$field.iter().map(ArenaRecord::record_identity));)*
        };
    }
    topology_arenas!(collect);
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

/// The ids of `noted` whose record `delta` holds and `current` does not
/// hold as it is.
fn stated<'t>(delta: &'t Topology, current: &Topology, noted: &HashSet<&str>) -> HashSet<&'t str> {
    let mut out = HashSet::new();
    macro_rules! find {
        ($($field:ident $arm:ident),*) => {$({
            let held = delta.$field.iter()
                .filter(|record| noted.contains(record.record_identity()))
                .collect::<Vec<_>>();
            if !held.is_empty() {
                let present = current.$field.iter()
                    .filter(|record| noted.contains(record.record_identity()))
                    .map(|record| (record.record_identity(), record))
                    .collect::<HashMap<_, _>>();
                for record in held {
                    if present.get(record.record_identity()) != Some(&record) {
                        out.insert(record.record_identity());
                    }
                }
            }
        })*};
    }
    topology_arenas!(find);
    out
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
