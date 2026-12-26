// SPDX-License-Identifier: Apache-2.0
//! Opaque public types for the pure `cadmpeg-asm` incremental B-rep engine.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace};

use crate::history::{ArchiveRecordId, ArchivedRecord};
use crate::sab::Record;

/// Canonical emission pass ordinal matching baseline `brep::units::Pass`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

impl OrderPass {
    #[inline]
    pub(crate) const fn ordinal(self) -> u8 {
        match self {
            Self::Carriers => 3,
            Self::Pcurves => 4,
            Self::Points => 5,
            Self::Vertices => 6,
            Self::Edges => 7,
            Self::Coedges => 8,
            Self::Loops => 9,
            Self::FaceRows => 10,
            Self::Shells => 11,
            Self::Containers => 12,
            Self::SavedEdges => 13,
            Self::Attributes => 14,
            Self::InheritedAttributes => 15,
            Self::Unknowns => 16,
            Self::PointEdges => 17,
        }
    }
}

/// Opaque canonical row ordering key matching baseline `decode_graph_with_workers`
/// emission order (`pass`, primary record `slot`, within-record `sub_ordinal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OrderKey {
    pass: u8,
    slot: i64,
    sub_ordinal: u32,
}

impl OrderKey {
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

    /// Add `[decompressed, retained, entities]` amounts and one recursion-depth peak.
    pub fn add_charges(&mut self, amounts: [u64; 3], peak: u64) {
        for (total, amount) in self.amounts.iter_mut().zip(amounts) {
            *total += u128::from(amount);
        }
        if let Ok(idx) = usize::try_from(peak) {
            if idx < self.peak_counts.len() {
                self.peak_counts[idx] += 1;
                self.count += 1;
                return;
            }
        }
        *self.overflow_peaks.entry(peak).or_default() += 1;
        self.count += 1;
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
            } else {
                *entry.get_mut() -= 1;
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
            self.non_additive_count += 1;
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
        for (dst, src) in self.amounts.iter_mut().zip(other.amounts) {
            *dst += src;
        }
        for (dst, &src) in self.peak_counts.iter_mut().zip(&other.peak_counts) {
            *dst += src;
        }
        for (&peak, &cnt) in &other.overflow_peaks {
            *self.overflow_peaks.entry(peak).or_default() += cnt;
        }
        self.count += other.count;
        self.non_additive_count += other.non_additive_count;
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

/// Ordered subphase identifier within one incremental ASM decode step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SubphaseId {
    /// Subphase 0: live-slot graph update, reachability across faces, saved edges,
    /// wire shells, forward shell chains, subshell ancestry, and reverse maps.
    Subphase0Reachability,
    /// Subphase 1: gated points/vertices, canonical surfaces, and raw pcurves.
    Subphase1LeavesAndRawCarriers,
    /// Subphase 2: shared-curve sense, 6-stage `intcurve` recovery, and saved free edges.
    Subphase2CurvesAndSavedEdges,
    /// Subphase 3a: edges, coedges, loops, and faces.
    Subphase3aTopology,
    /// Subphase 3b: shells, regions, bodies, and sequential `body_native_keys` ordinals.
    Subphase3bContainers,
    /// Subphase 4a: tolerant line-pcurve restatement with full reverse dependencies.
    Subphase4aPcurveRestate,
    /// Subphase 4b: two-pass attribute first-claim arbitration.
    Subphase4bAttributes,
    /// Subphase 4c: collapsed/point-edge predicates, `BodyKind` fold, clamping, unknowns.
    Subphase4cPostEmitAndKinds,
}

/// Provenance of an input consumed by a subphase inside a multi-step wave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputSource {
    /// Input was unchanged since the wave's base snapshot.
    WaveBase,
    /// Input was produced by an earlier step `step` in the same wave at `subphase`.
    PriorStepInWave {
        /// Zero-based index of the producing step within the current wave.
        step: u32,
        /// Subphase that produced the forwarded value.
        subphase: SubphaseId,
    },
    /// Input was produced by an earlier subphase of the same step.
    ThisStep(SubphaseId),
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
    /// Emitted [`cadmpeg_ir::unknown::UnknownRecord`] rows.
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

/// Manifest of every arena key mutated by one incremental step, plus wave
/// input-source forwarding records for verification and downstream consumers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirtyEditManifest {
    changed_slots: Vec<i64>,
    arenas: BTreeMap<ArenaKind, ArenaDirtyKeys>,
    input_sources: BTreeMap<(SubphaseId, i64), InputSource>,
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

    /// Recorded wave [`InputSource`] for `(subphase, slot)` when executed in a wave.
    #[must_use]
    pub fn input_source(&self, subphase: SubphaseId, slot: i64) -> Option<InputSource> {
        self.input_sources.get(&(subphase, slot)).copied()
    }

    /// All recorded wave [`InputSource`] entries for this step.
    pub fn input_sources(&self) -> impl Iterator<Item = ((SubphaseId, i64), InputSource)> + '_ {
        self.input_sources.iter().map(|(&k, &v)| (k, v))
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

    pub(crate) fn record_input_source(
        &mut self,
        subphase: SubphaseId,
        slot: i64,
        source: InputSource,
    ) {
        self.input_sources.insert((subphase, slot), source);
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
        let archive_id = Some(archived.id());
        let record = Arc::new(archived.into_untracked_record());
        Self { record, archive_id }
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
