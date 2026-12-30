// SPDX-License-Identifier: Apache-2.0
//! Opaque public types for the pure `cadmpeg-asm` incremental B-rep engine.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace};
use cadmpeg_core::parallelism::Schedule;

use crate::history::{
    ArchiveLease, ArchiveRecordId, ArchiveRecordKey, ArchivedRecord, ExecutionAuthority,
    MemoryLedger,
};
use crate::sab::Record;

/// Canonical emission pass ordinal matching baseline `brep::units::Pass`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, cadmpeg_derive::WireCode)]
#[wire(repr = u8, start = 3, method = ordinal)]
pub(crate) enum OrderPass {
    Carriers,
    Pcurves,
    Points,
    Vertices,
    Edges,
    Coedges,
    Loops,
    FaceRows,
    Shells,
    Containers,
    SavedEdges,
    Attributes,
    InheritedAttributes,
    Unknowns,
    PointEdges,
}

/// Opaque canonical row ordering key matching baseline `decode_graph_with_workers`
/// emission order (`pass`, primary record `slot`, within-record `sub_ordinal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OrderKey {
    pass: u8,
    slot: i64,
    sub_ordinal: u32,
}

impl OrderKey {
    #[inline]
    fn sort_key(self) -> u128 {
        let slot_ord = self.slot.cast_unsigned() ^ (1_u64 << 63);
        (u128::from(self.pass) << 96) | (u128::from(slot_ord) << 32) | u128::from(self.sub_ordinal)
    }

    #[inline]
    pub(crate) const fn new(pass: OrderPass, slot: i64, sub_ordinal: u32) -> Self {
        Self {
            pass: pass.ordinal(),
            slot,
            sub_ordinal,
        }
    }

    /// The primary ASM entity slot that emitted this row.
    #[must_use]
    #[inline]
    pub const fn slot(self) -> i64 {
        self.slot
    }

    /// Within-slot emission ordinal (`0` for primary rows; `1..` for child/support rows).
    #[must_use]
    #[inline]
    pub const fn sub_ordinal(self) -> u32 {
        self.sub_ordinal
    }

    /// Raw pass ordinal matching baseline pass sequence (`1..=18`).
    #[must_use]
    #[inline]
    pub const fn pass_ordinal(self) -> u8 {
        self.pass
    }
}

impl PartialOrd for OrderKey {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrderKey {
    #[inline]
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.sort_key().cmp(&other.sort_key())
    }
}

/// Reusable additive resource-trace accumulator shared by [`super::SlotAdmissionTracker`],
/// incremental carrier/entity emission, and unknown retained copies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdditiveTraceTotals {
    amounts: [u128; 3],
    peak_counts: [usize; 32],
    overflow_peaks: BTreeMap<u64, usize>,
    count: usize,
    non_additive_count: usize,
}

impl AdditiveTraceTotals {
    /// Empty accumulator with zero charges and depth peak `0`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether no charges or peaks are currently recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0 && self.non_additive_count == 0
    }

    /// Whether every recorded trace was purely additive (no non-additive observations).
    #[must_use]
    pub fn is_purely_additive(&self) -> bool {
        self.non_additive_count == 0
    }

    #[inline]
    fn checked_inc(slot: &mut usize) -> bool {
        if let Some(next) = slot.checked_add(1) {
            *slot = next;
            true
        } else {
            false
        }
    }

    fn mark_non_additive(&mut self) {
        if let Some(next) = self.non_additive_count.checked_add(1) {
            self.non_additive_count = next;
        }
    }

    /// Add `[decompressed, retained, entities]` amounts and one recursion-depth peak.
    pub fn add_charges(&mut self, amounts: [u64; 3], peak: u64) {
        let mut overflow = false;
        for (total, amount) in self.amounts.iter_mut().zip(amounts) {
            if let Some(next) = total.checked_add(u128::from(amount)) {
                *total = next;
            } else {
                overflow = true;
            }
        }
        let peak_ok = if let Ok(idx) = usize::try_from(peak) {
            if let Some(slot) = self.peak_counts.get_mut(idx) {
                Self::checked_inc(slot)
            } else {
                Self::checked_inc(self.overflow_peaks.entry(peak).or_default())
            }
        } else {
            Self::checked_inc(self.overflow_peaks.entry(peak).or_default())
        };
        if overflow || !peak_ok || !Self::checked_inc(&mut self.count) {
            self.mark_non_additive();
        }
    }

    /// Subtract a previously added `[decompressed, retained, entities]` and depth peak.
    pub fn remove_charges(&mut self, amounts: [u64; 3], peak: u64) {
        for (total, amount) in self.amounts.iter_mut().zip(amounts) {
            let delta = u128::from(amount);
            if let Some(next) = total.checked_sub(delta) {
                *total = next;
            } else {
                *total = 0;
            }
        }
        if let Ok(idx) = usize::try_from(peak) {
            if idx < self.peak_counts.len() {
                if let Some(next) = self.peak_counts[idx].checked_sub(1) {
                    self.peak_counts[idx] = next;
                }
                if let Some(next) = self.count.checked_sub(1) {
                    self.count = next;
                }
                return;
            }
        }
        if let std::collections::btree_map::Entry::Occupied(mut entry) =
            self.overflow_peaks.entry(peak)
        {
            if *entry.get() <= 1 {
                entry.remove();
            } else if let Some(next) = entry.get().checked_sub(1) {
                *entry.get_mut() = next;
            }
        }
        if let Some(next) = self.count.checked_sub(1) {
            self.count = next;
        }
    }

    /// Add retained-byte charge (e.g., for `retained_copy` or `retain_bytes`).
    pub fn add_retained_bytes(&mut self, bytes: u64) {
        self.add_charges([0, bytes, 0], 0);
    }

    /// Subtract a previously added retained-byte charge.
    pub fn remove_retained_bytes(&mut self, bytes: u64) {
        self.remove_charges([0, bytes, 0], 0);
    }

    /// Add one recursion-depth peak (e.g., live-table subtype reference reach).
    pub fn add_depth_peak(&mut self, peak: u64) {
        self.add_charges([0, 0, 0], peak);
    }

    /// Subtract one previously added recursion-depth peak.
    pub fn remove_depth_peak(&mut self, peak: u64) {
        self.remove_charges([0, 0, 0], peak);
    }

    /// Incorporate one [`DecodeTrace`]; returns `false` if the trace was
    /// refused or non-additive (incrementing the non-additive marker).
    pub fn add_trace(&mut self, trace: &DecodeTrace) -> bool {
        if let Some((amounts, peak)) = trace.additive_charges() {
            self.add_charges(amounts, peak);
            true
        } else {
            self.mark_non_additive();
            false
        }
    }

    /// Remove one previously incorporated [`DecodeTrace`].
    pub fn remove_trace(&mut self, trace: &DecodeTrace) -> bool {
        if let Some((amounts, peak)) = trace.additive_charges() {
            self.remove_charges(amounts, peak);
            true
        } else {
            if let Some(next) = self.non_additive_count.checked_sub(1) {
                self.non_additive_count = next;
            }
            false
        }
    }

    /// Merge another accumulator's totals into `self`.
    pub fn merge(&mut self, other: &Self) {
        let mut overflow = false;
        for (dst, src) in self.amounts.iter_mut().zip(other.amounts) {
            if let Some(next) = dst.checked_add(src) {
                *dst = next;
            } else {
                overflow = true;
            }
        }
        for (dst, &src) in self.peak_counts.iter_mut().zip(&other.peak_counts) {
            if let Some(next) = dst.checked_add(src) {
                *dst = next;
            } else {
                overflow = true;
            }
        }
        for (&peak, &cnt) in &other.overflow_peaks {
            let slot: &mut usize = self.overflow_peaks.entry(peak).or_default();
            if let Some(next) = slot.checked_add(cnt) {
                *slot = next;
            } else {
                overflow = true;
            }
        }
        if let Some(next) = self.count.checked_add(other.count) {
            self.count = next;
        } else {
            overflow = true;
        }
        if let Some(next) = self
            .non_additive_count
            .checked_add(other.non_additive_count)
        {
            self.non_additive_count = next;
        } else {
            overflow = true;
        }
        if overflow {
            self.mark_non_additive();
        }
    }

    /// Summed `[decompressed, retained, entities]` charges and maximum recursion-depth peak,
    /// or `None` if non-additive traces are present or any total overflows `u64`.
    #[must_use]
    pub fn summary(&self) -> Option<([u64; 3], u64)> {
        if self.non_additive_count != 0 {
            return None;
        }
        if self.count == 0 {
            return Some(([0, 0, 0], 0));
        }
        let amounts = [
            u64::try_from(self.amounts[0]).ok()?,
            u64::try_from(self.amounts[1]).ok()?,
            u64::try_from(self.amounts[2]).ok()?,
        ];
        let max_peak = if let Some((&peak, _)) = self.overflow_peaks.iter().next_back() {
            peak
        } else {
            let mut found = 0_u64;
            for (idx, &count) in self.peak_counts.iter().enumerate().rev() {
                if count > 0 {
                    found = u64_from_index(idx);
                    break;
                }
            }
            found
        };
        Some((amounts, max_peak))
    }

    /// Replay these additive totals onto `ctx` via `accept_additive_summary`.
    /// Returns `false` if non-additive or if `ctx` refuses the summary.
    #[must_use]
    pub fn apply_to(&self, ctx: &DecodeContext<'_>) -> bool {
        let Some((amounts, max_peak)) = self.summary() else {
            return false;
        };
        if amounts == [0, 0, 0] && max_peak == 0 {
            return ctx.resource_refusal().is_none();
        }
        ctx.accept_additive_summary(amounts, max_peak)
    }
}

/// Why a step fell back to whole-graph `Purpose::Unit` decoding instead of
/// running the incremental subphase closure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WholeDecodeReason {
    /// No prior state exists in the incremental engine yet.
    InitialStep,
    /// Dirty slot closure exceeded the incremental ratio threshold.
    DirtyRatioExceeded,
    /// The delta touched duplicate/aliased slot indices.
    DeltaTouchesAliasedSlot,
    /// The delta touched a cyclic container or attribute graph requiring whole rebuild.
    DeltaTouchesCyclicContainerOrAttr,
    /// The delta touched a shared loop or coedge across multiple owners.
    DeltaTouchesSharedLoopOrCoedge,
    /// The delta mutated global subtype definitions invalidating cached subtype ordinals.
    DeltaMutatesGlobalSubtypeDefs,
}

/// Execution plan chosen for one pure ASM decode step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AsmStepPlan {
    /// Incremental execution over the planned dirty slot set.
    Incremental {
        /// Sorted dirty ASM entity slots entering Subphase 0.
        dirty_slots: Vec<i64>,
    },
    /// Whole-table `Purpose::Unit` decode refilling the incremental engine snapshot.
    DecodeWhole(WholeDecodeReason),
}

/// Alias for [`AsmStepPlan`] matching the architecture blueprint naming.
pub type StepPlan = AsmStepPlan;

/// Arena identifier for [`DirtyEditManifest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArenaKind {
    /// Emitted [`cadmpeg_ir::topology::Body`] rows.
    Bodies,
    /// Emitted [`cadmpeg_ir::topology::Region`] rows.
    Regions,
    /// Emitted [`cadmpeg_ir::topology::Shell`] rows.
    Shells,
    /// Emitted [`cadmpeg_ir::topology::Face`] rows.
    Faces,
    /// Emitted [`cadmpeg_ir::topology::Loop`] rows.
    Loops,
    /// Emitted [`cadmpeg_ir::topology::Coedge`] rows.
    Coedges,
    /// Emitted [`cadmpeg_ir::topology::Edge`] rows.
    Edges,
    /// Emitted [`cadmpeg_ir::topology::Vertex`] rows.
    Vertices,
    /// Emitted [`cadmpeg_ir::topology::Point`] rows.
    Points,
    /// Emitted [`cadmpeg_ir::geometry::Surface`] rows.
    Surfaces,
    /// Emitted [`cadmpeg_ir::geometry::Curve`] rows.
    Curves,
    /// Emitted [`cadmpeg_ir::geometry::pcurve::Pcurve`] rows.
    Pcurves,
    /// Emitted procedural surface definitions.
    ProceduralSurfaces,
    /// Emitted procedural curve definitions.
    ProceduralCurves,
    /// Emitted [`crate::brep::records::BodyNativeKey`] rows.
    BodyNativeKeys,
    /// Emitted [`cadmpeg_ir::attributes::SourceAttribute`] rows.
    Attributes,
    /// Emitted [`cadmpeg_ir::native::unknown::UnknownRecord`] rows.
    Unknowns,
    /// Emitted [`crate::brep::UnboundedFace`] rows.
    UnboundedFaces,
    /// Emitted [`crate::brep::UndecodedProceduralCurveEdge`] rows.
    UndecodedProceduralCurveEdges,
    /// Emitted [`crate::brep::ApproximatedProceduralCurveEdge`] rows.
    ApproximatedProceduralCurveEdges,
}

/// Per-arena record of keys added, updated, or removed in one incremental step.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArenaDirtyKeys {
    upserted: BTreeSet<OrderKey>,
    removed: BTreeSet<OrderKey>,
}

impl ArenaDirtyKeys {
    /// Keys inserted or updated during this step.
    #[must_use]
    pub fn upserted(&self) -> &BTreeSet<OrderKey> {
        &self.upserted
    }

    /// Keys removed during this step.
    #[must_use]
    pub fn removed(&self) -> &BTreeSet<OrderKey> {
        &self.removed
    }

    /// Whether no key changed in this arena.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.upserted.is_empty() && self.removed.is_empty()
    }

    pub(crate) fn mark_upserted(&mut self, key: OrderKey) {
        self.removed.remove(&key);
        self.upserted.insert(key);
    }

    pub(crate) fn mark_removed(&mut self, key: OrderKey) {
        self.upserted.remove(&key);
        self.removed.insert(key);
    }
}

/// Manifest of every arena key mutated by one incremental step.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirtyEditManifest {
    changed_slots: Vec<i64>,
    arenas: BTreeMap<ArenaKind, ArenaDirtyKeys>,
}

impl DirtyEditManifest {
    /// Sorted ASM record slots directly changed in this step.
    #[must_use]
    pub fn changed_slots(&self) -> &[i64] {
        &self.changed_slots
    }

    /// Per-arena dirty keys for `arena`, if any keys changed.
    #[must_use]
    pub fn arena(&self, arena: ArenaKind) -> Option<&ArenaDirtyKeys> {
        self.arenas.get(&arena)
    }

    /// All arenas that experienced at least one insert, update, or removal.
    pub fn touched_arenas(&self) -> impl Iterator<Item = (ArenaKind, &ArenaDirtyKeys)> {
        self.arenas.iter().map(|(&k, v)| (k, v))
    }

    pub(crate) fn set_changed_slots(&mut self, mut slots: Vec<i64>) {
        slots.sort_unstable();
        slots.dedup();
        self.changed_slots = slots;
    }

    pub(crate) fn mark_upserted(&mut self, arena: ArenaKind, key: OrderKey) {
        self.arenas.entry(arena).or_default().mark_upserted(key);
    }

    pub(crate) fn mark_removed(&mut self, arena: ArenaKind, key: OrderKey) {
        self.arenas.entry(arena).or_default().mark_removed(key);
    }
}

/// Immutable record stored in the incremental engine's live-slot table,
/// optionally carrying its archive identity for zero-pin carrier caching.
#[derive(Clone, Debug)]
pub struct SlotRecord {
    record: Arc<Record>,
    archive_id: Option<ArchiveRecordId>,
}

impl SlotRecord {
    /// Wrap a materialized standalone [`Record`].
    #[must_use]
    pub fn from_record(record: Arc<Record>) -> Self {
        Self {
            record,
            archive_id: None,
        }
    }

    /// Wrap an [`ArchivedRecord`] while preserving its [`ArchiveRecordId`].
    #[must_use]
    pub fn from_archived(archived: ArchivedRecord) -> Self {
        let archive_id = archived.id();
        Self::from_slab_record(Arc::new(archived.into_untracked_record()), archive_id)
    }

    /// Wrap a record that [`ArchiveLease::materialize_untracked`] read for
    /// `archive_id`.
    #[must_use]
    pub const fn from_slab_record(record: Arc<Record>, archive_id: ArchiveRecordId) -> Self {
        Self {
            record,
            archive_id: Some(archive_id),
        }
    }

    /// The underlying SAB record.
    #[must_use]
    #[inline]
    pub fn as_record(&self) -> &Record {
        &self.record
    }

    /// The archive identity, if materialized from a `RawSabArchive`.
    #[must_use]
    #[inline]
    pub const fn archive_id(&self) -> Option<ArchiveRecordId> {
        self.archive_id
    }
}

impl AsRef<Record> for SlotRecord {
    fn as_ref(&self) -> &Record {
        &self.record
    }
}

/// One slot-level mutation applied between consecutive ASM states.
#[derive(Clone, Debug)]
pub enum AsmSlotChange {
    /// Insert or replace `slot` with `record`.
    Upsert {
        /// Entity slot index.
        slot: i64,
        /// New record residing at `slot`.
        record: SlotRecord,
    },
    /// Remove `slot` from the active table.
    Remove {
        /// Entity slot index to remove.
        slot: i64,
    },
    /// Mark `slot` as unresolved (present in version table, missing from archive).
    Unresolved {
        /// Unresolved entity slot index.
        slot: i64,
    },
}

impl AsmSlotChange {
    /// The slot affected by this change.
    #[must_use]
    pub const fn slot(&self) -> i64 {
        match self {
            Self::Upsert { slot, .. } | Self::Remove { slot } | Self::Unresolved { slot } => *slot,
        }
    }
}

/// Fewest pairs that [`materialize_slot_changes`] reads on worker threads.
const PARALLEL_SLOT_CHANGES: usize = 4_096;
/// Most pairs whose records share one token slab.
const SLOT_CHANGE_CHUNK: usize = 4_096;

/// The change that takes each `(slot, revision)` of `pairs` to its revision,
/// in `pairs` order: `Remove` without a revision, `Upsert` where `lease`
/// holds the revision for `slot` and materializes it under `authority`, and
/// `Unresolved` otherwise. Each chunk of pairs reads its records into one
/// token slab under one ledger reservation. Large inputs run chunks on up to
/// `workers` threads; under `SpeculativeWorker`, any chunk that hits a ledger
/// denial is replayed serially once worker reservations drop so output matches
/// single-threaded execution deterministically.
#[must_use]
pub fn materialize_slot_changes(
    lease: &ArchiveLease<'_>,
    pairs: &[(i64, Option<i64>)],
    ledger: &MemoryLedger,
    authority: ExecutionAuthority,
    workers: usize,
) -> Vec<AsmSlotChange> {
    let archive = lease.archive();
    let chunk_changes = |chunk: &[(i64, Option<i64>)]| {
        let keys: Vec<Option<ArchiveRecordKey>> = chunk
            .iter()
            .map(|&(slot, revision)| archive.key_at_slot(revision?, slot))
            .collect();
        let found: Vec<ArchiveRecordKey> = keys.iter().flatten().copied().collect();
        let mut records = lease
            .materialize_untracked(&found, ledger, authority)
            .into_iter();
        let mut denied = false;
        let out: Vec<AsmSlotChange> = chunk
            .iter()
            .zip(keys)
            .map(|(&(slot, revision), key)| {
                if revision.is_none() {
                    return AsmSlotChange::Remove { slot };
                }
                match key.and_then(|_| match records.next().flatten() {
                    Some(res) => Some(res),
                    None => {
                        denied = true;
                        None
                    }
                }) {
                    Some((archive_id, record)) => AsmSlotChange::Upsert {
                        slot,
                        record: SlotRecord::from_slab_record(Arc::new(record), archive_id),
                    },
                    None => AsmSlotChange::Unresolved { slot },
                }
            })
            .collect();
        (out, denied)
    };
    let chunks: Vec<&[(i64, Option<i64>)]> = pairs.chunks(SLOT_CHANGE_CHUNK).collect();
    let run_parallel = pairs.len() >= PARALLEL_SLOT_CHANGES && workers > 1;
    let results = Schedule::at_once(workers)
        .when(run_parallel)
        .map(chunks.len(), |at| chunk_changes(chunks[at]));
    let replay_denied = run_parallel && authority == ExecutionAuthority::SpeculativeWorker;
    let mut out = Vec::with_capacity(pairs.len());
    for (at, (mut chunk_out, denied)) in results.into_iter().enumerate() {
        if replay_denied && denied {
            chunk_out = chunk_changes(chunks[at]).0;
        }
        out.extend(chunk_out);
    }
    out
}
