// SPDX-License-Identifier: Apache-2.0
//! Pure `cadmpeg-asm` subphase-ordered incremental B-rep engine
//! (`AsmIncrementalEngine`), `O(1)` persistent `Arc`-paged snapshots/rewind
//! checkpoints, `AsmStepOutput`, and subphase-barriered multi-step wave execution.

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::Arc;

use cadmpeg_core::decode::{
    DecodeArena, DecodeCheckpoint, DecodeContext, DecodeTrace, ExpandSpec, Rollback,
};
use cadmpeg_core::graph::follow;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::geometry::{pcurve::Pcurve, Curve, ProceduralCurve, ProceduralSurface, Surface};
use cadmpeg_ir::ids::{CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, SurfaceId, VertexId};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, Face, FaceBoundary, Loop, Point, Region, Sense,
    Shell, ShellMember, Unstated, Vertex,
};
use cadmpeg_ir::unknown::UnknownRecord;

use super::admission::{
    PassthroughTriggerMask, PassthroughUnknownTracker, SlotAdmissionError, SlotAdmissionTracker,
};
use super::graph::{
    into_sorted_vec, ref_at, sort_dedup, LiveSlotGraph, Subphase0Delta, R_PCURVE_ENCOUNTERED,
};
use super::minter::ScopeMinter;
use super::paged::{PagedArena, PagedMap, PagedSet, SlotPagedMap, SlotPagedSet, SmallRevSet};
use super::subphases::{
    build_source_attribute, clamp_single_edge_to_curve, compute_body_unit, compute_coedge_unit,
    compute_curve_unit, compute_edge_unit, compute_face_unit, compute_loop_unit,
    compute_pcurve_restate, compute_point_edge_carrier, compute_point_unit,
    compute_raw_pcurve_unit, compute_region_unit, compute_saved_edge_unit, compute_shell_unit,
    compute_surface_unit, compute_vertex_unit, is_edge_collapsed, BodyUnitResult, CoedgeUnitResult,
    CurveUnitResult, EdgeUnitResult, FaceUnitResult, LoopUnitResult, PcurveRestateLookup,
    PcurveRestateOutput, PointUnitResult, RawPcurveUnitResult, RegionUnitResult,
    SavedEdgeUnitResult, ShellUnitOutcome, SurfaceUnitResult, UnknownSurfaceFaceStat,
    VertexUnitResult,
};
use super::types::{
    AdditiveTraceTotals, ArenaKind, AsmSlotChange, AsmStepPlan, DirtyEditManifest, InputSource,
    OrderKey, OrderPass, SubphaseId, WholeDecodeReason,
};
use crate::brep::attributes::{attribute_chain, attribute_owner};
use crate::brep::carriers::StreamCarriers;
use crate::brep::dense::{
    RecordKind, FLAG_ENDS_WITH_ATTRIB, R_COEDGE, R_EDGE, R_FACE, R_LOOP, R_POINT, R_VERTEX,
};
use crate::brep::geometry::{coedge_pcurve_ref, collect_carrier, vertex_point_ref};
use crate::brep::records::BodyNativeKey;
use crate::brep::{
    decode_graph_with_workers, ApproximatedProceduralCurveEdge, AsmBrep, ChainOrder, LocalAsmBrep,
    Purpose, ScopedAsmBrep, Stats, UnboundedFace, UndecodedProceduralCurveEdge,
};
use crate::fast_hash::{FastMap, FastSet};
use crate::ids::{BrepIdScope, IdFormat};
use crate::kernel_header::KernelHeader;
use crate::nurbs::toks::{ReferenceReach, SubtypeTable};
use crate::sab::Record;

/// Persistent `Arc`-paged output arenas of one ASM decode step (zero dense
/// `AsmBrep` allocation on incremental steps; `Clone` is `O(1)`).
#[derive(Clone, Debug, Default)]
pub struct AsmPagedArenas {
    bodies: PagedArena<Body>,
    regions: PagedArena<Region>,
    shells: PagedArena<Shell>,
    faces: PagedArena<Face>,
    loops: PagedArena<Loop>,
    coedges: PagedArena<Coedge>,
    edges: PagedArena<Edge>,
    vertices: PagedArena<Vertex>,
    points: PagedArena<Point>,
    surfaces: PagedArena<Surface>,
    curves: PagedArena<Curve>,
    pcurves: PagedArena<Pcurve>,
    procedural_surfaces: PagedArena<(SurfaceId, ProceduralSurface)>,
    procedural_curves: PagedArena<(CurveId, ProceduralCurve)>,
    body_native_keys: PagedArena<BodyNativeKey>,
    attributes: PagedArena<SourceAttribute>,
    unknowns: PagedArena<UnknownRecord>,
    unbounded_faces: PagedArena<UnboundedFace>,
    undecoded_procedural_curve_edges: PagedArena<UndecodedProceduralCurveEdge>,
    approximated_procedural_curve_edges: PagedArena<ApproximatedProceduralCurveEdge>,
}

impl AsmPagedArenas {
    /// Bodies arena.
    #[must_use]
    pub const fn bodies(&self) -> &PagedArena<Body> {
        &self.bodies
    }
    /// Regions arena.
    #[must_use]
    pub const fn regions(&self) -> &PagedArena<Region> {
        &self.regions
    }
    /// Shells arena.
    #[must_use]
    pub const fn shells(&self) -> &PagedArena<Shell> {
        &self.shells
    }
    /// Faces arena.
    #[must_use]
    pub const fn faces(&self) -> &PagedArena<Face> {
        &self.faces
    }
    /// Loops arena.
    #[must_use]
    pub const fn loops(&self) -> &PagedArena<Loop> {
        &self.loops
    }
    /// Coedges arena.
    #[must_use]
    pub const fn coedges(&self) -> &PagedArena<Coedge> {
        &self.coedges
    }
    /// Edges arena.
    #[must_use]
    pub const fn edges(&self) -> &PagedArena<Edge> {
        &self.edges
    }
    /// Vertices arena.
    #[must_use]
    pub const fn vertices(&self) -> &PagedArena<Vertex> {
        &self.vertices
    }
    /// Points arena.
    #[must_use]
    pub const fn points(&self) -> &PagedArena<Point> {
        &self.points
    }
    /// Surfaces arena.
    #[must_use]
    pub const fn surfaces(&self) -> &PagedArena<Surface> {
        &self.surfaces
    }
    /// Curves arena.
    #[must_use]
    pub const fn curves(&self) -> &PagedArena<Curve> {
        &self.curves
    }
    /// Pcurves arena.
    #[must_use]
    pub const fn pcurves(&self) -> &PagedArena<Pcurve> {
        &self.pcurves
    }
    /// Procedural surfaces arena.
    #[must_use]
    pub const fn procedural_surfaces(&self) -> &PagedArena<(SurfaceId, ProceduralSurface)> {
        &self.procedural_surfaces
    }
    /// Procedural curves arena.
    #[must_use]
    pub const fn procedural_curves(&self) -> &PagedArena<(CurveId, ProceduralCurve)> {
        &self.procedural_curves
    }
    /// Body native keys arena (sequentially ordinaled).
    #[must_use]
    pub const fn body_native_keys(&self) -> &PagedArena<BodyNativeKey> {
        &self.body_native_keys
    }
    /// Attributes arena.
    #[must_use]
    pub const fn attributes(&self) -> &PagedArena<SourceAttribute> {
        &self.attributes
    }
    /// Retained unknowns arena (`Pass::Shells` followed by `Pass::Unknowns`).
    #[must_use]
    pub const fn unknowns(&self) -> &PagedArena<UnknownRecord> {
        &self.unknowns
    }
    /// Unbounded faces arena.
    #[must_use]
    pub const fn unbounded_faces(&self) -> &PagedArena<UnboundedFace> {
        &self.unbounded_faces
    }
    /// Undecoded procedural curve edges arena.
    #[must_use]
    pub const fn undecoded_procedural_curve_edges(
        &self,
    ) -> &PagedArena<UndecodedProceduralCurveEdge> {
        &self.undecoded_procedural_curve_edges
    }
    /// Approximated procedural curve edges arena.
    #[must_use]
    pub const fn approximated_procedural_curve_edges(
        &self,
    ) -> &PagedArena<ApproximatedProceduralCurveEdge> {
        &self.approximated_procedural_curve_edges
    }

    fn set<T: PartialEq>(
        arena: &mut PagedArena<T>,
        kind: ArenaKind,
        key: OrderKey,
        val: Arc<T>,
        manifest: &mut DirtyEditManifest,
    ) {
        let changed = arena.get(key).is_none_or(|old| **old != *val);
        arena.insert(key, val);
        if changed {
            manifest.mark_upserted(kind, key);
        }
    }

    fn remove<T>(
        arena: &mut PagedArena<T>,
        kind: ArenaKind,
        key: OrderKey,
        manifest: &mut DirtyEditManifest,
    ) {
        if arena.remove(key).is_some() {
            manifest.mark_removed(kind, key);
        }
    }
}

/// Complete immutable output of one incremental ASM decode step.
///
/// Holds persistent `Arc`-paged arenas, [`DirtyEditManifest`],
/// `body_native_keys`, `helix_axes_assumed`, and [`AdditiveTraceTotals`] with
/// ZERO dense [`AsmBrep`] allocation on incremental steps.
#[derive(Clone)]
pub struct AsmStepOutput {
    arenas: AsmPagedArenas,
    dirty_manifest: DirtyEditManifest,
    plan: AsmStepPlan,
    helix_axes_assumed: usize,
    stats: Stats,
    trace_totals: AdditiveTraceTotals,
    chain_order_body_regions: SlotPagedMap<Arc<[RegionId]>>,
    chain_order_shell_faces: SlotPagedMap<Arc<[FaceId]>>,
}

impl AsmStepOutput {
    /// Persistent `Arc`-paged output arenas.
    #[must_use]
    pub const fn arenas(&self) -> &AsmPagedArenas {
        &self.arenas
    }

    /// Per-arena keys inserted, updated, or removed in this step.
    #[must_use]
    pub const fn dirty_manifest(&self) -> &DirtyEditManifest {
        &self.dirty_manifest
    }

    /// Execution plan taken for this step.
    #[must_use]
    pub const fn plan(&self) -> &AsmStepPlan {
        &self.plan
    }

    /// Sequentially ordinaled `body_native_keys` arena.
    #[must_use]
    pub const fn body_native_keys(&self) -> &PagedArena<BodyNativeKey> {
        &self.arenas.body_native_keys
    }

    /// Pre-retention ASM-wide `helix_axes_assumed` count.
    #[must_use]
    pub const fn helix_axes_assumed(&self) -> usize {
        self.helix_axes_assumed
    }

    /// Cumulative decode statistics.
    #[must_use]
    pub const fn stats(&self) -> &Stats {
        &self.stats
    }

    /// Cumulative additive resource trace totals across all live units,
    /// live subtype-depth admission, and unknown retained copies.
    #[must_use]
    pub const fn trace_totals(&self) -> &AdditiveTraceTotals {
        &self.trace_totals
    }

    /// Materialize a dense [`AsmBrep`] from the incremental output's paged arenas.
    #[must_use]
    pub fn to_asm_brep(&self) -> AsmBrep {
        let mut chain_order = ChainOrder::default();
        for (body_slot, regions) in &self.chain_order_body_regions {
            chain_order
                .body_regions
                .insert(body_slot, regions.iter().cloned().collect());
        }
        for (shell_slot, faces) in &self.chain_order_shell_faces {
            chain_order
                .shell_faces
                .insert(shell_slot, faces.iter().cloned().collect());
        }
        AsmBrep {
            bodies: self.arenas.bodies.to_vec(),
            regions: self.arenas.regions.to_vec(),
            shells: self.arenas.shells.to_vec(),
            faces: self.arenas.faces.to_vec(),
            loops: self.arenas.loops.to_vec(),
            coedges: self.arenas.coedges.to_vec(),
            edges: self.arenas.edges.to_vec(),
            vertices: self.arenas.vertices.to_vec(),
            points: self.arenas.points.to_vec(),
            surfaces: self.arenas.surfaces.to_vec(),
            curves: self.arenas.curves.to_vec(),
            pcurves: self.arenas.pcurves.to_vec(),
            procedural_surfaces: self.arenas.procedural_surfaces.to_vec(),
            procedural_curves: self.arenas.procedural_curves.to_vec(),
            body_native_keys: self.arenas.body_native_keys.to_vec(),
            attributes: self.arenas.attributes.to_vec(),
            unknowns: self.arenas.unknowns.to_vec(),
            stats: self.stats.clone(),
            unbounded_faces: self.arenas.unbounded_faces.to_vec(),
            chain_order,
            undecoded_procedural_curve_edges: self.arenas.undecoded_procedural_curve_edges.to_vec(),
            approximated_procedural_curve_edges: self
                .arenas
                .approximated_procedural_curve_edges
                .to_vec(),
            ..AsmBrep::default()
        }
    }
}

/// Per-body incremental `BodyKind` accumulator (`O(1)` kind query, `O(log N)`
/// edge-balance update — zero full-body walks on incremental edits).
#[derive(Clone, Debug, Default)]
struct BodyKindAcc {
    face_count: u64,
    wire_member_shells: u64,
    open_face_count: u64,
    /// `edge_slot -> (active_use_count, signed_balance)`
    edge_balance: PagedMap<i64, (u32, i64)>,
    active_edges: u64,
    unbalanced_edges: u64,
}

impl BodyKindAcc {
    fn is_empty(&self) -> bool {
        self.face_count == 0 && self.wire_member_shells == 0 && self.active_edges == 0
    }

    fn add_edge_use(&mut self, edge_slot: i64, sense: Sense) {
        let delta: i64 = match sense {
            Sense::Forward => 1,
            Sense::Reversed => -1,
        };
        let (old_uses, old_bal) = self.edge_balance.get(&edge_slot).copied().unwrap_or((0, 0));
        if old_uses == 0 {
            self.active_edges += 1;
        } else if old_bal != 0 {
            self.unbalanced_edges -= 1;
        }
        let new_uses = old_uses + 1;
        let new_bal = old_bal + delta;
        if new_bal != 0 {
            self.unbalanced_edges += 1;
        }
        self.edge_balance.insert(edge_slot, (new_uses, new_bal));
    }

    fn remove_edge_use(&mut self, edge_slot: i64, sense: Sense) {
        let delta: i64 = match sense {
            Sense::Forward => 1,
            Sense::Reversed => -1,
        };
        let Some((old_uses, old_bal)) = self.edge_balance.get(&edge_slot).copied() else {
            return;
        };
        if old_bal != 0 {
            self.unbalanced_edges -= 1;
        }
        if old_uses <= 1 {
            self.edge_balance.remove(&edge_slot);
            self.active_edges -= 1;
        } else {
            let new_uses = old_uses - 1;
            let new_bal = old_bal - delta;
            if new_bal != 0 {
                self.unbalanced_edges += 1;
            }
            self.edge_balance.insert(edge_slot, (new_uses, new_bal));
        }
    }

    #[inline]
    fn kind(&self) -> BodyKind {
        match (self.face_count > 0, self.wire_member_shells > 0) {
            (false, _) => BodyKind::Wire,
            (true, true) => BodyKind::General,
            (true, false) => {
                let closes = if self.active_edges > 0 {
                    self.unbalanced_edges == 0
                } else {
                    self.open_face_count == 0
                };
                if closes {
                    BodyKind::Solid
                } else {
                    BodyKind::Sheet
                }
            }
        }
    }
}

/// Recorded contribution of one emitted coedge to its owning body's [`BodyKindAcc`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CoedgeKindContrib {
    body_slot: i64,
    edge_slot: i64,
    sense: Sense,
    active_in_balance: bool,
}

/// Persistent internal snapshot of [`AsmIncrementalEngine`].
///
/// Every internal map is an `Arc`-paged `CoW` [`PagedMap`]/[`PagedArena`], so
/// snapshotting and rewinding are `O(1)`.
#[derive(Clone)]
pub struct AsmEngineSnapshot {
    format: IdFormat,
    scope: Option<BrepIdScope>,
    initialized: bool,
    step_sequence: u64,
    graph: LiveSlotGraph,
    admission: SlotAdmissionTracker,
    unknowns: PassthroughUnknownTracker,

    // Subphase 1 persistent unit outputs.
    point_units: SlotPagedMap<Arc<PointUnitResult>>,
    vertex_units: SlotPagedMap<Arc<VertexUnitResult>>,
    surface_units: SlotPagedMap<Arc<SurfaceUnitResult>>,
    surface_unit_face_count_applied: SlotPagedMap<u32>,
    raw_pcurve_units: SlotPagedMap<Arc<RawPcurveUnitResult>>,

    // Subphase 2 persistent unit outputs.
    curve_units: SlotPagedMap<Arc<CurveUnitResult>>,
    saved_edge_units: SlotPagedMap<Arc<SavedEdgeUnitResult>>,

    // Subphase 3 persistent unit outputs.
    edge_units: SlotPagedMap<Arc<EdgeUnitResult>>,
    coedge_units: SlotPagedMap<Arc<CoedgeUnitResult>>,
    loop_units: SlotPagedMap<Arc<LoopUnitResult>>,
    face_units: SlotPagedMap<Arc<FaceUnitResult>>,
    shell_units: SlotPagedMap<Arc<ShellUnitOutcome>>,
    region_units: SlotPagedMap<Arc<RegionUnitResult>>,
    body_units: SlotPagedMap<Arc<BodyUnitResult>>,
    body_native_key_slots: SlotPagedMap<Arc<BodyNativeKey>>,

    // Subphase 4a persistent restatement outputs.
    restated_coedge_slots: SlotPagedMap<SmallRevSet<i64>>, // pcurve_slot -> restated coedge slots
    pcurve_restate_traces: SlotPagedMap<DecodeTrace>,

    // Subphase 4b persistent attribute arbitration tables.
    /// Eligible host (`Face`/`Edge`) -> ordered attribute slots in its Pass-1 chain.
    host_attr_chains: SlotPagedMap<Arc<[i64]>>,
    /// `attr_slot` -> Pass-1 claimants `(host_slot, chain_ordinal)`.
    attr_claimants: SlotPagedMap<SmallRevSet<(i64, u32)>>,
    /// `attr_slot` -> currently emitted `(OrderKey, host_slot)`.
    attr_emitted: SlotPagedMap<(OrderKey, i64)>,

    // Subphase 4c persistent post-emit tables.
    collapsed_edges: SlotPagedSet,
    point_edge_curves: SlotPagedMap<OrderKey>,
    shell_withheld_faces: SlotPagedMap<SmallRevSet<i64>>, // shell_slot -> withheld face slots
    withheld_face_shell: SlotPagedMap<i64>, // withheld face_slot -> shell_slot (`O(1)` unlink)
    withheld_end_offsets: SlotPagedMap<usize>, // withheld slot -> end offset
    withheld_ends_ordered: PagedSet<(usize, i64)>, // `(end_offset, slot)` for `O(log N)` max check

    // Incremental `BodyKind` accumulators and per-entity contributions (`O(Δ log N)`).
    body_kind_acc: SlotPagedMap<BodyKindAcc>,
    shell_body_contrib: SlotPagedMap<(i64, bool)>,
    face_body_contrib: SlotPagedMap<(i64, bool)>,
    coedge_body_contrib: SlotPagedMap<CoedgeKindContrib>,
    edge_emitted_coedges: SlotPagedMap<SmallRevSet<i64>>,

    // Inverse ownership maps for O(|moved_subtree|) reparenting.
    body_emitted_regions: SlotPagedMap<SmallRevSet<i64>>,
    region_emitted_shells: SlotPagedMap<SmallRevSet<i64>>,
    shell_emitted_faces: SlotPagedMap<SmallRevSet<i64>>,
    face_emitted_loops: SlotPagedMap<SmallRevSet<i64>>,
    loop_emitted_coedges: SlotPagedMap<SmallRevSet<i64>>,

    // Output arenas + cumulative metadata.
    arenas: AsmPagedArenas,
    chain_order_body_regions: SlotPagedMap<Arc<[RegionId]>>,
    chain_order_shell_faces: SlotPagedMap<Arc<[FaceId]>>,
    unit_trace_totals: AdditiveTraceTotals,
    stats: Stats,
}

impl AsmEngineSnapshot {
    /// Current step sequence number (`0` before first step).
    #[must_use]
    pub const fn step_sequence(&self) -> u64 {
        self.step_sequence
    }

    /// Persistent output arenas at this snapshot.
    #[must_use]
    pub const fn arenas(&self) -> &AsmPagedArenas {
        &self.arenas
    }

    /// Layer A slot admission tracker at this snapshot.
    #[must_use]
    pub const fn admission(&self) -> &SlotAdmissionTracker {
        &self.admission
    }

    /// Layer A passthrough and shell unknown tracker at this snapshot.
    #[must_use]
    pub const fn unknowns(&self) -> &PassthroughUnknownTracker {
        &self.unknowns
    }

    /// Combined additive trace totals (live subtype depth + units + unknowns).
    #[must_use]
    pub fn total_trace_totals(&self) -> AdditiveTraceTotals {
        let mut total = self.unit_trace_totals.clone();
        total.merge(self.admission.subtype_trace_totals());
        total.merge(self.unknowns.trace_totals());
        total
    }
}

/// Lightweight `O(1)` rewind checkpoint for rolling back an [`AsmIncrementalEngine`]
/// to an exact prior step (used by wave execution and transaction retry).
#[derive(Clone)]
pub struct AsmRewindCheckpoint {
    snapshot: AsmEngineSnapshot,
}

impl AsmRewindCheckpoint {
    /// Step sequence captured in this checkpoint.
    #[must_use]
    pub const fn step_sequence(&self) -> u64 {
        self.snapshot.step_sequence
    }
}

/// Input bundle for a single step in [`AsmIncrementalEngine::apply_step`] or
/// [`AsmIncrementalEngine::apply_wave`].
pub struct AsmStepInput<'a> {
    /// Slot-level changes from the previous state to this state.
    pub changes: Vec<AsmSlotChange>,
    /// Duplicate bulletin-board slots detected for this state (marks `Ambiguous`).
    pub bulletin_duplicates: Vec<i64>,
    /// Source stream bytes (used for `bytes_in` unknown & withheld validation).
    pub bytes: &'a [u8],
    /// Optional parsed kernel header (`entity_count`, `save_format_major`, `linear`).
    pub header: Option<&'a KernelHeader>,
    /// Stream subtype table.
    pub token_table: &'a SubtypeTable,
    /// Optional shared carrier cache (serial mode only).
    pub shared: Option<&'a StreamCarriers<'a>>,
    /// Source stream name for `BodyNativeKey::source_brep`.
    pub stream: &'a str,
    /// Whether this step invalidated global subtype definitions (`WholeDecodeReason`).
    pub subtype_defs_mutated: bool,
    /// Force a whole `Purpose::Unit` decode with the given reason (optional).
    pub force_whole_decode: Option<WholeDecodeReason>,
}

/// Alias for [`AsmStepInput`] used in wave execution APIs.
pub type WaveStepInput<'a> = AsmStepInput<'a>;

/// Result of one step inside [`WaveExecutionOutput`].
#[derive(Clone)]
pub struct WaveStepResult {
    /// Zero-based index of this step within the wave.
    pub step_index: u32,
    /// Step output (persistent arenas + dirty manifest + trace totals).
    pub output: AsmStepOutput,
    /// `O(1)` rewind checkpoint capturing the exact post-step state.
    pub checkpoint: AsmRewindCheckpoint,
}

/// Output of [`AsmIncrementalEngine::apply_wave`].
#[derive(Clone)]
pub struct WaveExecutionOutput {
    /// Per-step outputs and rewind checkpoints in strict step order `0..M`.
    pub steps: Vec<WaveStepResult>,
    /// `O(1)` rewind checkpoint capturing the pre-wave base state.
    pub wave_base_checkpoint: AsmRewindCheckpoint,
}

/// Errors produced by [`AsmIncrementalEngine`] keeping whole-table admission
/// rejections separate from codec/resource errors.
#[derive(Debug)]
pub enum AsmStepError {
    /// Whole-table Layer A admission rejected the state.
    Admission(SlotAdmissionError),
    /// Codec malformed or resource-limit error.
    Codec(CodecError),
}

impl From<CodecError> for AsmStepError {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

impl From<SlotAdmissionError> for AsmStepError {
    fn from(error: SlotAdmissionError) -> Self {
        Self::Admission(error)
    }
}

impl std::fmt::Display for AsmStepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Admission(err) => write!(f, "ASM slot admission failed: {err:?}"),
            Self::Codec(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for AsmStepError {}

/// Pure `cadmpeg-asm` subphase-ordered incremental B-rep engine.
///
/// Maintains persistent `Arc`-paged `CoW` state across consecutive history states,
/// executes Subphases `0 -> 1 -> 2 -> 3a -> 3b -> 4a -> 4b -> 4c`, and matches
/// baseline `decode_graph_with_workers(..., Purpose::Unit(bytes), ...)` bit-for-bit.
#[derive(Clone)]
pub struct AsmIncrementalEngine {
    state: AsmEngineSnapshot,
}

impl AsmIncrementalEngine {
    /// Create a fresh incremental engine for `format` and optional validated
    /// [`BrepIdScope`]. When `scope` is `None`, IDs are minted unqualified.
    #[must_use]
    pub fn new(format: IdFormat, scope: Option<BrepIdScope>) -> Self {
        Self {
            state: AsmEngineSnapshot {
                format,
                scope,
                initialized: false,
                step_sequence: 0,
                graph: LiveSlotGraph::default(),
                admission: SlotAdmissionTracker::new(),
                unknowns: PassthroughUnknownTracker::new(),
                point_units: SlotPagedMap::new(),
                vertex_units: SlotPagedMap::new(),
                surface_units: SlotPagedMap::new(),
                surface_unit_face_count_applied: SlotPagedMap::new(),
                raw_pcurve_units: SlotPagedMap::new(),
                curve_units: SlotPagedMap::new(),
                saved_edge_units: SlotPagedMap::new(),
                edge_units: SlotPagedMap::new(),
                coedge_units: SlotPagedMap::new(),
                loop_units: SlotPagedMap::new(),
                face_units: SlotPagedMap::new(),
                shell_units: SlotPagedMap::new(),
                region_units: SlotPagedMap::new(),
                body_units: SlotPagedMap::new(),
                body_native_key_slots: SlotPagedMap::new(),
                restated_coedge_slots: SlotPagedMap::new(),
                pcurve_restate_traces: SlotPagedMap::new(),
                host_attr_chains: SlotPagedMap::new(),
                attr_claimants: SlotPagedMap::new(),
                attr_emitted: SlotPagedMap::new(),
                collapsed_edges: SlotPagedSet::new(),
                point_edge_curves: SlotPagedMap::new(),
                shell_withheld_faces: SlotPagedMap::new(),
                withheld_face_shell: SlotPagedMap::new(),
                withheld_end_offsets: SlotPagedMap::new(),
                withheld_ends_ordered: PagedSet::new(),
                body_kind_acc: SlotPagedMap::new(),
                shell_body_contrib: SlotPagedMap::new(),
                face_body_contrib: SlotPagedMap::new(),
                coedge_body_contrib: SlotPagedMap::new(),
                edge_emitted_coedges: SlotPagedMap::new(),
                body_emitted_regions: SlotPagedMap::new(),
                region_emitted_shells: SlotPagedMap::new(),
                shell_emitted_faces: SlotPagedMap::new(),
                face_emitted_loops: SlotPagedMap::new(),
                loop_emitted_coedges: SlotPagedMap::new(),
                arenas: AsmPagedArenas::default(),
                chain_order_body_regions: SlotPagedMap::new(),
                chain_order_shell_faces: SlotPagedMap::new(),
                unit_trace_totals: AdditiveTraceTotals::new(),
                stats: Stats::default(),
            },
        }
    }

    /// Cheap `O(1)` `CoW` snapshot of the engine's current state.
    #[must_use]
    pub fn snapshot(&self) -> AsmEngineSnapshot {
        self.state.clone()
    }

    /// Cheap `O(1)` rewind checkpoint of the engine's current state.
    #[must_use]
    pub fn checkpoint(&self) -> AsmRewindCheckpoint {
        AsmRewindCheckpoint {
            snapshot: self.state.clone(),
        }
    }

    /// Rewind the engine in `O(1)` to a previously captured [`AsmRewindCheckpoint`].
    pub fn rewind(&mut self, checkpoint: &AsmRewindCheckpoint) {
        self.state = checkpoint.snapshot.clone();
    }

    /// Layer A slot admission tracker.
    #[must_use]
    pub const fn admission(&self) -> &SlotAdmissionTracker {
        &self.state.admission
    }

    /// Layer A passthrough & shell unknown tracker.
    #[must_use]
    pub const fn unknowns(&self) -> &PassthroughUnknownTracker {
        &self.state.unknowns
    }

    /// Persistent `Arc`-paged arenas of the engine's current state.
    #[must_use]
    pub const fn arenas(&self) -> &AsmPagedArenas {
        &self.state.arenas
    }

    /// Materialize the current state as a dense [`AsmBrep`].
    #[must_use]
    pub fn to_asm_brep(&self) -> AsmBrep {
        let out = AsmStepOutput {
            arenas: self.state.arenas.clone(),
            dirty_manifest: DirtyEditManifest::default(),
            plan: AsmStepPlan::Incremental {
                dirty_slots: Vec::new(),
            },
            helix_axes_assumed: self.state.stats.helix_axes_assumed,
            stats: self.state.stats.clone(),
            trace_totals: self.state.total_trace_totals(),
            chain_order_body_regions: self.state.chain_order_body_regions.clone(),
            chain_order_shell_faces: self.state.chain_order_shell_faces.clone(),
        };
        out.to_asm_brep()
    }

    /// Apply one step (either incremental subphase closure or whole-table
    /// `Purpose::Unit` refill when triggered).
    ///
    /// Executes resource replay inside [`DecodeContext::try_transaction`]. On
    /// error (`Admission` or `Codec`), both engine state and `ctx` counters are
    /// rolled back cleanly.
    pub fn apply_step(
        &mut self,
        ctx: &DecodeContext<'_>,
        input: &AsmStepInput<'_>,
        workers: usize,
    ) -> Result<AsmStepOutput, AsmStepError> {
        if let Some(limit) = ctx.resource_refusal() {
            return Err(AsmStepError::Codec(CodecError::ResourceLimit(limit)));
        }
        let rollback = self.checkpoint();
        let mut wave_tracker = WaveProvenanceTracker::default();
        let out = match self.execute_single_step(ctx, input, workers, None, &mut wave_tracker) {
            Ok(out) => out,
            Err(err) => {
                self.rewind(&rollback);
                return Err(err);
            }
        };
        if let Err(err) = commit_traces_on_ctx(ctx, std::slice::from_ref(&out.trace_totals)) {
            self.rewind(&rollback);
            return Err(AsmStepError::Codec(err));
        }
        Ok(out)
    }

    /// Execute a multi-step wave (`steps[0..M]`) with explicit [`InputSource`]
    /// dependency forwarding (`WaveBase`, `PriorStepInWave { step, subphase }`,
    /// `ThisStep(subphase)`) and per-step `O(1)` [`AsmRewindCheckpoint`]s.
    ///
    /// When `steps.len() > 1 && workers > 1` and no step carries a serial
    /// `StreamCarriers` cache, Subphase 0 runs once sequentially across `0..M`
    /// to capture `O(1)` persistent `LiveSlotGraph` and `SlotAdmissionTracker`
    /// snapshots, Subphases `1 -> 2 -> 3a -> 3b -> 4a -> 4b -> 4c` execute in
    /// cross-step parallel wave batches across `workers` threads, and all
    /// results fold deterministically in strict step order (`s_0 -> ... -> s_{M-1}`),
    /// matching wave length `1` bit-for-bit. Resource traces commit atomically
    /// via [`DecodeContext::try_transaction`].
    pub fn apply_wave(
        &mut self,
        ctx: &DecodeContext<'_>,
        steps: &[WaveStepInput<'_>],
        workers: usize,
    ) -> Result<WaveExecutionOutput, AsmStepError> {
        if let Some(limit) = ctx.resource_refusal() {
            return Err(AsmStepError::Codec(CodecError::ResourceLimit(limit)));
        }
        let wave_base_checkpoint = self.checkpoint();
        let mut wave_tracker = WaveProvenanceTracker::default();

        let results = if steps.len() > 1
            && workers > 1
            && self.state.initialized
            && steps.iter().all(|s| s.shared.is_none())
        {
            match self.execute_parallel_wave(ctx, steps, workers, &mut wave_tracker) {
                Ok(results) => results,
                Err(err) => {
                    self.rewind(&wave_base_checkpoint);
                    return Err(err);
                }
            }
        } else {
            let mut results = Vec::with_capacity(steps.len());
            for (idx, step_input) in steps.iter().enumerate() {
                let Ok(step_u32) = u32::try_from(idx) else {
                    self.rewind(&wave_base_checkpoint);
                    return Err(AsmStepError::Codec(CodecError::malformed(
                        "ASM wave step index exceeds the u32 range",
                    )));
                };
                match self.execute_single_step(
                    ctx,
                    step_input,
                    workers,
                    Some(step_u32),
                    &mut wave_tracker,
                ) {
                    Ok(output) => {
                        let checkpoint = self.checkpoint();
                        results.push(WaveStepResult {
                            step_index: step_u32,
                            output,
                            checkpoint,
                        });
                    }
                    Err(err) => {
                        self.rewind(&wave_base_checkpoint);
                        return Err(err);
                    }
                }
            }
            results
        };

        let step_traces: Vec<AdditiveTraceTotals> = results
            .iter()
            .map(|r| r.output.trace_totals.clone())
            .collect();
        if let Err(err) = commit_traces_on_ctx(ctx, &step_traces) {
            self.rewind(&wave_base_checkpoint);
            return Err(AsmStepError::Codec(err));
        }

        Ok(WaveExecutionOutput {
            steps: results,
            wave_base_checkpoint,
        })
    }

    /// Run Wave Subphase 0 once sequentially across `0..M`, execute pure
    /// Subphases `1 -> 2 -> 3a+Shells -> 3b(Regions)+4a+4c -> 3b(Bodies)+4b`
    /// in cross-step parallel batches over `workers` threads, then fold every
    /// step strictly in `0..M` order with zero duplicate Subphase-0 work.
    fn execute_parallel_wave(
        &mut self,
        ctx: &DecodeContext<'_>,
        steps: &[WaveStepInput<'_>],
        workers: usize,
        wave_tracker: &mut WaveProvenanceTracker,
    ) -> Result<Vec<WaveStepResult>, AsmStepError> {
        let step_count = steps.len();
        let minter = ScopeMinter::new(self.state.format, self.state.scope.as_ref());
        let checkpoint = ctx.checkpoint();

        // -------------------------------------------------------------------
        // Wave Subphase 0 (Sequential ONCE across `0..M` — zero duplication!)
        // -------------------------------------------------------------------
        let mut plans = self.plan_wave_subphase0(ctx, steps)?;

        // -------------------------------------------------------------------
        // Wave Subphase 1 (Parallel across `0..M`: Point, Vertex, Surface, RawPcurve)
        // -------------------------------------------------------------------
        let mut s1_out =
            self.run_wave_subphase1(&mut plans, steps, workers, &checkpoint, &minter)?;

        // -------------------------------------------------------------------
        // Wave Subphase 2 (Parallel across `0..M`: Curve, SavedEdge)
        // -------------------------------------------------------------------
        let s2_out =
            self.run_wave_subphase2(&mut plans, steps, &s1_out, workers, &checkpoint, &minter)?;

        // -------------------------------------------------------------------
        // Wave Subphase 3a + Shells (Parallel across `0..M`)
        // -------------------------------------------------------------------
        let s3a_out = self.run_wave_subphase3a_and_shells(
            &plans,
            steps,
            &mut s1_out,
            &s2_out,
            (workers, &checkpoint, &minter),
        )?;

        // -------------------------------------------------------------------
        // Wave Subphase 3b(Regions) + 4a(PcurveRestate) + 4c(PostEdge) (Parallel)
        // -------------------------------------------------------------------
        let mid_inputs = WaveMidInputs {
            plans: &plans,
            dirty_regions: &s3a_out.dirty_regions,
            dirty_restate: &s3a_out.dirty_restate,
            dirty_post_edges: &s3a_out.dirty_post_edges,
            snap_points: &s1_out.snap_points,
            snap_vertices: &s1_out.snap_vertices,
            snap_surfaces: &s1_out.snap_surfaces,
            snap_pcurves: &s1_out.snap_pcurves,
            snap_curves: &s2_out.snap_curves,
            snap_edges: &s3a_out.snap_edges,
            snap_coedges: &s3a_out.snap_coedges,
            snap_loops: &s3a_out.snap_loops,
            snap_faces: &s3a_out.snap_faces,
            snap_shells: &s3a_out.snap_shells,
        };
        let mid_out =
            Self::run_wave_regions_restate_post_edges(&mid_inputs, workers, &checkpoint, &minter)?;

        // -------------------------------------------------------------------
        // Wave Subphase 3b(Bodies) + 4b(Attributes) (Parallel across `0..M`)
        // -------------------------------------------------------------------
        let late_out = self.run_wave_bodies_and_attrs(
            &plans,
            steps,
            &mid_out.dirty_bodies,
            workers,
            &checkpoint,
            &minter,
        )?;

        // -------------------------------------------------------------------
        // Strict Sequential Fold `0..M` (bit-identical to `apply_step`!)
        // -------------------------------------------------------------------
        let mut results = Vec::with_capacity(step_count);
        let mut s1_iter = s1_out.batches.into_iter();
        let mut s2_iter = s2_out.batches.into_iter();
        let mut s3a_iter = s3a_out.batches.into_iter();
        let mut s3b_reg_iter = mid_out.regions.into_iter();
        let mut s3b_body_iter = late_out.bodies.into_iter();
        let mut s4a_iter = mid_out.restate.into_iter();
        let mut s4b_iter = late_out.s4b_batches.into_iter();
        let mut s4c_iter = mid_out.post_edges.into_iter();
        let mut dirty_restate_iter = s3a_out.dirty_restate.into_iter();
        let mut dirty_post_iter = s3a_out.dirty_post_edges.into_iter();

        for (idx, (step_input, plan0)) in steps.iter().zip(plans).enumerate() {
            let Ok(step_u32) = u32::try_from(idx) else {
                return Err(AsmStepError::Codec(CodecError::malformed(
                    "ASM wave step index exceeds the u32 range",
                )));
            };
            let pre = PrecomputedWaveStep {
                plan0,
                s1: s1_iter.next().unwrap_or_default(),
                s2: s2_iter.next().unwrap_or_default(),
                s3a: s3a_iter.next().unwrap_or_default(),
                s3b_regions: s3b_reg_iter.next().unwrap_or_default(),
                s3b_bodies: s3b_body_iter.next().unwrap_or_default(),
                dirty_restate_pcurves: dirty_restate_iter.next().unwrap_or_default(),
                s4a_restate: s4a_iter.next().unwrap_or_default(),
                s4b: s4b_iter.next().unwrap_or_default(),
                dirty_post_edges: dirty_post_iter.next().unwrap_or_default(),
                s4c_post_edges: s4c_iter.next().unwrap_or_default(),
            };
            let output = self.fold_precomputed_wave_step(
                step_input,
                step_u32,
                wave_tracker,
                &checkpoint,
                &minter,
                pre,
            )?;
            let checkpoint_after = self.checkpoint();
            results.push(WaveStepResult {
                step_index: step_u32,
                output,
                checkpoint: checkpoint_after,
            });
        }

        Ok(results)
    }

    fn plan_wave_subphase0(
        &self,
        ctx: &DecodeContext<'_>,
        steps: &[WaveStepInput<'_>],
    ) -> Result<Vec<PlannedStep0>, AsmStepError> {
        let mut plan_graph = self.state.graph.clone();
        let mut plan_admission = self.state.admission.clone();
        let mut plans = Vec::with_capacity(steps.len());

        for step_input in steps {
            for &dup in &step_input.bulletin_duplicates {
                plan_admission.mark_ambiguous(dup);
            }
            {
                let mut local_reach = ReferenceReach::new(step_input.token_table);
                plan_admission.apply_record_changes_with_reach(
                    &step_input.changes,
                    step_input.token_table,
                    &mut local_reach,
                );
            }
            plan_admission.validate()?;
            {
                let probe_arena = DecodeArena::new();
                let probe_ctx = ctx.checkpoint().resume(&probe_arena);
                plan_admission.admit_subtypes_on(&probe_ctx)?;
            }

            let mut seen_slots = FastSet::default();
            let mut aliased = false;
            let mut dirty_unknown_slots = FastSet::default();
            for ch in &step_input.changes {
                let slot = ch.slot();
                dirty_unknown_slots.insert(slot);
                if !seen_slots.insert(slot) {
                    aliased = true;
                }
            }
            let saved_entity_limit = step_input
                .header
                .and_then(|h| h.entity_count)
                .and_then(|c| i64::try_from(c).ok());
            let save_format_major = step_input.header.and_then(KernelHeader::save_format_major);
            let resabs = step_input.header.and_then(KernelHeader::linear_tolerance);

            let mut delta = plan_graph.apply_subphase0(&step_input.changes, saved_entity_limit);
            let whole_reason = if let Some(forced) = step_input.force_whole_decode {
                Some(forced)
            } else if step_input.subtype_defs_mutated {
                Some(WholeDecodeReason::DeltaMutatesGlobalSubtypeDefs)
            } else if aliased {
                Some(WholeDecodeReason::DeltaTouchesAliasedSlot)
            } else {
                None
            };
            let plan = match whole_reason {
                Some(reason) => {
                    expand_delta_to_whole_on_graph(
                        &plan_graph,
                        &mut delta,
                        &mut dirty_unknown_slots,
                    );
                    AsmStepPlan::DecodeWhole(reason)
                }
                None => AsmStepPlan::Incremental {
                    dirty_slots: delta.changed_slots.clone(),
                },
            };
            plans.push(PlannedStep0 {
                graph: plan_graph.clone(),
                admission: plan_admission.clone(),
                delta,
                plan,
                dirty_unknown_slots,
                save_format_major,
                resabs,
            });
        }
        Ok(plans)
    }

    fn run_wave_subphase1(
        &self,
        plans: &mut [PlannedStep0],
        steps: &[WaveStepInput<'_>],
        workers: usize,
        checkpoint: &DecodeCheckpoint,
        minter: &ScopeMinter,
    ) -> Result<WaveS1Output, CodecError> {
        enum S1Job {
            Point(usize, i64),
            Vertex(usize, i64),
            Surface(usize, i64),
            RawPcurve(usize, i64),
        }
        enum S1Out {
            Point(usize, i64, Arc<PointUnitResult>),
            Vertex(usize, i64, Arc<VertexUnitResult>),
            Surface(usize, i64, Option<Arc<SurfaceUnitResult>>),
            RawPcurve(usize, i64, Option<Arc<RawPcurveUnitResult>>),
        }

        let step_count = plans.len();
        let mut jobs = Vec::<S1Job>::new();
        for (k, plan0) in plans.iter().enumerate() {
            for &s in &plan0.delta.dirty_points {
                jobs.push(S1Job::Point(k, s));
            }
            for &s in &plan0.delta.dirty_vertices {
                jobs.push(S1Job::Vertex(k, s));
            }
            for &s in &plan0.delta.dirty_surfaces {
                jobs.push(S1Job::Surface(k, s));
            }
            for &s in &plan0.delta.dirty_pcurves {
                jobs.push(S1Job::RawPcurve(k, s));
            }
        }

        let tables: Vec<&SubtypeTable> = steps.iter().map(|s| s.token_table).collect();
        let outs = parallel_map(&jobs, workers, checkpoint, |lctx, job| match *job {
            S1Job::Point(k, s) => Ok(S1Out::Point(
                k,
                s,
                Arc::new(compute_point_unit(&plans[k].graph, s, minter)?),
            )),
            S1Job::Vertex(k, s) => Ok(S1Out::Vertex(
                k,
                s,
                Arc::new(compute_vertex_unit(&plans[k].graph, s, minter)?),
            )),
            S1Job::Surface(k, s) => {
                let g = &plans[k].graph;
                let res = if g.face_surface_counts.get(s).copied().unwrap_or(0) > 0 {
                    Some(Arc::new(compute_surface_unit(
                        lctx, g, s, tables[k], None, minter,
                    )?))
                } else {
                    None
                };
                Ok(S1Out::Surface(k, s, res))
            }
            S1Job::RawPcurve(k, s) => {
                let g = &plans[k].graph;
                let res = if g.has_reach(s, R_PCURVE_ENCOUNTERED) {
                    Some(Arc::new(compute_raw_pcurve_unit(
                        lctx, g, s, tables[k], None, minter,
                    )?))
                } else {
                    None
                };
                Ok(S1Out::RawPcurve(k, s, res))
            }
        })?;

        let mut batches: Vec<WaveS1Batch> =
            (0..step_count).map(|_| WaveS1Batch::default()).collect();
        for out in outs {
            match out {
                S1Out::Point(k, s, r) => batches[k].points.push((s, r)),
                S1Out::Vertex(k, s, r) => batches[k].vertices.push((s, r)),
                S1Out::Surface(k, s, r) => batches[k].surfaces.push((s, r)),
                S1Out::RawPcurve(k, s, r) => batches[k].pcurves.push((s, r)),
            }
        }

        let mut run_points = self.state.point_units.clone();
        let mut run_vertices = self.state.vertex_units.clone();
        let mut run_surfaces = self.state.surface_units.clone();
        let mut run_pcurves = self.state.raw_pcurve_units.clone();
        let mut snap_points = Vec::with_capacity(step_count);
        let mut snap_vertices = Vec::with_capacity(step_count);
        let mut snap_surfaces = Vec::with_capacity(step_count);
        let mut snap_pcurves = Vec::with_capacity(step_count);
        let mut dirty_restate = Vec::with_capacity(step_count);

        for (plan0, batch) in plans.iter_mut().zip(&batches) {
            for (slot, res) in &batch.points {
                if res.emitted.is_some() {
                    run_points.insert(*slot, Arc::clone(res));
                } else {
                    run_points.remove(*slot);
                }
            }
            for (slot, res) in &batch.vertices {
                if res.emitted.is_some() {
                    run_vertices.insert(*slot, Arc::clone(res));
                } else {
                    run_vertices.remove(*slot);
                }
            }
            let mut faces_added = false;
            for (slot, res_opt) in &batch.surfaces {
                if let Some(res) = res_opt {
                    run_surfaces.insert(*slot, Arc::clone(res));
                } else {
                    run_surfaces.remove(*slot);
                }
                if let Some(faces) = plan0.graph.surface_faces.get(*slot) {
                    for f in faces.iter() {
                        plan0.delta.dirty_faces.push(f);
                        faces_added = true;
                    }
                }
            }
            if faces_added {
                sort_dedup(&mut plan0.delta.dirty_faces);
            }
            let mut restate_set = FastSet::default();
            let mut coedges_added = false;
            let mut curves_added = false;
            for (slot, res_opt) in &batch.pcurves {
                let old_decoded = run_pcurves.get(*slot).is_some_and(|u| u.pcurve_decoded);
                let new_decoded = res_opt.as_ref().is_some_and(|r| r.pcurve_decoded);
                if let Some(res) = res_opt {
                    run_pcurves.insert(*slot, Arc::clone(res));
                } else {
                    run_pcurves.remove(*slot);
                }
                if old_decoded != new_decoded || new_decoded {
                    if let Some(coedges) = plan0.graph.pcurve_coedges_rev.get(*slot) {
                        for ce in coedges.iter() {
                            plan0.delta.dirty_coedges.push(ce);
                            coedges_added = true;
                            if let Some(e) = plan0.graph.ref_at_slot(ce, 6) {
                                if let Some(cv) = plan0.graph.ref_at_slot(e, 8) {
                                    plan0.delta.dirty_curves.push(cv);
                                    curves_added = true;
                                }
                            }
                        }
                    }
                }
                restate_set.insert(*slot);
            }
            if coedges_added {
                sort_dedup(&mut plan0.delta.dirty_coedges);
            }
            if curves_added {
                sort_dedup(&mut plan0.delta.dirty_curves);
            }
            snap_points.push(run_points.clone());
            snap_vertices.push(run_vertices.clone());
            snap_surfaces.push(run_surfaces.clone());
            snap_pcurves.push(run_pcurves.clone());
            dirty_restate.push(restate_set);
        }

        Ok(WaveS1Output {
            batches,
            snap_points,
            snap_vertices,
            snap_surfaces,
            snap_pcurves,
            dirty_restate,
        })
    }

    fn run_wave_subphase2(
        &self,
        plans: &mut [PlannedStep0],
        steps: &[WaveStepInput<'_>],
        s1_out: &WaveS1Output,
        workers: usize,
        checkpoint: &DecodeCheckpoint,
        minter: &ScopeMinter,
    ) -> Result<WaveS2Output, CodecError> {
        enum S2Job {
            Curve(usize, i64),
            SavedEdge(usize, i64),
        }
        enum S2Out {
            Curve(usize, i64, Arc<CurveUnitResult>),
            SavedEdge(usize, i64, Arc<SavedEdgeUnitResult>),
        }

        let snap_surfaces = &s1_out.snap_surfaces;
        let snap_pcurves = &s1_out.snap_pcurves;
        let step_count = plans.len();
        let mut jobs = Vec::<S2Job>::new();
        for (k, plan0) in plans.iter().enumerate() {
            for &cv in &plan0.delta.dirty_curves {
                jobs.push(S2Job::Curve(k, cv));
            }
            for &e in &plan0.delta.dirty_saved_edges {
                jobs.push(S2Job::SavedEdge(k, e));
            }
        }

        let tables: Vec<&SubtypeTable> = steps.iter().map(|s| s.token_table).collect();
        let outs = parallel_map(&jobs, workers, checkpoint, |lctx, job| match *job {
            S2Job::Curve(k, cv) => {
                let surface_units = &snap_surfaces[k];
                let pcurve_units = &snap_pcurves[k];
                Ok(S2Out::Curve(
                    k,
                    cv,
                    Arc::new(compute_curve_unit(
                        lctx,
                        &plans[k].graph,
                        cv,
                        (tables[k], None, minter),
                        |si| surface_units.get(si).and_then(|u| u.raw_geometry.as_ref()),
                        |pi| pcurve_units.get(pi).and_then(|u| u.raw_nurbs.as_ref()),
                    )?),
                ))
            }
            S2Job::SavedEdge(k, e) => Ok(S2Out::SavedEdge(
                k,
                e,
                Arc::new(compute_saved_edge_unit(&plans[k].graph, e, minter)?),
            )),
        })?;

        let mut batches: Vec<WaveS2Batch> =
            (0..step_count).map(|_| WaveS2Batch::default()).collect();
        for out in outs {
            match out {
                S2Out::Curve(k, cv, r) => batches[k].curves.push((cv, r)),
                S2Out::SavedEdge(k, e, r) => batches[k].saved_edges.push((e, r)),
            }
        }

        let mut run_curves = self.state.curve_units.clone();
        let mut snap_curves = Vec::with_capacity(step_count);
        for (plan0, batch) in plans.iter_mut().zip(&batches) {
            let mut edges_added = false;
            for (cv_slot, res) in &batch.curves {
                if res.curve_decoded || res.sticky_undecoded {
                    run_curves.insert(*cv_slot, Arc::clone(res));
                } else {
                    run_curves.remove(*cv_slot);
                }
                if let Some(edges) = plan0.graph.curve_edges_rev.get(*cv_slot) {
                    for e in edges.iter() {
                        plan0.delta.dirty_edges.push(e);
                        edges_added = true;
                        plan0
                            .delta
                            .dirty_coedges
                            .extend(plan0.graph.curve_dependent_coedges(e));
                    }
                }
            }
            if edges_added {
                sort_dedup(&mut plan0.delta.dirty_edges);
                sort_dedup(&mut plan0.delta.dirty_coedges);
            }
            snap_curves.push(run_curves.clone());
        }

        Ok(WaveS2Output {
            batches,
            snap_curves,
        })
    }

    fn run_wave_subphase3a_and_shells(
        &self,
        plans: &[PlannedStep0],
        steps: &[WaveStepInput<'_>],
        s1_out: &mut WaveS1Output,
        s2_out: &WaveS2Output,
        exec: (usize, &DecodeCheckpoint, &ScopeMinter),
    ) -> Result<WaveS3aOutput, CodecError> {
        enum S3aJob {
            Edge(usize, i64),
            Coedge(usize, i64),
            Loop(usize, i64),
            Face(usize, i64),
            Shell(usize, i64),
        }
        enum S3aOut {
            Edge(usize, i64, Arc<EdgeUnitResult>),
            Coedge(usize, i64, Arc<CoedgeUnitResult>),
            Loop(usize, i64, Arc<LoopUnitResult>),
            Face(usize, i64, Arc<FaceUnitResult>),
            Shell(usize, i64, Arc<ShellUnitOutcome>),
        }

        let (workers, checkpoint, minter) = exec;
        let snap_surfaces = &s1_out.snap_surfaces;
        let snap_pcurves = &s1_out.snap_pcurves;
        let snap_curves = &s2_out.snap_curves;
        let dirty_restate = &mut s1_out.dirty_restate;
        let step_count = plans.len();
        let mut jobs = Vec::<S3aJob>::new();
        for (k, plan0) in plans.iter().enumerate() {
            for &e in &plan0.delta.dirty_edges {
                jobs.push(S3aJob::Edge(k, e));
            }
            for &ce in &plan0.delta.dirty_coedges {
                jobs.push(S3aJob::Coedge(k, ce));
            }
            for &lp in &plan0.delta.dirty_loops {
                jobs.push(S3aJob::Loop(k, lp));
            }
            for &f in &plan0.delta.dirty_faces {
                jobs.push(S3aJob::Face(k, f));
            }
            for &sh in &plan0.delta.dirty_shells {
                jobs.push(S3aJob::Shell(k, sh));
            }
        }

        let tables: Vec<&SubtypeTable> = steps.iter().map(|s| s.token_table).collect();
        let outs = parallel_map(&jobs, workers, checkpoint, |lctx, job| match *job {
            S3aJob::Edge(k, e) => {
                let g = &plans[k].graph;
                let cv_unit = g
                    .ref_at_slot(e, 8)
                    .and_then(|cv| snap_curves[k].get(cv).map(Arc::as_ref));
                Ok(S3aOut::Edge(
                    k,
                    e,
                    Arc::new(compute_edge_unit(g, e, cv_unit, minter)?),
                ))
            }
            S3aJob::Coedge(k, ce) => {
                let g = &plans[k].graph;
                let pc_unit = g
                    .record(ce)
                    .and_then(coedge_pcurve_ref)
                    .and_then(|pc| snap_pcurves[k].get(pc).map(Arc::as_ref));
                Ok(S3aOut::Coedge(
                    k,
                    ce,
                    Arc::new(compute_coedge_unit(
                        lctx,
                        g,
                        ce,
                        pc_unit,
                        tables[k],
                        plans[k].save_format_major,
                        minter,
                    )?),
                ))
            }
            S3aJob::Loop(k, lp) => Ok(S3aOut::Loop(
                k,
                lp,
                Arc::new(compute_loop_unit(&plans[k].graph, lp, minter)),
            )),
            S3aJob::Face(k, f) => {
                let g = &plans[k].graph;
                let su = g
                    .ref_at_slot(f, 7)
                    .and_then(|s| snap_surfaces[k].get(s).map(Arc::as_ref));
                Ok(S3aOut::Face(
                    k,
                    f,
                    Arc::new(compute_face_unit(lctx, g, f, su, minter)?),
                ))
            }
            S3aJob::Shell(k, sh) => Ok(S3aOut::Shell(
                k,
                sh,
                Arc::new(compute_shell_unit(&plans[k].graph, sh, minter)),
            )),
        })?;

        let mut batches: Vec<WaveS3aBatch> =
            (0..step_count).map(|_| WaveS3aBatch::default()).collect();
        for out in outs {
            match out {
                S3aOut::Edge(k, e, r) => batches[k].edges.push((e, r)),
                S3aOut::Coedge(k, ce, r) => batches[k].coedges.push((ce, r)),
                S3aOut::Loop(k, lp, r) => batches[k].loops.push((lp, r)),
                S3aOut::Face(k, f, r) => batches[k].faces.push((f, r)),
                S3aOut::Shell(k, sh, r) => batches[k].shells.push((sh, r)),
            }
        }

        let mut run_edges = self.state.edge_units.clone();
        let mut run_coedges = self.state.coedge_units.clone();
        let mut run_loops = self.state.loop_units.clone();
        let mut run_faces = self.state.face_units.clone();
        let mut run_shells = self.state.shell_units.clone();
        let mut snap_edges = Vec::with_capacity(step_count);
        let mut snap_coedges = Vec::with_capacity(step_count);
        let mut snap_loops = Vec::with_capacity(step_count);
        let mut snap_faces = Vec::with_capacity(step_count);
        let mut snap_shells = Vec::with_capacity(step_count);
        let mut dirty_regions_all = Vec::with_capacity(step_count);
        let mut dirty_restate_all = Vec::with_capacity(step_count);
        let mut dirty_post_edges_all = Vec::with_capacity(step_count);

        for k in 0..step_count {
            let plan0 = &plans[k];
            let batch = &batches[k];
            let restate = std::mem::take(&mut dirty_restate[k]);
            let mut restate = restate;
            let mut post_edges = FastSet::default();

            // Edges first (reads pre-step-k `run_coedges`, matching `execute_single_step`).
            for (e_slot, res) in &batch.edges {
                if res.raw_edge.is_some() || res.dangling_curve_stat || res.tedge_tol_unresolved {
                    run_edges.insert(*e_slot, Arc::clone(res));
                } else {
                    run_edges.remove(*e_slot);
                }
                post_edges.insert(*e_slot);
                if let Some(coedges) = plan0.graph.edge_coedges_rev.get(*e_slot) {
                    for ce in coedges.iter() {
                        if let Some(cu) = run_coedges.get(ce) {
                            if let Some(pc) = cu.pcurve_slot {
                                restate.insert(pc);
                            }
                        }
                    }
                }
            }
            // Coedges second.
            for (ce_slot, res) in &batch.coedges {
                if let Some(old) = run_coedges.remove(*ce_slot) {
                    if let Some(old_pc) = old.pcurve_slot {
                        restate.insert(old_pc);
                    }
                }
                if let Some(pc) = res.pcurve_slot {
                    restate.insert(pc);
                }
                if res.raw_coedge.is_some() {
                    run_coedges.insert(*ce_slot, Arc::clone(res));
                }
            }
            // Loops third (reads post-coedge `run_coedges`).
            for (lp_slot, res) in &batch.loops {
                if res.emitted.is_some() {
                    run_loops.insert(*lp_slot, Arc::clone(res));
                } else {
                    run_loops.remove(*lp_slot);
                }
                if let Some(coedges) = plan0.graph.loop_coedges_rev.get(*lp_slot) {
                    for ce in coedges.iter() {
                        if let Some(cu) = run_coedges.get(ce) {
                            if let Some(pc) = cu.pcurve_slot {
                                restate.insert(pc);
                            }
                        }
                    }
                }
            }
            // Faces fourth.
            for (f_slot, res) in &batch.faces {
                if res.emitted.is_some() {
                    run_faces.insert(*f_slot, Arc::clone(res));
                } else {
                    run_faces.remove(*f_slot);
                }
                if let Some(walk) = plan0.graph.face_walks.get(*f_slot) {
                    for &(pc, _) in walk.pcurve_uses.iter() {
                        restate.insert(pc);
                    }
                }
            }
            // Point/vertex reverse deps for Subphase 4a & 4c.
            for &pt in &plan0.delta.dirty_points {
                if let Some(verts) = plan0.graph.point_vertices_rev.get(pt) {
                    for v in verts.iter() {
                        if let Some(edges) = plan0.graph.vertex_edges_rev.get(v) {
                            for e in edges.iter() {
                                post_edges.insert(e);
                                if let Some(coedges) = plan0.graph.edge_coedges_rev.get(e) {
                                    for ce in coedges.iter() {
                                        if let Some(cu) = run_coedges.get(ce) {
                                            if let Some(pc) = cu.pcurve_slot {
                                                restate.insert(pc);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            for &v in &plan0.delta.dirty_vertices {
                if let Some(edges) = plan0.graph.vertex_edges_rev.get(v) {
                    for e in edges.iter() {
                        post_edges.insert(e);
                        if let Some(coedges) = plan0.graph.edge_coedges_rev.get(e) {
                            for ce in coedges.iter() {
                                if let Some(cu) = run_coedges.get(ce) {
                                    if let Some(pc) = cu.pcurve_slot {
                                        restate.insert(pc);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Shells -> dirty_regions propagation.
            let mut dirty_regions: FastSet<i64> =
                plan0.delta.dirty_regions.iter().copied().collect();
            for (shell_slot, outcome) in &batch.shells {
                if let Some(old) = run_shells.remove(*shell_slot) {
                    if let ShellUnitOutcome::Emitted { region_slot, .. } = *old {
                        dirty_regions.insert(region_slot);
                    }
                }
                match outcome.as_ref() {
                    ShellUnitOutcome::Emitted { region_slot, .. } => {
                        dirty_regions.insert(*region_slot);
                        run_shells.insert(*shell_slot, Arc::clone(outcome));
                    }
                    ShellUnitOutcome::RetainedUnknown => {
                        run_shells.insert(*shell_slot, Arc::clone(outcome));
                        if let Some(reg) = plan0.graph.ref_at_slot(*shell_slot, 7) {
                            dirty_regions.insert(reg);
                        }
                    }
                    ShellUnitOutcome::Absent => {}
                }
            }

            snap_edges.push(run_edges.clone());
            snap_coedges.push(run_coedges.clone());
            snap_loops.push(run_loops.clone());
            snap_faces.push(run_faces.clone());
            snap_shells.push(run_shells.clone());
            dirty_regions_all.push(into_sorted_vec(dirty_regions));
            dirty_restate_all.push(into_sorted_vec(restate));
            dirty_post_edges_all.push(into_sorted_vec(post_edges));
        }

        Ok(WaveS3aOutput {
            batches,
            snap_edges,
            snap_coedges,
            snap_loops,
            snap_faces,
            snap_shells,
            dirty_regions: dirty_regions_all,
            dirty_restate: dirty_restate_all,
            dirty_post_edges: dirty_post_edges_all,
        })
    }

    fn run_wave_regions_restate_post_edges(
        inputs: &WaveMidInputs<'_>,
        workers: usize,
        checkpoint: &DecodeCheckpoint,
        minter: &ScopeMinter,
    ) -> Result<WaveMidOutput, CodecError> {
        enum WaveMidJob {
            Region(usize, i64),
            Restate(usize, i64),
            PostEdge(usize, i64),
        }
        enum WaveMidOut {
            Region(usize, i64, Arc<RegionUnitResult>),
            Restate(usize, Option<(i64, OrderKey, PcurveRestateOutput)>),
            PostEdge(usize, PostEdgeRow),
        }

        let WaveMidInputs {
            plans,
            dirty_regions,
            dirty_restate,
            dirty_post_edges,
            snap_points,
            snap_vertices,
            snap_surfaces,
            snap_pcurves,
            snap_curves,
            snap_edges,
            snap_coedges,
            snap_loops,
            snap_faces,
            snap_shells,
        } = *inputs;
        let step_count = plans.len();
        let mut jobs = Vec::<WaveMidJob>::new();
        for k in 0..step_count {
            for &r in &dirty_regions[k] {
                jobs.push(WaveMidJob::Region(k, r));
            }
            for &pc in &dirty_restate[k] {
                jobs.push(WaveMidJob::Restate(k, pc));
            }
            for &e in &dirty_post_edges[k] {
                jobs.push(WaveMidJob::PostEdge(k, e));
            }
        }

        let outs = parallel_map(&jobs, workers, checkpoint, |lctx, job| match *job {
            WaveMidJob::Region(k, r) => {
                let shell_units = &snap_shells[k];
                let res = compute_region_unit(
                    &plans[k].graph,
                    r,
                    |s| {
                        matches!(
                            shell_units.get(s).map(Arc::as_ref),
                            Some(ShellUnitOutcome::Emitted { .. })
                        )
                    },
                    minter,
                );
                Ok(WaveMidOut::Region(k, r, Arc::new(res)))
            }
            WaveMidJob::Restate(k, pc_slot) => {
                let Some(raw_pc_unit) = snap_pcurves[k].get(pc_slot) else {
                    return Ok(WaveMidOut::Restate(k, None));
                };
                let Some((pc_order_key, raw_pcurve)) = &raw_pc_unit.raw_pcurve else {
                    return Ok(WaveMidOut::Restate(k, None));
                };
                let graph = &plans[k].graph;
                let coedge_units = &snap_coedges[k];
                let mut ref_coedges: Vec<(i64, &CoedgeUnitResult)> = Vec::new();
                if let Some(ce_set) = graph.pcurve_coedges_rev.get(pc_slot) {
                    for ce_slot in ce_set.iter() {
                        if let Some(cu) = coedge_units.get(ce_slot) {
                            if cu.raw_coedge.is_some() {
                                ref_coedges.push((ce_slot, cu.as_ref()));
                            }
                        }
                    }
                }
                let lookups = RestateUnitLookups {
                    loops: &snap_loops[k],
                    faces: &snap_faces[k],
                    surfaces: &snap_surfaces[k],
                    edges: &snap_edges[k],
                    vertices: &snap_vertices[k],
                    points: &snap_points[k],
                };
                let restate = compute_pcurve_restate(
                    lctx,
                    raw_pcurve,
                    &ref_coedges,
                    plans[k].resabs,
                    &lookups,
                )?;
                Ok(WaveMidOut::Restate(
                    k,
                    Some((pc_slot, *pc_order_key, restate)),
                ))
            }
            WaveMidJob::PostEdge(k, e_slot) => {
                let row = compute_post_edge_row(
                    &plans[k].graph,
                    &snap_edges[k],
                    &snap_vertices[k],
                    &snap_points[k],
                    &snap_curves[k],
                    e_slot,
                    minter,
                )?;
                Ok(WaveMidOut::PostEdge(k, row))
            }
        })?;

        let mut regions_all: Vec<Vec<(i64, Arc<RegionUnitResult>)>> =
            (0..step_count).map(|_| Vec::new()).collect();
        let mut restate_all: Vec<Vec<(i64, OrderKey, PcurveRestateOutput)>> =
            (0..step_count).map(|_| Vec::new()).collect();
        let mut post_edges_all: Vec<Vec<PostEdgeRow>> =
            (0..step_count).map(|_| Vec::new()).collect();
        for out in outs {
            match out {
                WaveMidOut::Region(k, r, res) => regions_all[k].push((r, res)),
                WaveMidOut::Restate(k, Some(row)) => restate_all[k].push(row),
                WaveMidOut::Restate(_, None) => {}
                WaveMidOut::PostEdge(k, row) => post_edges_all[k].push(row),
            }
        }

        let mut dirty_bodies_all = Vec::with_capacity(step_count);
        for k in 0..step_count {
            let mut dirty_bodies: FastSet<i64> =
                plans[k].delta.dirty_bodies.iter().copied().collect();
            for (_, res) in &regions_all[k] {
                if res.emitted.is_some() {
                    if let Some(body) = res.owner_body {
                        dirty_bodies.insert(body);
                    }
                }
            }
            dirty_bodies_all.push(into_sorted_vec(dirty_bodies));
        }

        Ok(WaveMidOutput {
            regions: regions_all,
            dirty_bodies: dirty_bodies_all,
            restate: restate_all,
            post_edges: post_edges_all,
        })
    }

    fn run_wave_bodies_and_attrs(
        &self,
        plans: &[PlannedStep0],
        steps: &[WaveStepInput<'_>],
        dirty_bodies: &[Vec<i64>],
        workers: usize,
        checkpoint: &DecodeCheckpoint,
        minter: &ScopeMinter,
    ) -> Result<WaveLateOutput, CodecError> {
        enum WaveLateJob {
            Body(usize, i64),
            Attr(usize, i64, OrderKey, i64, AttributeTarget),
        }
        enum WaveLateOut {
            Body(usize, i64, Arc<BodyUnitResult>),
            Attr(usize, Option<(i64, OrderKey, i64, Arc<SourceAttribute>)>),
        }

        let step_count = plans.len();
        let mut run_host_chains = self.state.host_attr_chains.clone();
        let mut run_claimants = self.state.attr_claimants.clone();
        let mut s4b_batches = Vec::with_capacity(step_count);
        let mut jobs = Vec::<WaveLateJob>::new();

        for k in 0..step_count {
            for &b in &dirty_bodies[k] {
                jobs.push(WaveLateJob::Body(k, b));
            }
            let graph = &plans[k].graph;
            let delta = &plans[k].delta;

            let mut dirty_hosts = FastSet::default();
            for &f in &delta.dirty_faces {
                dirty_hosts.insert(f);
            }
            for &e in &delta.dirty_edges {
                dirty_hosts.insert(e);
            }
            let mut dirty_attrs = FastSet::default();
            for &a in &delta.dirty_attribs {
                if graph.kind(a).is_some_and(|kind| {
                    matches!(
                        kind,
                        RecordKind::Face | RecordKind::Edge | RecordKind::TEdge
                    )
                }) || run_host_chains.contains_key(a)
                {
                    dirty_hosts.insert(a);
                } else {
                    dirty_attrs.insert(a);
                }
            }
            let seed_attrs: Vec<i64> = dirty_attrs.iter().copied().collect();
            for attr in seed_attrs {
                if let Some(claimants) = run_claimants.get(attr) {
                    for (host, _) in claimants.iter() {
                        dirty_hosts.insert(host);
                    }
                }
            }

            let dirty_hosts_vec = into_sorted_vec(dirty_hosts);
            for &host_slot in &dirty_hosts_vec {
                if let Some(old_chain) = run_host_chains.remove(host_slot) {
                    for (ord, &attr_slot) in old_chain.iter().enumerate() {
                        let ord_u32 = u32::try_from(ord).map_err(|_| {
                            CodecError::malformed(
                                "ASM attribute chain ordinal exceeds the u32 range",
                            )
                        })?;
                        Self::remove_from_pair_set(
                            &mut run_claimants,
                            attr_slot,
                            (host_slot, ord_u32),
                        );
                        dirty_attrs.insert(attr_slot);
                    }
                }
                if is_attr_host_eligible_on(graph, host_slot) {
                    if let Some(first_attr) = graph.ref_at_slot(host_slot, 0) {
                        let chain: Vec<i64> = attribute_chain(first_attr, |idx| graph.record(idx))
                            .map(|(idx, _)| idx)
                            .collect();
                        for (ord, &attr_slot) in chain.iter().enumerate() {
                            let ord_u32 = u32::try_from(ord).map_err(|_| {
                                CodecError::malformed(
                                    "ASM attribute chain ordinal exceeds the u32 range",
                                )
                            })?;
                            Self::insert_into_pair_set(
                                &mut run_claimants,
                                attr_slot,
                                (host_slot, ord_u32),
                            );
                            dirty_attrs.insert(attr_slot);
                        }
                        if !chain.is_empty() {
                            run_host_chains.insert(host_slot, Arc::from(chain));
                        }
                    }
                }
            }

            let mut stack: Vec<i64> = dirty_attrs
                .iter()
                .copied()
                .chain(delta.dirty_faces.iter().copied())
                .chain(delta.dirty_edges.iter().copied())
                .collect();
            let mut seen = FastSet::default();
            while let Some(cur) = stack.pop() {
                if !seen.insert(cur) {
                    continue;
                }
                if let Some(children) = graph.attr_owner_rev.get(cur) {
                    for ch in children.iter() {
                        dirty_attrs.insert(ch);
                        stack.push(ch);
                    }
                }
            }

            let dirty_attrs_vec = into_sorted_vec(dirty_attrs);
            for &attr_slot in &dirty_attrs_vec {
                let Some(rec) = graph.record(attr_slot) else {
                    continue;
                };
                if let Some((winner_host, chain_ord)) =
                    run_claimants.get(attr_slot).and_then(SmallRevSet::first)
                {
                    if let Some(target) = attr_target_of_host_on(graph, winner_host, minter) {
                        let key = OrderKey::new(OrderPass::Attributes, winner_host, chain_ord);
                        jobs.push(WaveLateJob::Attr(k, attr_slot, key, winner_host, target));
                    }
                    continue;
                }
                if (graph.flag(attr_slot) & FLAG_ENDS_WITH_ATTRIB) == 0 {
                    continue;
                }
                let Some(owner) = attribute_owner(rec) else {
                    continue;
                };
                let mut known = FastMap::default();
                let resolved_host = follow(owner, &mut known, |cur| {
                    if is_attr_host_eligible_on(graph, cur) {
                        return ControlFlow::Break(Some(cur));
                    }
                    if (graph.flag(cur) & FLAG_ENDS_WITH_ATTRIB) == 0 {
                        return ControlFlow::Break(None);
                    }
                    graph
                        .record(cur)
                        .and_then(attribute_owner)
                        .map_or(ControlFlow::Break(None), ControlFlow::Continue)
                });
                if let Some(host_slot) = resolved_host {
                    if let Some(target) = attr_target_of_host_on(graph, host_slot, minter) {
                        let key = OrderKey::new(OrderPass::InheritedAttributes, attr_slot, 0);
                        jobs.push(WaveLateJob::Attr(k, attr_slot, key, host_slot, target));
                    }
                }
            }

            s4b_batches.push(WaveS4bBatch {
                host_attr_chains: run_host_chains.clone(),
                attr_claimants: run_claimants.clone(),
                dirty_hosts: dirty_hosts_vec,
                dirty_attrs: dirty_attrs_vec,
                built: Vec::new(),
            });
        }

        let streams: Vec<&str> = steps.iter().map(|s| s.stream).collect();
        let outs = parallel_map(&jobs, workers, checkpoint, |lctx, job| match job {
            WaveLateJob::Body(k, b) => Ok(WaveLateOut::Body(
                *k,
                *b,
                Arc::new(compute_body_unit(
                    lctx,
                    &plans[*k].graph,
                    *b,
                    streams[*k],
                    minter,
                )?),
            )),
            WaveLateJob::Attr(k, attr_slot, key, host_slot, target) => {
                let Some(rec) = plans[*k].graph.record(*attr_slot) else {
                    return Ok(WaveLateOut::Attr(*k, None));
                };
                let attr = Arc::new(build_source_attribute(rec, target.clone(), minter)?);
                Ok(WaveLateOut::Attr(
                    *k,
                    Some((*attr_slot, *key, *host_slot, attr)),
                ))
            }
        })?;

        let mut bodies_all: Vec<Vec<(i64, Arc<BodyUnitResult>)>> =
            (0..step_count).map(|_| Vec::new()).collect();
        for out in outs {
            match out {
                WaveLateOut::Body(k, b, r) => bodies_all[k].push((b, r)),
                WaveLateOut::Attr(k, Some(row)) => s4b_batches[k].built.push(row),
                WaveLateOut::Attr(_, None) => {}
            }
        }

        Ok(WaveLateOutput {
            bodies: bodies_all,
            s4b_batches,
        })
    }

    fn fold_precomputed_wave_step(
        &mut self,
        input: &AsmStepInput<'_>,
        step_u32: u32,
        wave_tracker: &mut WaveProvenanceTracker,
        checkpoint: &DecodeCheckpoint,
        minter: &ScopeMinter,
        pre: PrecomputedWaveStep,
    ) -> Result<AsmStepOutput, AsmStepError> {
        let PrecomputedWaveStep {
            plan0,
            s1,
            s2,
            s3a,
            s3b_regions,
            s3b_bodies,
            dirty_restate_pcurves,
            s4a_restate,
            s4b,
            dirty_post_edges,
            s4c_post_edges,
        } = pre;
        let PlannedStep0 {
            graph,
            admission,
            delta,
            plan,
            mut dirty_unknown_slots,
            ..
        } = plan0;

        // Swap in already-computed Subphase 0 state (zero duplicate Subphase-0 work!).
        self.state.admission = admission;
        self.state.graph = graph;

        for ch in &input.changes {
            let slot = ch.slot();
            match ch {
                AsmSlotChange::Upsert { record, .. } => {
                    let rec = record.as_record();
                    let kind = RecordKind::from_head(rec.head());
                    let flags = super::graph::record_flags(rec);
                    let mask = PassthroughUnknownTracker::compute_static_triggers(kind, flags, rec);
                    self.state.unknowns.set_static_triggers(slot, mask);
                }
                AsmSlotChange::Remove { .. } | AsmSlotChange::Unresolved { .. } => {
                    self.state.unknowns.set_static_triggers(slot, 0);
                    self.state.unknowns.set_dynamic_triggers(slot, 0);
                }
            }
        }

        for missing in &delta.face_walk_missing_surface_removed {
            stats_sub_kind(&mut self.state.stats.missing_face_surface_kinds, missing, 1);
        }
        for missing in &delta.face_walk_missing_surface_added {
            stats_add_kind(&mut self.state.stats.missing_face_surface_kinds, missing, 1);
        }
        if delta.face_walk_dangling_pcurves_delta > 0 {
            let n = usize::try_from(delta.face_walk_dangling_pcurves_delta).unwrap_or(0);
            stats_add_kind(
                &mut self.state.stats.undecoded_pcurve_kinds,
                "dangling-reference",
                n,
            );
        } else if delta.face_walk_dangling_pcurves_delta < 0 {
            let n = usize::try_from(-delta.face_walk_dangling_pcurves_delta).unwrap_or(0);
            stats_sub_kind(
                &mut self.state.stats.undecoded_pcurve_kinds,
                "dangling-reference",
                n,
            );
        }

        for &surf_slot in delta.face_surface_count_deltas.keys() {
            if delta.dirty_surfaces.binary_search(&surf_slot).is_ok() {
                continue;
            }
            if let Some(su) = self.state.surface_units.get(surf_slot).cloned() {
                if let Some(face_stat) = &su.unknown_face_stat {
                    let old_applied = self
                        .state
                        .surface_unit_face_count_applied
                        .get(surf_slot)
                        .copied()
                        .unwrap_or(0);
                    let new_fc = self
                        .state
                        .graph
                        .face_surface_counts
                        .get(surf_slot)
                        .copied()
                        .unwrap_or(0);
                    if old_applied != new_fc {
                        apply_unknown_face_stat(
                            &mut self.state.stats,
                            face_stat,
                            usize::try_from(old_applied).unwrap_or(0),
                            false,
                        );
                        apply_unknown_face_stat(
                            &mut self.state.stats,
                            face_stat,
                            usize::try_from(new_fc).unwrap_or(0),
                            true,
                        );
                        if new_fc == 0 {
                            self.state.surface_unit_face_count_applied.remove(surf_slot);
                        } else {
                            self.state
                                .surface_unit_face_count_applied
                                .insert(surf_slot, new_fc);
                        }
                    }
                }
            }
        }

        let mut manifest = DirtyEditManifest::default();
        manifest.set_changed_slots(delta.changed_slots.clone());

        for &s in &delta.changed_slots {
            wave_tracker.record(SubphaseId::Subphase0Reachability, s, step_u32);
            manifest.record_input_source(
                SubphaseId::Subphase0Reachability,
                s,
                InputSource::ThisStep(SubphaseId::Subphase0Reachability),
            );
        }

        // Subphase 1 provenance + fold.
        for &s in delta
            .dirty_points
            .iter()
            .chain(&delta.dirty_vertices)
            .chain(&delta.dirty_surfaces)
            .chain(&delta.dirty_pcurves)
        {
            let src = wave_tracker.source_of(SubphaseId::Subphase0Reachability, s, step_u32);
            manifest.record_input_source(SubphaseId::Subphase1LeavesAndRawCarriers, s, src);
        }

        for (slot, res) in s1.points {
            if let Some(old) = self.state.point_units.get(slot).cloned() {
                if let Some((old_key, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.points,
                        ArenaKind::Points,
                        *old_key,
                        &mut manifest,
                    );
                }
            }
            if let Some((key, pt)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.points,
                    ArenaKind::Points,
                    *key,
                    Arc::clone(pt),
                    &mut manifest,
                );
                self.state.point_units.insert(slot, res);
            } else {
                self.state.point_units.remove(slot);
            }
            wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step_u32);
        }

        for (slot, res) in s1.vertices {
            if let Some(old) = self.state.vertex_units.get(slot).cloned() {
                if let Some((old_key, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.vertices,
                        ArenaKind::Vertices,
                        *old_key,
                        &mut manifest,
                    );
                }
            }
            if let Some((key, v)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.vertices,
                    ArenaKind::Vertices,
                    *key,
                    Arc::clone(v),
                    &mut manifest,
                );
                self.state.vertex_units.insert(slot, res);
            } else {
                self.state.vertex_units.remove(slot);
            }
            wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step_u32);
        }

        for (slot, res_opt) in s1.surfaces {
            if let Some(old) = self.state.surface_units.remove(slot) {
                self.state.unit_trace_totals.remove_trace(&old.trace);
                self.state.stats.remove(&old.stats);
                if let Some(face_stat) = &old.unknown_face_stat {
                    let old_applied = self
                        .state
                        .surface_unit_face_count_applied
                        .remove(slot)
                        .unwrap_or(0);
                    apply_unknown_face_stat(
                        &mut self.state.stats,
                        face_stat,
                        usize::try_from(old_applied).unwrap_or(0),
                        false,
                    );
                } else {
                    self.state.surface_unit_face_count_applied.remove(slot);
                }
                for (k, _) in &old.surfaces {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.surfaces,
                        ArenaKind::Surfaces,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.curves {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.curves,
                        ArenaKind::Curves,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.procedural_surfaces {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.procedural_surfaces,
                        ArenaKind::ProceduralSurfaces,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.procedural_curves {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.procedural_curves,
                        ArenaKind::ProceduralCurves,
                        *k,
                        &mut manifest,
                    );
                }
            }
            if let Some(res) = res_opt {
                self.state.unit_trace_totals.add_trace(&res.trace);
                self.state.stats.merge(&res.stats);
                if let Some(face_stat) = &res.unknown_face_stat {
                    let fc = self
                        .state
                        .graph
                        .face_surface_counts
                        .get(slot)
                        .copied()
                        .unwrap_or(0);
                    apply_unknown_face_stat(
                        &mut self.state.stats,
                        face_stat,
                        usize::try_from(fc).unwrap_or(0),
                        true,
                    );
                    if fc > 0 {
                        self.state.surface_unit_face_count_applied.insert(slot, fc);
                    }
                }
                for (k, s) in &res.surfaces {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.surfaces,
                        ArenaKind::Surfaces,
                        *k,
                        Arc::clone(s),
                        &mut manifest,
                    );
                }
                for (k, c) in &res.curves {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.curves,
                        ArenaKind::Curves,
                        *k,
                        Arc::clone(c),
                        &mut manifest,
                    );
                }
                for (k, ps) in &res.procedural_surfaces {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.procedural_surfaces,
                        ArenaKind::ProceduralSurfaces,
                        *k,
                        Arc::clone(ps),
                        &mut manifest,
                    );
                }
                for (k, pc) in &res.procedural_curves {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.procedural_curves,
                        ArenaKind::ProceduralCurves,
                        *k,
                        Arc::clone(pc),
                        &mut manifest,
                    );
                }
                let mut dyn_mask = 0_u8;
                if res.undecoded_carrier {
                    dyn_mask |= PassthroughTriggerMask::UNDECODED_CARRIER;
                }
                if res.cached_unknown_proc_surface {
                    dyn_mask |= PassthroughTriggerMask::CACHED_UNKNOWN_PROC_SURFACE;
                }
                self.state.unknowns.set_dynamic_triggers(slot, dyn_mask);
                dirty_unknown_slots.insert(slot);
                self.state.surface_units.insert(slot, res);
            } else {
                self.state.unknowns.set_dynamic_triggers(slot, 0);
                dirty_unknown_slots.insert(slot);
            }
            wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step_u32);
        }

        for (slot, res_opt) in s1.pcurves {
            if let Some(old) = self.state.raw_pcurve_units.remove(slot) {
                self.state.unit_trace_totals.remove_trace(&old.trace);
                if old.undecoded_uses > 0 {
                    stats_sub_kind(
                        &mut self.state.stats.undecoded_pcurve_kinds,
                        &old.head_name,
                        old.undecoded_uses,
                    );
                }
                if let Some((k, _)) = &old.raw_pcurve {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.pcurves,
                        ArenaKind::Pcurves,
                        *k,
                        &mut manifest,
                    );
                }
            }
            if let Some(res) = res_opt {
                self.state.unit_trace_totals.add_trace(&res.trace);
                if res.undecoded_uses > 0 {
                    stats_add_kind(
                        &mut self.state.stats.undecoded_pcurve_kinds,
                        &res.head_name,
                        res.undecoded_uses,
                    );
                }
                if let Some((k, pc)) = &res.raw_pcurve {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.pcurves,
                        ArenaKind::Pcurves,
                        *k,
                        Arc::clone(pc),
                        &mut manifest,
                    );
                }
                self.state.raw_pcurve_units.insert(slot, res);
            }
            wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step_u32);
        }

        // Subphase 2 provenance + fold.
        for &cv in &delta.dirty_curves {
            if let Some(edges) = self.state.graph.curve_edges_rev.get(cv) {
                for e in edges.iter() {
                    if let Some(uses) = self.state.graph.edge_face_uses.get(e) {
                        for u in uses.iter() {
                            if let Some(sr) = u.surface_slot {
                                let src = wave_tracker.source_of(
                                    SubphaseId::Subphase1LeavesAndRawCarriers,
                                    sr,
                                    step_u32,
                                );
                                manifest.record_input_source(
                                    SubphaseId::Subphase2CurvesAndSavedEdges,
                                    sr,
                                    src,
                                );
                            }
                            if let Some(pc) = u.pcurve_slot {
                                let src = wave_tracker.source_of(
                                    SubphaseId::Subphase1LeavesAndRawCarriers,
                                    pc,
                                    step_u32,
                                );
                                manifest.record_input_source(
                                    SubphaseId::Subphase2CurvesAndSavedEdges,
                                    pc,
                                    src,
                                );
                            }
                        }
                    }
                }
            }
        }

        for (cv_slot, res) in s2.curves {
            if let Some(old) = self.state.curve_units.remove(cv_slot) {
                self.state.unit_trace_totals.remove_trace(&old.trace);
                self.state.stats.remove(&old.stats);
                for (k, _) in &old.curves {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.curves,
                        ArenaKind::Curves,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.surfaces {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.surfaces,
                        ArenaKind::Surfaces,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.procedural_surfaces {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.procedural_surfaces,
                        ArenaKind::ProceduralSurfaces,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.procedural_curves {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.procedural_curves,
                        ArenaKind::ProceduralCurves,
                        *k,
                        &mut manifest,
                    );
                }
            }
            let active = res.curve_decoded || res.sticky_undecoded;
            if active {
                self.state.unit_trace_totals.add_trace(&res.trace);
                self.state.stats.merge(&res.stats);
                for (k, c) in &res.curves {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.curves,
                        ArenaKind::Curves,
                        *k,
                        Arc::clone(c),
                        &mut manifest,
                    );
                }
                for (k, s) in &res.surfaces {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.surfaces,
                        ArenaKind::Surfaces,
                        *k,
                        Arc::clone(s),
                        &mut manifest,
                    );
                }
                for (k, ps) in &res.procedural_surfaces {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.procedural_surfaces,
                        ArenaKind::ProceduralSurfaces,
                        *k,
                        Arc::clone(ps),
                        &mut manifest,
                    );
                }
                for (k, pc) in &res.procedural_curves {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.procedural_curves,
                        ArenaKind::ProceduralCurves,
                        *k,
                        Arc::clone(pc),
                        &mut manifest,
                    );
                }
                let dyn_mask = if res.sticky_undecoded {
                    PassthroughTriggerMask::UNDECODED_CARRIER
                } else {
                    0
                };
                self.state.unknowns.set_dynamic_triggers(cv_slot, dyn_mask);
                dirty_unknown_slots.insert(cv_slot);
                self.state.curve_units.insert(cv_slot, res);
            } else {
                self.state.unknowns.set_dynamic_triggers(cv_slot, 0);
                dirty_unknown_slots.insert(cv_slot);
            }
            wave_tracker.record(SubphaseId::Subphase2CurvesAndSavedEdges, cv_slot, step_u32);
        }

        for (edge_slot, res) in s2.saved_edges {
            if let Some(old) = self.state.saved_edge_units.remove(edge_slot) {
                if let Some((k, _)) = &old.body {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.bodies,
                        ArenaKind::Bodies,
                        *k,
                        &mut manifest,
                    );
                }
                if let Some((k, _)) = &old.region {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.regions,
                        ArenaKind::Regions,
                        *k,
                        &mut manifest,
                    );
                }
                if let Some((k, _)) = &old.shell {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.shells,
                        ArenaKind::Shells,
                        *k,
                        &mut manifest,
                    );
                }
            }
            if res.body.is_some() {
                if let Some((k, b)) = &res.body {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.bodies,
                        ArenaKind::Bodies,
                        *k,
                        Arc::clone(b),
                        &mut manifest,
                    );
                }
                if let Some((k, r)) = &res.region {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.regions,
                        ArenaKind::Regions,
                        *k,
                        Arc::clone(r),
                        &mut manifest,
                    );
                }
                if let Some((k, s)) = &res.shell {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.shells,
                        ArenaKind::Shells,
                        *k,
                        Arc::clone(s),
                        &mut manifest,
                    );
                }
                self.state.saved_edge_units.insert(edge_slot, res);
            }
        }

        // Subphase 3a provenance + fold.
        for &e in &delta.dirty_edges {
            if let Some(cv) = self.state.graph.ref_at_slot(e, 8) {
                let src =
                    wave_tracker.source_of(SubphaseId::Subphase2CurvesAndSavedEdges, cv, step_u32);
                manifest.record_input_source(SubphaseId::Subphase3aTopology, cv, src);
            }
        }
        for &ce in &delta.dirty_coedges {
            if let Some(pc) = self.state.graph.record(ce).and_then(coedge_pcurve_ref) {
                let src =
                    wave_tracker.source_of(SubphaseId::Subphase1LeavesAndRawCarriers, pc, step_u32);
                manifest.record_input_source(SubphaseId::Subphase3aTopology, pc, src);
            }
        }
        for &f in &delta.dirty_faces {
            if let Some(sr) = self.state.graph.ref_at_slot(f, 7) {
                let src =
                    wave_tracker.source_of(SubphaseId::Subphase1LeavesAndRawCarriers, sr, step_u32);
                manifest.record_input_source(SubphaseId::Subphase3aTopology, sr, src);
            }
        }

        let mut face_name_delta_bytes: i128 = 0;
        let mut dirty_bodies_for_kind = FastSet::default();

        for (e_slot, res) in s3a.edges {
            if let Some(old) = self.state.edge_units.remove(e_slot) {
                if old.dangling_curve_stat {
                    stats_sub_kind(
                        &mut self.state.stats.procedural_curve_kinds,
                        "dangling-reference",
                        1,
                    );
                }
                if old.tedge_tol_unresolved {
                    stats_sub_kind(
                        &mut self.state.stats.other_record_kinds,
                        crate::brep::stats::TEDGE_TOLERANCE_UNRESOLVED,
                        1,
                    );
                }
                if let Some((k, _)) = &old.raw_edge {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.edges,
                        ArenaKind::Edges,
                        *k,
                        &mut manifest,
                    );
                }
                if let Some((k, _)) = &old.undecoded_edge {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.undecoded_procedural_curve_edges,
                        ArenaKind::UndecodedProceduralCurveEdges,
                        *k,
                        &mut manifest,
                    );
                }
                if let Some((k, _)) = &old.approximated_edge {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.approximated_procedural_curve_edges,
                        ArenaKind::ApproximatedProceduralCurveEdges,
                        *k,
                        &mut manifest,
                    );
                }
            }
            if res.dangling_curve_stat {
                stats_add_kind(
                    &mut self.state.stats.procedural_curve_kinds,
                    "dangling-reference",
                    1,
                );
            }
            if res.tedge_tol_unresolved {
                stats_add_kind(
                    &mut self.state.stats.other_record_kinds,
                    crate::brep::stats::TEDGE_TOLERANCE_UNRESOLVED,
                    1,
                );
            }
            if let Some((k, edge)) = &res.raw_edge {
                AsmPagedArenas::set(
                    &mut self.state.arenas.edges,
                    ArenaKind::Edges,
                    *k,
                    Arc::clone(edge),
                    &mut manifest,
                );
            }
            if let Some((k, ue)) = &res.undecoded_edge {
                AsmPagedArenas::set(
                    &mut self.state.arenas.undecoded_procedural_curve_edges,
                    ArenaKind::UndecodedProceduralCurveEdges,
                    *k,
                    Arc::clone(ue),
                    &mut manifest,
                );
            }
            if let Some((k, ae)) = &res.approximated_edge {
                AsmPagedArenas::set(
                    &mut self.state.arenas.approximated_procedural_curve_edges,
                    ArenaKind::ApproximatedProceduralCurveEdges,
                    *k,
                    Arc::clone(ae),
                    &mut manifest,
                );
            }
            if res.raw_edge.is_some() || res.dangling_curve_stat || res.tedge_tol_unresolved {
                self.state.edge_units.insert(e_slot, res);
            }
            wave_tracker.record(SubphaseId::Subphase3aTopology, e_slot, step_u32);
        }

        for (ce_slot, res) in s3a.coedges {
            if let Some(old) = self.state.coedge_units.remove(ce_slot) {
                self.state.stats.remove(&old.stats);
                self.unlink_coedge_body_contrib(ce_slot, &mut dirty_bodies_for_kind);
                if let Some((k, _)) = &old.raw_coedge {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.coedges,
                        ArenaKind::Coedges,
                        *k,
                        &mut manifest,
                    );
                    if let Some(old_lp) = old.owner_loop_slot {
                        Self::remove_from_set_map(
                            &mut self.state.loop_emitted_coedges,
                            old_lp,
                            ce_slot,
                        );
                    }
                    if let Some(old_edge) = old.edge_slot {
                        Self::remove_from_set_map(
                            &mut self.state.edge_emitted_coedges,
                            old_edge,
                            ce_slot,
                        );
                    }
                }
                if let Some((k, _)) = &old.use_curve {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.curves,
                        ArenaKind::Curves,
                        *k,
                        &mut manifest,
                    );
                }
            }
            if let Some((k, coedge)) = &res.raw_coedge {
                AsmPagedArenas::set(
                    &mut self.state.arenas.coedges,
                    ArenaKind::Coedges,
                    *k,
                    Arc::clone(coedge),
                    &mut manifest,
                );
                if let Some(lp) = res.owner_loop_slot {
                    Self::insert_into_set_map(&mut self.state.loop_emitted_coedges, lp, ce_slot);
                }
                if let Some(edge_slot) = res.edge_slot {
                    Self::insert_into_set_map(
                        &mut self.state.edge_emitted_coedges,
                        edge_slot,
                        ce_slot,
                    );
                }
            }
            if let Some((k, uc)) = &res.use_curve {
                AsmPagedArenas::set(
                    &mut self.state.arenas.curves,
                    ArenaKind::Curves,
                    *k,
                    Arc::clone(uc),
                    &mut manifest,
                );
            }
            if res.raw_coedge.is_some() {
                self.state.stats.merge(&res.stats);
                self.state.coedge_units.insert(ce_slot, res);
                self.bind_coedge_body_contrib(ce_slot, &mut dirty_bodies_for_kind);
            }
            wave_tracker.record(SubphaseId::Subphase3aTopology, ce_slot, step_u32);
        }

        for (lp_slot, res) in s3a.loops {
            let mut old_face_opt = None;
            if let Some(old) = self.state.loop_units.remove(lp_slot) {
                if let Some((k, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.loops,
                        ArenaKind::Loops,
                        *k,
                        &mut manifest,
                    );
                    old_face_opt = old.face_slot;
                    if let Some(old_face) = old_face_opt {
                        Self::remove_from_set_map(
                            &mut self.state.face_emitted_loops,
                            old_face,
                            lp_slot,
                        );
                    }
                }
            }
            let mut new_face_opt = None;
            if let Some((k, lp)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.loops,
                    ArenaKind::Loops,
                    *k,
                    Arc::clone(lp),
                    &mut manifest,
                );
                new_face_opt = res.face_slot;
                if let Some(face_slot) = new_face_opt {
                    Self::insert_into_set_map(
                        &mut self.state.face_emitted_loops,
                        face_slot,
                        lp_slot,
                    );
                }
                self.state.loop_units.insert(lp_slot, res);
            }
            if old_face_opt != new_face_opt {
                self.rebind_loop_coedges_body(lp_slot, &mut dirty_bodies_for_kind);
            }
        }

        for (f_slot, res) in s3a.faces {
            let old_face_body = self.unlink_face_body_contrib(f_slot, &mut dirty_bodies_for_kind);
            if let Some(old) = self.state.face_units.remove(f_slot) {
                face_name_delta_bytes -= i128::from(old.name_retained_bytes);
                if let Some((k, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.faces,
                        ArenaKind::Faces,
                        *k,
                        &mut manifest,
                    );
                    if let Some(old_shell) = old.shell_slot {
                        Self::remove_from_set_map(
                            &mut self.state.shell_emitted_faces,
                            old_shell,
                            f_slot,
                        );
                    }
                }
                if let Some((k, _)) = &old.unbounded {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.unbounded_faces,
                        ArenaKind::UnboundedFaces,
                        *k,
                        &mut manifest,
                    );
                }
            }
            face_name_delta_bytes += i128::from(res.name_retained_bytes);
            if let Some((k, face)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.faces,
                    ArenaKind::Faces,
                    *k,
                    Arc::clone(face),
                    &mut manifest,
                );
                if let Some(shell_slot) = res.shell_slot {
                    Self::insert_into_set_map(
                        &mut self.state.shell_emitted_faces,
                        shell_slot,
                        f_slot,
                    );
                }
            }
            if let Some((k, ub)) = &res.unbounded {
                AsmPagedArenas::set(
                    &mut self.state.arenas.unbounded_faces,
                    ArenaKind::UnboundedFaces,
                    *k,
                    Arc::clone(ub),
                    &mut manifest,
                );
            }
            let mut new_face_body = None;
            if res.emitted.is_some() {
                self.state.face_units.insert(f_slot, res);
                new_face_body = self.bind_face_body_contrib(f_slot, &mut dirty_bodies_for_kind);
            }
            if old_face_body != new_face_body {
                self.rebind_face_coedges_body(f_slot, &mut dirty_bodies_for_kind);
            }
            wave_tracker.record(SubphaseId::Subphase3aTopology, f_slot, step_u32);
        }
        if face_name_delta_bytes > 0 {
            let bytes = u64::try_from(face_name_delta_bytes).map_err(|_| {
                CodecError::malformed("ASM face attribute name byte delta exceeds u64")
            })?;
            self.state.unit_trace_totals.add_retained_bytes(bytes);
        } else if face_name_delta_bytes < 0 {
            let bytes = u64::try_from(-face_name_delta_bytes).map_err(|_| {
                CodecError::malformed("ASM face attribute name byte delta exceeds u64")
            })?;
            self.state.unit_trace_totals.remove_retained_bytes(bytes);
        }

        // Subphase 3b provenance + fold (Shells, Regions, Bodies).
        for &sh in &delta.dirty_shells {
            if let Some(faces) = self.state.graph.shell_faces.get(sh) {
                for &f in faces.iter() {
                    let src = wave_tracker.source_of(SubphaseId::Subphase3aTopology, f, step_u32);
                    manifest.record_input_source(SubphaseId::Subphase3bContainers, f, src);
                }
            }
        }

        for (shell_slot, outcome) in s3a.shells {
            let old_shell_body =
                self.unlink_shell_body_contrib(shell_slot, &mut dirty_bodies_for_kind);
            if let Some(old_outcome) = self.state.shell_units.remove(shell_slot) {
                if let ShellUnitOutcome::Emitted {
                    order_key,
                    region_slot: old_reg,
                    ..
                } = *old_outcome
                {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.shells,
                        ArenaKind::Shells,
                        order_key,
                        &mut manifest,
                    );
                    self.state.chain_order_shell_faces.remove(shell_slot);
                    Self::remove_from_set_map(
                        &mut self.state.region_emitted_shells,
                        old_reg,
                        shell_slot,
                    );
                }
            }

            let mut new_shell_body = None;
            match outcome.as_ref() {
                ShellUnitOutcome::Emitted {
                    order_key,
                    shell,
                    region_slot: reg,
                    chain_order_faces,
                } => {
                    let local_arena = DecodeArena::new();
                    let local_ctx = checkpoint.resume(&local_arena);
                    let (old_k, _) = self.state.unknowns.sync_shell_unknown(
                        &local_ctx,
                        shell_slot,
                        None,
                        input.bytes,
                        minter,
                    )?;
                    if let Some(k) = old_k {
                        AsmPagedArenas::remove(
                            &mut self.state.arenas.unknowns,
                            ArenaKind::Unknowns,
                            k,
                            &mut manifest,
                        );
                    }
                    let mut final_shell = (**shell).clone();
                    if self
                        .state
                        .shell_withheld_faces
                        .get(shell_slot)
                        .is_some_and(|set| !set.is_empty())
                    {
                        final_shell.unstated = Some(Unstated::Members);
                    }
                    AsmPagedArenas::set(
                        &mut self.state.arenas.shells,
                        ArenaKind::Shells,
                        *order_key,
                        Arc::new(final_shell),
                        &mut manifest,
                    );
                    self.state
                        .chain_order_shell_faces
                        .insert(shell_slot, Arc::clone(chain_order_faces));
                    Self::insert_into_set_map(
                        &mut self.state.region_emitted_shells,
                        *reg,
                        shell_slot,
                    );
                    self.state.shell_units.insert(shell_slot, outcome);
                    new_shell_body =
                        self.bind_shell_body_contrib(shell_slot, &mut dirty_bodies_for_kind);
                }
                ShellUnitOutcome::RetainedUnknown => {
                    let rec = self.state.graph.record(shell_slot);
                    let local_arena = DecodeArena::new();
                    let local_ctx = checkpoint.resume(&local_arena);
                    let (old_k, new_entry) = self.state.unknowns.sync_shell_unknown(
                        &local_ctx,
                        shell_slot,
                        rec,
                        input.bytes,
                        minter,
                    )?;
                    if let Some(entry) = new_entry {
                        AsmPagedArenas::set(
                            &mut self.state.arenas.unknowns,
                            ArenaKind::Unknowns,
                            entry.order_key(),
                            Arc::clone(entry.record()),
                            &mut manifest,
                        );
                    } else if let Some(k) = old_k {
                        AsmPagedArenas::remove(
                            &mut self.state.arenas.unknowns,
                            ArenaKind::Unknowns,
                            k,
                            &mut manifest,
                        );
                    }
                    self.state.shell_units.insert(shell_slot, outcome);
                }
                ShellUnitOutcome::Absent => {
                    let local_arena = DecodeArena::new();
                    let local_ctx = checkpoint.resume(&local_arena);
                    let (old_k, _) = self.state.unknowns.sync_shell_unknown(
                        &local_ctx,
                        shell_slot,
                        None,
                        input.bytes,
                        minter,
                    )?;
                    if let Some(k) = old_k {
                        AsmPagedArenas::remove(
                            &mut self.state.arenas.unknowns,
                            ArenaKind::Unknowns,
                            k,
                            &mut manifest,
                        );
                    }
                }
            }
            if old_shell_body != new_shell_body {
                self.rebind_shell_subtree_body(shell_slot, &mut dirty_bodies_for_kind);
            }
        }

        for (reg_slot, res) in s3b_regions {
            let mut old_reg_body = None;
            if let Some(old) = self.state.region_units.remove(reg_slot) {
                old_reg_body = old.owner_body;
                if let Some((k, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.regions,
                        ArenaKind::Regions,
                        *k,
                        &mut manifest,
                    );
                }
                if let Some(old_body) = old.owner_body {
                    Self::remove_from_set_map(
                        &mut self.state.body_emitted_regions,
                        old_body,
                        reg_slot,
                    );
                    dirty_bodies_for_kind.insert(old_body);
                }
            }
            let new_reg_body = if res.emitted.is_some() {
                res.owner_body
            } else {
                None
            };
            if let Some((k, reg)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.regions,
                    ArenaKind::Regions,
                    *k,
                    Arc::clone(reg),
                    &mut manifest,
                );
                if let Some(body) = res.owner_body {
                    Self::insert_into_set_map(&mut self.state.body_emitted_regions, body, reg_slot);
                    dirty_bodies_for_kind.insert(body);
                }
                self.state.region_units.insert(reg_slot, res);
            }
            if old_reg_body != new_reg_body {
                if let Some(shells) = self.state.region_emitted_shells.get(reg_slot).cloned() {
                    for sh in shells.iter() {
                        self.unlink_shell_body_contrib(sh, &mut dirty_bodies_for_kind);
                        self.bind_shell_body_contrib(sh, &mut dirty_bodies_for_kind);
                        self.rebind_shell_subtree_body(sh, &mut dirty_bodies_for_kind);
                    }
                }
            }
        }

        let mut body_name_delta_bytes: i128 = 0;
        let mut keyed_bodies_changed = false;
        for (body_slot, res) in s3b_bodies {
            if let Some(old) = self.state.body_units.remove(body_slot) {
                body_name_delta_bytes -= i128::from(old.name_retained_bytes);
                if let Some((k, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.bodies,
                        ArenaKind::Bodies,
                        *k,
                        &mut manifest,
                    );
                    self.state.chain_order_body_regions.remove(body_slot);
                }
                if old.native_key.is_some() {
                    self.state.body_native_key_slots.remove(body_slot);
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.body_native_keys,
                        ArenaKind::BodyNativeKeys,
                        OrderKey::new(OrderPass::Containers, body_slot, 0),
                        &mut manifest,
                    );
                    keyed_bodies_changed = true;
                }
            }
            body_name_delta_bytes += i128::from(res.name_retained_bytes);
            if let Some((k, body)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.bodies,
                    ArenaKind::Bodies,
                    *k,
                    Arc::clone(body),
                    &mut manifest,
                );
                if let Some(regions) = &res.chain_order_regions {
                    self.state
                        .chain_order_body_regions
                        .insert(body_slot, Arc::clone(regions));
                }
                if let Some((_, nk)) = &res.native_key {
                    self.state
                        .body_native_key_slots
                        .insert(body_slot, Arc::new(nk.clone()));
                    keyed_bodies_changed = true;
                }
                self.state.body_units.insert(body_slot, res);
                dirty_bodies_for_kind.insert(body_slot);
            }
            wave_tracker.record(SubphaseId::Subphase3bContainers, body_slot, step_u32);
        }
        if body_name_delta_bytes > 0 {
            let bytes = u64::try_from(body_name_delta_bytes).map_err(|_| {
                CodecError::malformed("ASM body attribute name byte delta exceeds u64")
            })?;
            self.state.unit_trace_totals.add_retained_bytes(bytes);
        } else if body_name_delta_bytes < 0 {
            let bytes = u64::try_from(-body_name_delta_bytes).map_err(|_| {
                CodecError::malformed("ASM body attribute name byte delta exceeds u64")
            })?;
            self.state.unit_trace_totals.remove_retained_bytes(bytes);
        }
        if keyed_bodies_changed {
            for (ordinal, (body_slot, raw_key)) in
                self.state.body_native_key_slots.iter().enumerate()
            {
                let ord_u32 = u32::try_from(ordinal).map_err(|_| {
                    CodecError::malformed("ASM native record index exceeds the u32 range")
                })?;
                let mut keyed = (**raw_key).clone();
                keyed.body_ordinal = ord_u32;
                let order_key = OrderKey::new(OrderPass::Containers, body_slot, 0);
                AsmPagedArenas::set(
                    &mut self.state.arenas.body_native_keys,
                    ArenaKind::BodyNativeKeys,
                    order_key,
                    Arc::new(keyed),
                    &mut manifest,
                );
            }
        }

        // Subphase 4a provenance + fold (PcurveRestate).
        for &pc_slot in &dirty_restate_pcurves {
            let src = wave_tracker.source_of(
                SubphaseId::Subphase1LeavesAndRawCarriers,
                pc_slot,
                step_u32,
            );
            manifest.record_input_source(SubphaseId::Subphase4aPcurveRestate, pc_slot, src);
            if let Some(prev_ce_set) = self.state.restated_coedge_slots.remove(pc_slot) {
                for ce_slot in prev_ce_set.iter() {
                    if let Some(cu) = self.state.coedge_units.get(ce_slot) {
                        if let Some((k, raw_ce)) = &cu.raw_coedge {
                            AsmPagedArenas::set(
                                &mut self.state.arenas.coedges,
                                ArenaKind::Coedges,
                                *k,
                                Arc::clone(raw_ce),
                                &mut manifest,
                            );
                        }
                    }
                }
            }
            if let Some(old_trace) = self.state.pcurve_restate_traces.remove(pc_slot) {
                self.state.unit_trace_totals.remove_trace(&old_trace);
            }
        }
        for (pc_slot, pc_order_key, restate) in s4a_restate {
            self.state.unit_trace_totals.add_trace(&restate.trace);
            self.state
                .pcurve_restate_traces
                .insert(pc_slot, restate.trace);
            AsmPagedArenas::set(
                &mut self.state.arenas.pcurves,
                ArenaKind::Pcurves,
                pc_order_key,
                restate.restated_pcurve,
                &mut manifest,
            );
            let mut new_restated = SmallRevSet::new();
            for (ce_slot, ce_key, updated_ce) in restate.restated_coedges {
                new_restated.insert(ce_slot);
                AsmPagedArenas::set(
                    &mut self.state.arenas.coedges,
                    ArenaKind::Coedges,
                    ce_key,
                    updated_ce,
                    &mut manifest,
                );
            }
            if !new_restated.is_empty() {
                self.state
                    .restated_coedge_slots
                    .insert(pc_slot, new_restated);
            }
            wave_tracker.record(SubphaseId::Subphase4aPcurveRestate, pc_slot, step_u32);
        }

        // Subphase 4b provenance + fold (Attributes).
        for host_slot in s4b.dirty_hosts {
            let src = wave_tracker.source_of(SubphaseId::Subphase3aTopology, host_slot, step_u32);
            manifest.record_input_source(SubphaseId::Subphase4bAttributes, host_slot, src);
        }
        self.state.host_attr_chains = s4b.host_attr_chains;
        self.state.attr_claimants = s4b.attr_claimants;
        for attr_slot in s4b.dirty_attrs {
            if let Some((old_key, _)) = self.state.attr_emitted.remove(attr_slot) {
                AsmPagedArenas::remove(
                    &mut self.state.arenas.attributes,
                    ArenaKind::Attributes,
                    old_key,
                    &mut manifest,
                );
            }
        }
        for (attr_slot, key, host_slot, attr) in s4b.built {
            AsmPagedArenas::set(
                &mut self.state.arenas.attributes,
                ArenaKind::Attributes,
                key,
                attr,
                &mut manifest,
            );
            self.state.attr_emitted.insert(attr_slot, (key, host_slot));
            wave_tracker.record(SubphaseId::Subphase4bAttributes, attr_slot, step_u32);
        }

        // Subphase 4c provenance + fold (PostEdges, BodyKind, Unknowns, Withheld).
        for &e in &dirty_post_edges {
            let src = wave_tracker.source_of(SubphaseId::Subphase3aTopology, e, step_u32);
            manifest.record_input_source(SubphaseId::Subphase4cPostEmitAndKinds, e, src);
        }
        for (e_slot, now_collapsed, emitted_opt) in s4c_post_edges {
            let was_collapsed = self.state.collapsed_edges.contains(e_slot);
            if was_collapsed != now_collapsed {
                if now_collapsed {
                    self.state.collapsed_edges.insert(e_slot);
                } else {
                    self.state.collapsed_edges.remove(e_slot);
                }
                self.sync_edge_collapsed_in_body_kind(
                    e_slot,
                    now_collapsed,
                    &mut dirty_bodies_for_kind,
                );
            }
            if let Some(old_pe_key) = self.state.point_edge_curves.remove(e_slot) {
                AsmPagedArenas::remove(
                    &mut self.state.arenas.curves,
                    ArenaKind::Curves,
                    old_pe_key,
                    &mut manifest,
                );
            }
            let Some((e_key, final_edge, pe_curve)) = emitted_opt else {
                continue;
            };
            if let Some(curve_arc) = pe_curve {
                let pe_key = OrderKey::new(OrderPass::PointEdges, e_slot, 0);
                AsmPagedArenas::set(
                    &mut self.state.arenas.curves,
                    ArenaKind::Curves,
                    pe_key,
                    curve_arc,
                    &mut manifest,
                );
                self.state.point_edge_curves.insert(e_slot, pe_key);
            }
            AsmPagedArenas::set(
                &mut self.state.arenas.edges,
                ArenaKind::Edges,
                e_key,
                final_edge,
                &mut manifest,
            );
            wave_tracker.record(SubphaseId::Subphase4cPostEmitAndKinds, e_slot, step_u32);
        }

        for body_slot in into_sorted_vec(dirty_bodies_for_kind) {
            if let Some(body_unit) = self.state.body_units.get(body_slot).cloned() {
                if let Some((b_key, base_body)) = &body_unit.emitted {
                    let kind = self
                        .state
                        .body_kind_acc
                        .get(body_slot)
                        .map_or(BodyKind::Wire, BodyKindAcc::kind);
                    let mut updated = (**base_body).clone();
                    updated.kind = kind;
                    AsmPagedArenas::set(
                        &mut self.state.arenas.bodies,
                        ArenaKind::Bodies,
                        *b_key,
                        Arc::new(updated),
                        &mut manifest,
                    );
                }
            }
        }

        for slot in into_sorted_vec(dirty_unknown_slots) {
            let rec = self.state.graph.record(slot);
            let local_arena = DecodeArena::new();
            let local_ctx = checkpoint.resume(&local_arena);
            let (old_k, new_entry) = self.state.unknowns.sync_passthrough_slot(
                &local_ctx,
                slot,
                rec,
                input.bytes,
                minter,
            )?;
            if let Some(entry) = new_entry {
                AsmPagedArenas::set(
                    &mut self.state.arenas.unknowns,
                    ArenaKind::Unknowns,
                    entry.order_key(),
                    Arc::clone(entry.record()),
                    &mut manifest,
                );
            } else if let Some(k) = old_k {
                AsmPagedArenas::remove(
                    &mut self.state.arenas.unknowns,
                    ArenaKind::Unknowns,
                    k,
                    &mut manifest,
                );
            }
        }

        self.validate_withheld_and_shell_unstated(&delta, input.bytes, minter, &mut manifest)?;

        let total_trace = self.state.total_trace_totals();
        self.state.initialized = true;
        self.state.step_sequence += 1;

        Ok(AsmStepOutput {
            arenas: self.state.arenas.clone(),
            dirty_manifest: manifest,
            plan,
            helix_axes_assumed: self.state.stats.helix_axes_assumed,
            stats: self.state.stats.clone(),
            trace_totals: total_trace,
            chain_order_body_regions: self.state.chain_order_body_regions.clone(),
            chain_order_shell_faces: self.state.chain_order_shell_faces.clone(),
        })
    }

    fn execute_single_step(
        &mut self,
        ctx: &DecodeContext<'_>,
        input: &AsmStepInput<'_>,
        workers: usize,
        wave_step: Option<u32>,
        wave_tracker: &mut WaveProvenanceTracker,
    ) -> Result<AsmStepOutput, AsmStepError> {
        let minter = ScopeMinter::new(self.state.format, self.state.scope.as_ref());

        // Layer A: Update `SlotAdmissionTracker` in `O(Δ)`.
        for &dup in &input.bulletin_duplicates {
            self.state.admission.mark_ambiguous(dup);
        }
        {
            let mut local_reach = ReferenceReach::new(input.token_table);
            self.state.admission.apply_record_changes_with_reach(
                &input.changes,
                input.token_table,
                &mut local_reach,
            );
        }
        self.state.admission.validate()?;
        {
            // Probe subtype depth on a checkpointed local context so we NEVER leak
            // charges onto `ctx` if a later check fails!
            let probe_arena = DecodeArena::new();
            let probe_ctx = ctx.checkpoint().resume(&probe_arena);
            self.state.admission.admit_subtypes_on(&probe_ctx)?;
        }

        // Check for duplicate slot indices inside `input.changes` (aliased slot).
        let mut seen_change_slots = FastSet::default();
        let mut aliased_slot = false;
        for ch in &input.changes {
            if !seen_change_slots.insert(ch.slot()) {
                aliased_slot = true;
            }
        }

        // Update static passthrough triggers for changed slots across ALL live slots.
        let mut dirty_unknown_slots = FastSet::default();
        for ch in &input.changes {
            let slot = ch.slot();
            dirty_unknown_slots.insert(slot);
            match ch {
                AsmSlotChange::Upsert { record, .. } => {
                    let rec = record.as_record();
                    let kind = RecordKind::from_head(rec.head());
                    let flags = super::graph::record_flags(rec);
                    let mask = PassthroughUnknownTracker::compute_static_triggers(kind, flags, rec);
                    self.state.unknowns.set_static_triggers(slot, mask);
                }
                AsmSlotChange::Remove { .. } | AsmSlotChange::Unresolved { .. } => {
                    self.state.unknowns.set_static_triggers(slot, 0);
                    self.state.unknowns.set_dynamic_triggers(slot, 0);
                }
            }
        }

        let saved_entity_limit = input
            .header
            .and_then(|h| h.entity_count)
            .and_then(|c| i64::try_from(c).ok());
        let save_format_major = input.header.and_then(KernelHeader::save_format_major);
        let resabs = input.header.and_then(KernelHeader::linear_tolerance);

        // Subphase 0 (Sequential O(Δ)): Update LiveSlotGraph & reachability!
        let mut delta = self
            .state
            .graph
            .apply_subphase0(&input.changes, saved_entity_limit);

        // Apply Subphase 0 incremental `Stats` deltas (`missing_face_surface_kinds`,
        // `dangling-reference` pcurves, and face-count changes on untouched unknown surfaces).
        for missing in &delta.face_walk_missing_surface_removed {
            stats_sub_kind(&mut self.state.stats.missing_face_surface_kinds, missing, 1);
        }
        for missing in &delta.face_walk_missing_surface_added {
            stats_add_kind(&mut self.state.stats.missing_face_surface_kinds, missing, 1);
        }
        if delta.face_walk_dangling_pcurves_delta > 0 {
            let n = usize::try_from(delta.face_walk_dangling_pcurves_delta).unwrap_or(0);
            stats_add_kind(
                &mut self.state.stats.undecoded_pcurve_kinds,
                "dangling-reference",
                n,
            );
        } else if delta.face_walk_dangling_pcurves_delta < 0 {
            let n = usize::try_from(-delta.face_walk_dangling_pcurves_delta).unwrap_or(0);
            stats_sub_kind(
                &mut self.state.stats.undecoded_pcurve_kinds,
                "dangling-reference",
                n,
            );
        }

        // Determine execution plan (`Incremental` vs `DecodeWhole`).
        let whole_reason = if let Some(forced) = input.force_whole_decode {
            Some(forced)
        } else if !self.state.initialized {
            Some(WholeDecodeReason::InitialStep)
        } else if input.subtype_defs_mutated {
            Some(WholeDecodeReason::DeltaMutatesGlobalSubtypeDefs)
        } else if aliased_slot {
            Some(WholeDecodeReason::DeltaTouchesAliasedSlot)
        } else {
            None
        };

        let plan = match whole_reason {
            Some(reason) => {
                // On `DecodeWhole`, mark all live slots dirty so our subphase DAG
                // rebuilds the persistent paged arenas cleanly in `Purpose::Unit`
                // semantics (with `double_sided = false` constantly!).
                expand_delta_to_whole_on_graph(
                    &self.state.graph,
                    &mut delta,
                    &mut dirty_unknown_slots,
                );
                AsmStepPlan::DecodeWhole(reason)
            }
            None => AsmStepPlan::Incremental {
                dirty_slots: delta.changed_slots.clone(),
            },
        };

        // Adjust unknown-surface face stats for surfaces whose face count changed
        // without re-running `SurfaceUnit` in Subphase 1!
        for &surf_slot in delta.face_surface_count_deltas.keys() {
            if delta.dirty_surfaces.binary_search(&surf_slot).is_ok() {
                continue;
            }
            if let Some(su) = self.state.surface_units.get(surf_slot).cloned() {
                if let Some(face_stat) = &su.unknown_face_stat {
                    let old_applied = self
                        .state
                        .surface_unit_face_count_applied
                        .get(surf_slot)
                        .copied()
                        .unwrap_or(0);
                    let new_fc = self
                        .state
                        .graph
                        .face_surface_counts
                        .get(surf_slot)
                        .copied()
                        .unwrap_or(0);
                    if old_applied != new_fc {
                        apply_unknown_face_stat(
                            &mut self.state.stats,
                            face_stat,
                            usize::try_from(old_applied).unwrap_or(0),
                            false,
                        );
                        apply_unknown_face_stat(
                            &mut self.state.stats,
                            face_stat,
                            usize::try_from(new_fc).unwrap_or(0),
                            true,
                        );
                        if new_fc == 0 {
                            self.state.surface_unit_face_count_applied.remove(surf_slot);
                        } else {
                            self.state
                                .surface_unit_face_count_applied
                                .insert(surf_slot, new_fc);
                        }
                    }
                }
            }
        }

        let mut manifest = DirtyEditManifest::default();
        manifest.set_changed_slots(delta.changed_slots.clone());

        // Record Subphase 0 wave provenance.
        if let Some(step) = wave_step {
            for &s in &delta.changed_slots {
                wave_tracker.record(SubphaseId::Subphase0Reachability, s, step);
                manifest.record_input_source(
                    SubphaseId::Subphase0Reachability,
                    s,
                    InputSource::ThisStep(SubphaseId::Subphase0Reachability),
                );
            }
        }

        let effective_workers = if input.shared.is_none() { workers } else { 1 };
        let checkpoint = ctx.checkpoint();

        // -------------------------------------------------------------------
        // Subphase 1 (Parallel, honors `workers`): Point, Vertex, Surface, RawPcurve
        // -------------------------------------------------------------------
        let dirty_points = &delta.dirty_points;
        let dirty_vertices = &delta.dirty_vertices;
        let dirty_surfaces = &delta.dirty_surfaces;
        let dirty_pcurves = &delta.dirty_pcurves;

        if let Some(step) = wave_step {
            for &s in dirty_points
                .iter()
                .chain(dirty_vertices)
                .chain(dirty_surfaces)
                .chain(dirty_pcurves)
            {
                let src = wave_tracker.source_of(SubphaseId::Subphase0Reachability, s, step);
                manifest.record_input_source(SubphaseId::Subphase1LeavesAndRawCarriers, s, src);
            }
        }

        let (point_results, vertex_results, surface_results, pcurve_results) = if effective_workers
            > 1
        {
            let graph = &self.state.graph;
            let token_table = input.token_table;
            let minter_ref = &minter;
            let pts = parallel_map(dirty_points, effective_workers, &checkpoint, |_, &s| {
                Ok((s, compute_point_unit(graph, s, minter_ref)?))
            })?;
            let verts = parallel_map(dirty_vertices, effective_workers, &checkpoint, |_, &s| {
                Ok((s, compute_vertex_unit(graph, s, minter_ref)?))
            })?;
            let surfs = parallel_map(
                dirty_surfaces,
                effective_workers,
                &checkpoint,
                |lctx, &s| {
                    if graph.face_surface_counts.get(s).copied().unwrap_or(0) > 0 {
                        Ok((
                            s,
                            Some(compute_surface_unit(
                                lctx,
                                graph,
                                s,
                                token_table,
                                None,
                                minter_ref,
                            )?),
                        ))
                    } else {
                        Ok((s, None))
                    }
                },
            )?;
            let pcs = parallel_map(dirty_pcurves, effective_workers, &checkpoint, |lctx, &s| {
                if graph.has_reach(s, R_PCURVE_ENCOUNTERED) {
                    Ok((
                        s,
                        Some(compute_raw_pcurve_unit(
                            lctx,
                            graph,
                            s,
                            token_table,
                            None,
                            minter_ref,
                        )?),
                    ))
                } else {
                    Ok((s, None))
                }
            })?;
            (pts, verts, surfs, pcs)
        } else {
            let pts = dirty_points
                .iter()
                .map(|&s| Ok((s, compute_point_unit(&self.state.graph, s, &minter)?)))
                .collect::<Result<Vec<_>, CodecError>>()?;
            let verts = dirty_vertices
                .iter()
                .map(|&s| Ok((s, compute_vertex_unit(&self.state.graph, s, &minter)?)))
                .collect::<Result<Vec<_>, CodecError>>()?;
            let surfs = dirty_surfaces
                .iter()
                .map(|&s| {
                    if self
                        .state
                        .graph
                        .face_surface_counts
                        .get(s)
                        .copied()
                        .unwrap_or(0)
                        > 0
                    {
                        let local_arena = DecodeArena::new();
                        let local_ctx = checkpoint.resume(&local_arena);
                        Ok((
                            s,
                            Some(compute_surface_unit(
                                &local_ctx,
                                &self.state.graph,
                                s,
                                input.token_table,
                                input.shared,
                                &minter,
                            )?),
                        ))
                    } else {
                        Ok((s, None))
                    }
                })
                .collect::<Result<Vec<_>, CodecError>>()?;
            let pcs = dirty_pcurves
                .iter()
                .map(|&s| {
                    if self.state.graph.has_reach(s, R_PCURVE_ENCOUNTERED) {
                        let local_arena = DecodeArena::new();
                        let local_ctx = checkpoint.resume(&local_arena);
                        Ok((
                            s,
                            Some(compute_raw_pcurve_unit(
                                &local_ctx,
                                &self.state.graph,
                                s,
                                input.token_table,
                                input.shared,
                                &minter,
                            )?),
                        ))
                    } else {
                        Ok((s, None))
                    }
                })
                .collect::<Result<Vec<_>, CodecError>>()?;
            (pts, verts, surfs, pcs)
        };

        // Fold Subphase 1 results into persistent arenas and propagate downstream dirtiness.
        for (slot, res) in point_results {
            if let Some(old) = self.state.point_units.get(slot).cloned() {
                if let Some((old_key, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.points,
                        ArenaKind::Points,
                        *old_key,
                        &mut manifest,
                    );
                }
            }
            if let Some((key, pt)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.points,
                    ArenaKind::Points,
                    *key,
                    Arc::clone(pt),
                    &mut manifest,
                );
                self.state.point_units.insert(slot, Arc::new(res));
            } else {
                self.state.point_units.remove(slot);
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step);
            }
        }

        for (slot, res) in vertex_results {
            if let Some(old) = self.state.vertex_units.get(slot).cloned() {
                if let Some((old_key, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.vertices,
                        ArenaKind::Vertices,
                        *old_key,
                        &mut manifest,
                    );
                }
            }
            if let Some((key, v)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.vertices,
                    ArenaKind::Vertices,
                    *key,
                    Arc::clone(v),
                    &mut manifest,
                );
                self.state.vertex_units.insert(slot, Arc::new(res));
            } else {
                self.state.vertex_units.remove(slot);
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step);
            }
        }

        for (slot, res_opt) in surface_results {
            if let Some(old) = self.state.surface_units.remove(slot) {
                self.state.unit_trace_totals.remove_trace(&old.trace);
                self.state.stats.remove(&old.stats);
                if let Some(face_stat) = &old.unknown_face_stat {
                    let old_applied = self
                        .state
                        .surface_unit_face_count_applied
                        .remove(slot)
                        .unwrap_or(0);
                    apply_unknown_face_stat(
                        &mut self.state.stats,
                        face_stat,
                        usize::try_from(old_applied).unwrap_or(0),
                        false,
                    );
                } else {
                    self.state.surface_unit_face_count_applied.remove(slot);
                }
                for (k, _) in &old.surfaces {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.surfaces,
                        ArenaKind::Surfaces,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.curves {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.curves,
                        ArenaKind::Curves,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.procedural_surfaces {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.procedural_surfaces,
                        ArenaKind::ProceduralSurfaces,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.procedural_curves {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.procedural_curves,
                        ArenaKind::ProceduralCurves,
                        *k,
                        &mut manifest,
                    );
                }
            }
            if let Some(res) = res_opt {
                self.state.unit_trace_totals.add_trace(&res.trace);
                self.state.stats.merge(&res.stats);
                if let Some(face_stat) = &res.unknown_face_stat {
                    let fc = self
                        .state
                        .graph
                        .face_surface_counts
                        .get(slot)
                        .copied()
                        .unwrap_or(0);
                    apply_unknown_face_stat(
                        &mut self.state.stats,
                        face_stat,
                        usize::try_from(fc).unwrap_or(0),
                        true,
                    );
                    if fc > 0 {
                        self.state.surface_unit_face_count_applied.insert(slot, fc);
                    }
                }
                for (k, s) in &res.surfaces {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.surfaces,
                        ArenaKind::Surfaces,
                        *k,
                        Arc::clone(s),
                        &mut manifest,
                    );
                }
                for (k, c) in &res.curves {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.curves,
                        ArenaKind::Curves,
                        *k,
                        Arc::clone(c),
                        &mut manifest,
                    );
                }
                for (k, ps) in &res.procedural_surfaces {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.procedural_surfaces,
                        ArenaKind::ProceduralSurfaces,
                        *k,
                        Arc::clone(ps),
                        &mut manifest,
                    );
                }
                for (k, pc) in &res.procedural_curves {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.procedural_curves,
                        ArenaKind::ProceduralCurves,
                        *k,
                        Arc::clone(pc),
                        &mut manifest,
                    );
                }
                let mut dyn_mask = 0_u8;
                if res.undecoded_carrier {
                    dyn_mask |= PassthroughTriggerMask::UNDECODED_CARRIER;
                }
                if res.cached_unknown_proc_surface {
                    dyn_mask |= PassthroughTriggerMask::CACHED_UNKNOWN_PROC_SURFACE;
                }
                self.state.unknowns.set_dynamic_triggers(slot, dyn_mask);
                dirty_unknown_slots.insert(slot);
                self.state.surface_units.insert(slot, Arc::new(res));
            } else {
                self.state.unknowns.set_dynamic_triggers(slot, 0);
                dirty_unknown_slots.insert(slot);
            }
            // Invalidate faces using this surface so Subphase 3a sees updated inward_normal/surface!
            if let Some(faces) = self.state.graph.surface_faces.get(slot) {
                for f in faces.iter() {
                    delta.dirty_faces.push(f);
                }
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step);
            }
        }
        sort_dedup(&mut delta.dirty_faces);

        let mut dirty_restate_pcurves = FastSet::default();
        let mut coedges_added = false;
        let mut curves_added = false;
        for (slot, res_opt) in pcurve_results {
            let old_decoded = self
                .state
                .raw_pcurve_units
                .get(slot)
                .is_some_and(|u| u.pcurve_decoded);
            if let Some(old) = self.state.raw_pcurve_units.remove(slot) {
                self.state.unit_trace_totals.remove_trace(&old.trace);
                if old.undecoded_uses > 0 {
                    stats_sub_kind(
                        &mut self.state.stats.undecoded_pcurve_kinds,
                        &old.head_name,
                        old.undecoded_uses,
                    );
                }
                if let Some((k, _)) = &old.raw_pcurve {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.pcurves,
                        ArenaKind::Pcurves,
                        *k,
                        &mut manifest,
                    );
                }
            }
            let new_decoded = res_opt.as_ref().is_some_and(|r| r.pcurve_decoded);
            if let Some(res) = res_opt {
                self.state.unit_trace_totals.add_trace(&res.trace);
                if res.undecoded_uses > 0 {
                    stats_add_kind(
                        &mut self.state.stats.undecoded_pcurve_kinds,
                        &res.head_name,
                        res.undecoded_uses,
                    );
                }
                if let Some((k, pc)) = &res.raw_pcurve {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.pcurves,
                        ArenaKind::Pcurves,
                        *k,
                        Arc::clone(pc),
                        &mut manifest,
                    );
                }
                self.state.raw_pcurve_units.insert(slot, Arc::new(res));
            }
            // Invalidate ALL referencing coedges whenever `PcurveDecoded` or raw pcurve changed!
            if old_decoded != new_decoded || new_decoded {
                if let Some(coedges) = self.state.graph.pcurve_coedges_rev.get(slot) {
                    for ce in coedges.iter() {
                        delta.dirty_coedges.push(ce);
                        coedges_added = true;
                        if let Some(e) = self.state.graph.ref_at_slot(ce, 6) {
                            if let Some(cv) = self.state.graph.ref_at_slot(e, 8) {
                                delta.dirty_curves.push(cv);
                                curves_added = true;
                            }
                        }
                    }
                }
            }
            dirty_restate_pcurves.insert(slot);
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step);
            }
        }
        if coedges_added {
            sort_dedup(&mut delta.dirty_coedges);
        }
        if curves_added {
            sort_dedup(&mut delta.dirty_curves);
        }

        // -------------------------------------------------------------------
        // Subphase 2 (Parallel, consumes Subphase 1): CurveUnit & SavedEdgeUnit
        // -------------------------------------------------------------------
        let dirty_curves = &delta.dirty_curves;
        let dirty_saved_edges = &delta.dirty_saved_edges;

        // Record wave provenance for Subphase 2 inputs from Subphase 1 (e.g. T21!).
        if let Some(step) = wave_step {
            for &cv in dirty_curves {
                if let Some(edges) = self.state.graph.curve_edges_rev.get(cv) {
                    for e in edges.iter() {
                        if let Some(uses) = self.state.graph.edge_face_uses.get(e) {
                            for u in uses.iter() {
                                if let Some(sr) = u.surface_slot {
                                    let src = wave_tracker.source_of(
                                        SubphaseId::Subphase1LeavesAndRawCarriers,
                                        sr,
                                        step,
                                    );
                                    manifest.record_input_source(
                                        SubphaseId::Subphase2CurvesAndSavedEdges,
                                        sr,
                                        src,
                                    );
                                }
                                if let Some(pc) = u.pcurve_slot {
                                    let src = wave_tracker.source_of(
                                        SubphaseId::Subphase1LeavesAndRawCarriers,
                                        pc,
                                        step,
                                    );
                                    manifest.record_input_source(
                                        SubphaseId::Subphase2CurvesAndSavedEdges,
                                        pc,
                                        src,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        let (curve_results, saved_edge_results) = if effective_workers > 1 {
            let graph = &self.state.graph;
            let surface_units = &self.state.surface_units;
            let pcurve_units = &self.state.raw_pcurve_units;
            let token_table = input.token_table;
            let minter_ref = &minter;
            let cs = parallel_map(
                dirty_curves,
                effective_workers,
                &checkpoint,
                |local_ctx, &cv| {
                    Ok((
                        cv,
                        compute_curve_unit(
                            local_ctx,
                            graph,
                            cv,
                            (token_table, None, minter_ref),
                            |si| surface_units.get(si).and_then(|u| u.raw_geometry.as_ref()),
                            |pi| pcurve_units.get(pi).and_then(|u| u.raw_nurbs.as_ref()),
                        )?,
                    ))
                },
            )?;
            let sv = parallel_map(
                dirty_saved_edges,
                effective_workers,
                &checkpoint,
                |_, &e| Ok((e, compute_saved_edge_unit(graph, e, minter_ref)?)),
            )?;
            (cs, sv)
        } else {
            let surface_units = &self.state.surface_units;
            let pcurve_units = &self.state.raw_pcurve_units;
            let cs = dirty_curves
                .iter()
                .map(|&cv| {
                    let local_arena = DecodeArena::new();
                    let local_ctx = checkpoint.resume(&local_arena);
                    Ok((
                        cv,
                        compute_curve_unit(
                            &local_ctx,
                            &self.state.graph,
                            cv,
                            (input.token_table, input.shared, &minter),
                            |si| surface_units.get(si).and_then(|u| u.raw_geometry.as_ref()),
                            |pi| pcurve_units.get(pi).and_then(|u| u.raw_nurbs.as_ref()),
                        )?,
                    ))
                })
                .collect::<Result<Vec<_>, CodecError>>()?;
            let sv = dirty_saved_edges
                .iter()
                .map(|&e| Ok((e, compute_saved_edge_unit(&self.state.graph, e, &minter)?)))
                .collect::<Result<Vec<_>, CodecError>>()?;
            (cs, sv)
        };

        // Fold Subphase 2 results into persistent arenas.
        for (cv_slot, res) in curve_results {
            if let Some(old) = self.state.curve_units.remove(cv_slot) {
                self.state.unit_trace_totals.remove_trace(&old.trace);
                self.state.stats.remove(&old.stats);
                for (k, _) in &old.curves {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.curves,
                        ArenaKind::Curves,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.surfaces {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.surfaces,
                        ArenaKind::Surfaces,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.procedural_surfaces {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.procedural_surfaces,
                        ArenaKind::ProceduralSurfaces,
                        *k,
                        &mut manifest,
                    );
                }
                for (k, _) in &old.procedural_curves {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.procedural_curves,
                        ArenaKind::ProceduralCurves,
                        *k,
                        &mut manifest,
                    );
                }
            }
            let active = res.curve_decoded || res.sticky_undecoded;
            if active {
                self.state.unit_trace_totals.add_trace(&res.trace);
                self.state.stats.merge(&res.stats);
                for (k, c) in &res.curves {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.curves,
                        ArenaKind::Curves,
                        *k,
                        Arc::clone(c),
                        &mut manifest,
                    );
                }
                for (k, s) in &res.surfaces {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.surfaces,
                        ArenaKind::Surfaces,
                        *k,
                        Arc::clone(s),
                        &mut manifest,
                    );
                }
                for (k, ps) in &res.procedural_surfaces {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.procedural_surfaces,
                        ArenaKind::ProceduralSurfaces,
                        *k,
                        Arc::clone(ps),
                        &mut manifest,
                    );
                }
                for (k, pc) in &res.procedural_curves {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.procedural_curves,
                        ArenaKind::ProceduralCurves,
                        *k,
                        Arc::clone(pc),
                        &mut manifest,
                    );
                }
                let dyn_mask = if res.sticky_undecoded {
                    PassthroughTriggerMask::UNDECODED_CARRIER
                } else {
                    0
                };
                self.state.unknowns.set_dynamic_triggers(cv_slot, dyn_mask);
                dirty_unknown_slots.insert(cv_slot);
                self.state.curve_units.insert(cv_slot, Arc::new(res));
            } else {
                self.state.unknowns.set_dynamic_triggers(cv_slot, 0);
                dirty_unknown_slots.insert(cv_slot);
            }
            if let Some(edges) = self.state.graph.curve_edges_rev.get(cv_slot) {
                for e in edges.iter() {
                    delta.dirty_edges.push(e);
                    delta
                        .dirty_coedges
                        .extend(self.state.graph.curve_dependent_coedges(e));
                }
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase2CurvesAndSavedEdges, cv_slot, step);
            }
        }
        sort_dedup(&mut delta.dirty_edges);
        sort_dedup(&mut delta.dirty_coedges);

        for (edge_slot, res) in saved_edge_results {
            if let Some(old) = self.state.saved_edge_units.remove(edge_slot) {
                if let Some((k, _)) = &old.body {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.bodies,
                        ArenaKind::Bodies,
                        *k,
                        &mut manifest,
                    );
                }
                if let Some((k, _)) = &old.region {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.regions,
                        ArenaKind::Regions,
                        *k,
                        &mut manifest,
                    );
                }
                if let Some((k, _)) = &old.shell {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.shells,
                        ArenaKind::Shells,
                        *k,
                        &mut manifest,
                    );
                }
            }
            if res.body.is_some() {
                if let Some((k, b)) = &res.body {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.bodies,
                        ArenaKind::Bodies,
                        *k,
                        Arc::clone(b),
                        &mut manifest,
                    );
                }
                if let Some((k, r)) = &res.region {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.regions,
                        ArenaKind::Regions,
                        *k,
                        Arc::clone(r),
                        &mut manifest,
                    );
                }
                if let Some((k, s)) = &res.shell {
                    AsmPagedArenas::set(
                        &mut self.state.arenas.shells,
                        ArenaKind::Shells,
                        *k,
                        Arc::clone(s),
                        &mut manifest,
                    );
                }
                self.state.saved_edge_units.insert(edge_slot, Arc::new(res));
            }
        }

        // -------------------------------------------------------------------
        // Subphase 3a (Parallel, honors `workers`): Edge, Coedge, Loop, Face
        // -------------------------------------------------------------------
        let dirty_edges = &delta.dirty_edges;
        let dirty_coedges = &delta.dirty_coedges;
        let dirty_loops = &delta.dirty_loops;
        let dirty_faces = &delta.dirty_faces;

        if let Some(step) = wave_step {
            for &e in dirty_edges {
                if let Some(cv) = self.state.graph.ref_at_slot(e, 8) {
                    let src =
                        wave_tracker.source_of(SubphaseId::Subphase2CurvesAndSavedEdges, cv, step);
                    manifest.record_input_source(SubphaseId::Subphase3aTopology, cv, src);
                }
            }
            for &ce in dirty_coedges {
                if let Some(pc) = self.state.graph.record(ce).and_then(coedge_pcurve_ref) {
                    let src =
                        wave_tracker.source_of(SubphaseId::Subphase1LeavesAndRawCarriers, pc, step);
                    manifest.record_input_source(SubphaseId::Subphase3aTopology, pc, src);
                }
            }
            for &f in dirty_faces {
                if let Some(sr) = self.state.graph.ref_at_slot(f, 7) {
                    let src =
                        wave_tracker.source_of(SubphaseId::Subphase1LeavesAndRawCarriers, sr, step);
                    manifest.record_input_source(SubphaseId::Subphase3aTopology, sr, src);
                }
            }
        }

        let (edge_results, coedge_results, loop_results, face_results) = {
            let graph = &self.state.graph;
            let curve_units = &self.state.curve_units;
            let raw_pcurve_units = &self.state.raw_pcurve_units;
            let surface_units = &self.state.surface_units;
            let token_table = input.token_table;
            let minter_ref = &minter;
            let edges = parallel_map(dirty_edges, effective_workers, &checkpoint, |_, &e| {
                let cv_unit = graph
                    .ref_at_slot(e, 8)
                    .and_then(|cv| curve_units.get(cv).map(Arc::as_ref));
                Ok((e, compute_edge_unit(graph, e, cv_unit, minter_ref)?))
            })?;
            let coedges = parallel_map(
                dirty_coedges,
                effective_workers,
                &checkpoint,
                |lctx, &ce| {
                    let pc_unit = graph
                        .record(ce)
                        .and_then(coedge_pcurve_ref)
                        .and_then(|pc| raw_pcurve_units.get(pc).map(Arc::as_ref));
                    Ok((
                        ce,
                        compute_coedge_unit(
                            lctx,
                            graph,
                            ce,
                            pc_unit,
                            token_table,
                            save_format_major,
                            minter_ref,
                        )?,
                    ))
                },
            )?;
            let loops = parallel_map(dirty_loops, effective_workers, &checkpoint, |_, &lp| {
                Ok((lp, compute_loop_unit(graph, lp, minter_ref)))
            })?;
            let faces = parallel_map(dirty_faces, effective_workers, &checkpoint, |lctx, &f| {
                let su = graph
                    .ref_at_slot(f, 7)
                    .and_then(|s| surface_units.get(s).map(Arc::as_ref));
                Ok((f, compute_face_unit(lctx, graph, f, su, minter_ref)?))
            })?;
            (edges, coedges, loops, faces)
        };

        let mut face_name_delta_bytes: i128 = 0;
        let mut dirty_bodies_for_kind = FastSet::default();
        let mut dirty_post_edges = FastSet::default();

        // Fold Edges.
        for (e_slot, res) in edge_results {
            if let Some(old) = self.state.edge_units.remove(e_slot) {
                if old.dangling_curve_stat {
                    stats_sub_kind(
                        &mut self.state.stats.procedural_curve_kinds,
                        "dangling-reference",
                        1,
                    );
                }
                if old.tedge_tol_unresolved {
                    stats_sub_kind(
                        &mut self.state.stats.other_record_kinds,
                        crate::brep::stats::TEDGE_TOLERANCE_UNRESOLVED,
                        1,
                    );
                }
                if let Some((k, _)) = &old.raw_edge {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.edges,
                        ArenaKind::Edges,
                        *k,
                        &mut manifest,
                    );
                }
                if let Some((k, _)) = &old.undecoded_edge {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.undecoded_procedural_curve_edges,
                        ArenaKind::UndecodedProceduralCurveEdges,
                        *k,
                        &mut manifest,
                    );
                }
                if let Some((k, _)) = &old.approximated_edge {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.approximated_procedural_curve_edges,
                        ArenaKind::ApproximatedProceduralCurveEdges,
                        *k,
                        &mut manifest,
                    );
                }
            }
            if res.dangling_curve_stat {
                stats_add_kind(
                    &mut self.state.stats.procedural_curve_kinds,
                    "dangling-reference",
                    1,
                );
            }
            if res.tedge_tol_unresolved {
                stats_add_kind(
                    &mut self.state.stats.other_record_kinds,
                    crate::brep::stats::TEDGE_TOLERANCE_UNRESOLVED,
                    1,
                );
            }
            if let Some((k, edge)) = &res.raw_edge {
                AsmPagedArenas::set(
                    &mut self.state.arenas.edges,
                    ArenaKind::Edges,
                    *k,
                    Arc::clone(edge),
                    &mut manifest,
                );
            }
            if let Some((k, ue)) = &res.undecoded_edge {
                AsmPagedArenas::set(
                    &mut self.state.arenas.undecoded_procedural_curve_edges,
                    ArenaKind::UndecodedProceduralCurveEdges,
                    *k,
                    Arc::clone(ue),
                    &mut manifest,
                );
            }
            if let Some((k, ae)) = &res.approximated_edge {
                AsmPagedArenas::set(
                    &mut self.state.arenas.approximated_procedural_curve_edges,
                    ArenaKind::ApproximatedProceduralCurveEdges,
                    *k,
                    Arc::clone(ae),
                    &mut manifest,
                );
            }
            if res.raw_edge.is_some() || res.dangling_curve_stat || res.tedge_tol_unresolved {
                self.state.edge_units.insert(e_slot, Arc::new(res));
            }
            dirty_post_edges.insert(e_slot);
            if let Some(coedges) = self.state.graph.edge_coedges_rev.get(e_slot) {
                for ce in coedges.iter() {
                    if let Some(cu) = self.state.coedge_units.get(ce) {
                        if let Some(pc) = cu.pcurve_slot {
                            dirty_restate_pcurves.insert(pc);
                        }
                    }
                }
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase3aTopology, e_slot, step);
            }
        }

        // Fold Coedges (reads `old_lp` & `old_edge` strictly from `old.raw_coedge`
        // rather than post-Subphase-0 `graph` so reparenting/deletion updates
        // BOTH old and new bodies' `BodyKindAcc` cleanly!).
        for (ce_slot, res) in coedge_results {
            if let Some(old) = self.state.coedge_units.remove(ce_slot) {
                self.state.stats.remove(&old.stats);
                if let Some(old_pc) = old.pcurve_slot {
                    dirty_restate_pcurves.insert(old_pc);
                }
                self.unlink_coedge_body_contrib(ce_slot, &mut dirty_bodies_for_kind);
                if let Some((k, _)) = &old.raw_coedge {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.coedges,
                        ArenaKind::Coedges,
                        *k,
                        &mut manifest,
                    );
                    if let Some(old_lp) = old.owner_loop_slot {
                        Self::remove_from_set_map(
                            &mut self.state.loop_emitted_coedges,
                            old_lp,
                            ce_slot,
                        );
                    }
                    if let Some(old_edge) = old.edge_slot {
                        Self::remove_from_set_map(
                            &mut self.state.edge_emitted_coedges,
                            old_edge,
                            ce_slot,
                        );
                    }
                }
                if let Some((k, _)) = &old.use_curve {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.curves,
                        ArenaKind::Curves,
                        *k,
                        &mut manifest,
                    );
                }
            }
            if let Some(pc) = res.pcurve_slot {
                dirty_restate_pcurves.insert(pc);
            }
            if let Some((k, coedge)) = &res.raw_coedge {
                AsmPagedArenas::set(
                    &mut self.state.arenas.coedges,
                    ArenaKind::Coedges,
                    *k,
                    Arc::clone(coedge),
                    &mut manifest,
                );
                if let Some(lp) = res.owner_loop_slot {
                    Self::insert_into_set_map(&mut self.state.loop_emitted_coedges, lp, ce_slot);
                }
                if let Some(edge_slot) = res.edge_slot {
                    Self::insert_into_set_map(
                        &mut self.state.edge_emitted_coedges,
                        edge_slot,
                        ce_slot,
                    );
                }
            }
            if let Some((k, uc)) = &res.use_curve {
                AsmPagedArenas::set(
                    &mut self.state.arenas.curves,
                    ArenaKind::Curves,
                    *k,
                    Arc::clone(uc),
                    &mut manifest,
                );
            }
            if res.raw_coedge.is_some() {
                self.state.stats.merge(&res.stats);
                self.state.coedge_units.insert(ce_slot, Arc::new(res));
                self.bind_coedge_body_contrib(ce_slot, &mut dirty_bodies_for_kind);
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase3aTopology, ce_slot, step);
            }
        }

        // Fold Loops.
        for (lp_slot, res) in loop_results {
            let mut old_face_opt = None;
            if let Some(old) = self.state.loop_units.remove(lp_slot) {
                if let Some((k, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.loops,
                        ArenaKind::Loops,
                        *k,
                        &mut manifest,
                    );
                    old_face_opt = old.face_slot;
                    if let Some(old_face) = old_face_opt {
                        Self::remove_from_set_map(
                            &mut self.state.face_emitted_loops,
                            old_face,
                            lp_slot,
                        );
                    }
                }
            }
            let mut new_face_opt = None;
            if let Some((k, lp)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.loops,
                    ArenaKind::Loops,
                    *k,
                    Arc::clone(lp),
                    &mut manifest,
                );
                new_face_opt = res.face_slot;
                if let Some(face_slot) = new_face_opt {
                    Self::insert_into_set_map(
                        &mut self.state.face_emitted_loops,
                        face_slot,
                        lp_slot,
                    );
                }
                self.state.loop_units.insert(lp_slot, Arc::new(res));
            }
            if old_face_opt != new_face_opt {
                self.rebind_loop_coedges_body(lp_slot, &mut dirty_bodies_for_kind);
            }
            // Invalidate pcurves on coedges of this loop for Subphase 4a!
            if let Some(coedges) = self.state.graph.loop_coedges_rev.get(lp_slot) {
                for ce in coedges.iter() {
                    if let Some(cu) = self.state.coedge_units.get(ce) {
                        if let Some(pc) = cu.pcurve_slot {
                            dirty_restate_pcurves.insert(pc);
                        }
                    }
                }
            }
        }

        // Fold Faces.
        for (f_slot, res) in face_results {
            let old_face_body = self.unlink_face_body_contrib(f_slot, &mut dirty_bodies_for_kind);
            if let Some(old) = self.state.face_units.remove(f_slot) {
                face_name_delta_bytes -= i128::from(old.name_retained_bytes);
                if let Some((k, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.faces,
                        ArenaKind::Faces,
                        *k,
                        &mut manifest,
                    );
                    if let Some(old_shell) = old.shell_slot {
                        Self::remove_from_set_map(
                            &mut self.state.shell_emitted_faces,
                            old_shell,
                            f_slot,
                        );
                    }
                }
                if let Some((k, _)) = &old.unbounded {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.unbounded_faces,
                        ArenaKind::UnboundedFaces,
                        *k,
                        &mut manifest,
                    );
                }
            }
            face_name_delta_bytes += i128::from(res.name_retained_bytes);
            if let Some((k, face)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.faces,
                    ArenaKind::Faces,
                    *k,
                    Arc::clone(face),
                    &mut manifest,
                );
                if let Some(shell_slot) = res.shell_slot {
                    Self::insert_into_set_map(
                        &mut self.state.shell_emitted_faces,
                        shell_slot,
                        f_slot,
                    );
                }
            }
            if let Some((k, ub)) = &res.unbounded {
                AsmPagedArenas::set(
                    &mut self.state.arenas.unbounded_faces,
                    ArenaKind::UnboundedFaces,
                    *k,
                    Arc::clone(ub),
                    &mut manifest,
                );
            }
            let mut new_face_body = None;
            if res.emitted.is_some() {
                self.state.face_units.insert(f_slot, Arc::new(res));
                new_face_body = self.bind_face_body_contrib(f_slot, &mut dirty_bodies_for_kind);
            }
            if old_face_body != new_face_body {
                self.rebind_face_coedges_body(f_slot, &mut dirty_bodies_for_kind);
            }
            // Invalidate pcurves on this face for Subphase 4a (`Loop -> Face -> Surface` dep!).
            if let Some(walk) = self.state.graph.face_walks.get(f_slot) {
                for &(pc, _) in walk.pcurve_uses.iter() {
                    dirty_restate_pcurves.insert(pc);
                }
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase3aTopology, f_slot, step);
            }
        }
        if face_name_delta_bytes > 0 {
            let bytes = u64::try_from(face_name_delta_bytes).map_err(|_| {
                CodecError::malformed("ASM face attribute name byte delta exceeds u64")
            })?;
            self.state.unit_trace_totals.add_retained_bytes(bytes);
        } else if face_name_delta_bytes < 0 {
            let bytes = u64::try_from(-face_name_delta_bytes).map_err(|_| {
                CodecError::malformed("ASM face attribute name byte delta exceeds u64")
            })?;
            self.state.unit_trace_totals.remove_retained_bytes(bytes);
        }

        // -------------------------------------------------------------------
        // Subphase 3b (Parallel Contrib -> Seq Fold): Shells, Regions, Bodies
        // -------------------------------------------------------------------
        let dirty_shells = &delta.dirty_shells;
        let mut dirty_regions: FastSet<i64> = delta.dirty_regions.iter().copied().collect();
        let mut dirty_bodies: FastSet<i64> = delta.dirty_bodies.iter().copied().collect();

        if let Some(step) = wave_step {
            for &sh in dirty_shells {
                if let Some(faces) = self.state.graph.shell_faces.get(sh) {
                    for &f in faces.iter() {
                        let src = wave_tracker.source_of(SubphaseId::Subphase3aTopology, f, step);
                        manifest.record_input_source(SubphaseId::Subphase3bContainers, f, src);
                    }
                }
            }
        }

        let shell_outcomes = {
            let graph = &self.state.graph;
            let minter_ref = &minter;
            parallel_map(dirty_shells, effective_workers, &checkpoint, |_, &sh| {
                Ok((sh, compute_shell_unit(graph, sh, minter_ref)))
            })?
        };

        for (shell_slot, outcome) in shell_outcomes {
            let old_shell_body =
                self.unlink_shell_body_contrib(shell_slot, &mut dirty_bodies_for_kind);
            let old = self.state.shell_units.remove(shell_slot);
            if let Some(old_outcome) = old {
                if let ShellUnitOutcome::Emitted {
                    order_key,
                    region_slot: old_reg,
                    ..
                } = *old_outcome
                {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.shells,
                        ArenaKind::Shells,
                        order_key,
                        &mut manifest,
                    );
                    self.state.chain_order_shell_faces.remove(shell_slot);
                    Self::remove_from_set_map(
                        &mut self.state.region_emitted_shells,
                        old_reg,
                        shell_slot,
                    );
                    dirty_regions.insert(old_reg);
                }
            }

            let mut new_shell_body = None;
            match &outcome {
                ShellUnitOutcome::Emitted {
                    order_key,
                    shell,
                    region_slot: reg,
                    chain_order_faces,
                } => {
                    // Clear any prior `Pass::Shells` unknown if shell transitioned back to Emitted!
                    let local_arena = DecodeArena::new();
                    let local_ctx = checkpoint.resume(&local_arena);
                    let (old_k, _) = self.state.unknowns.sync_shell_unknown(
                        &local_ctx,
                        shell_slot,
                        None,
                        input.bytes,
                        &minter,
                    )?;
                    if let Some(k) = old_k {
                        AsmPagedArenas::remove(
                            &mut self.state.arenas.unknowns,
                            ArenaKind::Unknowns,
                            k,
                            &mut manifest,
                        );
                    }
                    let mut final_shell = (**shell).clone();
                    if self
                        .state
                        .shell_withheld_faces
                        .get(shell_slot)
                        .is_some_and(|set| !set.is_empty())
                    {
                        final_shell.unstated = Some(Unstated::Members);
                    }
                    AsmPagedArenas::set(
                        &mut self.state.arenas.shells,
                        ArenaKind::Shells,
                        *order_key,
                        Arc::new(final_shell),
                        &mut manifest,
                    );
                    self.state
                        .chain_order_shell_faces
                        .insert(shell_slot, Arc::clone(chain_order_faces));
                    Self::insert_into_set_map(
                        &mut self.state.region_emitted_shells,
                        *reg,
                        shell_slot,
                    );
                    dirty_regions.insert(*reg);
                    self.state.shell_units.insert(shell_slot, Arc::new(outcome));
                    new_shell_body =
                        self.bind_shell_body_contrib(shell_slot, &mut dirty_bodies_for_kind);
                }
                ShellUnitOutcome::RetainedUnknown => {
                    // Emitted-shell -> `Pass::Shells` retained-unknown transition!
                    let rec = self.state.graph.record(shell_slot);
                    let local_arena = DecodeArena::new();
                    let local_ctx = checkpoint.resume(&local_arena);
                    let (old_k, new_entry) = self.state.unknowns.sync_shell_unknown(
                        &local_ctx,
                        shell_slot,
                        rec,
                        input.bytes,
                        &minter,
                    )?;
                    if let Some(entry) = new_entry {
                        AsmPagedArenas::set(
                            &mut self.state.arenas.unknowns,
                            ArenaKind::Unknowns,
                            entry.order_key(),
                            Arc::clone(entry.record()),
                            &mut manifest,
                        );
                    } else if let Some(k) = old_k {
                        AsmPagedArenas::remove(
                            &mut self.state.arenas.unknowns,
                            ArenaKind::Unknowns,
                            k,
                            &mut manifest,
                        );
                    }
                    self.state.shell_units.insert(shell_slot, Arc::new(outcome));
                    if let Some(reg) = self.state.graph.ref_at_slot(shell_slot, 7) {
                        dirty_regions.insert(reg);
                    }
                }
                ShellUnitOutcome::Absent => {
                    let local_arena = DecodeArena::new();
                    let local_ctx = checkpoint.resume(&local_arena);
                    let (old_k, _) = self.state.unknowns.sync_shell_unknown(
                        &local_ctx,
                        shell_slot,
                        None,
                        input.bytes,
                        &minter,
                    )?;
                    if let Some(k) = old_k {
                        AsmPagedArenas::remove(
                            &mut self.state.arenas.unknowns,
                            ArenaKind::Unknowns,
                            k,
                            &mut manifest,
                        );
                    }
                }
            }
            if old_shell_body != new_shell_body {
                self.rebind_shell_subtree_body(shell_slot, &mut dirty_bodies_for_kind);
            }
        }

        let dirty_regions_vec = into_sorted_vec(dirty_regions);
        let region_results = {
            let graph = &self.state.graph;
            let shell_units = &self.state.shell_units;
            let minter_ref = &minter;
            parallel_map(
                &dirty_regions_vec,
                effective_workers,
                &checkpoint,
                |_, &r| {
                    let res = compute_region_unit(
                        graph,
                        r,
                        |s| {
                            matches!(
                                shell_units.get(s).map(Arc::as_ref),
                                Some(ShellUnitOutcome::Emitted { .. })
                            )
                        },
                        minter_ref,
                    );
                    Ok((r, res))
                },
            )?
        };

        for (reg_slot, res) in region_results {
            let mut old_reg_body = None;
            if let Some(old) = self.state.region_units.remove(reg_slot) {
                old_reg_body = old.owner_body;
                if let Some((k, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.regions,
                        ArenaKind::Regions,
                        *k,
                        &mut manifest,
                    );
                }
                if let Some(old_body) = old.owner_body {
                    Self::remove_from_set_map(
                        &mut self.state.body_emitted_regions,
                        old_body,
                        reg_slot,
                    );
                    dirty_bodies_for_kind.insert(old_body);
                }
            }
            let new_reg_body = if res.emitted.is_some() {
                res.owner_body
            } else {
                None
            };
            if let Some((k, reg)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.regions,
                    ArenaKind::Regions,
                    *k,
                    Arc::clone(reg),
                    &mut manifest,
                );
                if let Some(body) = res.owner_body {
                    Self::insert_into_set_map(&mut self.state.body_emitted_regions, body, reg_slot);
                    dirty_bodies.insert(body);
                    dirty_bodies_for_kind.insert(body);
                }
                self.state.region_units.insert(reg_slot, Arc::new(res));
            }
            if old_reg_body != new_reg_body {
                if let Some(shells) = self.state.region_emitted_shells.get(reg_slot).cloned() {
                    for sh in shells.iter() {
                        self.unlink_shell_body_contrib(sh, &mut dirty_bodies_for_kind);
                        self.bind_shell_body_contrib(sh, &mut dirty_bodies_for_kind);
                        self.rebind_shell_subtree_body(sh, &mut dirty_bodies_for_kind);
                    }
                }
            }
        }

        let dirty_bodies_vec = into_sorted_vec(dirty_bodies);
        let body_results = {
            let graph = &self.state.graph;
            let stream = input.stream;
            let minter_ref = &minter;
            parallel_map(
                &dirty_bodies_vec,
                effective_workers,
                &checkpoint,
                |lctx, &b| Ok((b, compute_body_unit(lctx, graph, b, stream, minter_ref)?)),
            )?
        };

        let mut body_name_delta_bytes: i128 = 0;
        let mut keyed_bodies_changed = false;
        for (body_slot, res) in body_results {
            if let Some(old) = self.state.body_units.remove(body_slot) {
                body_name_delta_bytes -= i128::from(old.name_retained_bytes);
                if let Some((k, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.bodies,
                        ArenaKind::Bodies,
                        *k,
                        &mut manifest,
                    );
                    self.state.chain_order_body_regions.remove(body_slot);
                }
                if old.native_key.is_some() {
                    self.state.body_native_key_slots.remove(body_slot);
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.body_native_keys,
                        ArenaKind::BodyNativeKeys,
                        OrderKey::new(OrderPass::Containers, body_slot, 0),
                        &mut manifest,
                    );
                    keyed_bodies_changed = true;
                }
            }
            body_name_delta_bytes += i128::from(res.name_retained_bytes);
            if let Some((k, body)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.bodies,
                    ArenaKind::Bodies,
                    *k,
                    Arc::clone(body),
                    &mut manifest,
                );
                if let Some(regions) = &res.chain_order_regions {
                    self.state
                        .chain_order_body_regions
                        .insert(body_slot, Arc::clone(regions));
                }
                if let Some((_, nk)) = &res.native_key {
                    self.state
                        .body_native_key_slots
                        .insert(body_slot, Arc::new(nk.clone()));
                    keyed_bodies_changed = true;
                }
                self.state.body_units.insert(body_slot, Arc::new(res));
                dirty_bodies_for_kind.insert(body_slot);
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase3bContainers, body_slot, step);
            }
        }
        if body_name_delta_bytes > 0 {
            let bytes = u64::try_from(body_name_delta_bytes).map_err(|_| {
                CodecError::malformed("ASM body attribute name byte delta exceeds u64")
            })?;
            self.state.unit_trace_totals.add_retained_bytes(bytes);
        } else if body_name_delta_bytes < 0 {
            let bytes = u64::try_from(-body_name_delta_bytes).map_err(|_| {
                CodecError::malformed("ASM body attribute name byte delta exceeds u64")
            })?;
            self.state.unit_trace_totals.remove_retained_bytes(bytes);
        }

        // Subphase 3b sequential fold: update global `body_native_keys` ordinals
        // whenever any keyed body was added, removed, or edited (handles T12
        // lower-index keyed body shifting later ordinals!).
        if keyed_bodies_changed {
            for (ordinal, (body_slot, raw_key)) in
                self.state.body_native_key_slots.iter().enumerate()
            {
                let ord_u32 = u32::try_from(ordinal).map_err(|_| {
                    CodecError::malformed("ASM native record index exceeds the u32 range")
                })?;
                let mut keyed = (**raw_key).clone();
                keyed.body_ordinal = ord_u32;
                let order_key = OrderKey::new(OrderPass::Containers, body_slot, 0);
                AsmPagedArenas::set(
                    &mut self.state.arenas.body_native_keys,
                    ArenaKind::BodyNativeKeys,
                    order_key,
                    Arc::new(keyed),
                    &mut manifest,
                );
            }
        }

        // -------------------------------------------------------------------
        // Subphase 4a (Parallel): PcurveRestate with COMPLETE reverse deps
        // -------------------------------------------------------------------
        // Ensure point/vertex/edge edits reach their coedges' pcurves!
        for &pt in &delta.dirty_points {
            if let Some(verts) = self.state.graph.point_vertices_rev.get(pt) {
                for v in verts.iter() {
                    if let Some(edges) = self.state.graph.vertex_edges_rev.get(v) {
                        for e in edges.iter() {
                            dirty_post_edges.insert(e);
                            if let Some(coedges) = self.state.graph.edge_coedges_rev.get(e) {
                                for ce in coedges.iter() {
                                    if let Some(cu) = self.state.coedge_units.get(ce) {
                                        if let Some(pc) = cu.pcurve_slot {
                                            dirty_restate_pcurves.insert(pc);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for &v in &delta.dirty_vertices {
            if let Some(edges) = self.state.graph.vertex_edges_rev.get(v) {
                for e in edges.iter() {
                    dirty_post_edges.insert(e);
                    if let Some(coedges) = self.state.graph.edge_coedges_rev.get(e) {
                        for ce in coedges.iter() {
                            if let Some(cu) = self.state.coedge_units.get(ce) {
                                if let Some(pc) = cu.pcurve_slot {
                                    dirty_restate_pcurves.insert(pc);
                                }
                            }
                        }
                    }
                }
            }
        }

        let dirty_restate_vec = into_sorted_vec(dirty_restate_pcurves);
        if let Some(step) = wave_step {
            for &pc in &dirty_restate_vec {
                let src =
                    wave_tracker.source_of(SubphaseId::Subphase1LeavesAndRawCarriers, pc, step);
                manifest.record_input_source(SubphaseId::Subphase4aPcurveRestate, pc, src);
            }
        }

        // First revert any previously restated coedges & traces for dirty pcurves.
        for &pc_slot in &dirty_restate_vec {
            if let Some(prev_ce_set) = self.state.restated_coedge_slots.remove(pc_slot) {
                for ce_slot in prev_ce_set.iter() {
                    if let Some(cu) = self.state.coedge_units.get(ce_slot) {
                        if let Some((k, raw_ce)) = &cu.raw_coedge {
                            AsmPagedArenas::set(
                                &mut self.state.arenas.coedges,
                                ArenaKind::Coedges,
                                *k,
                                Arc::clone(raw_ce),
                                &mut manifest,
                            );
                        }
                    }
                }
            }
            if let Some(old_trace) = self.state.pcurve_restate_traces.remove(pc_slot) {
                self.state.unit_trace_totals.remove_trace(&old_trace);
            }
        }

        let restate_results = {
            let graph = &self.state.graph;
            let raw_pcurve_units = &self.state.raw_pcurve_units;
            let coedge_units = &self.state.coedge_units;
            let lookups = RestateUnitLookups {
                loops: &self.state.loop_units,
                faces: &self.state.face_units,
                surfaces: &self.state.surface_units,
                edges: &self.state.edge_units,
                vertices: &self.state.vertex_units,
                points: &self.state.point_units,
            };
            parallel_map(
                &dirty_restate_vec,
                effective_workers,
                &checkpoint,
                |lctx, &pc_slot| {
                    let Some(raw_pc_unit) = raw_pcurve_units.get(pc_slot) else {
                        return Ok(None);
                    };
                    let Some((pc_order_key, raw_pcurve)) = &raw_pc_unit.raw_pcurve else {
                        return Ok(None);
                    };
                    let mut ref_coedges: Vec<(i64, &CoedgeUnitResult)> = Vec::new();
                    if let Some(ce_set) = graph.pcurve_coedges_rev.get(pc_slot) {
                        for ce_slot in ce_set.iter() {
                            if let Some(cu) = coedge_units.get(ce_slot) {
                                if cu.raw_coedge.is_some() {
                                    ref_coedges.push((ce_slot, cu.as_ref()));
                                }
                            }
                        }
                    }
                    let restate =
                        compute_pcurve_restate(lctx, raw_pcurve, &ref_coedges, resabs, &lookups)?;
                    Ok(Some((pc_slot, *pc_order_key, restate)))
                },
            )?
        };

        for (pc_slot, pc_order_key, restate) in restate_results.into_iter().flatten() {
            self.state.unit_trace_totals.add_trace(&restate.trace);
            self.state
                .pcurve_restate_traces
                .insert(pc_slot, restate.trace);

            AsmPagedArenas::set(
                &mut self.state.arenas.pcurves,
                ArenaKind::Pcurves,
                pc_order_key,
                restate.restated_pcurve,
                &mut manifest,
            );
            let mut new_restated = SmallRevSet::new();
            for (ce_slot, ce_key, updated_ce) in restate.restated_coedges {
                new_restated.insert(ce_slot);
                AsmPagedArenas::set(
                    &mut self.state.arenas.coedges,
                    ArenaKind::Coedges,
                    ce_key,
                    updated_ce,
                    &mut manifest,
                );
            }
            if !new_restated.is_empty() {
                self.state
                    .restated_coedge_slots
                    .insert(pc_slot, new_restated);
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase4aPcurveRestate, pc_slot, step);
            }
        }

        // -------------------------------------------------------------------
        // Subphase 4b (Parallel Contrib -> Seq Fold): Attribute arbitration
        // -------------------------------------------------------------------
        self.run_subphase4b_attributes(
            &delta,
            &minter,
            effective_workers,
            &checkpoint,
            (wave_step, wave_tracker),
            &mut manifest,
        )?;

        // -------------------------------------------------------------------
        // Subphase 4c (Parallel Contrib -> Seq Fold): Complete edge predicates,
        //             O(1) BodyKind fold, edge clamping, PassthroughUnknownTracker,
        //             withheld `bytes_in` + `shell.unstated`
        // -------------------------------------------------------------------
        let dirty_post_edges_vec = into_sorted_vec(dirty_post_edges);
        if let Some(step) = wave_step {
            for &e in &dirty_post_edges_vec {
                let src = wave_tracker.source_of(SubphaseId::Subphase3aTopology, e, step);
                manifest.record_input_source(SubphaseId::Subphase4cPostEmitAndKinds, e, src);
            }
        }

        let post_edge_results = {
            let graph = &self.state.graph;
            let edge_units = &self.state.edge_units;
            let vertex_units = &self.state.vertex_units;
            let point_units = &self.state.point_units;
            let curve_units = &self.state.curve_units;
            let minter_ref = &minter;
            parallel_map(
                &dirty_post_edges_vec,
                effective_workers,
                &checkpoint,
                |_, &e_slot| {
                    let now_collapsed = is_edge_collapsed(graph, e_slot);
                    let Some(edge_unit) = edge_units.get(e_slot) else {
                        return Ok((e_slot, now_collapsed, None));
                    };
                    let Some((e_key, raw_edge)) = &edge_unit.raw_edge else {
                        return Ok((e_slot, now_collapsed, None));
                    };
                    let mut final_edge = (**raw_edge).clone();
                    let point_edge = compute_point_edge_carrier(
                        graph,
                        e_slot,
                        &final_edge,
                        |v_id| {
                            let v_slot = parse_entity_slot(v_id.as_str())?;
                            let v_unit = vertex_units.get(v_slot)?;
                            let (_, vertex) = v_unit.emitted.as_ref()?;
                            let p_slot = parse_entity_slot(vertex.point.as_str())?;
                            let p_unit = point_units.get(p_slot)?;
                            let (_, pt) = p_unit.emitted.as_ref()?;
                            Some(pt.position())
                        },
                        minter_ref,
                    );
                    let pe_curve = if let Some((curve_id, curve)) = point_edge {
                        final_edge.carrier = EdgeCarrier::Curve(curve_id);
                        Some(Arc::new(curve))
                    } else {
                        None
                    };
                    if let Some(curve_id) = final_edge.curve() {
                        let curve_arc = find_emitted_curve_in(curve_units, curve_id);
                        if let Some(clamped) =
                            clamp_single_edge_to_curve(&final_edge, curve_arc.as_deref())?
                        {
                            final_edge = clamped;
                        }
                    }
                    Ok((
                        e_slot,
                        now_collapsed,
                        Some((*e_key, Arc::new(final_edge), pe_curve)),
                    ))
                },
            )?
        };

        // 1. Sequential fold of edge predicates + point-edge carriers + clamping.
        for (e_slot, now_collapsed, emitted_opt) in post_edge_results {
            let was_collapsed = self.state.collapsed_edges.contains(e_slot);
            if was_collapsed != now_collapsed {
                if now_collapsed {
                    self.state.collapsed_edges.insert(e_slot);
                } else {
                    self.state.collapsed_edges.remove(e_slot);
                }
                self.sync_edge_collapsed_in_body_kind(
                    e_slot,
                    now_collapsed,
                    &mut dirty_bodies_for_kind,
                );
            }

            if let Some(old_pe_key) = self.state.point_edge_curves.remove(e_slot) {
                AsmPagedArenas::remove(
                    &mut self.state.arenas.curves,
                    ArenaKind::Curves,
                    old_pe_key,
                    &mut manifest,
                );
            }

            let Some((e_key, final_edge, pe_curve)) = emitted_opt else {
                continue;
            };
            if let Some(curve_arc) = pe_curve {
                let pe_key = OrderKey::new(OrderPass::PointEdges, e_slot, 0);
                AsmPagedArenas::set(
                    &mut self.state.arenas.curves,
                    ArenaKind::Curves,
                    pe_key,
                    curve_arc,
                    &mut manifest,
                );
                self.state.point_edge_curves.insert(e_slot, pe_key);
            }
            AsmPagedArenas::set(
                &mut self.state.arenas.edges,
                ArenaKind::Edges,
                e_key,
                final_edge,
                &mut manifest,
            );
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase4cPostEmitAndKinds, e_slot, step);
            }
        }

        // 2. Sequential `O(1)` `BodyKind` fold (`double_sided = false` constantly for `Purpose::Unit`).
        for body_slot in into_sorted_vec(dirty_bodies_for_kind) {
            if let Some(body_unit) = self.state.body_units.get(body_slot).cloned() {
                if let Some((b_key, base_body)) = &body_unit.emitted {
                    let kind = self
                        .state
                        .body_kind_acc
                        .get(body_slot)
                        .map_or(BodyKind::Wire, BodyKindAcc::kind);
                    let mut updated = (**base_body).clone();
                    updated.kind = kind;
                    AsmPagedArenas::set(
                        &mut self.state.arenas.bodies,
                        ArenaKind::Bodies,
                        *b_key,
                        Arc::new(updated),
                        &mut manifest,
                    );
                }
            }
        }

        // 3. Synchronize `PassthroughUnknownTracker` (`Pass::Unknowns`) for dirty slots.
        for slot in into_sorted_vec(dirty_unknown_slots) {
            let rec = self.state.graph.record(slot);
            let local_arena = DecodeArena::new();
            let local_ctx = checkpoint.resume(&local_arena);
            let (old_k, new_entry) = self.state.unknowns.sync_passthrough_slot(
                &local_ctx,
                slot,
                rec,
                input.bytes,
                &minter,
            )?;
            if let Some(entry) = new_entry {
                AsmPagedArenas::set(
                    &mut self.state.arenas.unknowns,
                    ArenaKind::Unknowns,
                    entry.order_key(),
                    Arc::clone(entry.record()),
                    &mut manifest,
                );
            } else if let Some(k) = old_k {
                AsmPagedArenas::remove(
                    &mut self.state.arenas.unknowns,
                    ArenaKind::Unknowns,
                    k,
                    &mut manifest,
                );
            }
        }

        // 4. Withheld `bytes_in` validation (even when `keep == false`) & `shell.unstated` (`O(Δ + log N)`).
        self.validate_withheld_and_shell_unstated(&delta, input.bytes, &minter, &mut manifest)?;

        // 5. Collect cumulative additive trace totals (committed atomically via
        //    `ctx.try_transaction` in `apply_step` / `apply_wave`).
        let total_trace = self.state.total_trace_totals();

        self.state.initialized = true;
        self.state.step_sequence += 1;

        Ok(AsmStepOutput {
            arenas: self.state.arenas.clone(),
            dirty_manifest: manifest,
            plan,
            helix_axes_assumed: self.state.stats.helix_axes_assumed,
            stats: self.state.stats.clone(),
            trace_totals: total_trace,
            chain_order_body_regions: self.state.chain_order_body_regions.clone(),
            chain_order_shell_faces: self.state.chain_order_shell_faces.clone(),
        })
    }

    fn run_subphase4b_attributes(
        &mut self,
        delta: &Subphase0Delta,
        minter: &ScopeMinter,
        workers: usize,
        checkpoint: &DecodeCheckpoint,
        wave: (Option<u32>, &mut WaveProvenanceTracker),
        manifest: &mut DirtyEditManifest,
    ) -> Result<(), CodecError> {
        let (wave_step, wave_tracker) = wave;
        // Identify dirty eligible hosts (`Face` with `R_FACE`, `Edge|TEdge` with `R_EDGE`)
        // and dirty attributes.
        let mut dirty_hosts = FastSet::default();
        for &f in &delta.dirty_faces {
            dirty_hosts.insert(f);
        }
        for &e in &delta.dirty_edges {
            dirty_hosts.insert(e);
        }
        let mut dirty_attrs = FastSet::default();
        for &a in &delta.dirty_attribs {
            if self.state.graph.kind(a).is_some_and(|k| {
                matches!(k, RecordKind::Face | RecordKind::Edge | RecordKind::TEdge)
            }) || self.state.host_attr_chains.contains_key(a)
            {
                dirty_hosts.insert(a);
            } else {
                dirty_attrs.insert(a);
            }
        }
        // Also find any hosts whose existing chain contains a dirty attribute!
        let seed_attrs: Vec<i64> = dirty_attrs.iter().copied().collect();
        for attr in seed_attrs {
            if let Some(claimants) = self.state.attr_claimants.get(attr) {
                for (host, _) in claimants.iter() {
                    dirty_hosts.insert(host);
                }
            }
        }

        // Update Pass-1 chains for dirty hosts and collect all affected attributes.
        for host_slot in into_sorted_vec(dirty_hosts) {
            if let Some(step) = wave_step {
                let src = wave_tracker.source_of(SubphaseId::Subphase3aTopology, host_slot, step);
                manifest.record_input_source(SubphaseId::Subphase4bAttributes, host_slot, src);
            }
            if let Some(old_chain) = self.state.host_attr_chains.remove(host_slot) {
                for (ord, &attr_slot) in old_chain.iter().enumerate() {
                    let ord_u32 = u32::try_from(ord).map_err(|_| {
                        CodecError::malformed("ASM attribute chain ordinal exceeds the u32 range")
                    })?;
                    Self::remove_from_pair_set(
                        &mut self.state.attr_claimants,
                        attr_slot,
                        (host_slot, ord_u32),
                    );
                    dirty_attrs.insert(attr_slot);
                }
            }
            if self.is_attr_host_eligible(host_slot) {
                if let Some(first_attr) = self.state.graph.ref_at_slot(host_slot, 0) {
                    let chain: Vec<i64> =
                        attribute_chain(first_attr, |idx| self.state.graph.record(idx))
                            .map(|(idx, _)| idx)
                            .collect();
                    for (ord, &attr_slot) in chain.iter().enumerate() {
                        let ord_u32 = u32::try_from(ord).map_err(|_| {
                            CodecError::malformed(
                                "ASM attribute chain ordinal exceeds the u32 range",
                            )
                        })?;
                        Self::insert_into_pair_set(
                            &mut self.state.attr_claimants,
                            attr_slot,
                            (host_slot, ord_u32),
                        );
                        dirty_attrs.insert(attr_slot);
                    }
                    if !chain.is_empty() {
                        self.state
                            .host_attr_chains
                            .insert(host_slot, Arc::from(chain));
                    }
                }
            }
        }

        // Also propagate to Pass-2 inherited attributes whose `owner` chain passes
        // through any dirty host or dirty attribute!
        let mut stack: Vec<i64> = dirty_attrs
            .iter()
            .copied()
            .chain(delta.dirty_faces.iter().copied())
            .chain(delta.dirty_edges.iter().copied())
            .collect();
        let mut seen = FastSet::default();
        while let Some(cur) = stack.pop() {
            if !seen.insert(cur) {
                continue;
            }
            if let Some(children) = self.state.graph.attr_owner_rev.get(cur) {
                for ch in children.iter() {
                    dirty_attrs.insert(ch);
                    stack.push(ch);
                }
            }
        }

        // Resolve winning `(attr_slot, OrderKey, host_slot, AttributeTarget)` first,
        // then build attribute payloads in parallel across `workers` threads!
        let mut to_build = Vec::<(i64, OrderKey, i64, AttributeTarget)>::new();
        for attr_slot in into_sorted_vec(dirty_attrs) {
            if let Some((old_key, _)) = self.state.attr_emitted.remove(attr_slot) {
                AsmPagedArenas::remove(
                    &mut self.state.arenas.attributes,
                    ArenaKind::Attributes,
                    old_key,
                    manifest,
                );
            }
            let Some(rec) = self.state.graph.record(attr_slot) else {
                continue;
            };
            // Pass 1 winner?
            if let Some((winner_host, chain_ord)) = self
                .state
                .attr_claimants
                .get(attr_slot)
                .and_then(SmallRevSet::first)
            {
                if let Some(target) = self.attr_target_of_host(winner_host, minter) {
                    let key = OrderKey::new(OrderPass::Attributes, winner_host, chain_ord);
                    to_build.push((attr_slot, key, winner_host, target));
                }
                continue;
            }
            // Pass 2 (`InheritedAttributes`): only records with `FLAG_ENDS_WITH_ATTRIB`.
            if (self.state.graph.flag(attr_slot) & FLAG_ENDS_WITH_ATTRIB) == 0 {
                continue;
            }
            let Some(owner) = attribute_owner(rec) else {
                continue;
            };
            let mut known = FastMap::default();
            let resolved_host = follow(owner, &mut known, |cur| {
                if self.is_attr_host_eligible(cur) {
                    return ControlFlow::Break(Some(cur));
                }
                if (self.state.graph.flag(cur) & FLAG_ENDS_WITH_ATTRIB) == 0 {
                    return ControlFlow::Break(None);
                }
                self.state
                    .graph
                    .record(cur)
                    .and_then(attribute_owner)
                    .map_or(ControlFlow::Break(None), ControlFlow::Continue)
            });
            if let Some(host_slot) = resolved_host {
                if let Some(target) = self.attr_target_of_host(host_slot, minter) {
                    let key = OrderKey::new(OrderPass::InheritedAttributes, attr_slot, 0);
                    to_build.push((attr_slot, key, host_slot, target));
                }
            }
        }

        let graph = &self.state.graph;
        let built = parallel_map(&to_build, workers, checkpoint, |_, item| {
            let (attr_slot, key, host_slot, target) = item;
            let Some(rec) = graph.record(*attr_slot) else {
                return Ok(None);
            };
            let attr = Arc::new(build_source_attribute(rec, target.clone(), minter)?);
            Ok(Some((*attr_slot, *key, *host_slot, attr)))
        })?;

        for (attr_slot, key, host_slot, attr) in built.into_iter().flatten() {
            AsmPagedArenas::set(
                &mut self.state.arenas.attributes,
                ArenaKind::Attributes,
                key,
                attr,
                manifest,
            );
            self.state.attr_emitted.insert(attr_slot, (key, host_slot));
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase4bAttributes, attr_slot, step);
            }
        }
        Ok(())
    }

    fn is_attr_host_eligible(&self, slot: i64) -> bool {
        match self.state.graph.kind(slot) {
            Some(RecordKind::Face) => self.state.graph.has_reach(slot, R_FACE),
            Some(RecordKind::Edge | RecordKind::TEdge) => self.state.graph.has_reach(slot, R_EDGE),
            _ => false,
        }
    }

    fn attr_target_of_host(&self, slot: i64, minter: &ScopeMinter) -> Option<AttributeTarget> {
        match self.state.graph.kind(slot) {
            Some(RecordKind::Face) => Some(AttributeTarget::Face(minter.face(slot))),
            Some(RecordKind::Edge | RecordKind::TEdge) => {
                Some(AttributeTarget::Edge(minter.edge(slot)))
            }
            _ => None,
        }
    }

    // -----------------------------------------------------------------------
    // Incremental `BodyKindAcc` helpers (`O(Δ log N)` — zero full-body walks!)
    // -----------------------------------------------------------------------

    fn body_of_region_emitted(&self, reg_slot: i64) -> Option<i64> {
        let ru = self.state.region_units.get(reg_slot)?;
        ru.emitted.as_ref()?;
        ru.owner_body
    }

    fn body_of_shell_emitted(&self, shell_slot: i64) -> Option<i64> {
        let ShellUnitOutcome::Emitted { region_slot, .. } =
            self.state.shell_units.get(shell_slot).map(Arc::as_ref)?
        else {
            return None;
        };
        self.body_of_region_emitted(*region_slot)
    }

    fn body_of_face_emitted(&self, face_slot: i64) -> Option<i64> {
        let face_unit = self.state.face_units.get(face_slot)?;
        face_unit.emitted.as_ref()?;
        let shell_slot = face_unit.shell_slot?;
        self.body_of_shell_emitted(shell_slot)
    }

    fn body_of_loop_emitted(&self, lp_slot: i64) -> Option<i64> {
        let lp_unit = self.state.loop_units.get(lp_slot)?;
        lp_unit.emitted.as_ref()?;
        let face_slot = lp_unit.face_slot?;
        self.body_of_face_emitted(face_slot)
    }

    fn update_body_acc(&mut self, body_slot: i64, f: impl FnOnce(&mut BodyKindAcc)) {
        if let Some(acc) = self.state.body_kind_acc.get_mut_dense(body_slot) {
            f(acc);
            if acc.is_empty() {
                self.state.body_kind_acc.remove(body_slot);
            }
            return;
        }
        let mut acc = self
            .state
            .body_kind_acc
            .get(body_slot)
            .cloned()
            .unwrap_or_default();
        f(&mut acc);
        if acc.is_empty() {
            self.state.body_kind_acc.remove(body_slot);
        } else {
            self.state.body_kind_acc.insert(body_slot, acc);
        }
    }

    fn unlink_shell_body_contrib(
        &mut self,
        shell_slot: i64,
        dirty_bodies: &mut FastSet<i64>,
    ) -> Option<i64> {
        let (old_body, had_wires) = self.state.shell_body_contrib.remove(shell_slot)?;
        if had_wires {
            self.update_body_acc(old_body, |acc| {
                if let Some(next) = acc.wire_member_shells.checked_sub(1) {
                    acc.wire_member_shells = next;
                }
            });
        }
        dirty_bodies.insert(old_body);
        Some(old_body)
    }

    fn bind_shell_body_contrib(
        &mut self,
        shell_slot: i64,
        dirty_bodies: &mut FastSet<i64>,
    ) -> Option<i64> {
        let ShellUnitOutcome::Emitted {
            shell, region_slot, ..
        } = self.state.shell_units.get(shell_slot).map(Arc::as_ref)?
        else {
            return None;
        };
        let has_wires = shell.members.iter().any(|m| {
            matches!(
                m,
                ShellMember::WireEdge { .. } | ShellMember::FreeVertex { .. }
            )
        });
        let body_slot = self.body_of_region_emitted(*region_slot)?;
        self.state
            .shell_body_contrib
            .insert(shell_slot, (body_slot, has_wires));
        if has_wires {
            self.update_body_acc(body_slot, |acc| {
                acc.wire_member_shells += 1;
            });
        }
        dirty_bodies.insert(body_slot);
        Some(body_slot)
    }

    fn unlink_face_body_contrib(
        &mut self,
        face_slot: i64,
        dirty_bodies: &mut FastSet<i64>,
    ) -> Option<i64> {
        let (old_body, was_open) = self.state.face_body_contrib.remove(face_slot)?;
        self.update_body_acc(old_body, |acc| {
            if let Some(next) = acc.face_count.checked_sub(1) {
                acc.face_count = next;
            }
            if was_open {
                if let Some(next) = acc.open_face_count.checked_sub(1) {
                    acc.open_face_count = next;
                }
            }
        });
        dirty_bodies.insert(old_body);
        Some(old_body)
    }

    fn bind_face_body_contrib(
        &mut self,
        face_slot: i64,
        dirty_bodies: &mut FastSet<i64>,
    ) -> Option<i64> {
        let face_unit = self.state.face_units.get(face_slot)?;
        let (_, face) = face_unit.emitted.as_ref()?;
        let is_open = !face.loops.boundary().is_some_and(FaceBoundary::is_empty);
        let shell_slot = face_unit.shell_slot?;
        let body_slot = self.body_of_shell_emitted(shell_slot)?;
        self.state
            .face_body_contrib
            .insert(face_slot, (body_slot, is_open));
        self.update_body_acc(body_slot, |acc| {
            acc.face_count += 1;
            if is_open {
                acc.open_face_count += 1;
            }
        });
        dirty_bodies.insert(body_slot);
        Some(body_slot)
    }

    fn unlink_coedge_body_contrib(&mut self, ce_slot: i64, dirty_bodies: &mut FastSet<i64>) {
        let Some(old) = self.state.coedge_body_contrib.remove(ce_slot) else {
            return;
        };
        if old.active_in_balance {
            self.update_body_acc(old.body_slot, |acc| {
                acc.remove_edge_use(old.edge_slot, old.sense);
            });
        }
        dirty_bodies.insert(old.body_slot);
    }

    fn bind_coedge_body_contrib(&mut self, ce_slot: i64, dirty_bodies: &mut FastSet<i64>) {
        let Some(coedge_unit) = self.state.coedge_units.get(ce_slot) else {
            return;
        };
        let Some((_, coedge)) = coedge_unit.raw_coedge.as_ref() else {
            return;
        };
        let Some(lp_slot) = coedge_unit.owner_loop_slot else {
            return;
        };
        let Some(edge_slot) = coedge_unit.edge_slot else {
            return;
        };
        let sense = coedge.sense;
        let Some(body_slot) = self.body_of_loop_emitted(lp_slot) else {
            return;
        };
        let active_in_balance = !self.state.collapsed_edges.contains(edge_slot);
        self.state.coedge_body_contrib.insert(
            ce_slot,
            CoedgeKindContrib {
                body_slot,
                edge_slot,
                sense,
                active_in_balance,
            },
        );
        if active_in_balance {
            self.update_body_acc(body_slot, |acc| {
                acc.add_edge_use(edge_slot, sense);
            });
        }
        dirty_bodies.insert(body_slot);
    }

    fn rebind_loop_coedges_body(&mut self, lp_slot: i64, dirty_bodies: &mut FastSet<i64>) {
        let Some(coedges) = self.state.loop_emitted_coedges.get(lp_slot).cloned() else {
            return;
        };
        for ce_slot in coedges.iter() {
            self.unlink_coedge_body_contrib(ce_slot, dirty_bodies);
            self.bind_coedge_body_contrib(ce_slot, dirty_bodies);
        }
    }

    fn rebind_face_coedges_body(&mut self, face_slot: i64, dirty_bodies: &mut FastSet<i64>) {
        let Some(loops) = self.state.face_emitted_loops.get(face_slot).cloned() else {
            return;
        };
        for lp_slot in loops.iter() {
            self.rebind_loop_coedges_body(lp_slot, dirty_bodies);
        }
    }

    fn rebind_shell_subtree_body(&mut self, shell_slot: i64, dirty_bodies: &mut FastSet<i64>) {
        let Some(faces) = self.state.shell_emitted_faces.get(shell_slot).cloned() else {
            return;
        };
        for face_slot in faces.iter() {
            self.unlink_face_body_contrib(face_slot, dirty_bodies);
            self.bind_face_body_contrib(face_slot, dirty_bodies);
            self.rebind_face_coedges_body(face_slot, dirty_bodies);
        }
    }

    fn sync_edge_collapsed_in_body_kind(
        &mut self,
        edge_slot: i64,
        now_collapsed: bool,
        dirty_bodies: &mut FastSet<i64>,
    ) {
        let Some(coedges) = self.state.edge_emitted_coedges.get(edge_slot).cloned() else {
            return;
        };
        for ce_slot in coedges.iter() {
            let Some(mut contrib) = self.state.coedge_body_contrib.get(ce_slot).copied() else {
                continue;
            };
            let new_active = !now_collapsed;
            if contrib.active_in_balance == new_active {
                continue;
            }
            if new_active {
                self.update_body_acc(contrib.body_slot, |acc| {
                    acc.add_edge_use(contrib.edge_slot, contrib.sense);
                });
            } else {
                self.update_body_acc(contrib.body_slot, |acc| {
                    acc.remove_edge_use(contrib.edge_slot, contrib.sense);
                });
            }
            contrib.active_in_balance = new_active;
            self.state.coedge_body_contrib.insert(ce_slot, contrib);
            dirty_bodies.insert(contrib.body_slot);
        }
    }

    /// Exact `list_withheld_dense` parity when `keep == false` in `O(Δ + log N)`:
    /// 1. Validates `r.bytes_in(bytes)?` on every withheld record (using `O(log N)`
    ///    max end-offset check for unchanged withheld records),
    /// 2. Sets `shell.unstated = Some(Unstated::Members)` on the owning shell
    ///    of any withheld face (`O(1)` unlinking via `withheld_face_shell`),
    /// 3. Validates `unknown_record_id` on un-emitted children from
    ///    `face_children_in_graph` (`given_up.rs:161-164`).
    fn validate_withheld_and_shell_unstated(
        &mut self,
        delta: &Subphase0Delta,
        bytes: &[u8],
        minter: &ScopeMinter,
        manifest: &mut DirtyEditManifest,
    ) -> Result<(), CodecError> {
        let mut candidate_slots = FastSet::default();
        for &s in &delta.changed_slots {
            candidate_slots.insert(s);
        }
        for &s in &delta.dirty_faces {
            candidate_slots.insert(s);
        }
        for &s in &delta.dirty_loops {
            candidate_slots.insert(s);
        }
        for &s in &delta.dirty_coedges {
            candidate_slots.insert(s);
        }
        for &s in &delta.dirty_edges {
            candidate_slots.insert(s);
        }
        for &s in &delta.dirty_vertices {
            candidate_slots.insert(s);
        }
        for &s in &delta.dirty_points {
            candidate_slots.insert(s);
        }
        for &s in &delta.dirty_regions {
            candidate_slots.insert(s);
        }

        let mut shells_to_refresh = FastSet::default();
        for slot in into_sorted_vec(candidate_slots) {
            // `O(1)` unlink prior withheld face ownership via `withheld_face_shell`.
            if let Some(old_sh) = self.state.withheld_face_shell.remove(slot) {
                Self::remove_from_set_map(&mut self.state.shell_withheld_faces, old_sh, slot);
                shells_to_refresh.insert(old_sh);
            }
            if let Some(old_end) = self.state.withheld_end_offsets.remove(slot) {
                self.state.withheld_ends_ordered.remove(&(old_end, slot));
            }

            if self.is_entity_emitted(slot) {
                continue;
            }
            let Some(rec) = self.state.graph.record(slot) else {
                continue;
            };
            let Some(kind) = self.state.graph.kind(slot) else {
                continue;
            };
            if !self.is_slot_withheld(slot, kind, rec) {
                continue;
            }

            // Validate `bytes_in(bytes)?` EVEN WHEN `keep == false` (`given_up.rs:175`, `T5`)!
            let span = rec.bytes_in(bytes)?;
            let end_offset = rec
                .offset
                .checked_add(span.len())
                .ok_or_else(|| CodecError::malformed("ASM record byte span overflow"))?;
            self.state.withheld_end_offsets.insert(slot, end_offset);
            self.state.withheld_ends_ordered.insert((end_offset, slot));

            if kind == RecordKind::Face {
                if let Some(owner) = self.state.graph.ref_at_slot(slot, 5) {
                    let shell_slot = self
                        .state
                        .graph
                        .subshell_ancestor_shells
                        .get(owner)
                        .copied()
                        .unwrap_or(owner);
                    Self::insert_into_set_map(
                        &mut self.state.shell_withheld_faces,
                        shell_slot,
                        slot,
                    );
                    self.state.withheld_face_shell.insert(slot, shell_slot);
                    shells_to_refresh.insert(shell_slot);
                }
                // Validate `unknown_record_id` on un-emitted face children identically to
                // `given_up.rs:161-164` (`face_children_dense`).
                for (child_slot, child_rec) in face_children_in_graph(&self.state.graph, slot) {
                    if !self.is_entity_emitted(child_slot) {
                        minter.unknown_record_id(child_rec)?;
                    }
                }
            }
        }

        // `O(log N)` bounds validation for all unchanged withheld records:
        // if the maximum end offset exceeds `bytes.len()`, call `bytes_in` on
        // that record to produce the exact baseline `CodecError::Malformed`.
        if let Some((max_end, failing_slot)) = self.state.withheld_ends_ordered.last() {
            if max_end > bytes.len() {
                if let Some(rec) = self.state.graph.record(failing_slot) {
                    rec.bytes_in(bytes)?;
                }
            }
        }

        // Refresh `shell.unstated` on affected emitted shells.
        for shell_slot in into_sorted_vec(shells_to_refresh) {
            if let Some(ShellUnitOutcome::Emitted {
                order_key, shell, ..
            }) = self.state.shell_units.get(shell_slot).map(Arc::as_ref)
            {
                let mut updated = (**shell).clone();
                if self
                    .state
                    .shell_withheld_faces
                    .get(shell_slot)
                    .is_some_and(|set| !set.is_empty())
                {
                    updated.unstated = Some(Unstated::Members);
                } else {
                    updated.unstated = None;
                }
                AsmPagedArenas::set(
                    &mut self.state.arenas.shells,
                    ArenaKind::Shells,
                    *order_key,
                    Arc::new(updated),
                    manifest,
                );
            }
        }
        Ok(())
    }

    fn is_entity_emitted(&self, slot: i64) -> bool {
        match self.state.graph.kind(slot) {
            Some(RecordKind::Face) => self
                .state
                .face_units
                .get(slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::Loop) => self
                .state
                .loop_units
                .get(slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::Coedge | RecordKind::TCoedge) => self
                .state
                .coedge_units
                .get(slot)
                .is_some_and(|u| u.raw_coedge.is_some()),
            Some(RecordKind::Edge | RecordKind::TEdge) => self
                .state
                .edge_units
                .get(slot)
                .is_some_and(|u| u.raw_edge.is_some()),
            Some(RecordKind::Vertex | RecordKind::TVertex) => self
                .state
                .vertex_units
                .get(slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::Point) => self
                .state
                .point_units
                .get(slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::RegionOrLump) => self
                .state
                .region_units
                .get(slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::Body) => self
                .state
                .body_units
                .get(slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::Shell) => matches!(
                self.state.shell_units.get(slot).map(Arc::as_ref),
                Some(ShellUnitOutcome::Emitted { .. })
            ),
            _ => false,
        }
    }

    fn is_slot_withheld(&self, slot: i64, kind: RecordKind, r: &Record) -> bool {
        let g = &self.state.graph;
        let flags = g.flag(slot);
        match kind {
            RecordKind::Face if ref_at(flags, r, 5).is_none() => true,
            RecordKind::Face => match ref_at(flags, r, 7) {
                None => true,
                Some(surf) => g.record(surf).is_none(),
            },
            RecordKind::Loop if g.has_reach(slot, R_LOOP) => true,
            k if k.is_coedge() && g.has_reach(slot, R_COEDGE) => true,
            k if k.is_edge() && g.has_reach(slot, R_EDGE) => true,
            k if k.is_vertex() && g.has_reach(slot, R_VERTEX) => true,
            RecordKind::Point
                if g.has_reach(slot, R_POINT) && collect_carrier(r).first_position().is_none() =>
            {
                true
            }
            RecordKind::RegionOrLump if ref_at(flags, r, 5).is_none() => true,
            _ => false,
        }
    }

    #[inline]
    fn insert_into_set_map(map: &mut SlotPagedMap<SmallRevSet<i64>>, key: i64, val: i64) {
        map.insert_rev(key, val);
    }

    #[inline]
    fn remove_from_set_map(map: &mut SlotPagedMap<SmallRevSet<i64>>, key: i64, val: i64) {
        map.remove_rev(key, &val);
    }

    #[inline]
    fn insert_into_pair_set(
        map: &mut SlotPagedMap<SmallRevSet<(i64, u32)>>,
        key: i64,
        val: (i64, u32),
    ) {
        map.insert_rev(key, val);
    }

    #[inline]
    fn remove_from_pair_set(
        map: &mut SlotPagedMap<SmallRevSet<(i64, u32)>>,
        key: i64,
        val: (i64, u32),
    ) {
        map.remove_rev(key, &val);
    }
}

struct RestateUnitLookups<'a> {
    loops: &'a SlotPagedMap<Arc<LoopUnitResult>>,
    faces: &'a SlotPagedMap<Arc<FaceUnitResult>>,
    surfaces: &'a SlotPagedMap<Arc<SurfaceUnitResult>>,
    edges: &'a SlotPagedMap<Arc<EdgeUnitResult>>,
    vertices: &'a SlotPagedMap<Arc<VertexUnitResult>>,
    points: &'a SlotPagedMap<Arc<PointUnitResult>>,
}

impl PcurveRestateLookup for RestateUnitLookups<'_> {
    fn loop_by_id(&self, id: &LoopId) -> Option<&Loop> {
        parse_entity_slot(id.as_str())
            .and_then(|s| self.loops.get(s))
            .and_then(|u| u.emitted.as_ref().map(|(_, v)| v.as_ref()))
    }

    fn face_by_id(&self, id: &FaceId) -> Option<&Face> {
        parse_entity_slot(id.as_str())
            .and_then(|s| self.faces.get(s))
            .and_then(|u| u.emitted.as_ref().map(|(_, v)| v.as_ref()))
    }

    fn surface_by_id(&self, id: &SurfaceId) -> Option<&Surface> {
        parse_entity_slot(id.as_str())
            .and_then(|s| self.surfaces.get(s))
            .and_then(|u| u.primary_surface.as_deref())
    }

    fn edge_by_id(&self, id: &EdgeId) -> Option<&Edge> {
        parse_entity_slot(id.as_str())
            .and_then(|s| self.edges.get(s))
            .and_then(|u| u.raw_edge.as_ref().map(|(_, v)| v.as_ref()))
    }

    fn vertex_by_id(&self, id: &VertexId) -> Option<&Vertex> {
        parse_entity_slot(id.as_str())
            .and_then(|s| self.vertices.get(s))
            .and_then(|u| u.emitted.as_ref().map(|(_, v)| v.as_ref()))
    }

    fn point_by_id(&self, id: &PointId) -> Option<&Point> {
        parse_entity_slot(id.as_str())
            .and_then(|s| self.points.get(s))
            .and_then(|u| u.emitted.as_ref().map(|(_, v)| v.as_ref()))
    }
}

/// Per-step Subphase 0 planning snapshot captured once across `0..M`.
struct PlannedStep0 {
    graph: LiveSlotGraph,
    admission: SlotAdmissionTracker,
    delta: Subphase0Delta,
    plan: AsmStepPlan,
    dirty_unknown_slots: FastSet<i64>,
    save_format_major: Option<u32>,
    resabs: Option<PositiveLength>,
}

#[derive(Default)]
struct WaveS1Batch {
    points: Vec<(i64, Arc<PointUnitResult>)>,
    vertices: Vec<(i64, Arc<VertexUnitResult>)>,
    surfaces: Vec<(i64, Option<Arc<SurfaceUnitResult>>)>,
    pcurves: Vec<(i64, Option<Arc<RawPcurveUnitResult>>)>,
}

#[derive(Default)]
struct WaveS2Batch {
    curves: Vec<(i64, Arc<CurveUnitResult>)>,
    saved_edges: Vec<(i64, Arc<SavedEdgeUnitResult>)>,
}

#[derive(Default)]
struct WaveS3aBatch {
    edges: Vec<(i64, Arc<EdgeUnitResult>)>,
    coedges: Vec<(i64, Arc<CoedgeUnitResult>)>,
    loops: Vec<(i64, Arc<LoopUnitResult>)>,
    faces: Vec<(i64, Arc<FaceUnitResult>)>,
    shells: Vec<(i64, Arc<ShellUnitOutcome>)>,
}

#[derive(Default)]
struct WaveS4bBatch {
    host_attr_chains: SlotPagedMap<Arc<[i64]>>,
    attr_claimants: SlotPagedMap<SmallRevSet<(i64, u32)>>,
    dirty_hosts: Vec<i64>,
    dirty_attrs: Vec<i64>,
    built: Vec<(i64, OrderKey, i64, Arc<SourceAttribute>)>,
}

type PostEdgeRow = (i64, bool, Option<(OrderKey, Arc<Edge>, Option<Arc<Curve>>)>);

struct WaveS1Output {
    batches: Vec<WaveS1Batch>,
    snap_points: Vec<SlotPagedMap<Arc<PointUnitResult>>>,
    snap_vertices: Vec<SlotPagedMap<Arc<VertexUnitResult>>>,
    snap_surfaces: Vec<SlotPagedMap<Arc<SurfaceUnitResult>>>,
    snap_pcurves: Vec<SlotPagedMap<Arc<RawPcurveUnitResult>>>,
    dirty_restate: Vec<FastSet<i64>>,
}

struct WaveS2Output {
    batches: Vec<WaveS2Batch>,
    snap_curves: Vec<SlotPagedMap<Arc<CurveUnitResult>>>,
}

struct WaveS3aOutput {
    batches: Vec<WaveS3aBatch>,
    snap_edges: Vec<SlotPagedMap<Arc<EdgeUnitResult>>>,
    snap_coedges: Vec<SlotPagedMap<Arc<CoedgeUnitResult>>>,
    snap_loops: Vec<SlotPagedMap<Arc<LoopUnitResult>>>,
    snap_faces: Vec<SlotPagedMap<Arc<FaceUnitResult>>>,
    snap_shells: Vec<SlotPagedMap<Arc<ShellUnitOutcome>>>,
    dirty_regions: Vec<Vec<i64>>,
    dirty_restate: Vec<Vec<i64>>,
    dirty_post_edges: Vec<Vec<i64>>,
}

struct WaveMidInputs<'a> {
    plans: &'a [PlannedStep0],
    dirty_regions: &'a [Vec<i64>],
    dirty_restate: &'a [Vec<i64>],
    dirty_post_edges: &'a [Vec<i64>],
    snap_points: &'a [SlotPagedMap<Arc<PointUnitResult>>],
    snap_vertices: &'a [SlotPagedMap<Arc<VertexUnitResult>>],
    snap_surfaces: &'a [SlotPagedMap<Arc<SurfaceUnitResult>>],
    snap_pcurves: &'a [SlotPagedMap<Arc<RawPcurveUnitResult>>],
    snap_curves: &'a [SlotPagedMap<Arc<CurveUnitResult>>],
    snap_edges: &'a [SlotPagedMap<Arc<EdgeUnitResult>>],
    snap_coedges: &'a [SlotPagedMap<Arc<CoedgeUnitResult>>],
    snap_loops: &'a [SlotPagedMap<Arc<LoopUnitResult>>],
    snap_faces: &'a [SlotPagedMap<Arc<FaceUnitResult>>],
    snap_shells: &'a [SlotPagedMap<Arc<ShellUnitOutcome>>],
}

struct WaveMidOutput {
    regions: Vec<Vec<(i64, Arc<RegionUnitResult>)>>,
    dirty_bodies: Vec<Vec<i64>>,
    restate: Vec<Vec<(i64, OrderKey, PcurveRestateOutput)>>,
    post_edges: Vec<Vec<PostEdgeRow>>,
}

struct WaveLateOutput {
    bodies: Vec<Vec<(i64, Arc<BodyUnitResult>)>>,
    s4b_batches: Vec<WaveS4bBatch>,
}

struct PrecomputedWaveStep {
    plan0: PlannedStep0,
    s1: WaveS1Batch,
    s2: WaveS2Batch,
    s3a: WaveS3aBatch,
    s3b_regions: Vec<(i64, Arc<RegionUnitResult>)>,
    s3b_bodies: Vec<(i64, Arc<BodyUnitResult>)>,
    dirty_restate_pcurves: Vec<i64>,
    s4a_restate: Vec<(i64, OrderKey, PcurveRestateOutput)>,
    s4b: WaveS4bBatch,
    dirty_post_edges: Vec<i64>,
    s4c_post_edges: Vec<PostEdgeRow>,
}

fn is_attr_host_eligible_on(graph: &LiveSlotGraph, slot: i64) -> bool {
    match graph.kind(slot) {
        Some(RecordKind::Face) => graph.has_reach(slot, R_FACE),
        Some(RecordKind::Edge | RecordKind::TEdge) => graph.has_reach(slot, R_EDGE),
        _ => false,
    }
}

fn attr_target_of_host_on(
    graph: &LiveSlotGraph,
    slot: i64,
    minter: &ScopeMinter,
) -> Option<AttributeTarget> {
    match graph.kind(slot) {
        Some(RecordKind::Face) => Some(AttributeTarget::Face(minter.face(slot))),
        Some(RecordKind::Edge | RecordKind::TEdge) => {
            Some(AttributeTarget::Edge(minter.edge(slot)))
        }
        _ => None,
    }
}

fn compute_post_edge_row(
    graph: &LiveSlotGraph,
    edge_units: &SlotPagedMap<Arc<EdgeUnitResult>>,
    vertex_units: &SlotPagedMap<Arc<VertexUnitResult>>,
    point_units: &SlotPagedMap<Arc<PointUnitResult>>,
    curve_units: &SlotPagedMap<Arc<CurveUnitResult>>,
    e_slot: i64,
    minter: &ScopeMinter,
) -> Result<PostEdgeRow, CodecError> {
    let now_collapsed = is_edge_collapsed(graph, e_slot);
    let Some(edge_unit) = edge_units.get(e_slot) else {
        return Ok((e_slot, now_collapsed, None));
    };
    let Some((e_key, raw_edge)) = &edge_unit.raw_edge else {
        return Ok((e_slot, now_collapsed, None));
    };
    let mut final_edge = (**raw_edge).clone();
    let point_edge = compute_point_edge_carrier(
        graph,
        e_slot,
        &final_edge,
        |v_id| {
            let v_slot = parse_entity_slot(v_id.as_str())?;
            let v_unit = vertex_units.get(v_slot)?;
            let (_, vertex) = v_unit.emitted.as_ref()?;
            let p_slot = parse_entity_slot(vertex.point.as_str())?;
            let p_unit = point_units.get(p_slot)?;
            let (_, pt) = p_unit.emitted.as_ref()?;
            Some(pt.position())
        },
        minter,
    );
    let pe_curve = if let Some((curve_id, curve)) = point_edge {
        final_edge.carrier = EdgeCarrier::Curve(curve_id);
        Some(Arc::new(curve))
    } else {
        None
    };
    if let Some(curve_id) = final_edge.curve() {
        let curve_arc = find_emitted_curve_in(curve_units, curve_id);
        if let Some(clamped) = clamp_single_edge_to_curve(&final_edge, curve_arc.as_deref())? {
            final_edge = clamped;
        }
    }
    Ok((
        e_slot,
        now_collapsed,
        Some((*e_key, Arc::new(final_edge), pe_curve)),
    ))
}

/// Run `f` over `items` in deterministic order, splitting evenly across up to
/// `workers` scoped threads (each with its own local [`DecodeArena`] and resumed
/// [`DecodeCheckpoint`]) when `workers > 1 && items.len() >= 4`.
fn parallel_map<T, R, F>(
    items: &[T],
    workers: usize,
    checkpoint: &DecodeCheckpoint,
    f: F,
) -> Result<Vec<R>, CodecError>
where
    T: Sync,
    R: Send,
    F: Fn(&DecodeContext<'_>, &T) -> Result<R, CodecError> + Sync,
{
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let thread_count = workers.min(items.len());
    if thread_count <= 1 || items.len() < 4 {
        let local_arena = DecodeArena::new();
        let local_ctx = checkpoint.resume(&local_arena);
        return items.iter().map(|item| f(&local_ctx, item)).collect();
    }
    let chunk_size = items.len().div_ceil(thread_count);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(thread_count);
        for chunk in items.chunks(chunk_size) {
            let f_ref = &f;
            handles.push(scope.spawn(move || {
                let local_arena = DecodeArena::new();
                let local_ctx = checkpoint.resume(&local_arena);
                chunk
                    .iter()
                    .map(|item| f_ref(&local_ctx, item))
                    .collect::<Result<Vec<R>, CodecError>>()
            }));
        }
        let mut out = Vec::with_capacity(items.len());
        for handle in handles {
            let part = handle
                .join()
                .map_err(|_| CodecError::malformed("ASM incremental worker panicked"))??;
            out.extend(part);
        }
        Ok(out)
    })
}

/// Atomically commit one or more steps' [`AdditiveTraceTotals`] on `ctx` via
/// [`DecodeContext::try_transaction`]. On refusal, `ctx` counters remain
/// unchanged and all 4 resource dimensions (`RecursionDepth`,
/// `DecompressedBytes`, `RetainedBytes`, `Entities`) are probed to surface the
/// exact [`CodecError::ResourceLimit`].
fn commit_traces_on_ctx(
    ctx: &DecodeContext<'_>,
    traces: &[AdditiveTraceTotals],
) -> Result<(), CodecError> {
    let tx_arena = DecodeArena::new();
    match ctx.try_transaction(&tx_arena, |tx_ctx| {
        for trace in traces {
            if !trace.apply_to(tx_ctx) {
                return Err(());
            }
        }
        Ok(())
    }) {
        Ok(()) => Ok(()),
        Err(Rollback::Failed(()) | Rollback::Unfit) => {
            let probe_arena = DecodeArena::new();
            let probe_ctx = ctx.checkpoint().resume(&probe_arena);
            for trace in traces {
                if let Some(([decompressed, retained, entities], peak)) = trace.summary() {
                    if peak > 0 {
                        probe_recursion_depth(&probe_ctx, peak)?;
                    }
                    if decompressed > 0 {
                        // discarded-value: probing the decode context only to surface the ResourceLimit refusal
                        let _ = probe_ctx.begin_expand(ExpandSpec::Exact(decompressed))?;
                    }
                    if retained > 0 {
                        probe_ctx.retain_bytes(retained, "retain ASM incremental state")?;
                    }
                    if entities > 0 {
                        probe_ctx.charge_entities(entities, "admit ASM incremental entities")?;
                    }
                }
            }
            Err(CodecError::malformed(
                "ASM incremental resource trace refused by decode context",
            ))
        }
    }
}

fn probe_recursion_depth(ctx: &DecodeContext<'_>, depth: u64) -> Result<(), CodecError> {
    if depth == 0 {
        return Ok(());
    }
    let _guard = ctx.enter_nested("resolve ASM subtype reference")?;
    probe_recursion_depth(ctx, depth - 1)
}

fn expand_delta_to_whole_on_graph(
    graph: &LiveSlotGraph,
    delta: &mut Subphase0Delta,
    dirty_unknown_slots: &mut FastSet<i64>,
) {
    for (slot, _) in &graph.records {
        dirty_unknown_slots.insert(slot);
        match graph.kind(slot) {
            Some(RecordKind::Point) => {
                delta.dirty_points.push(slot);
            }
            Some(RecordKind::Vertex | RecordKind::TVertex) => {
                delta.dirty_vertices.push(slot);
            }
            Some(RecordKind::Edge | RecordKind::TEdge) => {
                delta.dirty_edges.push(slot);
                if graph.saved_free_edges.contains(slot) {
                    delta.dirty_saved_edges.push(slot);
                }
            }
            Some(RecordKind::Coedge | RecordKind::TCoedge) => {
                delta.dirty_coedges.push(slot);
            }
            Some(RecordKind::Loop) => {
                delta.dirty_loops.push(slot);
            }
            Some(RecordKind::Face) => {
                delta.dirty_faces.push(slot);
                if let Some(s) = graph.ref_at_slot(slot, 7) {
                    delta.dirty_surfaces.push(s);
                }
            }
            Some(RecordKind::Pcurve) => {
                delta.dirty_pcurves.push(slot);
            }
            Some(
                RecordKind::Straight
                | RecordKind::Ellipse
                | RecordKind::DegenerateCurve
                | RecordKind::Intcurve,
            ) => {
                delta.dirty_curves.push(slot);
            }
            Some(RecordKind::Shell) => {
                delta.dirty_shells.push(slot);
            }
            Some(RecordKind::RegionOrLump) => {
                delta.dirty_regions.push(slot);
            }
            Some(RecordKind::Body) => {
                delta.dirty_bodies.push(slot);
            }
            _ => {}
        }
        if (graph.flag(slot) & FLAG_ENDS_WITH_ATTRIB) != 0 {
            delta.dirty_attribs.push(slot);
        }
    }
    delta.sort_dedup_all();
}

fn find_emitted_curve_in(
    curve_units: &SlotPagedMap<Arc<CurveUnitResult>>,
    curve_id: &CurveId,
) -> Option<Arc<Curve>> {
    let slot = parse_entity_slot(curve_id.as_str())?;
    let cu = curve_units.get(slot)?;
    for (_, c) in &cu.curves {
        if &c.id == curve_id {
            return Some(Arc::clone(c));
        }
    }
    None
}

fn stats_add_kind(map: &mut BTreeMap<String, usize>, key: &str, count: usize) {
    if count == 0 {
        return;
    }
    if let Some(existing) = map.get_mut(key) {
        *existing += count;
    } else {
        map.insert(key.to_owned(), count);
    }
}

fn stats_sub_kind(map: &mut BTreeMap<String, usize>, key: &str, count: usize) {
    if count == 0 {
        return;
    }
    let remove = if let Some(existing) = map.get_mut(key) {
        if *existing <= count {
            true
        } else {
            *existing -= count;
            false
        }
    } else {
        false
    };
    if remove {
        map.remove(key);
    }
}

fn apply_unknown_face_stat(
    stats: &mut Stats,
    face_stat: &UnknownSurfaceFaceStat,
    count: usize,
    add: bool,
) {
    if count == 0 {
        return;
    }
    match face_stat {
        UnknownSurfaceFaceStat::MeshSentinel => {
            if add {
                stats.mesh_surface_faces += count;
            } else if let Some(next) = stats.mesh_surface_faces.checked_sub(count) {
                stats.mesh_surface_faces = next;
            } else {
                stats.mesh_surface_faces = 0;
            }
        }
        UnknownSurfaceFaceStat::Kind(kind) => {
            if add {
                stats_add_kind(&mut stats.unknown_surface_kinds, kind, count);
            } else {
                stats_sub_kind(&mut stats.unknown_surface_kinds, kind, count);
            }
        }
    }
}

fn reach_graph_child<'a>(
    graph: &'a LiveSlotGraph,
    slot_opt: Option<i64>,
    kind_ok: fn(RecordKind) -> bool,
    seen: &mut FastSet<i64>,
    reached: &mut Vec<(i64, &'a Record)>,
) -> Option<(i64, &'a Record)> {
    let s = slot_opt?;
    let k = graph.kind(s)?;
    if !kind_ok(k) {
        return None;
    }
    let rec = graph.record(s)?;
    if seen.insert(s) {
        reached.push((s, rec));
    }
    Some((s, rec))
}

/// Exact `face_children_dense` traversal over [`LiveSlotGraph`] (`given_up.rs:307-363`).
fn face_children_in_graph(graph: &LiveSlotGraph, face_slot: i64) -> Vec<(i64, &Record)> {
    let mut reached = Vec::new();
    let mut seen = FastSet::default();

    reach_graph_child(
        graph,
        graph.ref_at_slot(face_slot, 7),
        |k| k.is_analytic_surface() || k == RecordKind::Spline,
        &mut seen,
        &mut reached,
    );
    let mut next_loop = graph.ref_at_slot(face_slot, 4);
    while let Some(loop_slot) = next_loop {
        if graph.kind(loop_slot) != Some(RecordKind::Loop)
            || graph.ref_at_slot(loop_slot, 5) != Some(face_slot)
        {
            break;
        }
        let Some(lp_rec) = graph.record(loop_slot) else {
            break;
        };
        if !seen.insert(loop_slot) {
            break;
        }
        reached.push((loop_slot, lp_rec));

        let mut next_coedge = graph.ref_at_slot(loop_slot, 4);
        while let Some(ce_slot) = next_coedge {
            if !graph.kind(ce_slot).is_some_and(RecordKind::is_coedge)
                || graph.ref_at_slot(ce_slot, 8) != Some(loop_slot)
            {
                break;
            }
            let Some(ce_rec) = graph.record(ce_slot) else {
                break;
            };
            if !seen.insert(ce_slot) {
                break;
            }
            reached.push((ce_slot, ce_rec));

            reach_graph_child(
                graph,
                coedge_pcurve_ref(ce_rec),
                |k| k == RecordKind::Pcurve,
                &mut seen,
                &mut reached,
            );
            if let Some((e_slot, _)) = reach_graph_child(
                graph,
                graph.ref_at_slot(ce_slot, 6),
                RecordKind::is_edge,
                &mut seen,
                &mut reached,
            ) {
                reach_graph_child(
                    graph,
                    graph.ref_at_slot(e_slot, 8),
                    |k| k.is_analytic_curve() || k == RecordKind::Intcurve,
                    &mut seen,
                    &mut reached,
                );
                for field in [3_usize, 5] {
                    if let Some((_, v_rec)) = reach_graph_child(
                        graph,
                        graph.ref_at_slot(e_slot, field),
                        RecordKind::is_vertex,
                        &mut seen,
                        &mut reached,
                    ) {
                        reach_graph_child(
                            graph,
                            vertex_point_ref(v_rec),
                            |k| k == RecordKind::Point,
                            &mut seen,
                            &mut reached,
                        );
                    }
                }
            }
            next_coedge = graph.ref_at_slot(ce_slot, 3);
        }
        next_loop = graph.ref_at_slot(loop_slot, 3);
    }
    reached
}

/// Tracks which wave step last produced each `(SubphaseId, slot)` so
/// downstream steps in the same wave record exact [`InputSource`] provenance.
#[derive(Default)]
struct WaveProvenanceTracker {
    produced: BTreeMap<(SubphaseId, i64), u32>,
}

impl WaveProvenanceTracker {
    fn record(&mut self, subphase: SubphaseId, slot: i64, step: u32) {
        self.produced.insert((subphase, slot), step);
    }

    fn source_of(&self, subphase: SubphaseId, slot: i64, current_step: u32) -> InputSource {
        match self.produced.get(&(subphase, slot)) {
            Some(&step) if step == current_step => InputSource::ThisStep(subphase),
            Some(&step) => InputSource::PriorStepInWave { step, subphase },
            None => InputSource::WaveBase,
        }
    }
}

/// Parse the trailing numeric entity slot from `<prefix>:entity#<slot>` (or `...#<slot>:reversed`).
#[inline]
fn parse_entity_slot(id: &str) -> Option<i64> {
    let bytes = id.as_bytes();
    let mut i = bytes.len();
    let tail = loop {
        if i == 0 {
            return None;
        }
        i -= 1;
        if bytes[i] == b'#' {
            break &bytes[i + 1..];
        }
    };
    let mut end = 0;
    while end < tail.len() && tail[end] != b':' {
        end += 1;
    }
    let digits = &tail[..end];
    let (neg, digits) = match digits {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        rest => (false, rest),
    };
    if digits.is_empty() {
        return None;
    }
    let mut acc: i64 = 0;
    if neg {
        for &b in digits {
            if !b.is_ascii_digit() {
                return None;
            }
            acc = acc.checked_mul(10)?.checked_sub(i64::from(b - b'0'))?;
        }
    } else {
        for &b in digits {
            if !b.is_ascii_digit() {
                return None;
            }
            acc = acc.checked_mul(10)?.checked_add(i64::from(b - b'0'))?;
        }
    }
    Some(acc)
}

/// Whole-graph `Purpose::Unit` decode minted directly in `scope`
/// (`double_sided = false` constantly, matching baseline `Purpose::Unit`),
/// with zero thread-local namespace mutation.
pub fn decode_whole_unit_scoped(
    ctx: &DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    tables: (Option<&KernelHeader>, &SubtypeTable),
    shared: Option<&StreamCarriers<'_>>,
    stream: &str,
    scope: &BrepIdScope,
) -> Result<ScopedAsmBrep, CodecError> {
    let mut brep = decode_graph_with_workers(
        ctx,
        records,
        tables,
        stream,
        scope.format(),
        Purpose::Unit(bytes),
        (shared, 1),
    )?;
    if let Some(ns) = scope.namespace() {
        let minter = ScopeMinter::new(scope.format(), Some(scope));
        brep = minter.qualify_brep(brep)?;
        // Keep `AttributeValue::Reference` strictly source-local per §6.1!
        let qualified_prefix = format!("{}:brep/{ns}/", scope.format());
        let unqualified_prefix = format!("{}:", scope.format());
        for attribute in &mut brep.attributes {
            for value in attribute.values.iter_mut().flatten() {
                if let cadmpeg_ir::attributes::AttributeValue::Reference(reference) = value {
                    if reference.starts_with(&qualified_prefix) {
                        reference
                            .replace_range(unqualified_prefix.len()..qualified_prefix.len(), "");
                    }
                }
            }
        }
    }
    Ok(ScopedAsmBrep::minted_in(scope, brep))
}

/// Whole-graph `Purpose::Unit` decode with unqualified local IDs
/// (`double_sided = false` constantly).
pub fn decode_whole_unit_local(
    ctx: &DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    tables: (Option<&KernelHeader>, &SubtypeTable),
    shared: Option<&StreamCarriers<'_>>,
    stream: &str,
    format: IdFormat,
) -> Result<LocalAsmBrep, CodecError> {
    let brep = decode_graph_with_workers(
        ctx,
        records,
        tables,
        stream,
        format,
        Purpose::Unit(bytes),
        (shared, 1),
    )?;
    Ok(LocalAsmBrep::from_unqualified(brep))
}

/// Whole-graph `Purpose::State` fallback decode with unqualified local IDs
/// (retains `face_sidedness` so double-sided containment applies in `BodyKind`).
pub fn decode_whole_state_local(
    ctx: &DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    tables: (Option<&KernelHeader>, &SubtypeTable),
    shared: Option<&StreamCarriers<'_>>,
    stream: &str,
    format: IdFormat,
) -> Result<LocalAsmBrep, CodecError> {
    let brep = decode_graph_with_workers(
        ctx,
        records,
        tables,
        stream,
        format,
        Purpose::State(bytes),
        (shared, 1),
    )?;
    Ok(LocalAsmBrep::from_unqualified(brep))
}
