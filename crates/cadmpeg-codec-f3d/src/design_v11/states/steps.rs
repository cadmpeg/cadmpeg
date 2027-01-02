// SPDX-License-Identifier: Apache-2.0
//! The change of one history into each state that the timeline's states
//! step it through, taken as the walk reads each state.
//!
//! Operates directly over persistent `CoW` [`RowSnapshot`]s and
//! [`SlotRevisionTree`]s inside single-owner [`StepperSnapshots`], diffing in
//! `O(Δ)` by skipping identical `Arc::ptr_eq` subtrees and emitting compact
//! [`RowEdit::Historical`] / [`RowEdit::Current`] deltas with zero full-`Topology`
//! scans or clones on the hot path.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashSet};
use std::hash::BuildHasher;
use std::sync::Arc;

use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::brep::{ProceduralOwners, Topology};
use cadmpeg_ir::design::evaluation::StateDelta;
use cadmpeg_ir::design::refs::RecordRef;
use cadmpeg_ir::ids::{BodyId, ProceduralCurveId, ProceduralSurfaceId};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::queries::state_view::{GlobalRowHandle, ResolvedStateView, TopologyArena};
use cadmpeg_ir::schema::ArenaRecord;
use cadmpeg_ir::topology_arenas;

use crate::geometry_admission::Note;
use crate::history::stored_states::row_snapshot::{
    InitialHeadSnapshot, PagedRowArena, RequestedSnapshot, RowOrderKey, RowSnapshot,
    SlotRevisionTree, SourceMeta,
};
use crate::history::stored_states::{Revisions, Sink, Slots, StateRecords, Want};

// ---------------------------------------------------------------------------
// Compact `RowEdit::{Historical(Arc<Row>), Current(GlobalRowHandle)}` delta
// ---------------------------------------------------------------------------

/// One inserted or updated row inside [`CompactTopologyEdits`].
///
/// - [`RowEdit::Historical`]: refcounted historical row shared directly from
///   [`RowSnapshot`] (`O(1)` refcount bump during stepping; moved via
///   [`Arc::try_unwrap`] at final materialization when uniquely owned).
/// - [`RowEdit::Current`]: compact 16-byte handle addressing `&CadIr::geometry`
///   directly for BOTH whole and partial [`ResolvedStateView`] extents.
#[derive(Clone, PartialEq)]
pub(crate) enum RowEdit<T> {
    Historical(Arc<T>),
    Current(GlobalRowHandle),
}

impl<T: Clone> RowEdit<T> {
    #[inline]
    pub(crate) fn resolve<'a>(&'a self, global_arena: &'a [T]) -> &'a T {
        match self {
            Self::Historical(arc) => arc.as_ref(),
            Self::Current(handle) => &global_arena[handle.global_index()],
        }
    }

    #[inline]
    pub(crate) fn into_owned(self, global_arena: &[T]) -> T {
        match self {
            Self::Historical(arc) => {
                Arc::try_unwrap(arc).unwrap_or_else(|shared| (*shared).clone())
            }
            Self::Current(handle) => global_arena[handle.global_index()].clone(),
        }
    }
}

/// Compact per-arena list of [`RowEdit`]s for all 15 `Topology` record families.
#[derive(Clone, Default)]
pub(crate) struct CompactTopologyEdits {
    pub(crate) bodies: Vec<RowEdit<cadmpeg_ir::topology::Body>>,
    pub(crate) regions: Vec<RowEdit<cadmpeg_ir::topology::Region>>,
    pub(crate) shells: Vec<RowEdit<cadmpeg_ir::topology::Shell>>,
    pub(crate) faces: Vec<RowEdit<cadmpeg_ir::topology::Face>>,
    pub(crate) loops: Vec<RowEdit<cadmpeg_ir::topology::Loop>>,
    pub(crate) coedges: Vec<RowEdit<cadmpeg_ir::topology::Coedge>>,
    pub(crate) edges: Vec<RowEdit<cadmpeg_ir::topology::Edge>>,
    pub(crate) vertices: Vec<RowEdit<cadmpeg_ir::topology::Vertex>>,
    pub(crate) points: Vec<RowEdit<cadmpeg_ir::topology::Point>>,
    pub(crate) surfaces: Vec<RowEdit<cadmpeg_ir::geometry::Surface>>,
    pub(crate) curves: Vec<RowEdit<cadmpeg_ir::geometry::Curve>>,
    pub(crate) subds: Vec<RowEdit<cadmpeg_ir::subd::SubdSurface>>,
    pub(crate) pcurves: Vec<RowEdit<cadmpeg_ir::geometry::pcurve::Pcurve>>,
    pub(crate) procedural_surfaces: Vec<RowEdit<cadmpeg_ir::geometry::ProceduralSurface>>,
    pub(crate) procedural_curves: Vec<RowEdit<cadmpeg_ir::geometry::ProceduralCurve>>,
}

impl CompactTopologyEdits {
    pub(crate) fn len(&self) -> usize {
        let mut count = 0_usize;
        macro_rules! add {
            ($($field:ident $arm:ident),*) => {
                $(
                    if let Some(next) = count.checked_add(self.$field.len()) {
                        count = next;
                    } else {
                        return usize::MAX;
                    }
                )*
            };
        }
        topology_arenas!(add);
        count
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[cfg(test)]
    pub(crate) fn from_topology(topology: Topology) -> Self {
        let mut out = Self::default();
        macro_rules! wrap {
            ($($field:ident $arm:ident),*) => {
                $(out.$field = topology.$field.into_iter().map(|row| RowEdit::Historical(Arc::new(row))).collect();)*
            };
        }
        topology_arenas!(wrap);
        out
    }

    /// Consumes `self`, moving uniquely owned `Arc<Row>` via `Arc::try_unwrap`
    /// and cloning multiply-referenced rows and `RowEdit::Current` handles from
    /// `global_geometry`.
    pub(crate) fn materialize_into(self, global_geometry: &Topology, out: &mut Topology) {
        Self::write_into(std::borrow::Cow::Owned(self), global_geometry, out);
    }

    /// Clones edits into `out` when the owning `CompactChangeDelta` is shared.
    pub(crate) fn clone_into(&self, global_geometry: &Topology, out: &mut Topology) {
        Self::write_into(std::borrow::Cow::Borrowed(self), global_geometry, out);
    }

    fn write_into(
        edits: std::borrow::Cow<'_, Self>,
        global_geometry: &Topology,
        out: &mut Topology,
    ) {
        macro_rules! emit {
            ($($field:ident $arm:ident),*) => {
                match edits {
                    std::borrow::Cow::Owned(owned) => {
                        $(
                            if !owned.$field.is_empty() {
                                out.$field.reserve(owned.$field.len());
                                for edit in owned.$field {
                                    out.$field.push(edit.into_owned(&global_geometry.$field));
                                }
                            }
                        )*
                    }
                    std::borrow::Cow::Borrowed(borrowed) => {
                        $(
                            if !borrowed.$field.is_empty() {
                                out.$field.reserve(borrowed.$field.len());
                                for edit in &borrowed.$field {
                                    out.$field.push(edit.resolve(&global_geometry.$field).clone());
                                }
                            }
                        )*
                    }
                }
            };
        }
        topology_arenas!(emit);
    }

    pub(crate) fn to_topology(&self, global_geometry: &Topology) -> Topology {
        let mut out = Topology::default();
        self.clone_into(global_geometry, &mut out);
        out
    }
}

/// Compact change delta stored in `WalkArena` / `HistoryWalkMemo`.
///
/// Preserves exact arena-primary + before-`RowOrderKey`-secondary `removed`
/// ordering and defers `StateDelta` materialization until final emission.
#[derive(Clone, Default)]
pub(crate) struct CompactChangeDelta {
    pub(crate) records: CompactTopologyEdits,
    pub(crate) removed: Vec<RecordRef>,
    /// Unknown record IDs referenced by this delta when scanned for its single
    /// history's `source.unknowns` during [`StepStop::stops`].
    pub(crate) referenced: Option<Box<[String]>>,
}

impl CompactChangeDelta {
    pub(crate) fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.records.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn from_state_delta(delta: StateDelta) -> Self {
        Self {
            records: CompactTopologyEdits::from_topology(delta.records),
            removed: delta.removed,
            referenced: None,
        }
    }

    pub(crate) fn materialize_into(self, global_geometry: &Topology, out: &mut StateDelta) {
        self.records
            .materialize_into(global_geometry, &mut out.records);
        if out.removed.is_empty() {
            out.removed = self.removed;
        } else {
            out.removed.extend(self.removed);
        }
    }

    pub(crate) fn clone_into_delta(&self, global_geometry: &Topology, out: &mut StateDelta) {
        self.records.clone_into(global_geometry, &mut out.records);
        out.removed.extend(self.removed.iter().cloned());
    }

    pub(crate) fn into_state_delta(self, global_geometry: &Topology) -> StateDelta {
        let mut out = StateDelta::default();
        self.materialize_into(global_geometry, &mut out);
        out
    }
}

// ---------------------------------------------------------------------------
// Targets, sources, and step outputs
// ---------------------------------------------------------------------------

#[derive(Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct Target {
    pub(super) bodies: Vec<BodyId>,
    pub(super) named: Arc<cadmpeg_f3d_native::history_records::fast_map::FastSet<Arc<str>>>,
    pub(super) source: Option<Source>,
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct Source {
    pub(super) projected_ends: usize,
    pub(super) unknowns: Vec<UnknownRecord>,
    pub(super) notes: Vec<Note>,
    pub(super) helix_axes_assumed: usize,
}

impl Source {
    fn from_meta(meta: &SourceMeta) -> Self {
        Self {
            projected_ends: meta.projected_ends,
            unknowns: meta.unknowns.to_vec(),
            notes: meta.notes.to_vec(),
            helix_axes_assumed: meta.helix_axes_assumed,
        }
    }
}

pub(crate) enum CompactChange {
    Stepped(Box<CompactChangeDelta>, Target),
    Failed(String),
}

pub(crate) struct CompactSteps {
    pub(crate) first: Target,
    pub(crate) changes: Vec<CompactChange>,
    pub(crate) unnamed: bool,
    pub(crate) stops_at: Option<usize>,
    pub(crate) stops_chain: bool,
}

#[cfg(test)]
impl CompactSteps {
    pub(crate) fn into_steps(self, global_geometry: &Topology) -> Steps {
        let changes = self
            .changes
            .into_iter()
            .map(|change| match change {
                CompactChange::Stepped(delta, target) => {
                    Change::Stepped(Box::new(delta.into_state_delta(global_geometry)), target)
                }
                CompactChange::Failed(reason) => Change::Failed(reason),
            })
            .collect();
        Steps {
            first: self.first,
            changes,
            unnamed: self.unnamed,
            stops_at: self.stops_at,
            stops_chain: self.stops_chain,
        }
    }
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) enum Change {
    Stepped(Box<StateDelta>, Target),
    Failed(String),
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct Steps {
    pub(crate) first: Target,
    pub(crate) changes: Vec<Change>,
    pub(crate) unnamed: bool,
    pub(crate) stops_at: Option<usize>,
    #[cfg(test)]
    pub(crate) stops_chain: bool,
}

// ---------------------------------------------------------------------------
// Single-owner `StepperSnapshots` preserving all 3 baseline invariants
// ---------------------------------------------------------------------------

/// Lightweight status tag for a projected plain Head.
///
/// A successful projected plain Head's [`RequestedSnapshot`] has ONE single
/// owner ([`StepperSnapshots::pending`], counted in [`StepperSnapshots::kept`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HeadProjectionStatus {
    NotRequested,
    SuppressedUseInitialHead,
    RequestedPending,
    RequestedUnread,
}

/// Single-owner snapshot table preserving ALL THREE baseline `Stepper` invariants:
/// 1. `uses`: decremented to `0` WITHOUT removing its key (`contains_key`
///    retains duplicate physical state IDs like `8 -> 7a -> 7b -> 6` in
///    `pending`, updating `kept` identically).
/// 2. `pending`: SINGLE owner of BOTH projected plain Head AND ordinary wanted
///    states (`kept` is the exact sum of `logical_entity_count` over live
///    `pending` entries).
/// 3. `saved_revisions`: FIRST-SEEN [`SlotRevisionTree`] roots keyed by
///    `state_id`, NEVER overwritten when `pending` geometry for `7a` is later
///    replaced by `7b`.
pub(crate) struct StepperSnapshots {
    pub(crate) initial_head: Option<InitialHeadSnapshot>,
    pub(crate) projection_status: HeadProjectionStatus,
    pub(crate) uses: BTreeMap<Want, usize>,
    pub(crate) pending: BTreeMap<Want, Result<RequestedSnapshot, String>>,
    pub(crate) saved_revisions: FastMap<i64, SlotRevisionTree>,
    pub(crate) kept: usize,
}

impl StepperSnapshots {
    fn new(uses: BTreeMap<Want, usize>, unnamed: bool) -> Self {
        Self {
            initial_head: None,
            projection_status: if unnamed {
                HeadProjectionStatus::SuppressedUseInitialHead
            } else {
                HeadProjectionStatus::NotRequested
            },
            uses,
            pending: BTreeMap::new(),
            saved_revisions: FastMap::default(),
            kept: 0,
        }
    }

    fn snapshot_count(state: &Result<RequestedSnapshot, String>) -> usize {
        state
            .as_ref()
            .map_or(0, |snap| snap.rows.logical_entity_count)
    }

    fn keep(&mut self, want: Want, snapshot: Result<RequestedSnapshot, String>) {
        let added = Self::snapshot_count(&snapshot);
        if let Some(replaced) = self.pending.insert(want, snapshot) {
            let removed = Self::snapshot_count(&replaced);
            if removed >= self.kept {
                self.kept = 0;
            } else if let Some(left) = self.kept.checked_sub(removed) {
                self.kept = left;
            }
        }
        if let Some(sum) = self.kept.checked_add(added) {
            self.kept = sum;
        } else {
            self.kept = usize::MAX;
        }
    }

    fn take(&mut self, want: &Want) -> Option<Result<RequestedSnapshot, String>> {
        let snapshot = self.pending.remove(want)?;
        let removed = Self::snapshot_count(&snapshot);
        if removed >= self.kept {
            self.kept = 0;
        } else if let Some(left) = self.kept.checked_sub(removed) {
            self.kept = left;
        }
        Some(snapshot)
    }

    /// Saves the FIRST-SEEN revision tree for `state_id` (never overwriting an
    /// existing entry when a duplicate physical state ID arrives later).
    fn save_first_seen_revisions(&mut self, state_id: i64, tree: SlotRevisionTree) {
        self.saved_revisions.entry(state_id).or_insert(tree);
    }

    fn retain_live_revisions(&mut self, head_state: Option<i64>, previous_state: Option<i64>) {
        let uses = &self.uses;
        self.saved_revisions.retain(|state, _| {
            Some(*state) == head_state
                || Some(*state) == previous_state
                || uses
                    .iter()
                    .any(|(want, count)| want.state == *state && *count > 0)
        });
    }
}

enum HeldSnapshot {
    Empty,
    Head,
    InitialHead(Box<InitialHeadSnapshot>),
    ReleasedInitialHead(Box<InitialHeadSnapshot>),
    State(Box<RequestedSnapshot>),
    Released(Box<RequestedSnapshot>),
}

pub(crate) trait StepStop {
    fn stops(&mut self, change: &mut CompactChangeDelta, source: &Source) -> bool;
}

enum Stopping<'c> {
    Unchecked,
    Checked(Box<dyn StepStop + 'c>),
    Stopped,
}

pub(crate) struct Stepper<'c, 'r> {
    targets: Vec<Option<Want>>,
    unnamed: bool,
    settled: bool,
    current: &'c Current<'r>,
    names: &'c HashSet<&'c str>,
    snapshots: StepperSnapshots,
    repeated: Vec<bool>,
    revision_work: std::rc::Rc<cadmpeg_core::decode::WorkBudget>,
    head_sparse: Topology,
    empty_snapshot: RowSnapshot,
    versions: Versions<'r>,
    differs: bool,
    space: &'c str,
    previous: (Option<Want>, HeldSnapshot),
    previous_named: Option<Arc<cadmpeg_f3d_native::history_records::fast_map::FastSet<Arc<str>>>>,
    empty_named: Arc<cadmpeg_f3d_native::history_records::fast_map::FastSet<Arc<str>>>,
    first: Target,
    changes: Vec<CompactChange>,
    stop: Stopping<'c>,
    reach: Option<(&'c std::sync::atomic::AtomicUsize, &'c [usize])>,
    pub(super) cancelled: std::cell::Cell<bool>,
}

impl Sink for Stepper<'_, '_> {
    fn supports_row_snapshots(&self) -> bool {
        true
    }

    fn revisions(&mut self, state: i64, revisions: Revisions) {
        self.revisions_tree(state, SlotRevisionTree::from_revisions(&revisions));
    }

    fn revisions_tree(&mut self, state: i64, tree: SlotRevisionTree) {
        if !matches!(self.changes.last(), Some(CompactChange::Failed(_))) {
            self.snapshots.save_first_seen_revisions(state, tree);
        }
    }

    fn accepts_delta(&self, want: &Want) -> bool {
        !self.stopped()
            && self.targets.first().and_then(Option::as_ref) != Some(want)
            && self
                .changes
                .len()
                .checked_add(1)
                .and_then(|idx| self.targets.get(idx))
                .and_then(Option::as_ref)
                == Some(want)
            && !self.snapshots.pending.contains_key(want)
    }

    fn stands_at(&self) -> Option<i64> {
        self.previous.0.as_ref().map(|want| want.state)
    }

    fn must_save_revisions(&self, want: &Want) -> bool {
        if self.snapshots.uses.get(want).copied().unwrap_or(0) != 1 {
            return true;
        }
        let head = self.targets.first().and_then(Option::as_ref);
        let Some(next_idx) = self.changes.len().checked_add(2) else {
            return false;
        };
        match self.targets.get(next_idx) {
            None => false,
            Some(Some(next)) => {
                head == Some(next)
                    || self.snapshots.pending.contains_key(next)
                    || self.snapshots.uses.get(next).copied().unwrap_or(0) != 1
                    || self
                        .targets
                        .iter()
                        .skip(1)
                        .flatten()
                        .filter(|other| other.state == next.state)
                        .count()
                        != 1
            }
            Some(None) => true,
        }
    }

    fn state_snapshot_with_delta(
        &mut self,
        want: &Want,
        snapshot: Result<RequestedSnapshot, String>,
        changed: &Slots,
        tree: SlotRevisionTree,
        _after: &cadmpeg_asm::history::SlotVersions,
        _active_count: i64,
    ) {
        let head = self.targets.first().and_then(Option::as_ref);
        if head.map(|head| head.state) != Some(want.state) {
            self.settled = true;
        }
        if !self.snapshots.uses.contains_key(want) || self.stopped() {
            return;
        }
        if self
            .changes
            .len()
            .checked_add(1)
            .and_then(|idx| self.targets.get(idx))
            .and_then(Option::as_ref)
            != Some(want)
            || self.snapshots.pending.contains_key(want)
        {
            self.revisions_tree(want.state, tree);
            self.state_snapshot(want, snapshot);
            return;
        }
        let next = match snapshot {
            Ok(snap) => HeldSnapshot::State(Box::new(snap)),
            Err(reason) => {
                self.changes.push(CompactChange::Failed(reason));
                return;
            }
        };
        self.advance_one(Some(want.clone()), next, Some((changed, &tree)));
        self.advance();
    }

    fn head(&mut self, records: Topology, sequence: u64) {
        let state_records = StateRecords {
            records,
            projected_ends: 0,
            unknowns: Vec::new(),
            notes: Vec::new(),
            helix_axes_assumed: 0,
            sequence,
        };
        let rows = RowSnapshot::from_state_records(&state_records);
        self.head_snapshot(InitialHeadSnapshot { rows, sequence });
    }

    fn head_records(&mut self, records: StateRecords) {
        let sequence = records.sequence;
        let rows = RowSnapshot::from_state_records(&records);
        self.head_snapshot(InitialHeadSnapshot { rows, sequence });
    }

    fn head_snapshot(&mut self, snapshot: InitialHeadSnapshot) {
        self.differs = !super::sorted_topology_ids(&snapshot.rows)
            .into_iter()
            .eq(self.current.ids_in(self.space));
        let (versions, sparse) = Versions::new_sparse_snapshot(&snapshot.rows, self.current);
        self.versions = versions;
        self.head_sparse = sparse;
        self.first = self.target_from_snapshot(&snapshot.rows, None);
        self.previous_named = Some(self.first.named.clone());
        let head_want = self.targets.first().and_then(Option::as_ref);
        let head_reused_later =
            head_want.is_some_and(|hw| self.targets.iter().skip(1).flatten().any(|w| w == hw));
        if head_reused_later {
            self.snapshots.initial_head = Some(snapshot);
            self.previous.1 = HeldSnapshot::Head;
        } else {
            self.snapshots.initial_head = None;
            self.previous.1 = HeldSnapshot::InitialHead(Box::new(snapshot));
        }
    }

    fn done(&self) -> bool {
        if let Some((reach, items)) = self.reach {
            use std::sync::atomic::Ordering::Relaxed;
            if matches!(self.stop, Stopping::Stopped) {
                if let Some(last) = self.changes.len().checked_sub(1) {
                    reach.fetch_min(items[last], Relaxed);
                }
            } else if items
                .get(self.changes.len())
                .is_some_and(|item| *item > reach.load(Relaxed))
            {
                self.cancelled.set(true);
                return true;
            }
        }
        self.stopped()
            || self
                .changes
                .len()
                .checked_add(1)
                .is_none_or(|next| next >= self.targets.len())
    }

    fn state(&mut self, want: &Want, records: Result<StateRecords, String>) {
        self.state_snapshot(
            want,
            records.map(|rec| RequestedSnapshot::from_state_records(&rec)),
        );
    }

    fn state_snapshot(&mut self, want: &Want, snapshot: Result<RequestedSnapshot, String>) {
        let head = self.targets.first().and_then(Option::as_ref);
        if head.map(|head| head.state) != Some(want.state) {
            self.settled = true;
        }
        if self.unnamed && head == Some(want) {
            self.snapshots.projection_status = match &snapshot {
                Ok(_) => HeadProjectionStatus::RequestedPending,
                Err(_) => HeadProjectionStatus::RequestedUnread,
            };
        }
        if self.snapshots.uses.contains_key(want) {
            self.snapshots.keep(want.clone(), snapshot);
            self.advance();
        }
    }

    fn release_snapshot(&mut self, want: &Want) -> Option<RequestedSnapshot> {
        if matches!(self.changes.last(), Some(CompactChange::Failed(_)))
            || self.targets.first().and_then(Option::as_ref) == Some(want)
            || self
                .changes
                .len()
                .checked_add(1)
                .and_then(|idx| self.targets.get(idx))
                .and_then(Option::as_ref)
                != Some(want)
        {
            return None;
        }
        let previous = self.previous.0.as_ref()?;
        if self
            .snapshots
            .uses
            .get(previous)
            .is_some_and(|uses| *uses > 0)
        {
            return None;
        }
        match &self.previous.1 {
            HeldSnapshot::State(state) => {
                // O(1) CoW clone kept in `HeldSnapshot::Released` so `advance_one`
                // can still diff against `before` while `StateDecoder` sees `follows == true`.
                let released = (**state).clone();
                let HeldSnapshot::State(held) =
                    std::mem::replace(&mut self.previous.1, HeldSnapshot::Empty)
                else {
                    return None;
                };
                self.previous.1 = HeldSnapshot::Released(held);
                Some(released)
            }
            HeldSnapshot::InitialHead(head) => {
                let released = RequestedSnapshot {
                    rows: head.rows.clone(),
                    source: SourceMeta::default(),
                    sequence: head.sequence,
                };
                let HeldSnapshot::InitialHead(held) =
                    std::mem::replace(&mut self.previous.1, HeldSnapshot::Empty)
                else {
                    return None;
                };
                self.previous.1 = HeldSnapshot::ReleasedInitialHead(held);
                Some(released)
            }
            _ => None,
        }
    }

    fn kept(&self) -> usize {
        self.snapshots.kept
    }

    fn restore_snapshot(&mut self, snapshot: RequestedSnapshot) {
        match &self.previous.1 {
            HeldSnapshot::Released(held) if held.sequence == snapshot.sequence => {
                self.previous.1 = HeldSnapshot::State(Box::new(snapshot));
            }
            HeldSnapshot::ReleasedInitialHead(held) if held.sequence == snapshot.sequence => {
                let HeldSnapshot::ReleasedInitialHead(restored) =
                    std::mem::replace(&mut self.previous.1, HeldSnapshot::Empty)
                else {
                    return;
                };
                self.previous.1 = HeldSnapshot::InitialHead(restored);
            }
            _ => {}
        }
    }
}

impl<'c, 'r> Stepper<'c, 'r> {
    pub(crate) fn new(
        targets: Vec<Option<Want>>,
        unnamed: bool,
        current: &'c Current<'r>,
        names: &'c HashSet<&'c str>,
        space: &'c str,
    ) -> Self {
        let mut uses = BTreeMap::<Want, usize>::new();
        let mut repeated = Vec::with_capacity(targets.len());
        for (at, target) in targets.iter().enumerate() {
            let earlier = match target {
                Some(want) if at > 0 => {
                    let uses = uses.entry(want.clone()).or_default();
                    if let Some(next) = uses.checked_add(1) {
                        *uses = next;
                    } else {
                        *uses = usize::MAX;
                    }
                    *uses > 1
                }
                _ => false,
            };
            repeated.push(earlier);
        }
        let first = targets.first().cloned().flatten();
        Self {
            targets,
            unnamed,
            settled: false,
            current,
            names,
            snapshots: StepperSnapshots::new(uses, unnamed),
            repeated,
            revision_work: std::rc::Rc::new(cadmpeg_core::decode::WorkBudget::new(usize::MAX)),
            head_sparse: Topology::default(),
            empty_snapshot: RowSnapshot::default(),
            versions: Versions::default(),
            differs: false,
            space,
            previous: (first, HeldSnapshot::Empty),
            previous_named: None,
            empty_named: Arc::new(
                cadmpeg_f3d_native::history_records::fast_map::FastSet::default(),
            ),
            first: Target::default(),
            changes: Vec::new(),
            stop: Stopping::Unchecked,
            reach: None,
            cancelled: std::cell::Cell::new(false),
        }
    }

    fn stopped(&self) -> bool {
        matches!(self.stop, Stopping::Stopped)
            || matches!(self.changes.last(), Some(CompactChange::Failed(_)))
    }

    pub(super) fn set_reach(
        &mut self,
        reach: &'c std::sync::atomic::AtomicUsize,
        items: &'c [usize],
    ) {
        self.reach = Some((reach, items));
    }

    pub(crate) fn set_stop(&mut self, stop: Box<dyn StepStop + 'c>) {
        self.stop = Stopping::Checked(stop);
    }

    pub(super) fn set_revision_budget(
        &mut self,
        budget: std::rc::Rc<cadmpeg_core::decode::WorkBudget>,
    ) {
        self.revision_work = budget;
    }

    pub(super) fn head_differs(&self) -> bool {
        self.differs
    }

    /// Finishes the walk and returns compact [`CompactSteps`] containing
    /// [`RowEdit::Historical`] / [`RowEdit::Current`] deltas with ZERO
    /// `StateDelta` materialization.
    pub(crate) fn finish_compact(mut self) -> CompactSteps {
        self.settled = true;
        self.advance();
        let stops_chain = matches!(self.stop, Stopping::Stopped);
        let stops_at = if self.stopped() {
            self.changes.len().checked_sub(1)
        } else {
            Some(self.changes.len()).filter(|&read| {
                read.checked_add(1)
                    .is_some_and(|next| next < self.targets.len())
            })
        };
        CompactSteps {
            stops_at,
            stops_chain,
            unnamed: self
                .targets
                .get(1)
                .is_some_and(|target| target.is_some() && Some(target) == self.targets.first()),
            first: self.first,
            changes: self.changes,
        }
    }

    /// Finishes the walk and materializes [`Steps`] (used by tests).
    #[cfg(test)]
    pub(crate) fn finish(self) -> Steps {
        let global = self.current.global;
        self.finish_compact().into_steps(global)
    }

    fn advance(&mut self) {
        while let Some(target) = self
            .changes
            .len()
            .checked_add(1)
            .and_then(|idx| self.targets.get(idx))
        {
            if self.stopped() {
                return;
            }
            let target = target.clone();
            let next = match &target {
                None => HeldSnapshot::Empty,
                Some(want) if self.targets.first().and_then(Option::as_ref) == Some(want) => {
                    if self.unnamed {
                        match &self.snapshots.projection_status {
                            HeadProjectionStatus::RequestedPending => {
                                match self.snapshots.take(want) {
                                    Some(Ok(snap)) => HeldSnapshot::State(Box::new(snap)),
                                    Some(Err(_)) | None => HeldSnapshot::Head,
                                }
                            }
                            HeadProjectionStatus::RequestedUnread => {
                                drop(self.snapshots.take(want));
                                HeldSnapshot::Head
                            }
                            HeadProjectionStatus::SuppressedUseInitialHead => HeldSnapshot::Head,
                            HeadProjectionStatus::NotRequested => {
                                if self.settled {
                                    self.snapshots.projection_status =
                                        HeadProjectionStatus::SuppressedUseInitialHead;
                                    HeldSnapshot::Head
                                } else {
                                    return;
                                }
                            }
                        }
                    } else {
                        HeldSnapshot::Head
                    }
                }
                Some(want) => match self.snapshots.take(want) {
                    None => return,
                    Some(Err(reason)) => {
                        self.changes.push(CompactChange::Failed(reason));
                        return;
                    }
                    Some(Ok(snap)) => HeldSnapshot::State(Box::new(snap)),
                },
            };
            self.advance_one(target, next, None);
        }
    }

    fn advance_one(
        &mut self,
        target: Option<Want>,
        next: HeldSnapshot,
        direct_revisions: Option<(&Slots, &SlotRevisionTree)>,
    ) {
        let head = self
            .targets
            .first()
            .and_then(Option::as_ref)
            .map(|want| want.state);

        let mut delta = CompactChangeDelta::default();
        let (stepped, after_bodies) = {
            let before = self.snapshot_rows(&self.previous.1);
            let after = self.snapshot_rows(&next);
            let after_bodies = after.target_meta.bodies.to_vec();
            let head_rev = head.and_then(|h| self.snapshots.saved_revisions.get(&h));
            let computed_changed: Slots;
            let revisions_result = match direct_revisions {
                Some((changed, after_tree)) => Ok(SnapshotRevisionDiff::Direct {
                    changed,
                    after: after_tree,
                    head: head_rev,
                }),
                None => {
                    let after_rev = target
                        .as_ref()
                        .and_then(|w| self.snapshots.saved_revisions.get(&w.state));
                    let before_rev = self
                        .previous
                        .0
                        .as_ref()
                        .and_then(|w| self.snapshots.saved_revisions.get(&w.state));
                    let work = match after_rev {
                        Some(after_tree)
                            if self
                                .changes
                                .len()
                                .checked_add(1)
                                .is_some_and(|idx| self.repeated[idx]) =>
                        {
                            after_tree.len()
                        }
                        _ => 0,
                    };
                    if work > 0 && !self.revision_work.charge_by(work) {
                        Err("the state revision comparison work bound is reached".to_owned())
                    } else {
                        computed_changed = match after_rev {
                            Some(after_tree) => after_tree.diff_changed(before_rev),
                            None => Slots::default(),
                        };
                        Ok(SnapshotRevisionDiff::Saved {
                            changed: &computed_changed,
                            after: after_rev,
                            head: head_rev,
                        })
                    }
                }
            };
            let stepped = revisions_result.and_then(|revisions| {
                step_row_snapshots(
                    before,
                    after,
                    &self.head_sparse,
                    self.current,
                    &self.versions,
                    &revisions,
                    &mut delta,
                )
            });
            (stepped, after_bodies)
        };

        let mut change = match stepped {
            Ok(()) => {
                let source = match (&target, &next) {
                    (Some(want), HeldSnapshot::State(snap)) => Some(self.source(want, snap)),
                    _ => None,
                };
                let target_out = if self.names.is_empty() {
                    Target {
                        bodies: after_bodies,
                        named: Arc::clone(&self.empty_named),
                        source,
                    }
                } else if let Some(prev_named) = self.previous_named.as_ref() {
                    let named = apply_named_delta_compact(
                        prev_named,
                        self.names,
                        &delta,
                        self.current.global,
                    );
                    self.previous_named = Some(Arc::clone(&named));
                    Target {
                        bodies: after_bodies,
                        named,
                        source,
                    }
                } else {
                    let after = self.snapshot_rows(&next);
                    let out = self.target_from_snapshot(after, source);
                    self.previous_named = Some(Arc::clone(&out.named));
                    out
                };
                CompactChange::Stepped(Box::new(delta), target_out)
            }
            Err(reason) => CompactChange::Failed(reason),
        };

        if let (
            Stopping::Checked(stop),
            CompactChange::Stepped(
                delta,
                Target {
                    source: Some(source),
                    ..
                },
            ),
        ) = (&mut self.stop, &mut change)
        {
            if stop.stops(delta, source) {
                self.stop = Stopping::Stopped;
            }
        }
        self.changes.push(change);

        let (left, held_left) = std::mem::replace(&mut self.previous, (target, next));
        if let (Some(want), HeldSnapshot::State(snap) | HeldSnapshot::Released(snap)) =
            (left, held_left)
        {
            if self.snapshots.uses.get(&want).is_some_and(|uses| *uses > 0) {
                self.snapshots.keep(want, Ok(*snap));
            }
        }
        let previous_state = self.previous.0.as_ref().map(|want| want.state);
        self.snapshots.retain_live_revisions(head, previous_state);
    }

    fn source(&mut self, want: &Want, snap: &RequestedSnapshot) -> Source {
        if let Some(uses) = self.snapshots.uses.get_mut(want) {
            if let Some(left) = uses.checked_sub(1) {
                *uses = left;
            }
        }
        Source::from_meta(&snap.source)
    }

    fn snapshot_rows<'h>(&'h self, held: &'h HeldSnapshot) -> &'h RowSnapshot {
        match held {
            HeldSnapshot::Empty => &self.empty_snapshot,
            HeldSnapshot::Head => self
                .snapshots
                .initial_head
                .as_ref()
                .map_or(&self.empty_snapshot, |head| &head.rows),
            HeldSnapshot::InitialHead(head) | HeldSnapshot::ReleasedInitialHead(head) => &head.rows,
            HeldSnapshot::State(snap) | HeldSnapshot::Released(snap) => &snap.rows,
        }
    }

    fn target_from_snapshot(&self, snapshot: &RowSnapshot, source: Option<Source>) -> Target {
        if self.names.is_empty() {
            return Target {
                bodies: snapshot.target_meta.bodies.to_vec(),
                named: Arc::clone(&self.empty_named),
                source,
            };
        }
        let mut named = cadmpeg_f3d_native::history_records::fast_map::FastSet::default();
        macro_rules! collect {
            ($($field:ident $arm:ident),*) => {$(
                named.extend(
                    snapshot.arenas.$field.values()
                        .map(|row| row.record_identity())
                        .filter(|id| self.names.contains(id))
                        .map(Arc::<str>::from),
                );
            )*};
        }
        topology_arenas!(collect);
        Target {
            bodies: snapshot.target_meta.bodies.to_vec(),
            named: Arc::new(named),
            source,
        }
    }
}

impl<'a> super::TopologyIdView<'a> for &'a RowSnapshot {
    fn for_each_id(self, mut f: impl FnMut(&'a str)) {
        macro_rules! run {
            ($($field:ident $arm:ident),*) => {
                $(for record in self.arenas.$field.values() { f(record.record_identity()); })*
            };
        }
        topology_arenas!(run);
    }
}

fn apply_named_delta_compact(
    prev_named: &Arc<cadmpeg_f3d_native::history_records::fast_map::FastSet<Arc<str>>>,
    names: &HashSet<&str>,
    delta: &CompactChangeDelta,
    global: &Topology,
) -> Arc<cadmpeg_f3d_native::history_records::fast_map::FastSet<Arc<str>>> {
    let any_removed = delta
        .removed
        .iter()
        .any(|removed| prev_named.contains(removed.id()));
    let mut any_added = false;
    macro_rules! check_added {
        ($($field:ident $arm:ident),*) => {$(
            if !any_added {
                for edit in &delta.records.$field {
                    let id = edit.resolve(&global.$field).record_identity();
                    if names.contains(id) && !prev_named.contains(id) {
                        any_added = true;
                        break;
                    }
                }
            }
        )*};
    }
    topology_arenas!(check_added);
    if !any_removed && !any_added {
        return Arc::clone(prev_named);
    }
    let mut named = (**prev_named).clone();
    for removed in &delta.removed {
        named.remove(removed.id());
    }
    macro_rules! insert_added {
        ($($field:ident $arm:ident),*) => {$(
            for edit in &delta.records.$field {
                let id = edit.resolve(&global.$field).record_identity();
                if names.contains(id) && !named.contains(id) {
                    named.insert(Arc::from(id));
                }
            }
        )*};
    }
    topology_arenas!(insert_added);
    Arc::new(named)
}

// ---------------------------------------------------------------------------
// `CurrentIndex` + `GlobalExtentMap` (`Whole` & `Partial` `local_to_global`)
// ---------------------------------------------------------------------------

struct HeadMatch<R> {
    current: usize,
    diff: usize,
    head_arc: Option<Arc<R>>,
}

#[derive(Clone, Copy)]
struct ArenaIdEntry {
    hash: u64,
    first: usize,
    last: usize,
}

#[derive(Default)]
struct ArenaIdIndex {
    slots: Vec<usize>,
    entries: Vec<ArenaIdEntry>,
    hasher: cadmpeg_ir::identity_hash::FastBuildHasher,
}

impl ArenaIdIndex {
    fn new<R: ArenaRecord>(arena: &[R]) -> Self {
        if arena.is_empty() {
            return Self::default();
        }
        let cap = arena
            .len()
            .checked_mul(2)
            .and_then(usize::checked_next_power_of_two)
            .map_or(16_usize, |n| n.max(16));
        let mut slots: Vec<usize> = (0..cap).map(|_| 0_usize).collect();
        let mut entries = Vec::with_capacity(arena.len());
        let Some(mask) = cap.checked_sub(1) else {
            return Self::default();
        };
        let hasher = cadmpeg_ir::identity_hash::FastBuildHasher::default();
        for (at, record) in arena.iter().enumerate() {
            let id = record.record_identity();
            let hash = hasher.hash_one(id.as_bytes());
            let Some(mut slot) = Self::slot_index(hash, mask) else {
                continue;
            };
            loop {
                let stored = slots[slot];
                if stored == 0 {
                    let entry_idx = entries.len();
                    if let Some(stored_idx) = entry_idx.checked_add(1) {
                        entries.push(ArenaIdEntry {
                            hash,
                            first: at,
                            last: at,
                        });
                        slots[slot] = stored_idx;
                    }
                    break;
                }
                let Some(prev_idx) = stored.checked_sub(1) else {
                    break;
                };
                let entry = &mut entries[prev_idx];
                if entry.hash == hash && arena[entry.first].record_identity() == id {
                    entry.last = at;
                    break;
                }
                if slot == mask {
                    slot = 0;
                } else if let Some(next_slot) = slot.checked_add(1) {
                    slot = next_slot;
                }
            }
        }
        Self {
            slots,
            entries,
            hasher,
        }
    }

    fn slot_index(hash: u64, mask: usize) -> Option<usize> {
        let masked = hash & u64::try_from(mask).ok()?;
        usize::try_from(masked).ok()
    }

    fn get<R: ArenaRecord>(&self, arena: &[R], key: &str) -> Option<ArenaIdEntry> {
        let mask = self.slots.len().checked_sub(1)?;
        let hash = self.hasher.hash_one(key.as_bytes());
        let mut slot = Self::slot_index(hash, mask)?;
        loop {
            let stored = self.slots[slot];
            if stored == 0 {
                return None;
            }
            let entry = self.entries[stored.checked_sub(1)?];
            if entry.hash == hash && arena[entry.first].record_identity() == key {
                return Some(entry);
            }
            if slot == mask {
                slot = 0;
            } else {
                slot = slot.checked_add(1)?;
            }
        }
    }

    fn first<'a, R: ArenaRecord>(&self, arena: &'a [R], key: &str) -> Option<(&'a str, usize)> {
        let entry = self.get(arena, key)?;
        Some((arena[entry.first].record_identity(), entry.first))
    }

    fn last<'a, R: ArenaRecord>(&self, arena: &'a [R], key: &str) -> Option<&'a R> {
        let entry = self.get(arena, key)?;
        Some(&arena[entry.last])
    }
}

/// Maps local indices inside a partial current-state extent back to their
/// [`GlobalRowHandle`] inside `&CadIr::geometry`.
#[derive(Default)]
pub(crate) struct PartialGlobalHandles {
    arenas: [Vec<Option<GlobalRowHandle>>; TopologyArena::COUNT],
}

impl PartialGlobalHandles {
    pub(crate) fn capture(view: &ResolvedStateView<'_>) -> Self {
        let records = view.records();
        let mut arenas: [Vec<Option<GlobalRowHandle>>; TopologyArena::COUNT] = Default::default();
        macro_rules! capture_arena {
            ($($field:ident => $ta:ident),* $(,)?) => {
                $(
                    let ta = TopologyArena::$ta;
                    let len = records.$field.len();
                    let mut handles = Vec::with_capacity(len);
                    for local_idx in 0..len {
                        handles.push(view.local_to_global(ta, local_idx));
                    }
                    arenas[ta.index()] = handles;
                )*
            };
        }
        capture_arena!(
            bodies => Bodies,
            regions => Regions,
            shells => Shells,
            faces => Faces,
            loops => Loops,
            coedges => Coedges,
            edges => Edges,
            vertices => Vertices,
            points => Points,
            surfaces => Surfaces,
            curves => Curves,
            subds => Subds,
            pcurves => Pcurves,
            procedural_surfaces => ProceduralSurfaces,
            procedural_curves => ProceduralCurves,
        );
        Self { arenas }
    }

    #[inline]
    fn get(&self, arena: TopologyArena, local_index: usize) -> Option<GlobalRowHandle> {
        self.arenas[arena.index()]
            .get(local_index)
            .copied()
            .flatten()
    }
}

enum GlobalExtentMap {
    Whole,
    Partial(Box<PartialGlobalHandles>),
    #[cfg(test)]
    Unavailable,
}

#[derive(Default)]
pub(super) struct Versions<'c> {
    bodies: FastMap<&'c str, HeadMatch<cadmpeg_ir::topology::Body>>,
    regions: FastMap<&'c str, HeadMatch<cadmpeg_ir::topology::Region>>,
    shells: FastMap<&'c str, HeadMatch<cadmpeg_ir::topology::Shell>>,
    faces: FastMap<&'c str, HeadMatch<cadmpeg_ir::topology::Face>>,
    loops: FastMap<&'c str, HeadMatch<cadmpeg_ir::topology::Loop>>,
    coedges: FastMap<&'c str, HeadMatch<cadmpeg_ir::topology::Coedge>>,
    edges: FastMap<&'c str, HeadMatch<cadmpeg_ir::topology::Edge>>,
    vertices: FastMap<&'c str, HeadMatch<cadmpeg_ir::topology::Vertex>>,
    points: FastMap<&'c str, HeadMatch<cadmpeg_ir::topology::Point>>,
    surfaces: FastMap<&'c str, HeadMatch<cadmpeg_ir::geometry::Surface>>,
    curves: FastMap<&'c str, HeadMatch<cadmpeg_ir::geometry::Curve>>,
    subds: FastMap<&'c str, HeadMatch<cadmpeg_ir::subd::SubdSurface>>,
    pcurves: FastMap<&'c str, HeadMatch<cadmpeg_ir::geometry::pcurve::Pcurve>>,
    procedural_surfaces: FastMap<&'c str, HeadMatch<cadmpeg_ir::geometry::ProceduralSurface>>,
    procedural_curves: FastMap<&'c str, HeadMatch<cadmpeg_ir::geometry::ProceduralCurve>>,
}

/// Identities that one worker sorts before the merge.
const SORTED_ID_RUN: usize = 1 << 16;

macro_rules! versions {
    ($($field:ident $arm:ident),*) => {
        #[derive(Clone, Copy)]
        enum ArenaKind {
            $($arm,)*
        }

        #[derive(Clone, Copy)]
        struct SortedRecordRef {
            arena: ArenaKind,
            index: usize,
        }

        impl SortedRecordRef {
            fn id(self, records: &Topology) -> &str {
                match self.arena {
                    $(ArenaKind::$arm => records.$field[self.index].record_identity(),)*
                }
            }
        }

        #[derive(Default)]
        struct ArenaIndices {
            $($field: ArenaIdIndex,)*
        }

        /// Immutable, `'static` current-geometry index shared across Pass 1,
        /// Pass 2, and all owned-state retries of one scope.
        ///
        /// Tracks both `first` (for `version()`) and `last` (for `O(1)`
        /// `stated()`) matches per arena in a single pass, plus a lazily
        /// initialized sorted ID table and `local_to_global` handle mapping.
        pub(crate) struct CurrentIndex {
            arenas: ArenaIndices,
            sorted: std::sync::OnceLock<Vec<SortedRecordRef>>,
            global_map: GlobalExtentMap,
        }

        impl CurrentIndex {
            fn build_arenas(records: &Topology) -> ArenaIndices {
                let mut total = 0_usize;
                $(
                    if let Some(next) = total.checked_add(records.$field.len()) {
                        total = next;
                    } else {
                        total = usize::MAX;
                    }
                )*
                let workers = cadmpeg_core::parallelism::parallelism();
                let indices: Vec<ArenaIdIndex> = cadmpeg_core::parallelism::Schedule::at_once(workers)
                    .when(total >= 4_096 && workers > 1)
                    .map(TopologyArena::COUNT, |at| match at {
                        0 => ArenaIdIndex::new(&records.bodies),
                        1 => ArenaIdIndex::new(&records.regions),
                        2 => ArenaIdIndex::new(&records.shells),
                        3 => ArenaIdIndex::new(&records.faces),
                        4 => ArenaIdIndex::new(&records.loops),
                        5 => ArenaIdIndex::new(&records.coedges),
                        6 => ArenaIdIndex::new(&records.edges),
                        7 => ArenaIdIndex::new(&records.vertices),
                        8 => ArenaIdIndex::new(&records.points),
                        9 => ArenaIdIndex::new(&records.surfaces),
                        10 => ArenaIdIndex::new(&records.curves),
                        11 => ArenaIdIndex::new(&records.subds),
                        12 => ArenaIdIndex::new(&records.pcurves),
                        13 => ArenaIdIndex::new(&records.procedural_surfaces),
                        14 => ArenaIdIndex::new(&records.procedural_curves),
                        _ => ArenaIdIndex::default(),
                    });
                let mut iter = indices.into_iter();
                ArenaIndices {
                    $($field: iter.next().unwrap_or_default(),)*
                }
            }

            pub(crate) fn new_whole(records: &Topology) -> Self {
                Self {
                    arenas: Self::build_arenas(records),
                    sorted: std::sync::OnceLock::new(),
                    global_map: GlobalExtentMap::Whole,
                }
            }

            pub(crate) fn new_partial(records: &Topology, handles: PartialGlobalHandles) -> Self {
                Self {
                    arenas: Self::build_arenas(records),
                    sorted: std::sync::OnceLock::new(),
                    global_map: GlobalExtentMap::Partial(Box::new(handles)),
                }
            }

            #[cfg(test)]
            pub(crate) fn new_unavailable(records: &Topology) -> Self {
                Self {
                    arenas: Self::build_arenas(records),
                    sorted: std::sync::OnceLock::new(),
                    global_map: GlobalExtentMap::Unavailable,
                }
            }

            #[inline]
            pub(crate) fn global_handle(
                &self,
                arena: TopologyArena,
                local_index: usize,
            ) -> Option<GlobalRowHandle> {
                match &self.global_map {
                    GlobalExtentMap::Whole => Some(GlobalRowHandle::new(arena, local_index)),
                    GlobalExtentMap::Partial(handles) => handles.get(arena, local_index),
                    #[cfg(test)]
                    GlobalExtentMap::Unavailable => None,
                }
            }

            fn sorted(&self, records: &Topology, workers: usize) -> &[SortedRecordRef] {
                self.sorted.get_or_init(|| {
                    let mut total = 0_usize;
                    $(
                        if let Some(next) = total.checked_add(self.arenas.$field.entries.len()) {
                            total = next;
                        }
                    )*
                    let mut refs = Vec::with_capacity(total);
                    $(
                        for entry in &self.arenas.$field.entries {
                            refs.push(SortedRecordRef {
                                arena: ArenaKind::$arm,
                                index: entry.first,
                            });
                        }
                    )*
                    let by_id = |left: &SortedRecordRef, right: &SortedRecordRef| {
                        left.id(records).cmp(right.id(records))
                    };
                    if refs.len() > SORTED_ID_RUN {
                        let runs = refs.chunks_mut(SORTED_ID_RUN).collect();
                        cadmpeg_core::parallelism::Schedule::at_once(workers)
                            .map_owned(runs, |run: &mut [SortedRecordRef]| {
                                run.sort_unstable_by(by_id);
                            });
                    }
                    // A stable sort merges the sorted runs.
                    refs.sort_by(by_id);
                    refs.dedup_by(|left, right| left.id(records) == right.id(records));
                    refs
                })
            }
        }

        impl<'c> Versions<'c> {
            #[cfg(test)]
            pub(super) fn new(head: &Topology, current: &Current<'c>) -> Self {
                Self::new_sparse(head, current).0
            }

            #[cfg(test)]
            pub(super) fn new_sparse(head: &Topology, current: &Current<'c>) -> (Self, Topology) {
                let snap = RowSnapshot {
                    arenas: crate::history::stored_states::row_snapshot::PagedArcIrArenas::from_topology(head),
                    target_meta: Default::default(),
                    logical_entity_count: head.entity_count(),
                };
                Self::new_sparse_snapshot(&snap, current)
            }

            fn new_sparse_snapshot(head: &RowSnapshot, current: &Current<'c>) -> (Self, Topology) {
                let mut versions = Self::default();
                let mut sparse = Topology::default();
                let index = current.index();
                $(
                    for record in head.arenas.$field.values() {
                        if let Some((id, found)) = index
                            .arenas
                            .$field
                            .first(&current.records.$field, record.record_identity())
                        {
                            let entry = versions.$field.entry(id);
                            if matches!(entry, std::collections::hash_map::Entry::Vacant(_)) {
                                let diff = if current.records.$field[found] == **record {
                                    usize::MAX
                                } else {
                                    let idx = sparse.$field.len();
                                    sparse.$field.push((**record).clone());
                                    idx
                                };
                                entry.or_insert(HeadMatch {
                                    current: found,
                                    diff,
                                    head_arc: Some(Arc::clone(record)),
                                });
                            }
                        }
                    }
                )*
                (versions, sparse)
            }
        }

        impl<'c> Current<'c> {
            #[cfg(test)]
            pub(crate) fn new(records: &'c Topology) -> Self {
                Self {
                    records,
                    global: records,
                    index: CurrentIndexRef::Owned(Box::new(CurrentIndex::new_whole(records))),
                }
            }

            #[cfg(test)]
            pub(crate) fn from_records_only(records: &'c Topology) -> Self {
                Self {
                    records,
                    global: records,
                    index: CurrentIndexRef::Owned(Box::new(CurrentIndex::new_unavailable(records))),
                }
            }

            pub(crate) fn from_index(
                records: &'c Topology,
                global: &'c Topology,
                index: &'c CurrentIndex,
            ) -> Self {
                Self {
                    records,
                    global,
                    index: CurrentIndexRef::Borrowed(index),
                }
            }

            /// Returns each record identity in `delta` that is present in `noted`
            /// and differs from the **last** matching record in `self` (`Current::lasts`).
            pub(crate) fn stated<'t>(
                &self,
                delta: &'t Topology,
                noted: &HashSet<&str>,
            ) -> HashSet<&'t str> {
                let mut out = HashSet::new();
                let index = self.index();
                $(
                    for record in &delta.$field {
                        let id = record.record_identity();
                        if noted.contains(id)
                            && index.arenas.$field.last(&self.records.$field, id) != Some(record)
                        {
                            out.insert(id);
                        }
                    }
                )*
                out
            }

            /// Compact equivalent of [`Self::stated`] inspecting [`CompactTopologyEdits`]
            /// directly without materializing a `Topology`.
            pub(crate) fn stated_compact<'t>(
                &self,
                edits: &'t CompactTopologyEdits,
                global_geometry: &'t Topology,
                noted: &HashSet<&str>,
            ) -> HashSet<&'t str> {
                let mut out = HashSet::new();
                let index = self.index();
                $(
                    for edit in &edits.$field {
                        let record = edit.resolve(&global_geometry.$field);
                        let id = record.record_identity();
                        if noted.contains(id)
                            && index.arenas.$field.last(&self.records.$field, id) != Some(record)
                        {
                            out.insert(id);
                        }
                    }
                )*
                out
            }

            fn sorted(&self) -> &[SortedRecordRef] {
                // A sort on the pool can wait inside this lock and take a
                // walk that asks for the same order, so a lazy sort is serial.
                self.index().sorted(self.records, 1)
            }
        }
    };
}
topology_arenas!(versions);

enum CurrentIndexRef<'c> {
    #[cfg(test)]
    Owned(Box<CurrentIndex>),
    Borrowed(&'c CurrentIndex),
}

pub(crate) struct Current<'c> {
    pub(super) records: &'c Topology,
    pub(super) global: &'c Topology,
    index: CurrentIndexRef<'c>,
}

impl<'c> Current<'c> {
    fn index(&self) -> &CurrentIndex {
        match &self.index {
            #[cfg(test)]
            CurrentIndexRef::Owned(index) => index,
            CurrentIndexRef::Borrowed(index) => index,
        }
    }

    #[inline]
    pub(crate) fn global_handle(
        &self,
        arena: TopologyArena,
        local_index: usize,
    ) -> Option<GlobalRowHandle> {
        self.index().global_handle(arena, local_index)
    }

    /// Sorts the identities on the whole pool. A walk calls this before its
    /// threads need the order, because they would wait on one of them to sort.
    pub(crate) fn sort_ids(&self) {
        self.index()
            .sorted(self.records, cadmpeg_core::parallelism::parallelism());
    }

    pub(crate) fn sorted_ids(&self) -> impl Iterator<Item = &'c str> + '_ {
        self.sorted().iter().map(|entry| entry.id(self.records))
    }

    fn ids_in<'s>(&'s self, space: &'s str) -> impl Iterator<Item = &'c str> + 's {
        let sorted = self.sorted();
        let start = sorted.partition_point(|entry| entry.id(self.records) < space);
        sorted[start..]
            .iter()
            .map(|entry| entry.id(self.records))
            .take_while(move |id| id.starts_with(space))
    }
}

// ---------------------------------------------------------------------------
// `O(Δ)` `RowSnapshot` + `SlotRevisionTree` diffing
// ---------------------------------------------------------------------------

enum SnapshotRevisionDiff<'a> {
    Direct {
        changed: &'a Slots,
        after: &'a SlotRevisionTree,
        head: Option<&'a SlotRevisionTree>,
    },
    Saved {
        changed: &'a Slots,
        after: Option<&'a SlotRevisionTree>,
        head: Option<&'a SlotRevisionTree>,
    },
}

impl SnapshotRevisionDiff<'_> {
    #[inline]
    fn changed(&self) -> &Slots {
        match self {
            Self::Direct { changed, .. } | Self::Saved { changed, .. } => changed,
        }
    }

    #[inline]
    fn slot_of(key: RowOrderKey, id: &str) -> Option<i64> {
        match key {
            RowOrderKey::Asm(k) => Some(k.slot()),
            RowOrderKey::Dense(_) => crate::history::body_closures::stable_ref(id),
        }
    }

    #[inline]
    fn is_historical(&self, key: RowOrderKey, id: &str) -> bool {
        let Some(slot) = Self::slot_of(key, id) else {
            return false;
        };
        match self {
            Self::Direct { after, head, .. } => after.is_historical(slot, *head),
            Self::Saved { after, head, .. } => {
                after.is_some_and(|tree| tree.is_historical(slot, *head))
            }
        }
    }

    #[inline]
    fn contains_changed(&self, key: RowOrderKey, id: &str) -> bool {
        Self::slot_of(key, id).is_some_and(|slot| self.changed().contains(slot))
    }
}

struct ArenaVersionCtx<'a, 'c, R> {
    positions: &'a FastMap<&'a str, HeadMatch<R>>,
    head: &'a [R],
    current_local: &'a [R],
    current: &'a Current<'c>,
    arena: TopologyArena,
}

fn version_edit<R: ArenaRecord + PartialEq + Clone>(
    key: RowOrderKey,
    record: &Arc<R>,
    ctx: &ArenaVersionCtx<'_, '_, R>,
    revisions: &SnapshotRevisionDiff<'_>,
) -> RowEdit<R> {
    if revisions.is_historical(key, record.record_identity()) {
        return RowEdit::Historical(Arc::clone(record));
    }
    let matched_local = match ctx.positions.get(record.record_identity()) {
        Some(HeadMatch {
            current: found,
            diff: usize::MAX,
            head_arc,
        }) if head_arc
            .as_ref()
            .is_some_and(|arc| Arc::ptr_eq(arc, record))
            || ctx.current_local[*found] == **record =>
        {
            Some(*found)
        }
        Some(HeadMatch {
            current: found,
            diff,
            head_arc,
        }) if *diff != usize::MAX
            && (head_arc
                .as_ref()
                .is_some_and(|arc| Arc::ptr_eq(arc, record))
                || ctx.head[*diff] == **record) =>
        {
            Some(*found)
        }
        _ => None,
    };
    if let Some(found) = matched_local {
        if let Some(handle) = ctx.current.global_handle(ctx.arena, found) {
            return RowEdit::Current(handle);
        }
        return RowEdit::Historical(Arc::new(ctx.current_local[found].clone()));
    }
    RowEdit::Historical(Arc::clone(record))
}

fn diff_paged_arena<R: ArenaRecord + PartialEq + Clone>(
    (before, after): (&PagedRowArena<R>, &PagedRowArena<R>),
    ctx: &ArenaVersionCtx<'_, '_, R>,
    revisions: &SnapshotRevisionDiff<'_>,
    (out_edits, out_removed): (&mut Vec<RowEdit<R>>, &mut Vec<RecordRef>),
    make_ref: impl Fn(&R) -> RecordRef,
) {
    if before.is_empty() {
        for (key, row) in after.iter() {
            out_edits.push(version_edit(key, row, ctx, revisions));
        }
        return;
    }

    // 1. Collect ONLY keys differing between `before` and `after` (skipping
    //    `Arc::ptr_eq` subtrees in `O(1)`!), preserving exact `RowOrderKey` order.
    let mut removed_entries: Vec<(RowOrderKey, &Arc<R>)> = Vec::new();
    let mut added_entries: Vec<(RowOrderKey, &Arc<R>)> = Vec::new();
    let mut updated_entries: Vec<(RowOrderKey, &Arc<R>, &Arc<R>)> = Vec::new();
    before.diff_against(
        after,
        |k, old| removed_entries.push((k, old)),
        |k, new| added_entries.push((k, new)),
        |k, old, new| updated_entries.push((k, old, new)),
    );

    // 2. Collect any slots whose revision changed even if the row content/Arc
    //    stayed equal (`O(|changed_slots| log N)` via `slot_keys`).
    let mut revised_keys: Vec<RowOrderKey> = Vec::new();
    if !revisions.changed().is_empty() {
        for slot in revisions.changed().iter() {
            revised_keys.extend_from_slice(after.keys_for_slot(slot));
        }
        if revised_keys.len() > 1 {
            revised_keys.sort_unstable();
            revised_keys.dedup();
        }
    }

    if removed_entries.is_empty()
        && added_entries.is_empty()
        && updated_entries.is_empty()
        && revised_keys.is_empty()
    {
        return;
    }

    // Fast path when no keys were added or removed across different OrderKeys:
    // check whether every updated entry keeps the same identity at the same key.
    let pure_in_place = removed_entries.is_empty()
        && added_entries.is_empty()
        && updated_entries
            .iter()
            .all(|(_, old, new)| old.record_identity() == new.record_identity());
    if pure_in_place {
        // Linearly merge sorted `updated_entries` and sorted `revised_keys` in
        // strict ascending `RowOrderKey` order so `carry_owners_compact` and
        // raw deltas observe identical emission order to baseline.
        let mut u_idx = 0_usize;
        let mut r_idx = 0_usize;
        while u_idx < updated_entries.len() || r_idx < revised_keys.len() {
            let take_updated = match (updated_entries.get(u_idx), revised_keys.get(r_idx)) {
                (Some(&(uk, _, _)), Some(&rk)) => {
                    if uk == rk {
                        let Some(next) = r_idx.checked_add(1) else {
                            break;
                        };
                        r_idx = next;
                        true
                    } else {
                        uk < rk
                    }
                }
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => break,
            };
            if take_updated {
                let (uk, _, new) = updated_entries[u_idx];
                let Some(next) = u_idx.checked_add(1) else {
                    break;
                };
                u_idx = next;
                out_edits.push(version_edit(uk, new, ctx, revisions));
            } else {
                let rk = revised_keys[r_idx];
                let Some(next) = r_idx.checked_add(1) else {
                    break;
                };
                r_idx = next;
                if let Some(row) = after.get(rk) {
                    if revisions.contains_changed(rk, row.record_identity()) {
                        out_edits.push(version_edit(rk, row, ctx, revisions));
                    }
                }
            }
        }
        return;
    }

    // General `O(Δ)` path handling key moves (same ID at a different OrderKey),
    // additions, removals, updates, and revised-but-equal rows with exact
    // before-`RowOrderKey` ordering for `delta.removed`.
    let mut earlier_by_id: FastMap<&str, &Arc<R>> = FastMap::default();
    for &(_, old) in &removed_entries {
        earlier_by_id.insert(old.record_identity(), old);
    }
    for &(_, old, _) in &updated_entries {
        earlier_by_id.insert(old.record_identity(), old);
    }

    let mut after_candidates: Vec<(RowOrderKey, &Arc<R>)> = Vec::new();
    if let Some(cap) = added_entries
        .len()
        .checked_add(updated_entries.len())
        .and_then(|n| n.checked_add(revised_keys.len()))
    {
        after_candidates.reserve(cap);
    }
    after_candidates.extend(added_entries.iter().copied());
    for &(k, _, new) in &updated_entries {
        after_candidates.push((k, new));
    }
    if !revised_keys.is_empty() {
        let seen_after: FastSet<RowOrderKey> = after_candidates.iter().map(|&(k, _)| k).collect();
        for k in revised_keys {
            if !seen_after.contains(&k) {
                if let Some(row) = after.get(k) {
                    after_candidates.push((k, row));
                }
            }
        }
    }
    after_candidates.sort_by_key(|&(k, _)| k);

    let mut kept_ids: FastSet<&str> = FastSet::default();
    for &(k, row) in &after_candidates {
        let id = row.record_identity();
        kept_ids.insert(id);
        let same_as_before = earlier_by_id
            .get(id)
            .is_some_and(|old| Arc::ptr_eq(old, row) || ***old == **row);
        if same_as_before && !revisions.contains_changed(k, id) {
            continue;
        }
        out_edits.push(version_edit(k, row, ctx, revisions));
    }

    // Emit `delta.removed` strictly in ascending before-`RowOrderKey` order!
    let mut before_candidates: Vec<(RowOrderKey, &Arc<R>)> = Vec::new();
    if let Some(cap) = removed_entries.len().checked_add(updated_entries.len()) {
        before_candidates.reserve(cap);
    }
    before_candidates.extend(removed_entries.iter().copied());
    for &(k, old, _) in &updated_entries {
        before_candidates.push((k, old));
    }
    before_candidates.sort_by_key(|&(k, _)| k);
    for (_, old) in before_candidates {
        if !kept_ids.contains(old.record_identity()) {
            out_removed.push(make_ref(old.as_ref()));
        }
    }
}

fn step_row_snapshots(
    before: &RowSnapshot,
    after: &RowSnapshot,
    head_sparse: &Topology,
    current: &Current<'_>,
    versions: &Versions<'_>,
    revisions: &SnapshotRevisionDiff<'_>,
    delta: &mut CompactChangeDelta,
) -> Result<(), String> {
    macro_rules! diff_all {
        ($($field:ident => $arm:ident, $ta:ident);* $(;)?) => {
            $(
                diff_paged_arena(
                    (&before.arenas.$field, &after.arenas.$field),
                    &ArenaVersionCtx {
                        positions: &versions.$field,
                        head: &head_sparse.$field,
                        current_local: &current.records.$field,
                        current,
                        arena: TopologyArena::$ta,
                    },
                    revisions,
                    (&mut delta.records.$field, &mut delta.removed),
                    |row| RecordRef::$arm(row.id.clone()),
                );
            )*
        };
    }
    diff_all!(
        bodies => Body, Bodies;
        regions => Region, Regions;
        shells => Shell, Shells;
        faces => Face, Faces;
        loops => Loop, Loops;
        coedges => Coedge, Coedges;
        edges => Edge, Edges;
        vertices => Vertex, Vertices;
        points => Point, Points;
        surfaces => Surface, Surfaces;
        curves => Curve, Curves;
        subds => Subd, Subds;
        pcurves => Pcurve, Pcurves;
        procedural_surfaces => ProceduralSurface, ProceduralSurfaces;
        procedural_curves => ProceduralCurve, ProceduralCurves;
    );
    carry_owners_compact(after, head_sparse, current, versions, revisions, delta)
}

fn carry_owners_compact(
    after: &RowSnapshot,
    head_sparse: &Topology,
    current: &Current<'_>,
    versions: &Versions<'_>,
    revisions: &SnapshotRevisionDiff<'_>,
    delta: &mut CompactChangeDelta,
) -> Result<(), String> {
    let surfaces = owners_of_compact(
        &delta.records.procedural_surfaces,
        &current.global.procedural_surfaces,
        &delta.records.surfaces,
        &current.global.surfaces,
        &after.arenas.surfaces,
        |surface| {
            surface
                .geometry
                .procedural_construction()
                .map(ProceduralSurfaceId::as_str)
        },
    )
    .map_err(|err| owner_error("surface", err))?
    .into_iter()
    .map(|(key, owner)| {
        version_edit(
            key,
            owner,
            &ArenaVersionCtx {
                positions: &versions.surfaces,
                head: &head_sparse.surfaces,
                current_local: &current.records.surfaces,
                current,
                arena: TopologyArena::Surfaces,
            },
            revisions,
        )
    })
    .collect::<Vec<_>>();

    let curves = owners_of_compact(
        &delta.records.procedural_curves,
        &current.global.procedural_curves,
        &delta.records.curves,
        &current.global.curves,
        &after.arenas.curves,
        |curve| {
            curve
                .geometry
                .procedural_construction()
                .map(ProceduralCurveId::as_str)
        },
    )
    .map_err(|err| owner_error("curve", err))?
    .into_iter()
    .map(|(key, owner)| {
        version_edit(
            key,
            owner,
            &ArenaVersionCtx {
                positions: &versions.curves,
                head: &head_sparse.curves,
                current_local: &current.records.curves,
                current,
                arena: TopologyArena::Curves,
            },
            revisions,
        )
    })
    .collect::<Vec<_>>();

    delta.records.surfaces.extend(surfaces);
    delta.records.curves.extend(curves);
    Ok(())
}

type KeyedOwner<'t, R> = (RowOrderKey, &'t Arc<R>);
type OwnerLookupError = (String, Option<String>);

fn owner_error(noun: &str, (procedural, owner): OwnerLookupError) -> String {
    match owner {
        None => format!(
            "the {}",
            cadmpeg_ir::brep::procedural::missing_owner_message(noun, &procedural)
        ),
        Some(owner) => format!(
            "the {noun} {owner} of the change does not own its procedural {noun} {procedural}"
        ),
    }
}

fn owners_of_compact<'t, P: ArenaRecord + Clone, R: ArenaRecord + Clone>(
    procedurals: &[RowEdit<P>],
    global_procedurals: &[P],
    held: &[RowEdit<R>],
    global_held: &[R],
    after: &'t PagedRowArena<R>,
    construction: impl Fn(&R) -> Option<&str>,
) -> Result<Vec<KeyedOwner<'t, R>>, OwnerLookupError> {
    if procedurals.is_empty() {
        return Ok(Vec::new());
    }
    let stated = ProceduralOwners::from_claims(
        held.iter()
            .filter_map(|edit| Some((construction(edit.resolve(global_held))?, ()))),
    );
    if procedurals.iter().all(|procedural| {
        let id = procedural.resolve(global_procedurals).record_identity();
        stated.get(id).is_some()
    }) {
        return Ok(Vec::new());
    }
    let owners = ProceduralOwners::from_claims(
        after
            .iter()
            .filter_map(|(key, record)| Some((construction(record.as_ref())?, (key, record)))),
    );
    let ids = held
        .iter()
        .map(|edit| edit.resolve(global_held).record_identity())
        .collect::<FastSet<_>>();
    let mut out = Vec::new();
    for procedural in procedurals {
        let id = procedural.resolve(global_procedurals).record_identity();
        if stated.get(id).is_some() {
            continue;
        }
        let Some((key, owner)) = owners.get(id) else {
            return Err((id.to_owned(), None));
        };
        if ids.contains(owner.record_identity()) {
            return Err((id.to_owned(), Some(owner.record_identity().to_owned())));
        }
        out.push((key, owner));
    }
    Ok(out)
}

#[cfg(test)]
#[derive(Clone, Copy)]
pub(super) struct Geometry<'g> {
    pub(super) head: &'g Topology,
    pub(super) current: &'g Topology,
}

#[cfg(test)]
pub(super) struct RevisionDiff<'a> {
    changed: Slots,
    after: SlotRevisionTree,
    head: Option<SlotRevisionTree>,
    _marker: std::marker::PhantomData<&'a ()>,
}

#[cfg(test)]
impl Default for RevisionDiff<'_> {
    fn default() -> Self {
        Self {
            changed: Slots::default(),
            after: SlotRevisionTree::default(),
            head: None,
            _marker: std::marker::PhantomData,
        }
    }
}

#[cfg(test)]
impl<'a> RevisionDiff<'a> {
    pub(super) fn from_revisions(
        before: Option<&Revisions>,
        after: Option<&Revisions>,
        head: Option<&Revisions>,
    ) -> Self {
        let Some(after) = after else {
            return Self::default();
        };
        let after_tree = SlotRevisionTree::from_revisions(after);
        let before_tree = before.map(SlotRevisionTree::from_revisions);
        let head_tree = head.map(SlotRevisionTree::from_revisions);
        let changed = after_tree.diff_changed(before_tree.as_ref());
        Self {
            changed,
            after: after_tree,
            head: head_tree,
            _marker: std::marker::PhantomData,
        }
    }

    pub(super) fn from_delta(
        changed: &'a Slots,
        after: &'a cadmpeg_asm::history::SlotVersions,
        active_count: i64,
    ) -> Self {
        let after_tree = SlotRevisionTree::from_slot_versions(after, None, None);
        let mut head_slots = cadmpeg_asm::history::SlotVersions::new(active_count);
        for slot in 0..active_count {
            head_slots.insert(slot, slot);
        }
        let head_tree = SlotRevisionTree::from_slot_versions(&head_slots, None, None);
        Self {
            changed: changed.clone(),
            after: after_tree,
            head: Some(head_tree),
            _marker: std::marker::PhantomData,
        }
    }
}

#[cfg(test)]
pub(super) fn step_with_revisions(
    before: &Topology,
    after: &Topology,
    geometry: Geometry<'_>,
    versions: &Versions<'_>,
    revisions: &RevisionDiff<'_>,
    delta: &mut StateDelta,
) -> Result<(), String> {
    let before_snap = RowSnapshot {
        arenas: crate::history::stored_states::row_snapshot::PagedArcIrArenas::from_topology(
            before,
        ),
        target_meta: crate::history::stored_states::row_snapshot::PersistentTargetMeta::default(),
        logical_entity_count: before.entity_count(),
    };
    let after_snap = RowSnapshot {
        arenas: crate::history::stored_states::row_snapshot::PagedArcIrArenas::from_topology(after),
        target_meta: crate::history::stored_states::row_snapshot::PersistentTargetMeta::default(),
        logical_entity_count: after.entity_count(),
    };
    let current = Current::new(geometry.current);
    let rev_diff = SnapshotRevisionDiff::Saved {
        changed: &revisions.changed,
        after: Some(&revisions.after),
        head: revisions.head.as_ref(),
    };
    let mut compact = CompactChangeDelta::default();
    step_row_snapshots(
        &before_snap,
        &after_snap,
        geometry.head,
        &current,
        versions,
        &rev_diff,
        &mut compact,
    )?;
    compact.materialize_into(geometry.current, delta);
    Ok(())
}

#[cfg(test)]
pub(super) fn step(
    before: &Topology,
    after: &Topology,
    head: &Topology,
    current: &Topology,
    _versions: &Versions<'_>,
    delta: &mut StateDelta,
) -> Result<(), String> {
    let current_index = Current::new(current);
    let (versions, sparse) = Versions::new_sparse(head, &current_index);
    step_with_revisions(
        before,
        after,
        Geometry {
            head: &sparse,
            current,
        },
        &versions,
        &RevisionDiff::default(),
        delta,
    )
}
